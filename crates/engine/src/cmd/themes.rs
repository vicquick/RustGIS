//! Map themes (#4887): record which of a map's layers, web tile layers and groups are visible,
//! and switch the map between such records.

use std::collections::{HashMap, HashSet};

use rustgis_map::Map;
use rustgis_map::layout::ElementKind;
use rustgis_map::themes::{MAX_THEME_NAME, MAX_THEMES, MapTheme};
use serde_json::{Value, json};

use crate::notice_text::NoticeText;
use crate::project::{Project, StyleItem, Tally, short_name};

use super::items::{LabelsPut, put_style, style_misfit};
use super::navigate::map_at;
use super::ps;
use crate::{CmdResult, CommandSpec as C, OnACopy, Session};

pub fn commands() -> Vec<C> {
    vec![
        C::new("map.theme.add", "New Map Theme", "Layers", add).inputs(map_inputs).roles(&[]).effects(crate::policy::Effects::NONE)
            .on_a_copy(OnACopy::UnlessItTouchesFiles)
            .params(r#"{"name": string (at most 120 characters; a number is added when another theme of the map has it), "styles"?: [{"layer": name|id, "style": a project style's name}] (the styles the theme draws those layers with; the others stay as the map draws them), "map"?: name (default: the active map)} — records which of the map's layers, web tile layers and groups are visible now"#),
        C::new("map.theme.apply", "Apply Map Theme", "Layers", apply).inputs(theme_inputs).roles(&[]).effects(crate::policy::Effects::NONE)
            .on_a_copy(OnACopy::UnlessItTouchesFiles)
            .params(r#"{"name": string, "map"?: name (default: the active map)} — shows and hides layers, web tile layers and groups as the theme records them, one undo step; what it doesn't record keeps its visibility, as does a web tile layer whose name doesn't say which record is its own; layers it names a style for take it, as style.apply does"#),
        C::new("map.theme.update", "Update Map Theme", "Layers", update).inputs(theme_inputs).roles(&[]).effects(crate::policy::Effects::NONE)
            .on_a_copy(OnACopy::UnlessItTouchesFiles)
            .params(r#"{"name": string, "styles"?: [{"layer": name|id, "style": a project style's name | null (none)}] (changes the styles of those layers), "map"?: name (default: the active map)} — records the map's visibility now in place of the theme's; layers still in the map keep the styles it names for them"#),
        C::new("map.theme.rename", "Rename Map Theme", "Layers", rename).inputs(theme_inputs).roles(&[]).effects(crate::policy::Effects::NONE)
            .on_a_copy(OnACopy::UnlessItTouchesFiles)
            .params(r#"{"name": string, "newName": string (at most 120 characters; a number is added when another theme of the map has it), "map"?: name}"#),
        C::new("map.theme.remove", "Remove Map Theme", "Layers", remove).inputs(theme_inputs).roles(&[]).effects(crate::policy::Effects::NONE)
            .on_a_copy(OnACopy::UnlessItTouchesFiles)
            .params(r#"{"name": string, "map"?: name} — a layout's map frame that follows it shows the map's layers again, and a notice names the frame"#),
        C::new("map.themes", "Map Themes", "Layers", list).inputs(map_inputs).roles(&[]).effects(crate::policy::Effects::NONE)
            .view()
            .params(r#"{"map"?: name (default: the active map)} → [{name, visible: [names it shows], hidden: [names it hides], uncovered: how many of the map's it doesn't record, shared: how many web tile layers its records can't tell apart by name, missing: how many it records that the map no longer has, styles?: [{layer, style}] (when it names any)}], counting layers, web tile layers and groups"#),
    ]
}

/// The name given under `key`, trimmed and within the limit.
fn given_name(p: &Value, key: &str) -> Result<String, String> {
    let name = ps(p, key).map(str::trim).filter(|n| !n.is_empty()).ok_or_else(|| format!("{key} is required"))?;
    super::within(key, "a map theme's name", name, MAX_THEME_NAME)
}

/// The map and theme `p` names; the theme by its name, ignoring case.
fn theme_at(input: &impl super::InputSource, p: &Value) -> Result<(usize, usize), String> {
    let mi = map_at(input, p)?;
    let name = ps(p, "name").map(str::trim).filter(|n| !n.is_empty()).ok_or("name is required")?;
    let context = input.input_context();
    let ti = context.project.maps.get(mi).and_then(|m| m.theme_index(name));
    Ok((mi, ti.ok_or_else(|| format!("no map theme '{name}'"))?))
}

/// The styles `p` gives for layers of the map: each layer's id, and its style's name or none.
fn given_styles(s: &Session, mi: usize, p: &Value) -> Result<Vec<(u32, Option<String>)>, String> {
    let items = match p.get("styles") {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(items)) => items,
        Some(_) => return Err("styles is a list of {\"layer\": name or id, \"style\": style name}".into()),
    };
    let map = s.project.maps.get(mi).ok_or("no map")?;
    super::at_most("styles", "a theme of this map", items, map.layers.len())?;
    let mut out: Vec<(u32, Option<String>)> = Vec::with_capacity(items.len());
    let mut given = HashSet::new();
    for item in items {
        let layer = super::given_layer(map, item, "layer").ok_or("each of styles needs a \"layer\": its name or id")??;
        if !given.insert(layer.id) {
            return Err(format!("layer '{}' is listed twice in styles", layer.name));
        }
        let style = match item.get("style") {
            Some(Value::Null) => None,
            // The layer's own style of that name first (QGIS's), else a project style.
            Some(Value::String(name)) if layer.style_named(name).is_some() => layer.style_named(name).map(str::to_string),
            Some(Value::String(name)) => {
                let named = s.project.styles.iter().find(|t| t.name.eq_ignore_ascii_case(name));
                let style = named.ok_or_else(|| format!("no style '{name}'"))?;
                if let Some(why) = style_misfit(&style.name, style, layer) {
                    return Err(why);
                }
                Some(style.name.clone())
            }
            _ => return Err("each of styles needs a \"style\": a project style's name".into()),
        };
        out.push((layer.id, style));
    }
    Ok(out)
}

/// Records for each layer `theme` shows that has styles of its own the one it is drawn with now, as
/// a QGIS theme does. A layer it hides keeps the style it is in, so it names none of the layer's.
pub(crate) fn record_layer_styles(map: &Map, theme: &mut MapTheme) {
    for item in &mut theme.layers {
        let Some(l) = map.layer(item.id).filter(|l| l.has_other_styles()) else { continue };
        if item.visible {
            item.style = Some(l.current_style().to_string());
        } else if item.style.as_deref().is_some_and(|s| l.style_named(s).is_some()) {
            item.style = None;
        }
    }
}

/// Gives the layers of `theme` the styles [`given_styles`] read.
fn set_styles(theme: &mut MapTheme, styles: Vec<(u32, Option<String>)>) {
    let mut styles: HashMap<u32, Option<String>> = styles.into_iter().collect();
    for layer in &mut theme.layers {
        if let Some(style) = styles.remove(&layer.id) {
            layer.style = style;
        }
    }
}

/// What putting a theme's styles on its layers left to say.
#[derive(Default)]
struct StylesPut {
    /// The layers drawn with the style the theme names, and whether any looks other than before.
    styled: Vec<u32>,
    changed: bool,
    labels: LabelsPut,
    /// The fills No Fill hid that are dropped.
    fills: Vec<String>,
    /// The styles not put on their layers, each with its layer and why.
    refused: Vec<String>,
    /// Whether a layer's own style it switched to places labels elsewhere than a lock holds.
    relock: bool,
}

/// Draws the layers of `map` with the styles `theme` names for them, as `style.apply` does.
fn put_styles(map: &mut Map, theme: &MapTheme, styles: &[StyleItem]) -> StylesPut {
    let mut done = StylesPut::default();
    for recorded in &theme.layers {
        let Some(name) = &recorded.style else { continue };
        // One removed since the theme was made is counted with those missing.
        let Some(layer) = map.layer_mut(recorded.id) else { continue };
        if layer.style_named(name).is_some() {
            let labels = layer.labels.clone();
            let switched = layer.use_style(name).unwrap_or(false);
            done.changed |= switched;
            done.relock |= switched && !super::labels::lock_holds(layer, &labels);
            done.styled.push(layer.id);
            continue;
        }
        let refused = |why: &str| format!("'{}' on '{}' ({why})", short_name(name), short_name(&layer.name));
        let Some(style) = styles.iter().find(|s| s.name.eq_ignore_ascii_case(name)) else {
            done.refused.push(refused("no such style"));
            continue;
        };
        if style_misfit(name, style, layer).is_some() {
            done.refused.push(refused("made for another kind of layer"));
            continue;
        }
        let before = (layer.renderer.clone(), layer.labels.clone(), layer.transparency);
        let (fill, put) = put_style(layer, style.clone());
        done.changed |= fill.is_some() || before != (layer.renderer.clone(), layer.labels.clone(), layer.transparency);
        done.fills.extend(fill);
        done.labels.add(put);
        done.styled.push(layer.id);
    }
    done
}

/// Puts the styles `theme` names on `copy`, a copy of its map showing the theme on a layout's page
/// ([`rustgis_map::layout::Layout::with_themes_finished`]): one that can't be put leaves its layer
/// drawn as the map draws it, and is returned, with its layer and why.
pub(crate) fn style_copy(copy: &mut Map, theme: &MapTheme, styles: &[StyleItem]) -> Vec<String> {
    if !theme.names_styles() {
        return Vec::new();
    }
    let mut put = put_styles(copy, theme, styles);
    // The copy's labels are placed anew, as the map's would be.
    if put.labels.take_relock() | put.relock {
        copy.label_lock = None;
        copy.label_lock_line_anchors.clear();
    }
    put.refused
}

/// Says the styles of map themes [`style_copy`] couldn't put on the copies a page drew, each once.
pub(crate) fn say_copy_styles(s: &mut Session, refused: std::collections::BTreeSet<String>) {
    if refused.is_empty() {
        return;
    }
    let text = "{n} style(s) of map themes not applied, their layers drawn as the map draws them: {styles}";
    let args = [("n", refused.len().to_string().into()), ("styles", named(refused.into_iter().collect::<Vec<_>>()).into())];
    s.notify_text(NoticeText::format(text, args), false);
}

/// Says what [`put_styles`] left out of the theme `name`, put on the map `mi`.
fn say_styles(s: &mut Session, mi: usize, name: &str, mut put: StylesPut) {
    let Some(map) = s.project.maps.get_mut(mi) else { return };
    // The labels' lock is this map's, which needn't be the active one.
    if put.labels.take_relock() | put.relock {
        map.label_lock = None;
        map.label_lock_line_anchors.clear();
    }
    let areas = super::design::display_area_messages(map.layers.iter().filter(|l| put.styled.contains(&l.id)));
    for fill in put.fills {
        super::layer::notify_no_fill_dropped(s, Some(fill));
    }
    if let Some(notice) = areas {
        s.notify(notice, false);
    }
    put.labels.say(s, &format!("map theme {name}"), "the layers the styles were made from");
    if !put.refused.is_empty() {
        let text = "{n} style(s) of map theme '{name}' not applied: {styles}";
        let args = [("n", put.refused.len().to_string().into()), ("name", name.to_string().into()), ("styles", named(put.refused).into())];
        s.notify_text(NoticeText::format(text, args), false);
    }
}

/// `items` in one line, the first ten of them and how many more.
fn named(items: impl IntoIterator<Item = String, IntoIter: ExactSizeIterator>) -> String {
    const NAMED: usize = 10;
    let items = items.into_iter();
    let more = items.len().saturating_sub(NAMED);
    let mut out = items.take(NAMED).collect::<Vec<_>>().join(", ");
    if more > 0 {
        out.push_str(&format!(" and {more} more"));
    }
    out
}

/// Binds the map and the layers a theme records or shows.
fn map_inputs(input: &super::InputContext<'_>, p: &Value) -> Result<super::Inputs, String> {
    let map = input.project.maps.get(map_at(input, p)?).ok_or("no map")?;
    let mut inputs = super::Inputs::layers(map.layers.iter().map(|l| (map, l)));
    inputs.maps.push(map.instance_id());
    Ok(inputs)
}

/// As [`map_inputs`], and the theme named: freezes its recorded visibility choices plus the map's
/// groups and web tile layer instances so a change to any of them after a review asks for a new
/// one.
fn theme_inputs(input: &super::InputContext<'_>, p: &Value) -> Result<super::Inputs, String> {
    use std::hash::{DefaultHasher, Hash, Hasher};
    let (mi, ti) = theme_at(input, p)?;
    let mut inputs = map_inputs(input, p)?;
    let map = input.project.maps.get(mi).ok_or("no map")?;
    let theme = map.themes.get(ti).ok_or("no map theme")?;
    let mut digest = DefaultHasher::new();
    theme.name.hash(&mut digest);
    theme.layers.len().hash(&mut digest);
    for e in &theme.layers {
        (e.id, e.visible, &e.style).hash(&mut digest);
        // The style it draws the layer with, which may be replaced by another of its name.
        if let Some(name) = &e.style
            && let Some(style) = input.project.styles.iter().find(|s| s.name.eq_ignore_ascii_case(name))
        {
            serde_json::to_string(style).map_err(|e| e.to_string())?.hash(&mut digest);
        }
    }
    theme.groups.len().hash(&mut digest);
    for e in &theme.groups {
        (e.id, e.visible).hash(&mut digest);
    }
    theme.tiles.len().hash(&mut digest);
    for t in &theme.tiles {
        (&t.name, t.visible).hash(&mut digest);
    }
    map.groups.len().hash(&mut digest);
    for g in &map.groups {
        g.id.hash(&mut digest);
    }
    map.tiles.len().hash(&mut digest);
    for t in &map.tiles {
        (&t.id, &t.name, &t.url, &t.connection, t.reads_anonymously(&t.url)).hash(&mut digest);
    }
    inputs.state = json!({"theme": ti, "name": theme.name, "digest": digest.finish()});
    Ok(inputs)
}

/// `base`, numbered when another of the map's themes (not `own`) has it, ignoring case.
fn unique_name(map: &Map, own: Option<usize>, base: &str) -> String {
    let taken = |n: &str| map.theme_index(n).is_some_and(|i| Some(i) != own);
    super::numbered_within(base, MAX_THEME_NAME, taken)
}

fn add(s: &mut Session, p: &Value) -> CmdResult {
    let mi = map_at(s, p)?;
    let given = given_name(p, "name")?;
    let styles = given_styles(s, mi, p)?;
    let map = s.project.maps.get_mut(mi).ok_or("no map")?;
    if map.themes.len() >= MAX_THEMES {
        return Err(format!("a map keeps at most {MAX_THEMES} themes"));
    }
    let name = unique_name(map, None, &given);
    let mut theme = map.record_theme(name.clone())?;
    record_layer_styles(map, &mut theme);
    set_styles(&mut theme, styles);
    let ti = map.themes.len();
    map.themes.push(theme);
    super::say_name_cut(s, "New Map Theme", "the name given", &given, &name);
    say_shared_tile_names(s, mi, ti);
    Ok(json!({"name": name}))
}

/// Says how many web tile layers theme `ti` leaves as they are for their name's sake.
fn say_shared_tile_names(s: &mut Session, mi: usize, ti: usize) {
    let Some(map) = s.project.maps.get(mi) else { return };
    let (Some(theme), Some(state)) = (map.themes.get(ti), map.theme_state(ti)) else { return };
    if state.shared > 0 {
        let text = "Map theme '{name}' leaves {n} web tile layer(s) as they are: their name alone doesn't say which of its records is theirs. Give web tile layers different names and update the theme";
        let args = [("name", theme.name.clone().into()), ("n", state.shared.to_string().into())];
        s.notify_text(NoticeText::format(text, args), false);
    }
}

fn apply(s: &mut Session, p: &Value) -> CmdResult {
    let (mi, ti) = theme_at(s, p)?;
    let map = s.project.maps.get_mut(mi).ok_or("no map")?;
    let theme = map.themes.get(ti).cloned().ok_or("no map theme")?;
    let name = theme.name.clone();
    let done = map.apply_theme(ti).ok_or("no map theme")?;
    let put = put_styles(map, &theme, &s.project.styles);
    let styled = put.styled.len();
    // Nothing shown, hidden or drawn otherwise is no edit: no undo step.
    if done.changed == 0 && !put.changed {
        s.request_only = true;
    }
    let (uncovered, shared, missing) = (done.uncovered, done.shared, done.missing);
    let text = match (uncovered, missing) {
        (0, 0) => None,
        (_, 0) => Some("Theme '{name}' doesn't cover {uncovered} layer(s) or group(s) of this map: their visibility is left as it was"),
        (0, _) => Some("Theme '{name}' records {missing} layer(s) or group(s) that are no longer in this map"),
        _ => Some(
            "Theme '{name}' doesn't cover {uncovered} layer(s) or group(s) of this map: their visibility is left as it was. It also records {missing} layer(s) or group(s) that are no longer in this map",
        ),
    };
    if let Some(text) = text {
        let args = [("name", name.clone().into()), ("uncovered", uncovered.to_string().into()), ("missing", missing.to_string().into())];
        s.notify_text(NoticeText::format(text, args), false);
    }
    say_shared_tile_names(s, mi, ti);
    say_styles(s, mi, &name, put);
    let mut out = json!({"name": name, "changed": done.changed, "uncovered": uncovered, "shared": shared, "missing": missing});
    if theme.names_styles() {
        out["styled"] = json!(styled);
    }
    Ok(out)
}

fn update(s: &mut Session, p: &Value) -> CmdResult {
    let (mi, ti) = theme_at(s, p)?;
    let styles = given_styles(s, mi, p)?;
    let map = s.project.maps.get_mut(mi).ok_or("no map")?;
    let name = map.themes.get(ti).map(|t| t.name.clone()).ok_or("no map theme")?;
    let mut now = map.record_theme(name.clone())?;
    let theme: &mut MapTheme = map.themes.get_mut(ti).ok_or("no map theme")?;
    now.keep_styles(theme);
    // A layer with styles of its own: the one drawn now, as Replace in QGIS records it.
    record_layer_styles(map, &mut now);
    let theme: &mut MapTheme = map.themes.get_mut(ti).ok_or("no map theme")?;
    set_styles(&mut now, styles);
    if *theme == now {
        s.request_only = true;
    } else {
        *theme = now;
    }
    say_shared_tile_names(s, mi, ti);
    Ok(json!({"name": name}))
}

fn rename(s: &mut Session, p: &Value) -> CmdResult {
    let new = given_name(p, "newName")?;
    let (mi, ti) = theme_at(s, p)?;
    let map = s.project.maps.get_mut(mi).ok_or("no map")?;
    let name = unique_name(map, Some(ti), &new);
    let theme = map.themes.get_mut(ti).ok_or("no map theme")?;
    if theme.name == name {
        s.request_only = true;
    } else {
        let old = std::mem::replace(&mut theme.name, name.clone());
        let map = map.name.clone();
        // The frames that follow it still do (#4887).
        for e in s.project.layouts.iter_mut().flat_map(|l| &mut l.elements) {
            if let ElementKind::MapFrame { map: shown, theme: Some(theme), .. } = &mut e.kind
                && shown.eq_ignore_ascii_case(&map)
                && theme.to_lowercase() == old.to_lowercase()
            {
                theme.clone_from(&name);
            }
        }
    }
    super::say_name_cut(s, "Rename Map Theme", "the name given", &new, &name);
    Ok(json!({"name": name}))
}

fn remove(s: &mut Session, p: &Value) -> CmdResult {
    let (mi, ti) = theme_at(s, p)?;
    let map = s.project.maps.get_mut(mi).ok_or("no map")?;
    map.themes.remove(ti);
    Ok(Value::Null)
}

/// Says what the map theme that map frame `id` of layout `li` was just given leaves to its map
/// (#4887): the items it doesn't record, and the web tile layers its names don't tell apart.
pub(super) fn say_frame_theme(s: &mut Session, li: usize, id: u32) {
    let Some(ElementKind::MapFrame { map, theme: Some(name), .. }) = s.project.layouts.get(li).and_then(|l| l.element(id)).map(|e| &e.kind)
    else {
        return;
    };
    let Some(mi) = s.project.maps.iter().position(|m| m.is_called(map)) else { return };
    let Some(map) = s.project.maps.get(mi) else { return };
    let Some(ti) = map.theme_index(name) else { return };
    let Some(state) = map.theme_state(ti) else { return };
    let unrecorded = state.layers.iter().chain(&state.groups).chain(&state.tiles).filter(|v| v.is_none()).count();
    let uncovered = unrecorded.saturating_sub(state.shared);
    if uncovered > 0 {
        let text = "Theme '{name}' doesn't cover {uncovered} layer(s) or group(s) of this map: the frame shows them as the map does";
        let args = [("name", name.clone().into()), ("uncovered", uncovered.to_string().into())];
        s.notify_text(NoticeText::format(text, args), false);
    }
    say_shared_tile_names(s, mi, ti);
}

/// Takes the map theme from every map frame that follows one its map doesn't have (the theme
/// removed, another map given, a layout file or a hand edit): it shows its map's layers again
/// (#4887), and this says which frames. The others keep theirs, spelled as the map has it; so does
/// a frame whose map isn't there, which draws no map until one of that name is. None when none
/// changed.
pub(crate) fn settle_frame_themes(project: &mut Project) -> Option<NoticeText> {
    let mut gone = Tally::default();
    let maps = &project.maps;
    for l in &mut project.layouts {
        for e in &mut l.elements {
            let ElementKind::MapFrame { map, theme, .. } = &mut e.kind else { continue };
            let Some(m) = maps.iter().find(|m| m.is_called(map)) else { continue };
            let Some(name) = theme.take() else { continue };
            // As a file's themes are cut, so the two still match ([`Map::repair_themes`]).
            let cut: String = name.trim().chars().take(MAX_THEME_NAME).collect();
            *theme = m.theme_index(cut.trim_end()).and_then(|i| m.themes.get(i)).map(|t| t.name.clone());
            if theme.is_none() {
                let frame = if e.name.trim().is_empty() { "Map Frame" } else { e.name.as_str() };
                gone.add(1, &format!("{}: {}, {}", short_name(&l.name), short_name(frame), short_name(&cut)));
            }
        }
    }
    (gone.count() > 0).then(|| {
        NoticeText::format(
            "{n} map frame(s) followed a map theme their map doesn't have, and show the layers their map shows instead (layout, frame and theme: {places})",
            [("n", gone.count().to_string().into()), ("places", gone.places())],
        )
    })
}

fn list(s: &mut Session, p: &Value) -> CmdResult {
    let map = s.project.maps.get(map_at(s, p)?).ok_or("no map")?;
    let names: Vec<&str> = (map.layers.iter().map(|l| l.name.as_str()))
        .chain(map.groups.iter().map(|g| g.name.as_str()))
        .chain(map.tiles.iter().map(|t| t.name.as_str()))
        .collect();
    let themes = map.themes.iter().enumerate().map(|(i, theme)| {
        let state = map.theme_state(i).unwrap_or_default();
        let recorded: Vec<Option<bool>> = state.layers.into_iter().chain(state.groups).chain(state.tiles).collect();
        let those = |visible| -> Vec<&str> { names.iter().zip(&recorded).filter(|(_, v)| **v == Some(visible)).map(|(n, _)| *n).collect() };
        let uncovered = recorded.iter().filter(|v| v.is_none()).count().saturating_sub(state.shared);
        let mut out = json!({"name": theme.name, "visible": those(true), "hidden": those(false), "uncovered": uncovered, "shared": state.shared, "missing": state.missing});
        if theme.names_styles() {
            let styles = theme.layers.iter().filter_map(|l| Some(json!({"layer": map.layer(l.id)?.name, "style": l.style.as_ref()?})));
            out["styles"] = Value::Array(styles.collect());
        }
        out
    });
    Ok(Value::Array(themes.collect()))
}

//! Map themes: named sets of a map's layers with the styles they are drawn with
//! ([`rustgis_map::theme`]), to put the map into or to show in a layout's frames.

use rustgis_map::theme::{MAX_THEME_NAME, MAX_THEMES, MapTheme, ThemeLayer};
use serde_json::{Value, json};

use super::navigate::{map_at, map_inputs, map_with_layers_inputs};
use super::{at_most, given_layer, name_given, ps};
use crate::policy::Effects;
use crate::project::short_name;
use crate::{CmdResult, CommandSpec as C, Session};

pub fn commands() -> Vec<C> {
    vec![
        C::new("theme.set", "Set Map Theme", "Layers › Map Themes", set).inputs(map_inputs).roles(&[]).effects(Effects::NONE)
            .params(r#"{"name": string (a theme of that name is replaced), "layers": [{"layer": name|id, "style"?: a project style's name (default: as the map draws the layer)}] (the layers it shows; every other one is hidden), "map"?: name (default: the active map)}"#),
        C::new("theme.save", "Save Map Theme", "Layers › Map Themes", save).inputs(map_inputs).roles(&[]).effects(Effects::NONE)
            .params(r#"{"name": string (a theme of that name is replaced; it takes the layers the map shows now, without styles), "map"?: name (default: the active map)}"#),
        C::new("theme.apply", "Apply Map Theme", "Layers › Map Themes", apply).inputs(map_with_layers_inputs).roles(&[]).effects(Effects::NONE)
            .params(r#"{"name": string (shows its layers, hides the others and applies its styles as style.apply does), "map"?: name (default: the active map)}"#),
        C::new("theme.remove", "Remove Map Theme", "Layers › Map Themes", remove).inputs(map_inputs).roles(&[]).effects(Effects::NONE)
            .params(r#"{"name": string, "map"?: name (default: the active map)}"#),
        C::new("info.themes", "List Map Themes", "Layers › Map Themes", list).inputs(map_inputs).roles(&[]).effects(Effects::NONE).view()
            .params(r#"{"map"?: name (default: the active map)} → {map, themes: [{name, layers: [{layer: id, name (null: the map no longer has it), style?}]}]}"#),
    ]
}

/// The theme's name `p` gives.
fn theme_name(p: &Value) -> Result<String, String> {
    name_given(p, "a map theme's name", MAX_THEME_NAME)?.ok_or_else(|| "name is required".into())
}

/// The layers `p` lists, looked up in the map and its styles in the project.
fn listed_layers(s: &Session, mi: usize, p: &Value) -> Result<Vec<ThemeLayer>, String> {
    let map = s.project.maps.get(mi).ok_or("no map")?;
    let Some(Value::Array(items)) = p.get("layers") else {
        return Err("layers is a list of {\"layer\": name or id, \"style\"?: style name}".into());
    };
    at_most("layers", "a theme of this map", items, map.layers.len())?;
    let mut out: Vec<ThemeLayer> = Vec::with_capacity(items.len());
    for item in items {
        let layer = given_layer(map, item, "layer").ok_or("each of layers needs a \"layer\": its name or id")??;
        if out.iter().any(|l| l.layer == layer.id) {
            return Err(format!("layer '{}' is listed twice", layer.name));
        }
        let style = match item.get("style") {
            None | Some(Value::Null) => None,
            Some(Value::String(name)) => {
                let style =
                    s.project.styles.iter().find(|t| t.name.eq_ignore_ascii_case(name)).ok_or_else(|| format!("no style '{name}'"))?;
                if let Some(why) = super::items::style_misfit(&style.name, style, layer) {
                    return Err(why);
                }
                Some(style.name.clone())
            }
            Some(_) => return Err("style is a project style's name".into()),
        };
        out.push(ThemeLayer { layer: layer.id, style });
    }
    Ok(out)
}

/// Puts `theme` on the map `mi`, refusing one more than a map takes.
fn put(s: &mut Session, mi: usize, theme: MapTheme) -> CmdResult {
    let map = s.project.maps.get_mut(mi).ok_or("no map")?;
    if map.themes.len() >= MAX_THEMES && map.theme(&theme.name).is_none() {
        return Err(format!("a map takes at most {MAX_THEMES} themes"));
    }
    let (name, layers) = (theme.name.clone(), theme.layers.len());
    let replaced = map.put_theme(theme);
    Ok(json!({"theme": name, "layers": layers, "replaced": replaced}))
}

fn set(s: &mut Session, p: &Value) -> CmdResult {
    let (mi, name) = (map_at(s, p)?, theme_name(p)?);
    let layers = listed_layers(s, mi, p)?;
    put(s, mi, MapTheme { name, layers })
}

fn save(s: &mut Session, p: &Value) -> CmdResult {
    let (mi, name) = (map_at(s, p)?, theme_name(p)?);
    let layers = s.project.maps.get(mi).ok_or("no map")?.shown_theme_layers();
    put(s, mi, MapTheme { name, layers })
}

fn apply(s: &mut Session, p: &Value) -> CmdResult {
    let mi = map_at(s, p)?;
    let name = ps(p, "name").ok_or("name is required")?;
    let styles = &s.project.styles;
    let map = s.project.maps.get_mut(mi).ok_or("no map")?;
    let theme = map.theme(name).cloned().ok_or_else(|| format!("no map theme '{name}' in {}", map.name))?;
    map.show_theme(&theme);
    let mut labels = super::items::LabelsPut::default();
    let (mut fills, mut refused, mut restyled) = (Vec::new(), Vec::new(), Vec::new());
    let mut gone = 0usize;
    for listed in &theme.layers {
        let Some(layer) = map.layer_mut(listed.layer) else {
            gone = gone.saturating_add(1);
            continue;
        };
        let Some(style) = &listed.style else { continue };
        match styles.iter().find(|t| t.name.eq_ignore_ascii_case(style)) {
            None => refused.push(format!("no style '{}' for {}", short_name(style), short_name(&layer.name))),
            Some(style) => match super::items::style_misfit(&style.name, style, layer) {
                Some(why) => refused.push(why),
                None => {
                    let (fill, put) = super::items::put_style(layer, style.clone());
                    fills.extend(fill);
                    labels.add(put);
                    restyled.push(layer.id);
                }
            },
        }
    }
    // The labels' lock is this map's, which needn't be the active one.
    if labels.take_relock() {
        map.label_lock = None;
        map.label_lock_line_anchors.clear();
    }
    let areas = super::design::display_area_messages(map.layers.iter().filter(|l| restyled.contains(&l.id)));
    for fill in fills {
        super::layer::notify_no_fill_dropped(s, Some(fill));
    }
    if let Some(notice) = areas {
        s.notify(notice, false);
    }
    labels.say(s, &format!("map theme {}", theme.name), "the layers the styles were made from");
    if gone > 0 {
        s.warn(format!("{gone} layer(s) of map theme '{}' are no longer in the map", short_name(&theme.name)));
    }
    if !refused.is_empty() {
        let n = refused.len();
        let more = n.saturating_sub(10);
        refused.truncate(10);
        let more = if more > 0 { format!("; and {more} more") } else { String::new() };
        s.warn(format!("{n} style(s) of map theme '{}' not applied: {}{more}", short_name(&theme.name), refused.join("; ")));
    }
    Ok(json!({"theme": theme.name, "layers": theme.layers.len().saturating_sub(gone), "styled": restyled.len()}))
}

fn remove(s: &mut Session, p: &Value) -> CmdResult {
    let mi = map_at(s, p)?;
    let name = ps(p, "name").ok_or("name is required")?;
    let map = s.project.maps.get_mut(mi).ok_or("no map")?;
    if map.remove_theme(name) { Ok(Value::Null) } else { Err(format!("no map theme '{name}' in {}", map.name)) }
}

fn list(s: &mut Session, p: &Value) -> CmdResult {
    let map = s.project.maps.get(map_at(s, p)?).ok_or("no map")?;
    let layer = |l: &ThemeLayer| {
        let mut out = json!({"layer": l.layer, "name": map.layer(l.layer).map(|l| &l.name)});
        if let Some(style) = &l.style {
            out["style"] = json!(style);
        }
        out
    };
    let themes: Vec<Value> =
        map.themes.iter().map(|t| json!({"name": t.name, "layers": t.layers.iter().map(layer).collect::<Vec<_>>()})).collect();
    Ok(json!({"map": map.name, "themes": themes}))
}

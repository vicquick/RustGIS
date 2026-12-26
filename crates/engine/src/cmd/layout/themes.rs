//! Map themes on a page: the frames that show one are drawn from a copy of their map put into the
//! theme, so the project's maps stay as they are.

use std::collections::BTreeSet;

use rustgis_map::Map;
use rustgis_map::layout::{ElementKind, Layout};

use crate::Session;
use crate::cmd::items::{LabelsPut, label_field_notice, put_style, style_misfit};
use crate::project::{StyleItem, short_name};

/// The most themes, styles or fields a notice names; the rest are counted.
const NAMED: usize = 10;

/// What the pages drawn leave out of the themes their frames ask for, each thing once whatever
/// the pages, for one notice a kind.
#[derive(Default)]
pub struct ThemeNotes {
    /// Themes frames name that their map doesn't have, with the map's name.
    unknown: BTreeSet<(String, String)>,
    /// Theme fields a series' index layer doesn't have, with the layer's name.
    no_field: BTreeSet<(String, String)>,
    /// Styles that couldn't be drawn, each said with its layer and why.
    no_style: BTreeSet<String>,
    /// The styles put on a map's layers, by the map, the theme and the layer: a layer drawn on
    /// many pages says what its labels lost once.
    styled: BTreeSet<(u64, String, u32)>,
    labels: LabelsPut,
}

/// `items` in one line, the first [`NAMED`] of them and how many more.
fn named(items: impl ExactSizeIterator<Item = String>) -> String {
    let more = items.len().saturating_sub(NAMED);
    let mut out = items.take(NAMED).collect::<Vec<_>>().join(", ");
    if more > 0 {
        out.push_str(&format!(" and {more} more"));
    }
    out
}

impl ThemeNotes {
    /// What a page's frames don't show of the themes they ask for, one line a kind.
    fn missing(&self) -> Vec<String> {
        let pairs = |pairs: &BTreeSet<(String, String)>, of: &str| {
            named(pairs.iter().map(|(a, b)| format!("'{}' {of} '{}'", short_name(a), short_name(b))))
        };
        let mut out = Vec::new();
        if !self.unknown.is_empty() {
            let (n, names) = (self.unknown.len(), pairs(&self.unknown, "of map"));
            out.push(format!("{n} map theme(s) not found, so the frames asking for them show the map as it is: {names}"));
        }
        if !self.no_field.is_empty() {
            let (n, names) = (self.no_field.len(), pairs(&self.no_field, "of layer"));
            out.push(format!("{n} map series theme field(s) not found, so no page is given a theme by them: {names}"));
        }
        if !self.no_style.is_empty() {
            let (n, names) = (self.no_style.len(), named(self.no_style.iter().cloned()));
            out.push(format!("{n} style(s) of map themes not applied, their layers drawn as the map draws them: {names}"));
        }
        out
    }

    /// The same, with the label classes the styles move to another field: what the Layout view
    /// says of the page it shows.
    pub fn lines(&self) -> Vec<String> {
        let mut out = self.missing();
        let repointed = self.labels.repointed();
        if !repointed.is_empty() {
            out.push(label_field_notice("map themes", repointed));
        }
        out
    }

    /// Says it all in `s`, once for every page an export drew.
    pub(in crate::cmd) fn say(self, s: &mut Session) {
        for line in self.missing() {
            s.warn(line);
        }
        // Drawn on copies: the project's maps keep their locked labels.
        self.labels.off_the_map().say(s, "map themes", "the layers the styles were made from");
    }
}

/// The theme the frame `id` of `layout` asks for: the one its map series' page names, else the
/// frame's own.
fn frame_theme<'a>(layout: &'a Layout, maps: &[Map], id: u32, notes: &mut ThemeNotes) -> Option<std::borrow::Cow<'a, str>> {
    let mut of_page = || {
        let series = layout.series.as_ref().filter(|s| s.frame == id)?;
        let field = series.theme_field.as_deref()?;
        // A partial index is refused before a page is drawn, and a missing one said.
        let (index, _) = layout.series_index(maps).ok()??;
        let Some(column) = index.dataset.field_index(field) else {
            notes.no_field.insert((field.to_string(), index.name.clone()));
            return None;
        };
        if series.page >= index.dataset.features.len() {
            return None;
        }
        let value = index.dataset.value(series.page, column);
        Some(value.to_string()).filter(|name| !value.is_null() && !name.trim().is_empty())
    };
    match of_page() {
        Some(name) => Some(name.into()),
        None => layout.frame_themes.get(&id).map(|name| name.as_str().into()),
    }
}

/// `layout` with each frame that shows a theme turned to a copy of its map in that theme, and
/// those copies, which are drawn beside `maps` (after them, so the maps' own names still find
/// them). `None` when no frame shows one: the page is drawn as it is. A theme the map doesn't
/// have leaves its frame showing the map, noted in `notes`.
pub(crate) fn themed(layout: &Layout, maps: &[Map], styles: &[StyleItem], notes: &mut ThemeNotes) -> Option<(Layout, Vec<Map>)> {
    if layout.frame_themes.is_empty() && layout.series.as_ref().is_none_or(|s| s.theme_field.is_none()) {
        return None;
    }
    let mut copies: Vec<Map> = Vec::new();
    let mut turned: Vec<(u32, String)> = Vec::new();
    for e in &layout.elements {
        let ElementKind::MapFrame { map, .. } = &e.kind else { continue };
        let Some(map) = rustgis_render::layout::map_index(maps, map).and_then(|i| maps.get(i)) else { continue };
        let Some(asked) = frame_theme(layout, maps, e.id, notes) else { continue };
        let Some(theme) = map.theme(&asked) else {
            notes.unknown.insert((asked.into_owned(), map.name.clone()));
            continue;
        };
        // Names tell the maps apart: one of no other map, nor of a copy made for another theme.
        let taken = |n: &str| maps.iter().chain(&copies).any(|m| m.name.eq_ignore_ascii_case(n));
        let copy = map.themed(theme, crate::cmd::numbered(&format!("{} ({})", map.name, theme.name), taken));
        // Frames showing the same theme of the same map share its copy.
        if let Some(made) = copies.iter().find(|m| m.instance_id() == copy.instance_id()) {
            turned.push((e.id, made.name.clone()));
            continue;
        }
        turned.push((e.id, copy.name.clone()));
        copies.push(styled(copy, map, theme, styles, notes));
    }
    if turned.is_empty() {
        return None;
    }
    let mut out = layout.clone();
    for (id, name) in turned {
        if let Some(ElementKind::MapFrame { map, .. }) = out.element_mut(id).map(|e| &mut e.kind) {
            *map = name;
        }
    }
    Some((out, copies))
}

/// `copy`, made of `map` for `theme`, with the styles the theme names on its layers.
fn styled(mut copy: Map, map: &Map, theme: &rustgis_map::theme::MapTheme, styles: &[StyleItem], notes: &mut ThemeNotes) -> Map {
    for listed in &theme.layers {
        let Some(name) = &listed.style else { continue };
        // A layer removed since the theme was made shows nothing, and needs no style.
        let Some(layer) = copy.layer_mut(listed.layer) else { continue };
        let refused = |why: &str, layer: &str| format!("'{}' on '{}' ({why})", short_name(name), short_name(layer));
        let Some(style) = styles.iter().find(|s| s.name.eq_ignore_ascii_case(name)) else {
            notes.no_style.insert(refused("no such style", &layer.name));
            continue;
        };
        if style_misfit(name, style, layer).is_some() {
            notes.no_style.insert(refused("made for another kind of layer", &layer.name));
            continue;
        }
        let (_, put) = put_style(layer, style.clone());
        if notes.styled.insert((map.instance_id(), theme.name.to_lowercase(), listed.layer)) {
            notes.labels.add(put);
        }
    }
    copy
}

/// A session while a page of one of its layouts is drawn: the layout's frames that show a theme
/// are turned to copies of their maps ([`themed`]), which stand after the project's own, so all
/// that draws or measures the page sees the themes. However the drawing ends, dropping this puts
/// the layout back, takes the copies out and keeps what their streamed layers' reads noted. The
/// project's maps are never changed.
pub struct ThemedPage<'a> {
    s: &'a mut Session,
    /// The layout turned, by its place and as it was, and how many maps the project has.
    turned: Option<(usize, Layout, usize)>,
}

impl<'a> ThemedPage<'a> {
    /// Turns layout `li`'s current page to its themes; without one, or with no theme on it, `s` is
    /// left as it is. What isn't found goes in `notes`.
    pub fn new(s: &'a mut Session, li: Option<usize>, notes: &mut ThemeNotes) -> Self {
        let mut turned = None;
        if let Some(li) = li
            && let Some(layout) = s.project.layouts.get(li)
            && let Some((page, copies)) = themed(layout, &s.project.maps, &s.project.styles, notes)
            && let Some(layout) = s.project.layouts.get_mut(li)
        {
            turned = Some((li, std::mem::replace(layout, page), s.project.maps.len()));
            for mut copy in copies {
                leave_unsaid(&mut copy);
                s.project.maps.push(copy);
            }
        }
        ThemedPage { s, turned }
    }

    /// The session, its page turned to the themes.
    pub fn session(&mut self) -> &mut Session {
        self.s
    }
}

impl Drop for ThemedPage<'_> {
    fn drop(&mut self) {
        let Some((li, layout, own)) = self.turned.take() else { return };
        if let Some(page) = self.s.project.layouts.get_mut(li) {
            *page = layout;
        }
        let maps = &mut self.s.project.maps;
        let mut copies = maps.split_off(own.min(maps.len()));
        maps.iter_mut().for_each(Map::take_landed_rasters);
        self.s.take_noted(copies.iter_mut().flat_map(|m| &mut m.layers));
        keep_caches(&mut self.s.project.maps, &copies);
    }
}

/// Leaves to the map a copy was made of what its streamed layers had still to say.
fn leave_unsaid(copy: &mut Map) {
    for source in copy.layers.iter_mut().filter_map(|l| l.source.as_mut()) {
        source.leave_unsaid();
    }
}

/// Gives `maps` the geometry drawing `copies` projected, so the next page doesn't project it again.
fn keep_caches(maps: &mut [Map], copies: &[Map]) {
    for layer in copies.iter().flat_map(|m| &m.layers) {
        if let Some(own) = maps.iter_mut().flat_map(|m| &mut m.layers).find(|l| l.instance_id() == layer.instance_id()) {
            own.adopt_cache(layer);
        }
    }
}

/// Runs `draw` on `layout` and `maps` with the themes its frames show, for a page drawn away from
/// the session. `maps` has the maps it had afterwards, holding what the copies' reads noted, for
/// [`Session::land_noted`] to take on.
pub fn with_themes<T>(
    layout: &Layout,
    maps: &mut Vec<Map>,
    styles: &[StyleItem],
    notes: &mut ThemeNotes,
    draw: impl FnOnce(&Layout, &mut [Map]) -> T,
) -> T {
    let Some((page, copies)) = themed(layout, maps, styles, notes) else { return draw(layout, maps) };
    let own = maps.len();
    for mut copy in copies {
        leave_unsaid(&mut copy);
        maps.push(copy);
    }
    let maps = Copies { maps, own };
    draw(&page, maps.maps)
}

/// Maps with copies after the first `own`, taken out again when dropped, whatever the drawing did.
struct Copies<'a> {
    maps: &'a mut Vec<Map>,
    own: usize,
}

impl Drop for Copies<'_> {
    fn drop(&mut self) {
        let mut copies = self.maps.split_off(self.own.min(self.maps.len()));
        self.maps.iter_mut().for_each(Map::take_landed_rasters);
        for layer in copies.iter_mut().flat_map(|m| &mut m.layers) {
            let id = layer.instance_id();
            let areas = layer.source.is_some() && crate::cmd::design::has_area_display(layer);
            if let Some(own) = self.maps.iter_mut().flat_map(|m| &mut m.layers).find(|l| l.instance_id() == id)
                && let (Some(own), Some(source)) = (&mut own.source, &mut layer.source)
            {
                own.take_noted(source, areas);
            }
        }
        keep_caches(self.maps, &copies);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A notice names the first few and counts the rest.
    #[test]
    fn a_notice_counts_the_themes_past_ten() {
        let mut notes = ThemeNotes::default();
        assert!(notes.lines().is_empty());
        for k in 0..12 {
            notes.unknown.insert((format!("T{k:02}"), "Plan".into()));
        }
        let lines = notes.lines();
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("12 map theme(s) not found") && lines[0].contains("'T09' of map 'Plan' and 2 more"), "{lines:?}");
    }
}

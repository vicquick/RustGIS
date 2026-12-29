//! A layer's named styles (QGIS's style manager, [`rustgis_map::layer_styles`]): add one, draw
//! the layer with another, rename and remove them. The map themes that name a layer's style follow
//! it when it is renamed, and let it go when it is removed.

use rustgis_map::Map;
use serde_json::{Value, json};

use super::{need_layer, ps};
use crate::{CmdResult, CommandSpec as C, Session};

pub fn commands() -> Vec<C> {
    vec![
        C::new("layer.styles", "Layer Styles", "Layers", list).roles(&[]).effects(crate::policy::Effects::NONE).view().when(need_layer).params(
            r#"{"layer"?: name|id (default: the active layer)} → {"current": the style it is drawn with, "styles": [names, in order]} ("default" alone for a layer with one style)"#,
        ),
        C::new("layer.style.add", "Add Layer Style", "Layers", add).roles(&[]).effects(crate::policy::Effects::NONE).when(need_layer).params(
            r#"{"layer"?: name|id, "name": string (at most 120 characters, not another of the layer's)} — a new style of the layer, drawn as it is now, which the layer is then drawn with (the one before keeps how it looks)"#,
        ),
        C::new("layer.style.use", "Use Layer Style", "Layers", use_style).roles(&[]).effects(crate::policy::Effects::NONE).when(need_layer).params(
            r#"{"layer"?: name|id, "name": one of the layer's styles} — draws the layer with it; the style it leaves keeps how the layer was drawn"#,
        ),
        C::new("layer.style.rename", "Rename Layer Style", "Layers", rename).roles(&[]).effects(crate::policy::Effects::NONE).when(need_layer).params(
            r#"{"layer"?: name|id, "name"?: one of the layer's styles (default: the one it is drawn with), "newName": string} — map themes naming it name it by its new name"#,
        ),
        C::new("layer.style.remove", "Remove Layer Style", "Layers", remove).roles(&[]).effects(crate::policy::Effects::NONE).when(need_layer).params(
            r#"{"layer"?: name|id, "name"?: one of the layer's styles (default: the one it is drawn with)} — the layer keeps at least one; removing the one it is drawn with draws it with the first other; map themes naming it no longer do"#,
        ),
    ]
}

fn list(s: &mut Session, p: &Value) -> CmdResult {
    let id = s.layer_id(p)?;
    let l = s.map().layer(id).ok_or("no such layer")?;
    Ok(json!({"current": l.current_style(), "styles": l.style_names()}))
}

/// The style `p` names under "name", or the one the layer is drawn with.
fn named_or_current(s: &Session, id: u32, p: &Value) -> Result<String, String> {
    let l = s.map().layer(id).ok_or("no such layer")?;
    Ok(match ps(p, "name").map(str::trim).filter(|n| !n.is_empty()) {
        Some(n) => n.to_string(),
        None => l.current_style().to_string(),
    })
}

fn add(s: &mut Session, p: &Value) -> CmdResult {
    let id = s.layer_id(p)?;
    let name = ps(p, "name").ok_or("name is required")?.to_string();
    let l = s.map_mut().layer_mut(id).ok_or("no such layer")?;
    let name = l.add_style(&name)?;
    Ok(json!({"style": name}))
}

fn use_style(s: &mut Session, p: &Value) -> CmdResult {
    let id = s.layer_id(p)?;
    let name = ps(p, "name").ok_or("name is required")?.to_string();
    if !switch(s.map_mut(), id, &name)? {
        // Drawn with it already: no edit, no undo step.
        s.request_only = true;
    }
    let l = s.map().layer(id).ok_or("no such layer")?;
    Ok(json!({"style": l.current_style()}))
}

/// Draws layer `id` of `map` with its style `name`; false when it already is. The labels placed
/// under a lock are placed anew when the style's labels don't put them in the same places.
pub(crate) fn switch(map: &mut Map, id: u32, name: &str) -> Result<bool, String> {
    let l = map.layer_mut(id).ok_or("no such layer")?;
    let labels = l.labels.clone();
    if !l.use_style(name)? {
        return Ok(false);
    }
    if !super::labels::lock_holds(l, &labels) {
        map.label_lock = None;
        map.label_lock_line_anchors.clear();
    }
    Ok(true)
}

fn rename(s: &mut Session, p: &Value) -> CmdResult {
    let id = s.layer_id(p)?;
    let name = named_or_current(s, id, p)?;
    let new_name = ps(p, "newName").ok_or("newName is required")?.to_string();
    let l = s.map_mut().layer_mut(id).ok_or("no such layer")?;
    let old = l.rename_style(&name, &new_name)?;
    let new_name = l.style_named(&new_name).unwrap_or_default().to_string();
    if old == new_name {
        s.request_only = true;
    }
    for item in theme_items(s.map_mut(), id, &old) {
        *item = Some(new_name.clone());
    }
    Ok(json!({"style": new_name}))
}

fn remove(s: &mut Session, p: &Value) -> CmdResult {
    let id = s.layer_id(p)?;
    let name = named_or_current(s, id, p)?;
    let map = s.map_mut();
    let l = map.layer_mut(id).ok_or("no such layer")?;
    let labels = l.labels.clone();
    let (old, current) = l.remove_style(&name)?;
    let relock = !super::labels::lock_holds(l, &labels);
    let layer = l.name.clone();
    if relock {
        map.label_lock = None;
        map.label_lock_line_anchors.clear();
    }
    let mut themes = 0;
    for item in theme_items(map, id, &old) {
        *item = None;
        themes += 1;
    }
    if themes > 0 {
        s.notify(
            format!("Style '{old}' of {layer} removed: {themes} map theme(s) that drew the layer with it draw it as the map does"),
            false,
        );
    }
    Ok(json!({"removed": old, "current": current}))
}

/// The style of layer `id` that each of `map`'s themes naming `style` (ignoring case) gives.
fn theme_items<'a>(map: &'a mut Map, id: u32, style: &'a str) -> impl Iterator<Item = &'a mut Option<String>> + 'a {
    map.themes
        .iter_mut()
        .flat_map(|t| &mut t.layers)
        .filter(move |i| i.id == id && i.style.as_deref().is_some_and(|s| s.eq_ignore_ascii_case(style)))
        .map(|i| &mut i.style)
}

//! The expression that names a map frame's theme on each map series page: what it gives on the
//! page shown, said under the frame's theme in the Format pane, and the dialog of the ε button there,
//! which sets it.

use egui::{RichText, Ui};
use rustgis_engine::data::Dataset;
use rustgis_engine::map::Map;
use rustgis_engine::map::layout::{ElementKind, Layout};
use serde_json::{Value, json};

use crate::i18n;
use crate::theme::{Tokens, semibold};
use crate::{RustGisApp, dialogs};

/// Most characters shown of a name the expression gives, which can be any text of the data.
const MAX_SHOWN: usize = 80;

/// What the expression is for.
pub(super) fn help() -> &'static str {
    tl!(
        "Names the theme of each map series page, read on the page's feature: a field of theme names, for example. Where it gives none, the frame shows the map as it is."
    )
}

/// Why a frame with a theme of its own takes no expression.
pub(super) fn theme_set() -> &'static str {
    tl!("Set Map theme to None (as the map) to use an expression")
}

/// What an expression gives on the page shown, or why it gives nothing.
pub(super) enum Said {
    /// The expression can't be read.
    Invalid(String),
    /// The series' index can't be read.
    Failed(String),
    Note(String),
}

/// The data the expressions of `layout` are read against: its map series' index layer's.
pub(super) fn index_data<'a>(layout: &Layout, maps: &'a [Map]) -> Option<&'a Dataset> {
    layout.series_index(maps).ok().flatten().map(|(layer, _)| &layer.dataset)
}

/// What the expression `text` of the frame `id` gives on the page shown. Nothing while it is blank,
/// nor for an error while it is being typed (`typing`).
pub(super) fn said(layout: &Layout, maps: &[Map], id: u32, text: &str, typing: bool) -> Option<Said> {
    let text = text.trim();
    if text.is_empty() {
        return None;
    }
    if layout.series.is_none() {
        return Some(Said::Note(tl!("Used once the layout has a map series.").to_string()));
    }
    let index = match layout.series_index(maps) {
        Ok(found) => found.map(|(layer, _)| &layer.dataset)?,
        Err(why) => return Some(Said::Failed(why.into())),
    };
    if let Err(why) = rustgis_engine::data::query::parse_fields_with_diagnostics(text, index) {
        return (!typing).then_some(Said::Invalid(why));
    }
    let name = match layout.page_theme(maps, text)? {
        Ok(Some(name)) => name,
        Ok(None) => return Some(Said::Note(tl!("This page: empty → map as it is").to_string())),
        Err(why) => return (!typing).then_some(Said::Invalid(why)),
    };
    let theme = match layout.element(id).map(|e| &e.kind) {
        Some(ElementKind::MapFrame { map, .. }) => {
            maps.iter().find(|m| m.name.eq_ignore_ascii_case(map)).and_then(|m| m.themes.get(m.theme_index(name.trim())?))
        }
        _ => None,
    };
    let shown = match theme {
        Some(theme) => theme.name.clone(),
        None => {
            let mut short: String = name.chars().take(MAX_SHOWN).collect();
            if short.len() < name.len() {
                short.push('…');
            }
            i18n::fmt_raw("{name} (not found)", &[("name", &short)])
        }
    };
    Some(Said::Note(i18n::fmt("This page: {theme}", &[("theme", &shown)])))
}

/// Draws `said` in small text.
pub(super) fn say(ui: &mut Ui, said: Said) {
    let t = Tokens::get(ui.ctx());
    match said {
        Said::Invalid(why) => crate::diagnosticlog::invalid_expression(ui, &why, &t),
        Said::Failed(why) => crate::diagnosticlog::error_line(ui, &why, |text| text.small().color(t.red)),
        Said::Note(note) => {
            ui.label(RichText::new(note).small().weak());
        }
    }
}

/// Opens the dialog on the map frame `frame`, an id or a name, of the layout numbered `layout`
/// (default: the one in view), with its expression.
pub(crate) fn open(app: &mut RustGisApp, p: &Value) -> Result<(), String> {
    let asked = p.get("layout").and_then(Value::as_u64).and_then(|at| usize::try_from(at).ok());
    let at = asked.or(app.session.active_layout).ok_or_else(|| tl!("open a layout first").to_string())?;
    let layout = app.session.project.layouts.get(at).ok_or_else(|| tl!("open a layout first").to_string())?;
    let id = match p.get("frame") {
        Some(Value::String(name)) => Some(rustgis_engine::cmd::layout::element_named(layout, name)?),
        other => other.and_then(Value::as_u64).and_then(|id| u32::try_from(id).ok()),
    };
    let frame = id.and_then(|id| layout.element(id)).filter(|e| matches!(e.kind, ElementKind::MapFrame { .. }));
    let id = frame.ok_or("frame is the id or name of one of the layout's map frames")?.id;
    if matches!(&layout.element(id).map(|e| &e.kind), Some(ElementKind::MapFrame { theme: Some(_), .. })) {
        return Err(theme_set().to_string());
    }
    let text = layout.frame_theme_expressions.get(&id).cloned().unwrap_or_default();
    let instance = layout.instance_id();
    app.dialogs.open("themeExpression", &app.session)?;
    app.dialogs.theme_frame = Some((instance, id));
    app.dialogs.text = text;
    Ok(())
}

/// The dialog's contents: the expression in a box of several lines, buttons that add to it, what it
/// gives on the page shown, and a button that takes the frame's off. True once it is to be closed.
pub(crate) fn form(app: &mut RustGisApp, ui: &mut Ui) -> bool {
    let project = &app.session.project;
    let target = app.dialogs.theme_frame;
    let layout = target.and_then(|(instance, id)| Some((project.layouts.iter().find(|l| l.instance_id() == instance)?, id)));
    let index = layout.and_then(|(layout, _)| index_data(layout, &project.maps));
    let label = ui.label(RichText::new(tl!("Expression")).font(semibold(12.5)));
    let boxed = egui::Id::unique("theme_expression_dialog");
    crate::exprcomplete::expr_edit_lines(ui, boxed, &mut app.dialogs.text, index, |text| {
        dialogs::text_box(text).desired_rows(4).desired_width(f32::INFINITY).font(egui::TextStyle::Monospace)
    })
    .labelled_by(label.id);
    dialogs::field_chips(ui, index.map(|d| d.fields.as_slice()).unwrap_or_default(), &mut app.dialogs.text);
    let typing = crate::exprcomplete::offering(ui, boxed);
    if let Some(said) = layout.and_then(|(layout, id)| said(layout, &project.maps, id, &app.dialogs.text, typing)) {
        say(ui, said);
    }
    let has = layout.is_some_and(|(layout, id)| layout.frame_theme_expressions.contains_key(&id));
    dialogs::focus_dialog_box(app, ui, boxed);
    let removed = has && ui.button(tl!("Remove expression")).clicked();
    if removed {
        app.dialogs.text.clear();
    }
    let set = |app: &mut RustGisApp| -> Result<(), String> {
        let gone = tl!("The layout is no longer in the project; reopen the dialog for the intended layout.");
        let (instance, id) = target.ok_or(gone)?;
        let at = app.session.project.layouts.iter().position(|l| l.instance_id() == instance).ok_or(gone)?;
        let text = app.dialogs.text.trim().to_string();
        let same =
            app.session.project.layouts.get(at).is_some_and(|l| l.frame_theme_expressions.get(&id).map_or("", String::as_str) == text);
        if !same {
            app.run("layout.frameThemeExpression", json!({"layout": at, "frame": id, "expression": text}))?;
        }
        Ok(())
    };
    if removed {
        return set(app).map_err(|e| app.dialogs.error = Some(e)).is_ok();
    }
    dialogs::buttons(app, ui, "OK", set)
}

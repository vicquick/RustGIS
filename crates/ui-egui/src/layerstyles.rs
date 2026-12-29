//! A layer's named styles, as QGIS shows them: the Styles submenu of a layer's menu in the Layers
//! pane (the styles, a dot before the one drawn, then Add, Rename Current and Remove Current) and
//! the Style row at the top of the Symbology pane, which switches between them in place.

use egui::Ui;
use rustgis_engine::map::Layer;
use serde_json::json;

use crate::RustGisApp;
use crate::i18n;
use crate::widgets::{choice_row, enabled};

/// The name the Add Layer Style dialog opens with: the first number no style of `l` has.
pub(crate) fn new_name(l: &Layer) -> String {
    let numbered = |n: usize| i18n::fmt_raw("Style {n}", &[("n", &n.to_string())]);
    let count = l.style_names().len();
    (2..=count + 1).map(numbered).find(|name| l.style_named(name).is_none()).unwrap_or_else(|| numbered(count + 2))
}

/// Draws `l` with its style `name`; one switch is one undo step.
fn use_style(app: &mut RustGisApp, l: &Layer, name: &str) {
    if let Err(e) = app.run("layer.style.use", json!({"layer": l.id, "name": name})) {
        app.session.notify(e, true);
    }
}

/// The rows that add, rename and remove styles, for a menu.
fn edit_rows(app: &mut RustGisApp, ui: &mut Ui, l: &Layer) {
    if ui
        .add_enabled(enabled(app, "layer.style.add"), egui::Button::new(tl!("Add…")))
        .on_hover_text(tl!("A new style of the layer, drawn as it is now"))
        .clicked()
    {
        let _ = app.run("ui.dialog", json!({"name": "addLayerStyle"}));
        ui.close();
    }
    if ui.add_enabled(enabled(app, "layer.style.rename"), egui::Button::new(tl!("Rename Current…"))).clicked() {
        let _ = app.run("ui.dialog", json!({"name": "renameLayerStyle"}));
        ui.close();
    }
    let removable = l.style_names().len() > 1;
    let tip = if removable { tl!("The layer is then drawn with its first other style") } else { tl!("A layer keeps at least one style") };
    if ui.add_enabled(removable, egui::Button::new(tl!("Remove Current"))).on_hover_text(tip).on_disabled_hover_text(tip).clicked() {
        if let Err(e) = app.run("layer.style.remove", json!({"layer": l.id})) {
            app.session.notify(e, true);
        }
        ui.close();
    }
}

/// The Styles submenu of a layer's menu in the Layers pane.
pub(crate) fn menu(app: &mut RustGisApp, ui: &mut Ui, l: &Layer) {
    crate::widgets::submenu(ui, tl!("Styles"), |ui| {
        let current = l.current_style().to_string();
        for name in l.style_names() {
            if choice_row(ui, name == current, i18n::shaped(&style_label(name))).clicked() {
                if name != current {
                    use_style(app, l, name);
                }
                ui.close();
            }
        }
        ui.separator();
        edit_rows(app, ui, l);
    });
}

/// How a style's name is shown: QGIS's name for a layer's first style in the user's language.
pub(crate) fn style_label(name: &str) -> String {
    if name == rustgis_engine::map::layer_styles::DEFAULT_STYLE { tl!("default").to_string() } else { name.to_string() }
}

/// The Style row at the top of the Symbology pane (once the layer has more than one style) and of
/// Layer Properties: the style the layer is drawn with, picked from its styles, and a menu to add,
/// rename and remove them.
pub(crate) fn row(app: &mut RustGisApp, ui: &mut Ui, l: &Layer) {
    ui.horizontal(|ui| {
        let label = ui.label(tl!("Style"));
        let current = l.current_style().to_string();
        let names: Vec<String> = l.style_names().into_iter().map(str::to_string).collect();
        let can = enabled(app, "layer.style.use");
        ui.add_enabled_ui(can && names.len() > 1, |ui| {
            egui::ComboBox::from_id_salt(("layer_style", l.id))
                .selected_text(i18n::shaped(&style_label(&current)))
                .width(170.0)
                .show_ui(ui, |ui| {
                    for name in &names {
                        if ui.selectable_label(*name == current, i18n::shaped(&style_label(name))).clicked() && *name != current {
                            use_style(app, l, name);
                        }
                    }
                })
                .response
                .labelled_by(label.id);
        });
        crate::widgets::menu_button(ui, "⋯", egui::PopupCloseBehavior::CloseOnClick, |ui| edit_rows(app, ui, l))
            .on_hover_text(tl!("Add, rename or remove the layer's styles"));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_style_takes_the_first_number_free() {
        let mut l = Layer::new(1, rustgis_engine::data::Dataset::new("roads", rustgis_engine::data::GeometryType::Polyline, vec![]));
        assert_eq!(new_name(&l), "Style 2");
        l.add_style("Style 2").unwrap();
        assert_eq!(new_name(&l), "Style 3");
    }
}

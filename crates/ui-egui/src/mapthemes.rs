//! Map themes in the main window: the menu of the eye button at the top of the Layers pane, which
//! puts the map into a theme and adds, replaces and removes them, and what the Add Map Theme
//! dialog does. A layout frame's theme is picked in the Format pane (`layoutview/format/frame.rs`).

use egui::Ui;
use rustgis_engine::map::Map;
use serde_json::json;

use crate::RustGisApp;
use crate::i18n;
use crate::widgets::{choice_row, enabled, menu_item, submenu_row};

/// The active map's themes, a dot before the one it shows, then the rows that change them.
pub(crate) fn menu(ui: &mut Ui, app: &mut RustGisApp) {
    let map = app.session.map();
    let themes: Vec<(String, bool)> = map.themes.iter().enumerate().map(|(i, t)| (t.name.clone(), map.shows_theme(i))).collect();
    if themes.is_empty() {
        ui.label(egui::RichText::new(tl!("No map themes yet")).weak());
    }
    let can = enabled(app, "map.theme.apply");
    for (name, current) in &themes {
        if ui.add_enabled_ui(can, |ui| choice_row(ui, *current, i18n::shaped(name))).inner.clicked() {
            let _ = app.run("map.theme.apply", json!({"name": name}));
            ui.close();
        }
    }
    ui.separator();
    menu_item(ui, app, "eye", "Add Theme…", "ui.dialog", json!({"name": "mapTheme"}));
    if themes.is_empty() {
        return;
    }
    submenu_row(ui, "update", tl!("Replace Theme"), |ui| {
        for (name, _) in &themes {
            if ui.button(i18n::shaped(name)).clicked() {
                let _ = app.run("map.theme.update", json!({"name": name}));
                ui.close();
            }
        }
    });
    submenu_row(ui, "delete", tl!("Remove Theme"), |ui| {
        for (name, _) in &themes {
            if ui.button(i18n::shaped(name)).clicked() {
                let _ = app.run("map.theme.remove", json!({"name": name}));
                ui.close();
            }
        }
    });
}

/// The name of the theme `map` is as ([`Map::shows_theme`]), the first of them when several are alike.
pub(crate) fn shown_name(map: &Map) -> Option<String> {
    map.themes.iter().enumerate().find(|(i, _)| map.shows_theme(*i)).map(|(_, t)| t.name.clone())
}

/// The name the Add Map Theme dialog opens with: the first number no theme has.
pub(crate) fn new_name(map: &Map) -> String {
    let numbered = |n: usize| i18n::fmt_raw("Theme {n}", &[("n", &n.to_string())]);
    // One more than there are themes, so one of them is free.
    (1..=map.themes.len()).map(numbered).find(|name| map.theme_index(name).is_none()).unwrap_or_else(|| numbered(map.themes.len() + 1))
}

/// Adds what the map shows now as the theme `name`. A name taken is refused rather than numbered, as
/// `map.theme.add` does: replacing that theme is asked for by its own row of the menu.
pub(crate) fn add(app: &mut RustGisApp, name: &str) -> Result<(), String> {
    let map = app.session.map();
    if let Some(theme) = map.theme_index(name).and_then(|i| map.themes.get(i)) {
        return Err(i18n::fmt("There is already a map theme named {name}. To change it, choose Replace Theme.", &[("name", &theme.name)]));
    }
    app.run("map.theme.add", json!({"name": name})).map(|_| ())
}

#[cfg(test)]
mod tests {
    use egui::accesskit::Role;
    use egui_kittest::Harness;
    use egui_kittest::kittest::{NodeT, Queryable};

    use super::*;

    /// The whole window on the World Atlas.
    fn window(app: RustGisApp) -> Harness<'static, RustGisApp> {
        let mut h = Harness::builder()
            .with_size(egui::vec2(1400.0, 1000.0))
            .with_max_steps(8)
            .with_context_setup(|ctx| crate::theme::install_fonts(ctx, &[], None))
            .build_ui_state(
                |ui, app: &mut RustGisApp| {
                    let ctx = ui.ctx().clone();
                    app.logic(&ctx);
                    app.ui(ui);
                },
                app,
            );
        h.run_steps(3);
        h
    }

    fn open_menu(h: &mut Harness<'_, RustGisApp>) {
        h.get_by_role_and_label(Role::Button, "Map Themes").click();
        h.run_steps(3);
    }

    fn shown(app: &RustGisApp) -> Vec<String> {
        let map = app.session.map();
        map.layers.iter().filter(|l| map.shows(l)).map(|l| l.name.clone()).collect()
    }

    /// The active map's themes, each with the layers it shows.
    fn themes(app: &RustGisApp) -> Vec<(String, usize)> {
        app.session.map().themes.iter().map(|t| (t.name.clone(), t.layers.iter().filter(|l| l.visible).count())).collect()
    }

    /// Shows the layers `names` alone.
    fn show_only(app: &mut RustGisApp, names: &[&str]) {
        let layers: Vec<String> = app.session.map().layers.iter().map(|l| l.name.clone()).collect();
        for layer in layers {
            let visible = names.contains(&layer.as_str());
            app.run("layer.visibility", json!({"layer": layer, "visible": visible})).unwrap();
        }
    }

    /// The World Atlas with a theme of every layer, `Everything`, and one of `layers` alone, which it
    /// then shows.
    fn with_theme(name: &str, layers: &[&str]) -> RustGisApp {
        let mut app = RustGisApp::with_sample();
        app.run("map.theme.add", json!({"name": "Everything"})).unwrap();
        show_only(&mut app, layers);
        app.run("map.theme.add", json!({"name": name})).unwrap();
        app
    }

    /// Add Theme… keeps what the map shows under the name typed; a name taken is refused, and the
    /// theme of it kept.
    #[test]
    fn a_theme_is_added_from_the_layers_pane() {
        let mut h = window(RustGisApp::with_sample());
        let all = shown(h.state()).len();
        open_menu(&mut h);
        h.get_by_label("No map themes yet");
        assert!(h.query_by_label("Replace Theme").is_none() && h.query_by_label("Remove Theme").is_none());
        h.get_by_label("Add Theme…").click();
        h.run_steps(3);
        assert_eq!((h.state().dialogs.open, h.state().dialogs.text.as_str()), (Some("mapTheme"), "Theme 1"));
        h.event(egui::Event::Text("Everything".into()));
        h.run_steps(2);
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        assert_eq!(h.state().dialogs.open, None);
        assert_eq!(themes(h.state()), [("Everything".to_string(), all)]);

        h.state_mut().run("layer.visibility", json!({"layer": "Cities", "visible": false})).unwrap();
        h.state_mut().run("ui.dialog", json!({"name": "mapTheme"})).unwrap();
        h.run_steps(3);
        h.event(egui::Event::Text("everything".into()));
        h.run_steps(2);
        h.key_press(egui::Key::Enter);
        h.run_steps(3);
        assert_eq!(h.state().dialogs.open, Some("mapTheme"), "kept open to be corrected");
        assert!(h.state().dialogs.error.as_ref().is_some_and(|e| e.contains("Everything")), "{:?}", h.state().dialogs.error);
        assert_eq!(themes(h.state()), [("Everything".to_string(), all)]);
    }

    /// A theme's row puts the map into it, and the menu marks the theme the map shows.
    #[test]
    fn a_theme_is_applied_from_the_menu() {
        let mut app = with_theme("Places", &["Cities"]);
        app.run("map.theme.apply", json!({"name": "Everything"})).unwrap();
        let mut h = window(app);
        let marked = |h: &Harness<'_, RustGisApp>| {
            ["Everything", "Places"].map(|n| h.get_by_role_and_label(Role::RadioButton, n).accesskit_node().toggled())
        };
        open_menu(&mut h);
        use egui::accesskit::Toggled;
        assert_eq!(marked(&h), [Some(Toggled::True), Some(Toggled::False)]);
        h.get_by_role_and_label(Role::RadioButton, "Places").click();
        h.run_steps(3);
        assert_eq!(shown(h.state()), ["Cities"]);
        assert!(h.query_by_label("Add Theme…").is_none(), "a pick closes the menu");
        open_menu(&mut h);
        assert_eq!(marked(&h), [Some(Toggled::False), Some(Toggled::True)]);
    }

    /// Replace Theme gives a theme what the map shows, its layers keeping their styles; Remove Theme
    /// takes one out. Undo brings both back.
    #[test]
    fn a_theme_is_replaced_and_removed_from_the_menu() {
        let mut app = RustGisApp::with_sample();
        let all = shown(&app).len();
        assert!(all > 1);
        app.run("style.new", json!({"layer": "Cities", "name": "Dots"})).unwrap();
        show_only(&mut app, &["Cities"]);
        app.run("map.theme.add", json!({"name": "Places", "styles": [{"layer": "Cities", "style": "Dots"}]})).unwrap();
        let names: Vec<String> = app.session.map().layers.iter().map(|l| l.name.clone()).collect();
        show_only(&mut app, &names.iter().map(String::as_str).collect::<Vec<_>>());
        let mut h = window(app);
        for (row, after) in [("Replace Theme", vec![("Places".to_string(), all)]), ("Remove Theme", vec![])] {
            open_menu(&mut h);
            h.get_by_label(row).click();
            h.run_steps(3);
            h.get_by_role_and_label(Role::Button, "Places").click();
            h.run_steps(3);
            assert_eq!(themes(h.state()), after, "{row}");
            if let Some(theme) = h.state().session.map().themes.first() {
                assert_eq!(theme.layers.iter().filter_map(|l| l.style.as_deref()).collect::<Vec<_>>(), ["Dots"]);
            }
        }
        for _ in 0..2 {
            h.state_mut().run("edit.undo", json!(null)).unwrap();
        }
        assert_eq!(themes(h.state()), [("Places".to_string(), 1)]);
    }

    /// The chip beside the eye button names the theme the map shows, on hover in full, and opens the
    /// same menu. There is none while no theme is as the map is.
    #[test]
    fn the_theme_shown_is_named_beside_the_button() {
        let long = "Countries and nothing else, for the overview of the whole world";
        let mut app = with_theme(long, &["Countries"]);
        app.run("map.theme.remove", json!({"name": "Everything"})).unwrap();
        show_only(&mut app, &["Cities"]);
        let chip = format!("Map theme: {long}");
        let mut h = window(app);
        assert!(h.query_by_label(&chip).is_none());
        h.state_mut().run("map.theme.apply", json!({"name": long})).unwrap();
        h.run_steps(3);
        let (eye, at) = (h.get_by_role_and_label(Role::Button, "Map Themes").rect(), h.get_by_role_and_label(Role::Button, &chip).rect());
        assert!(at.right() <= eye.left() && at.left() > 0.0 && at.width() < 120.0, "{at:?} beside {eye:?}");
        h.get_by_role_and_label(Role::Button, &chip).click();
        h.run_steps(3);
        h.get_by_label("Add Theme…");
        h.get_by_role_and_label(Role::RadioButton, long);
        h.key_press(egui::Key::Escape);
        h.state_mut().run("layer.visibility", json!({"layer": "Cities", "visible": true})).unwrap();
        h.run_steps(3);
        assert!(h.query_by_label(&chip).is_none());
    }

    /// The name offered is one no theme has.
    #[test]
    fn a_new_themes_name_is_free() {
        let mut map = Map::new("Plan");
        assert_eq!(new_name(&map), "Theme 1");
        for name in ["theme 1", "Theme 3"] {
            let theme = map.record_theme(name.into()).unwrap();
            map.themes.push(theme);
        }
        assert_eq!(new_name(&map), "Theme 2");
    }
}

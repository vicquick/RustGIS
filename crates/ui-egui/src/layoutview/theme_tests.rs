//! Tests of a map frame's theme controls in the Format pane.

use super::refused_tests::format_harness;
use crate::RustGisApp;
use egui::accesskit::Role;
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT, Queryable};
use rustgis_engine::map::layout::ElementKind;
use serde_json::json;

/// The World Atlas with two themes, and a new layout's place and map frame.
fn with_frame() -> (RustGisApp, usize, u32) {
    let mut app = RustGisApp::with_sample();
    for name in ["Places", "Land"] {
        app.run("map.theme.add", json!({"name": name})).unwrap();
    }
    app.run("layout.new", json!({"name": "Sheet"})).unwrap();
    let li = app.session.active_layout.unwrap();
    let id = app.session.project.layouts[li].elements.iter().find(|e| matches!(e.kind, ElementKind::MapFrame { .. })).unwrap().id;
    (app, li, id)
}

fn theme_of(h: &Harness<'_, RustGisApp>, li: usize, id: u32) -> Option<String> {
    h.state().session.project.layouts[li].element(id).and_then(|e| e.kind.theme()).map(str::to_string)
}

fn expression_of(app: &RustGisApp, li: usize, id: u32) -> Option<String> {
    app.session.project.layouts[li].frame_theme_expressions.get(&id).cloned()
}

fn pick(h: &mut Harness<'_, RustGisApp>, theme: &str) {
    h.get_by_role_and_label(Role::ComboBox, "Map theme").click();
    h.run_steps(3);
    h.get_by_role_and_label(Role::Button, theme).click();
    h.run_steps(3);
}

/// Gives the frame an expression, as the dialog does.
fn express(h: &mut Harness<'_, RustGisApp>, li: usize, id: u32, text: &str) {
    h.state_mut().run("layout.frameThemeExpression", json!({"layout": li, "frame": id, "expression": text})).unwrap();
    h.run_steps(3);
}

fn list<'a>(h: &'a Harness<'_, RustGisApp>) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(Role::ComboBox, "Map theme")
}

fn button<'a>(h: &'a Harness<'_, RustGisApp>) -> egui_kittest::Node<'a> {
    h.get_by_role_and_label(Role::Button, "Edit Expression…")
}

/// The dialog alone, open on the frame.
fn dialog(mut app: RustGisApp, li: usize, id: u32) -> Harness<'static, RustGisApp> {
    app.run("ui.dialog", json!({"name": "themeExpression", "layout": li, "frame": id})).unwrap();
    let mut h = Harness::builder()
        .with_size(egui::vec2(900.0, 900.0))
        .with_context_setup(|ctx| crate::theme::install_fonts(ctx, &[], None))
        .build_ui_state(|ui, app: &mut RustGisApp| crate::dialogs::show(app, &ui.ctx().clone()), app);
    h.run_steps(3);
    h
}

/// The Map theme list has the frame's map's themes and None, and sets the one picked. A theme
/// removed since leaves the frame, which shows the map as it is.
#[test]
fn a_frames_theme_is_picked_in_the_format_pane() {
    let (app, li, id) = with_frame();
    let mut h = format_harness(app, li, id);
    pick(&mut h, "Land");
    assert_eq!(theme_of(&h, li, id).as_deref(), Some("Land"));
    pick(&mut h, "Places");
    assert_eq!(theme_of(&h, li, id).as_deref(), Some("Places"));
    h.state_mut().run("map.theme.remove", json!({"name": "Places"})).unwrap();
    h.run_steps(2);
    assert_eq!(theme_of(&h, li, id), None);
    assert_eq!(h.get_by_role_and_label(Role::ComboBox, "Map theme").value().as_deref(), Some("None (as the map)"));
    pick(&mut h, "Land");
    pick(&mut h, "None (as the map)");
    assert_eq!(theme_of(&h, li, id), None);
}

/// Without a map series an expression is kept, and the pane says it waits for one.
#[test]
fn an_expression_without_a_series_says_it_waits() {
    let (app, li, id) = with_frame();
    let mut h = format_harness(app, li, id);
    let waits = "Used once the layout has a map series.";
    assert!(h.query_by_label(waits).is_none());
    express(&mut h, li, id, "continent");
    assert!(h.query_by_label(waits).is_some());
}

/// Under the row is the theme the expression gives on the page shown: one of the map's, one it
/// lacks, or none, when the map is shown as it is. One the index layer can no longer read is said.
#[test]
fn the_pane_says_which_theme_the_page_shows() {
    let (mut app, li, id) = with_frame();
    app.run("layout.series", json!({"layout": li, "layer": "Countries", "frame": id})).unwrap();
    let mut h = format_harness(app, li, id);
    assert!(h.query_by_label_contains("This page").is_none());
    for (text, said) in [
        ("'places'", "This page: Places"),
        ("'Elsewhere'", "This page: Elsewhere (not found)"),
        ("if(1 = 2, 'Land', null)", "This page: empty → map as it is"),
        ("'  '", "This page: empty → map as it is"),
    ] {
        express(&mut h, li, id, text);
        assert!(h.query_by_label(said).is_some(), "{text}: {said}");
    }
    // Another page, another theme.
    let first = h.state().session.project.maps[0].layer_by_name("Countries").unwrap().dataset.clone();
    let name = first.field_index("name").unwrap();
    express(&mut h, li, id, &format!("if(name = '{}', 'Land', 'Places')", first.value(1, name)));
    assert!(h.query_by_label("This page: Places").is_some());
    h.state_mut().run("layout.seriesPage", json!({"layout": li, "page": 1})).unwrap();
    h.run_steps(3);
    assert!(h.query_by_label("This page: Land").is_some());
    h.state_mut().session.project.layouts[li].frame_theme_expressions.insert(id, "no_such_field".into());
    h.run_steps(3);
    assert!(h.query_by_label_contains("Invalid: ").is_some());
}

/// The list and the ε button are each disabled while the other is set. With an expression the button
/// is marked and the list shows it; a right-click on the button takes it off.
#[test]
fn a_frame_shows_a_theme_or_an_expression() {
    let (mut app, li, id) = with_frame();
    app.run("layout.series", json!({"layout": li, "layer": "Countries", "frame": id})).unwrap();
    let mut h = format_harness(app, li, id);
    let state = |h: &Harness<'_, RustGisApp>| {
        let (list, button) = (list(h), button(h));
        let on = button.accesskit_node().toggled() == Some(egui::accesskit::Toggled::True);
        (list.accesskit_node().is_disabled(), button.accesskit_node().is_disabled(), on, list.value().unwrap_or_default())
    };
    assert_eq!(state(&h), (false, false, false, "None (as the map)".into()));
    pick(&mut h, "Land");
    assert_eq!(state(&h), (false, true, false, "Land".into()));
    let refused = h.state_mut().run("ui.dialog", json!({"name": "themeExpression", "layout": li, "frame": id}));
    assert_eq!(refused.unwrap_err(), "Set Map theme to None (as the map) to use an expression");
    assert!(h.query_by_label_contains("This page").is_none());

    express(&mut h, li, id, "'Places'");
    assert_eq!(theme_of(&h, li, id), None);
    assert_eq!(state(&h), (true, false, true, "ε: 'Places'".into()));
    button(&h).click_secondary();
    h.run_steps(3);
    assert_eq!((expression_of(h.state(), li, id), state(&h)), (None, (false, false, false, "None (as the map)".into())));
    h.state_mut().run("edit.undo", json!(null)).unwrap();
    h.run_steps(3);
    assert_eq!(expression_of(h.state(), li, id).as_deref(), Some("'Places'"));
}

/// A long expression doesn't push the ε button out of the pane.
#[test]
fn a_long_expression_is_cut_in_the_list() {
    let (app, li, id) = with_frame();
    let mut h = format_harness(app, li, id);
    let before = button(&h).rect();
    express(&mut h, li, id, &format!("'{}'", "long ".repeat(80)));
    let after = button(&h).rect();
    assert!((before.left() - after.left()).abs() < 1.0 && after.right() < 420.0, "{before:?} {after:?}");
}

/// The ε button opens the expression in a dialog. Its field buttons add to it and OK sets it; one the
/// index layer can't read is refused there, and Remove expression takes it off.
#[test]
fn the_expression_is_edited_in_its_dialog() {
    let (mut app, li, id) = with_frame();
    app.run("layout.series", json!({"layout": li, "layer": "Countries", "frame": id})).unwrap();
    let mut h = format_harness(app, li, id);
    button(&h).click();
    h.run_steps(3);
    assert_eq!(h.state().dialogs.open, Some("themeExpression"));

    let app = std::mem::replace(h.state_mut(), RustGisApp::with_sample());
    let mut h = dialog(app, li, id);
    assert!(h.query_by_label("Remove expression").is_none(), "there is none yet");
    h.state_mut().dialogs.text = "no_such_field".into();
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(3);
    assert_eq!(h.state().dialogs.open, Some("themeExpression"), "kept open to be corrected");
    assert!(h.state().dialogs.error.as_ref().is_some_and(|e| e.contains("no_such_field")), "{:?}", h.state().dialogs.error);
    assert_eq!(expression_of(h.state(), li, id), None);

    h.state_mut().dialogs.text.clear();
    h.run_steps(2);
    h.get_by_role_and_label(Role::Button, "continent").click();
    h.run_steps(3);
    assert!(h.query_by_label_contains("This page: ").is_some());
    h.get_by_role_and_label(Role::Button, "OK").click();
    h.run_steps(3);
    assert_eq!(h.state().dialogs.open, None);
    assert_eq!(expression_of(h.state(), li, id).as_deref(), Some("continent"));

    let app = std::mem::replace(h.state_mut(), RustGisApp::with_sample());
    let mut h = dialog(app, li, id);
    assert_eq!(h.state().dialogs.text, "continent");
    h.get_by_role_and_label(Role::Button, "Remove expression").click();
    h.run_steps(3);
    assert_eq!((h.state().dialogs.open, expression_of(h.state(), li, id)), (None, None));
}

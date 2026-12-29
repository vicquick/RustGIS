//! A layer's named styles (`layer.style.*`, `layer.styles`), and map themes that switch them.

use serde_json::{Value, json};

use crate::{Project, Session};

fn transparency(s: &Session) -> f32 {
    s.map().layer_by_name("Countries").unwrap().transparency
}

fn style(s: &Session) -> String {
    s.map().layer_by_name("Countries").unwrap().current_style().to_string()
}

#[test]
fn a_layer_s_styles_are_added_used_renamed_and_removed_each_an_undo_step() {
    let mut s = super::world();
    let listed = s.run("layer.styles", &json!({"layer": "Countries"})).unwrap();
    assert_eq!(listed, json!({"current": "default", "styles": ["default"]}));
    s.run("layer.transparency", &json!({"layer": "Countries", "value": 20})).unwrap();
    let day = transparency(&s);
    assert_eq!(s.run("layer.style.add", &json!({"layer": "Countries", "name": "Night"})).unwrap()["style"], "Night");
    s.run("layer.transparency", &json!({"layer": "Countries", "value": 60})).unwrap();
    let night = transparency(&s);
    assert_ne!(day, night);
    s.run("layer.style.use", &json!({"layer": "Countries", "name": "DEFAULT"})).unwrap();
    assert_eq!((style(&s), transparency(&s)), ("default".into(), day));
    s.run("edit.undo", &Value::Null).unwrap();
    assert_eq!((style(&s), transparency(&s)), ("Night".into(), night));
    assert!(s.run("layer.style.add", &json!({"layer": "Countries", "name": " night "})).unwrap_err().contains("already has"));
    assert!(s.run("layer.style.use", &json!({"layer": "Countries", "name": "Dusk"})).is_err());
    s.run("layer.style.rename", &json!({"layer": "Countries", "newName": "Dark"})).unwrap();
    assert_eq!(s.run("layer.styles", &json!({"layer": "Countries"})).unwrap()["styles"], json!(["default", "Dark"]));
    let r = s.run("layer.style.remove", &json!({"layer": "Countries"})).unwrap();
    assert_eq!(r, json!({"removed": "Dark", "current": "default"}));
    assert_eq!(transparency(&s), day, "the style left draws the layer");
    assert!(s.run("layer.style.remove", &json!({"layer": "Countries"})).unwrap_err().contains("at least one"));
}

#[test]
fn a_layer_s_styles_are_saved_with_it() {
    let mut s = super::world();
    s.run("layer.style.add", &json!({"layer": "Countries", "name": "Night"})).unwrap();
    s.run("layer.transparency", &json!({"layer": "Countries", "value": 60})).unwrap();
    s.run("layer.style.use", &json!({"layer": "Countries", "name": "default"})).unwrap();
    let night = {
        let l = s.map().layer_by_name("Countries").unwrap().clone();
        let mut l = l;
        l.use_style("Night").unwrap();
        l.transparency
    };
    let saved = serde_json::to_string(&s.project).unwrap();
    let mut read = Session::new(Project::from_json(&saved).unwrap());
    assert_eq!(style(&read), "default");
    read.run("layer.style.use", &json!({"layer": "Countries", "name": "Night"})).unwrap();
    assert_eq!(transparency(&read), night);
    assert_ne!(night, transparency(&s));
}

#[test]
fn a_map_theme_records_each_layer_s_style_and_switches_it() {
    let mut s = super::world();
    s.run("layer.style.add", &json!({"layer": "Countries", "name": "Night"})).unwrap();
    s.run("layer.transparency", &json!({"layer": "Countries", "value": 50})).unwrap();
    let night = transparency(&s);
    s.run("map.theme.add", &json!({"name": "Dark"})).unwrap();
    s.run("layer.style.use", &json!({"layer": "Countries", "name": "default"})).unwrap();
    s.run("map.theme.add", &json!({"name": "Day"})).unwrap();
    s.run("map.theme.apply", &json!({"name": "Dark"})).unwrap();
    assert_eq!((style(&s), transparency(&s)), ("Night".into(), night));
    // Replace records the style drawn now, as QGIS does.
    s.run("layer.style.use", &json!({"layer": "Countries", "name": "default"})).unwrap();
    s.run("map.theme.update", &json!({"name": "Dark"})).unwrap();
    s.run("layer.style.use", &json!({"layer": "Countries", "name": "Night"})).unwrap();
    s.run("map.theme.apply", &json!({"name": "Dark"})).unwrap();
    assert_eq!(style(&s), "default");
    s.run("map.theme.update", &json!({"name": "Dark", "styles": [{"layer": "Countries", "style": "Night"}]})).unwrap();
    s.run("layer.style.rename", &json!({"layer": "Countries", "name": "Night", "newName": "Dusk"})).unwrap();
    s.run("map.theme.apply", &json!({"name": "Day"})).unwrap();
    assert_eq!(style(&s), "default");
    s.run("map.theme.apply", &json!({"name": "Dark"})).unwrap();
    assert_eq!(style(&s), "Dusk", "the theme follows the renamed style");
    s.run("layer.style.remove", &json!({"layer": "Countries", "name": "Dusk"})).unwrap();
    let themes = s.run("map.themes", &json!({})).unwrap();
    assert!(themes[0].get("styles").is_none(), "Dark no longer names a style: {themes}");
    assert_eq!(themes[1]["styles"], json!([{"layer": "Countries", "style": "default"}]));
}

#[test]
fn a_theme_of_layer_styles_is_shown_as_the_one_the_map_is_in() {
    let mut s = super::world();
    s.run("layer.style.add", &json!({"layer": "Countries", "name": "Night"})).unwrap();
    s.run("map.theme.add", &json!({"name": "Dark"})).unwrap();
    assert!(s.map().shows_theme(0));
    s.run("layer.style.use", &json!({"layer": "Countries", "name": "default"})).unwrap();
    assert!(!s.map().shows_theme(0), "the layer is drawn with another style");
    s.run("map.theme.apply", &json!({"name": "Dark"})).unwrap();
    assert!(s.map().shows_theme(0));
}

/// A theme names the style of the layers it shows only: applying it leaves a hidden one in its own.
#[test]
fn a_map_theme_leaves_the_style_of_a_layer_it_hides() {
    let mut s = super::world();
    let layer = s.map().layers[0].id;
    s.run("layer.style.add", &json!({"layer": layer, "name": "Night"})).unwrap();
    s.run("layer.visibility", &json!({"layer": layer, "visible": false})).unwrap();
    s.run("map.theme.add", &json!({"name": "Without"})).unwrap();
    s.run("layer.style.use", &json!({"layer": layer, "name": "default"})).unwrap();
    assert!(s.map().shows_theme(0));
    s.run("map.theme.apply", &json!({"name": "Without"})).unwrap();
    assert_eq!(s.map().layer(layer).unwrap().current_style(), "default");
}

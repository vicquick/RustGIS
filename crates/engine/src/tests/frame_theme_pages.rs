//! Map frames whose theme an expression names on each map series page
//! (`layout.frameThemeExpression`), and the styles a frame's theme names, drawn on the copy of the
//! map the frame shows while the map stays as it is.

use rustgis_map::Rgba;
use rustgis_map::symbology::Renderer;
use rustgis_render::Pixmap;
use serde_json::{Value, json};

use crate::project::LAYOUT_FRAME_THEME_EXPRESSIONS;
use crate::{Project, Session};

const RED: Rgba = Rgba::rgb(220, 30, 30);
const BLUE: Rgba = Rgba::rgb(30, 60, 220);
const GREEN: Rgba = Rgba::rgb(20, 160, 60);

/// Fills the layer `name` in one colour.
fn paint(s: &mut Session, name: &str, color: Rgba) {
    let id = s.map().layer_by_name(name).unwrap().id;
    let Renderer::Single(symbol) = &mut s.map_mut().layer_mut(id).unwrap().renderer else { panic!("single symbol") };
    (symbol.fill, symbol.stroke_width) = (color, 0.0);
}

/// A blank map of two layers over the same square, `Red` over `Blue`, and `Sheets`, whose three
/// features name the theme each page shows (`Reds`, `Blues` and none). A style `Green` is kept for
/// `Red`'s kind of layer. Themes `Reds` and `Blues` show `Red` and `Blue` alone, and `Greens` shows
/// `Red` in `Green`.
fn session() -> Session {
    super::isolate_plugins();
    let square = |props: Value| json!({"type": "Feature", "properties": props, "geometry": {"type": "Polygon", "coordinates": [[[0, 0], [4, 0], [4, 4], [0, 4], [0, 0]]]}});
    let mut s = Session::new(Project::default());
    s.run("map.basemap", &json!({"name": "blank"})).unwrap();
    s.run("map.graticule", &json!({"on": false})).unwrap();
    let sheets: Vec<Value> =
        [json!("Reds"), json!("Blues"), Value::Null].into_iter().map(|t| square(json!({"theme": t, "sheet": "S"}))).collect();
    for (name, features) in [("Sheets", sheets), ("Blue", vec![square(json!({"a": 1}))]), ("Red", vec![square(json!({"a": 1}))])] {
        let text = json!({"type": "FeatureCollection", "features": features}).to_string();
        s.run("layer.addDataText", &json!({"fileName": format!("{name}.geojson"), "text": text})).unwrap();
    }
    paint(&mut s, "Red", GREEN);
    s.run("style.new", &json!({"layer": "Red", "name": "Green"})).unwrap();
    paint(&mut s, "Red", RED);
    paint(&mut s, "Blue", BLUE);
    paint(&mut s, "Sheets", Rgba::rgb(128, 128, 128));
    theme(&mut s, "Reds", &["Red"], Value::Null);
    theme(&mut s, "Blues", &["Blue"], Value::Null);
    theme(&mut s, "Greens", &["Red"], json!([{"layer": "Red", "style": "Green"}]));
    s
}

/// Adds a theme that shows the layers `shown` alone, with `styles`, leaving the map as it was.
fn theme(s: &mut Session, name: &str, shown: &[&str], styles: Value) {
    let before: Vec<(u32, bool)> = s.map().layers.iter().map(|l| (l.id, l.visible)).collect();
    for l in &mut s.map_mut().layers {
        l.visible = shown.contains(&l.name.as_str());
    }
    s.run("map.theme.add", &json!({"name": name, "styles": styles})).unwrap();
    for (id, visible) in before {
        s.map_mut().layer_mut(id).unwrap().visible = visible;
    }
}

/// A layout "L" of two frames side by side on the square's middle, by their ids.
fn two_frames(s: &mut Session) -> (u64, u64) {
    s.run("layout.new", &json!({"name": "L", "width": 200, "height": 100, "template": "blank"})).unwrap();
    let mut frame = |x: f64| {
        let id = s.run("layout.addFrame", &json!({"layout": "L", "map": "Map", "x": x, "y": 10, "w": 80, "h": 80})).unwrap();
        let id = id["element"].as_u64().or_else(|| id["id"].as_u64()).unwrap_or_else(|| panic!("{id}"));
        s.run("layout.frameZoom", &json!({"layout": "L", "frame": id, "element": id, "to": "layer", "layer": "Red"})).unwrap();
        id
    };
    (frame(10.0), frame(110.0))
}

/// Which of the test's colours the page shows in the middle of each frame.
fn page(s: &mut Session) -> [Option<&'static str>; 2] {
    let png = crate::cmd::layout::layout_png(s, 0, 60.0, None).unwrap();
    let page = Pixmap::decode_png(&png).unwrap();
    [50.0, 150.0].map(|x| {
        let at = |mm: f64, of: f64, px: u32| ((mm / of) * f64::from(px)) as u32;
        let p = page.pixel(at(x, 200.0, page.width()), at(50.0, 100.0, page.height())).unwrap().demultiply();
        let near = |c: Rgba| [(p.red(), c.r()), (p.green(), c.g()), (p.blue(), c.b())].iter().all(|(a, b)| a.abs_diff(*b) < 12);
        [("red", RED), ("blue", BLUE), ("green", GREEN)].into_iter().find(|(_, c)| near(*c)).map(|(n, _)| n)
    })
}

fn fill(s: &Session, name: &str) -> Rgba {
    match &s.map().layer_by_name(name).unwrap().renderer {
        Renderer::Single(symbol) => symbol.fill,
        _ => panic!("single symbol"),
    }
}

fn expression(s: &mut Session, frame: u64, text: Value) -> Result<Value, String> {
    s.run("layout.frameThemeExpression", &json!({"layout": "L", "frame": frame, "expression": text}))
}

/// A frame that follows a theme draws its layers in the styles the theme names; the map keeps its
/// own.
#[test]
fn a_frame_s_theme_draws_its_styles_on_the_frame_alone() {
    let mut s = session();
    let (a, b) = two_frames(&mut s);
    s.run("layout.update", &json!({"layout": "L", "element": a, "theme": "Greens"})).unwrap();
    s.run("layout.update", &json!({"layout": "L", "element": b, "theme": "Reds"})).unwrap();
    assert_eq!(page(&mut s), [Some("green"), Some("red")]);
    assert_eq!(fill(&s, "Red"), RED);
    assert!(s.project.maps.len() == 1 && s.map().layers.iter().all(|l| l.visible));
}

/// Each page of a map series shows the theme its expression names on the page's feature, a blank
/// name the map as it is; a theme set takes the expression off and the other way round.
#[test]
fn a_map_series_page_names_its_frame_s_theme() {
    let mut s = session();
    let (a, b) = two_frames(&mut s);
    s.run("layout.series", &json!({"layout": "L", "layer": "Sheets", "nameField": "sheet", "frame": a})).unwrap();
    assert!(expression(&mut s, a, json!("\"nothing\"")).unwrap_err().starts_with("expression"));
    assert!(s.run("layout.frameThemeExpression", &json!({"layout": "L", "frame": a})).is_err());
    expression(&mut s, a, json!(" \"theme\" ")).unwrap();
    expression(&mut s, b, json!("CASE WHEN \"theme\" = 'Reds' THEN 'Greens' ELSE 'Reds' END")).unwrap();
    assert!(s.project.required_capabilities().contains(&LAYOUT_FRAME_THEME_EXPRESSIONS));
    let mut pages = Vec::new();
    for k in 0..3 {
        s.run("layout.seriesPage", &json!({"layout": "L", "page": k})).unwrap();
        pages.push(page(&mut s));
    }
    // The third page names none for the first frame: the map as it is, red over blue.
    assert_eq!(pages, [[Some("red"), Some("green")], [Some("blue"), Some("red")], [Some("red"), Some("red")]]);
    // The whole series as a PDF leaves the project as it was.
    let before = serde_json::to_string(&s.project).unwrap();
    assert!(crate::cmd::layout::layout_bytes(&mut s, 0, true, 60.0, true).unwrap().starts_with(b"%PDF"));
    assert_eq!(serde_json::to_string(&s.project).unwrap(), before);

    // A theme of its own takes the expression off, and an expression the theme.
    let id = u32::try_from(a).unwrap();
    let has = |s: &Session| {
        let l = &s.project.layouts[0];
        (l.element(id).and_then(|e| e.kind.theme()).map(str::to_string), l.frame_theme_expressions.get(&id).cloned())
    };
    s.run("layout.update", &json!({"layout": "L", "element": a, "theme": "Blues"})).unwrap();
    assert_eq!(has(&s), (Some("Blues".into()), None));
    assert!(s.undo());
    assert_eq!(has(&s), (None, Some("\"theme\"".into())), "one step");
    expression(&mut s, a, Value::Null).unwrap();
    s.run("layout.update", &json!({"layout": "L", "element": a, "theme": "Blues"})).unwrap();
    expression(&mut s, a, json!("'Reds'")).unwrap();
    assert_eq!(has(&s), (None, Some("'Reds'".into())));
    expression(&mut s, a, json!("")).unwrap();
    expression(&mut s, b, Value::Null).unwrap();
    assert!(s.project.layouts[0].frame_theme_expressions.is_empty());
}

/// A file whose frame has both keeps the expression, the theme what it falls back to, so its pages
/// are drawn as the file says; an expression of a frame it doesn't have goes.
#[test]
fn a_file_with_both_folds_the_theme_into_the_expression() {
    let mut s = session();
    s.run("map.theme.rename", &json!({"name": "Blues", "newName": "Mill's"})).unwrap();
    let (a, _) = two_frames(&mut s);
    s.run("layout.series", &json!({"layout": "L", "layer": "Sheets", "nameField": "sheet", "frame": a})).unwrap();
    expression(&mut s, a, json!("theme")).unwrap();
    let mut file = serde_json::to_value(&s.project).unwrap();
    let frame = file["layouts"][0]["elements"].as_array_mut().unwrap().iter_mut().find(|e| e["id"] == json!(a)).unwrap();
    frame["kind"]["MapFrame"]["theme"] = json!("Mill's");
    file["layouts"][0]["frame_theme_expressions"]["99"] = json!("theme");
    let read = Project::from_json(&file.to_string()).unwrap();
    let l = &read.layouts[0];
    let id = u32::try_from(a).unwrap();
    assert_eq!(l.element(id).unwrap().kind.theme(), None);
    assert_eq!(l.frame_theme_expressions.len(), 1);
    assert_eq!(l.frame_theme_expressions[&id], "coalesce(nullif(theme, ''), 'Mill''s')");
    let mut s = Session::new(read);
    let mut first = Vec::new();
    for k in [0, 2] {
        s.run("layout.seriesPage", &json!({"layout": "L", "page": k})).unwrap();
        first.push(page(&mut s)[0]);
    }
    assert_eq!(first, [Some("red"), Some("blue")]);
}

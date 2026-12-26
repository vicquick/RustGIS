//! Map themes: made, put into the map, and shown by layout frames and map series pages while the
//! map stays as it is.

use rustgis_map::Rgba;
use rustgis_map::symbology::Renderer;
use rustgis_render::Pixmap;
use serde_json::{Value, json};

use crate::project::MAP_THEMES;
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
/// `Red`'s kind of layer.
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
    s
}

/// The two themes [`session`]'s sheets name.
fn with_themes(mut s: Session) -> Session {
    s.run("theme.set", &json!({"name": "Reds", "layers": [{"layer": "Red"}]})).unwrap();
    s.run("theme.set", &json!({"name": "Blues", "layers": [{"layer": "Blue"}]})).unwrap();
    s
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
fn colours(png: &[u8]) -> [Option<&'static str>; 2] {
    let page = Pixmap::decode_png(png).unwrap();
    [50.0, 150.0].map(|x| {
        let at = |mm: f64, of: f64, px: u32| ((mm / of) * f64::from(px)) as u32;
        let p = page.pixel(at(x, 200.0, page.width()), at(50.0, 100.0, page.height())).unwrap().demultiply();
        let near = |c: Rgba| [(p.red(), c.r()), (p.green(), c.g()), (p.blue(), c.b())].iter().all(|(a, b)| a.abs_diff(*b) < 12);
        [("red", RED), ("blue", BLUE), ("green", GREEN)].into_iter().find(|(_, c)| near(*c)).map(|(n, _)| n)
    })
}

fn page(s: &mut Session) -> [Option<&'static str>; 2] {
    colours(&crate::cmd::layout::layout_png(s, 0, 60.0, None).unwrap())
}

fn shown(s: &Session) -> Vec<String> {
    s.map().layers.iter().filter(|l| s.map().shows(l)).map(|l| l.name.clone()).collect()
}

fn fill(s: &Session, name: &str) -> Rgba {
    match &s.map().layer_by_name(name).unwrap().renderer {
        Renderer::Single(symbol) => symbol.fill,
        _ => panic!("single symbol"),
    }
}

fn said(s: &Session, mark: u64, text: &str) -> usize {
    s.notices_since(mark).iter().filter(|n| n.text.contains(text)).count()
}

/// A theme is made, replaced whatever its name's case, listed and removed, each with its Undo; an
/// unknown layer or style, a style of another geometry and a layer given twice are refused.
#[test]
fn themes_are_set_listed_and_removed() {
    let mut s = session();
    let red = s.map().layer_by_name("Red").unwrap().id;
    let made = s.run("theme.set", &json!({"name": "Plan", "layers": [{"layer": "red", "style": "green"}, {"layer": "Blue"}]})).unwrap();
    assert_eq!(made, json!({"theme": "Plan", "layers": 2, "replaced": false}));
    let listed = s.run("info.themes", &Value::Null).unwrap();
    assert_eq!(listed["themes"][0]["layers"][0], json!({"layer": red, "name": "Red", "style": "Green"}));
    assert_eq!(listed["themes"][0]["layers"][1]["name"], "Blue");
    assert!(s.project.required_capabilities().contains(&MAP_THEMES));

    for (layers, why) in [
        (json!([{"layer": "Nowhere"}]), "Nowhere"),
        (json!([{"layer": 999}]), "999"),
        (json!([{"layer": "Red", "style": "Purple"}]), "no style 'Purple'"),
        (json!([{"layer": "Red"}, {"layer": red}]), "listed twice"),
        (json!([{"style": "Green"}]), "name or id"),
        (json!("Red"), "layers is a list"),
    ] {
        let e = s.run("theme.set", &json!({"name": "Bad", "layers": layers})).unwrap_err();
        assert!(e.contains(why), "{e}");
    }
    assert!(s.run("theme.set", &json!({"name": " ", "layers": []})).is_err());
    assert!(s.run("theme.set", &json!({"name": "x", "layers": [], "map": "Elsewhere"})).unwrap_err().contains("Elsewhere"));
    assert_eq!(s.map().themes.len(), 1);

    let replaced = s.run("theme.set", &json!({"name": "PLAN", "layers": []})).unwrap();
    assert_eq!(replaced["replaced"], true);
    assert_eq!((s.map().themes.len(), s.map().themes[0].layers.len()), (1, 0));
    assert!(s.undo());
    assert_eq!(s.map().themes[0].layers.len(), 2);

    assert!(s.run("theme.remove", &json!({"name": "Other"})).unwrap_err().contains("no map theme"));
    s.run("theme.remove", &json!({"name": "plan"})).unwrap();
    assert!(s.map().themes.is_empty() && !s.project.required_capabilities().contains(&MAP_THEMES));
    assert!(s.undo());
    assert_eq!(s.map().themes.len(), 1);
}

/// Saving keeps the layers shown; applying shows them alone and draws them with the theme's
/// styles, as Apply Style does, in one Undo step. A layer or style gone since is said.
#[test]
fn a_saved_theme_is_applied_with_its_styles() {
    let mut s = session();
    s.run("layer.visibility", &json!({"layer": "Blue", "visible": false})).unwrap();
    s.run("theme.save", &json!({"name": "Now"})).unwrap();
    s.run("theme.set", &json!({"name": "Green", "layers": [{"layer": "Red", "style": "Green"}]})).unwrap();
    s.run("theme.apply", &json!({"name": "green"})).unwrap();
    assert_eq!((shown(&s), fill(&s, "Red")), (vec!["Red".to_string()], GREEN));
    assert!(s.undo());
    assert_eq!((shown(&s), fill(&s, "Red")), (vec!["Red".to_string(), "Sheets".into()], RED));
    s.run("layer.visibility", &json!({"layer": "Blue", "visible": true})).unwrap();
    s.run("theme.apply", &json!({"name": "Now"})).unwrap();
    assert_eq!(shown(&s), ["Red", "Sheets"]);
    assert!(s.run("theme.apply", &json!({"name": "Other"})).unwrap_err().contains("no map theme 'Other'"));

    s.run("style.remove", &json!({"name": "Green"})).unwrap();
    s.run("layer.remove", &json!({"layer": "Sheets"})).unwrap();
    let mark = s.notice_mark();
    s.run("theme.apply", &json!({"name": "Green"})).unwrap();
    s.run("theme.apply", &json!({"name": "Now"})).unwrap();
    assert_eq!(said(&s, mark, "1 style(s) of map theme 'Green' not applied"), 1);
    assert_eq!(said(&s, mark, "1 layer(s) of map theme 'Now' are no longer in the map"), 1);
    assert_eq!(fill(&s, "Red"), RED);
}

/// Two frames on one map show two themes, in a picture, an SVG, a PDF and the Layout view, and
/// the map's own layers stay as they are.
#[test]
fn two_frames_of_one_map_show_two_themes() {
    let mut s = with_themes(session());
    s.run("theme.set", &json!({"name": "Greens", "layers": [{"layer": "Red", "style": "Green"}, {"layer": "Blue"}]})).unwrap();
    let (a, b) = two_frames(&mut s);
    assert_eq!(page(&mut s), [Some("red"); 2], "without a theme both show the map");
    let svg = |s: &mut Session| {
        let path = std::env::temp_dir().join(format!("rustgis-map-themes-{}.svg", std::process::id()));
        s.run("layout.export", &json!({"layout": "L", "path": path})).unwrap();
        let text = std::fs::read_to_string(&path).unwrap();
        let _ = std::fs::remove_file(path);
        [RED, BLUE, GREEN].map(|c| text.to_lowercase().contains(&format!("#{:02x}{:02x}{:02x}", c.r(), c.g(), c.b())))
    };
    let plain = svg(&mut s);

    s.run("layout.frameTheme", &json!({"layout": "L", "frame": a, "theme": "greens"})).unwrap();
    s.run("layout.frameTheme", &json!({"layout": "L", "frame": b, "theme": "Blues"})).unwrap();
    let before = serde_json::to_string(&s.project).unwrap();
    let mark = s.notice_mark();
    assert_eq!(page(&mut s), [Some("green"), Some("blue")]);
    assert_eq!(colours(&crate::cmd::layout::layout_bytes(&mut s, 0, false, 60.0, false).unwrap()), [Some("green"), Some("blue")]);
    assert!(crate::cmd::layout::layout_bytes(&mut s, 0, true, 60.0, true).unwrap().starts_with(b"%PDF"));
    let mut copy = s.page_maps();
    let layout = s.project.layouts[0].clone();
    let (maps, styles) = copy.parts_mut();
    let own = maps.len();
    let view = crate::cmd::layout::draw_view_page(&layout, maps, styles, 60.0, &Default::default(), false).map_err(|e| e.error).unwrap();
    assert_eq!(maps.len(), own);
    assert!(view.themes.is_empty(), "{:?}", view.themes);
    assert_eq!(colours(&view.pixmap.encode_png().unwrap()), [Some("green"), Some("blue")]);
    assert_eq!((plain, svg(&mut s)), ([true, true, false], [false, true, true]));
    assert_eq!(said(&s, mark, "map theme"), 0);
    assert_eq!(serde_json::to_string(&s.project).unwrap(), before, "drawing changes nothing in the project");
    assert_eq!((shown(&s).len(), fill(&s, "Red")), (3, RED));

    // Taken off a frame, or its frame removed, it goes; Undo brings it back.
    s.run("layout.frameTheme", &json!({"layout": "L", "frame": a, "theme": null})).unwrap();
    assert_eq!(page(&mut s), [Some("red"), Some("blue")]);
    assert!(s.undo());
    assert_eq!(page(&mut s), [Some("green"), Some("blue")]);
    assert!(
        s.run("layout.frameTheme", &json!({"layout": "L", "frame": a, "theme": "Other"})).unwrap_err().contains("no map theme 'Other'")
    );
    assert!(s.run("layout.frameTheme", &json!({"layout": "L", "theme": "Blues"})).unwrap_err().contains("frame is required"));
    assert!(s.run("layout.frameTheme", &json!({"layout": "L", "frame": 99, "theme": "Blues"})).is_err());

    // A theme and a style gone since leave the frames showing what there is, said once each.
    s.run("theme.remove", &json!({"name": "Blues"})).unwrap();
    s.run("style.remove", &json!({"name": "Green"})).unwrap();
    let mark = s.notice_mark();
    assert_eq!(page(&mut s), [Some("red"), Some("red")]);
    assert_eq!(said(&s, mark, "1 map theme(s) not found"), 1);
    assert_eq!(said(&s, mark, "1 style(s) of map themes not applied"), 1);
}

/// The text `{map}` of a themed frame prints the map's name, not the copy's it is drawn from, and
/// a frame's copy shows the theme too.
#[test]
fn a_themed_frame_keeps_the_maps_name_and_its_copy_the_theme() {
    let mut s = with_themes(session());
    let (a, _) = two_frames(&mut s);
    s.run("layout.frameTheme", &json!({"layout": "L", "frame": a, "theme": "Blues"})).unwrap();
    let mut themes = crate::cmd::layout::ThemeNotes::default();
    {
        let mut themed = crate::cmd::layout::ThemedPage::new(&mut s, Some(0), &mut themes);
        let project = &themed.session().project;
        assert_eq!((project.maps.len(), project.maps[1].name.as_str(), project.maps[1].shown_name()), (2, "Map (Blues)", "Map"));
        assert_eq!(rustgis_map::graphics::TokenValues::of(&project.maps[1], 1.0).map, "Map");
    }
    assert_eq!(s.project.maps.len(), 1);
    let copy = s.run("layout.duplicateElement", &json!({"layout": "L", "element": a})).unwrap();
    assert_eq!(s.project.layouts[0].frame_themes.len(), 2, "{copy}");
}

/// Each page of a map series shows the theme its feature names, before the frame's own, which a
/// page naming none shows; an unknown name is said once for the export.
#[test]
fn a_map_series_page_names_its_theme() {
    let mut s = with_themes(session());
    let (a, _) = two_frames(&mut s);
    let series = |field: Value| json!({"layout": "L", "layer": "Sheets", "nameField": "sheet", "frame": a, "themeField": field});
    assert!(s.run("layout.series", &series(json!("nothing"))).unwrap_err().contains("no field 'nothing'"));
    s.run("layout.series", &series(json!("THEME"))).unwrap();
    assert_eq!(s.project.layouts[0].series.as_ref().unwrap().theme_field.as_deref(), Some("theme"));
    s.run("layout.frameTheme", &json!({"layout": "L", "frame": a, "theme": "Blues"})).unwrap();
    let mut pages = Vec::new();
    for k in 0..3 {
        s.run("layout.seriesPage", &json!({"layout": "L", "page": k})).unwrap();
        pages.push(page(&mut s)[0]);
    }
    assert_eq!(pages, [Some("red"), Some("blue"), Some("blue")]);
    // The whole series, its first page's theme gone: said once, the layout left on its page.
    s.run("theme.remove", &json!({"name": "Reds"})).unwrap();
    let before = serde_json::to_string(&s.project).unwrap();
    let mark = s.notice_mark();
    assert!(crate::cmd::layout::layout_bytes(&mut s, 0, true, 60.0, true).unwrap().starts_with(b"%PDF"));
    assert_eq!(said(&s, mark, "1 map theme(s) not found"), 1);
    assert_eq!(serde_json::to_string(&s.project).unwrap(), before);
    s.run("layout.series", &series(Value::Null)).unwrap();
    assert_eq!(s.project.layouts[0].series.as_ref().unwrap().theme_field, None);
}

/// A project with themes comes back as saved and requires `map-themes`; one without is written
/// without a word of them.
#[test]
fn themes_are_saved_with_the_project() {
    let mut s = session();
    two_frames(&mut s);
    let plain = serde_json::to_value(&s.project).unwrap();
    assert!(!plain.to_string().contains("\"themes\"") && !plain.to_string().contains("frame_themes"));
    assert!(plain.get("requires").is_none_or(|r| !r.to_string().contains("map-themes")));

    let fixture = include_str!("../../../../schema/fixtures/map_themes.rgis");
    let read = Project::from_json(fixture).unwrap();
    assert_eq!(read.required_capabilities(), [MAP_THEMES]);
    assert_eq!(read.maps[0].themes[0].layers[1].style.as_deref(), Some("Bold"));
    assert_eq!(read.layouts[0].frame_themes.get(&2).map(String::as_str), Some("Survey"));
    let again = Project::from_json(&serde_json::to_string(&read).unwrap()).unwrap();
    assert_eq!((&again.maps[0].themes, &again.layouts), (&read.maps[0].themes, &read.layouts));
}

//! Text in an SVG picture marker drawn as paths: before the SVG is read, each `<text>` becomes a
//! `<g>` holding one `<path>` of its glyphs' outlines, in the label fonts RustGIS has already found
//! (no font file is named by the SVG or read for it, and no text shaper is brought in). The group
//! keeps the text's other attributes (its fill, stroke, transform, class, opacity), so the paths
//! are painted as the text would be, in the map, a PNG and a vector export alike.
//!
//! What it lays out: `x` and `y` (their first values) on the text and on a `<tspan>`, which starts
//! a new run there; `font-family` (the first installed of its list; `serif` and others, the label
//! fonts), `font-size` (user units, `px` or `pt`), `font-weight` (bold from 600, or `bold`),
//! `font-style` (an italic face, or slanted), `text-anchor` (the text's own), and kerning. Each set
//! as an attribute or in a `style` on the text or an element around it; style sheets aren't read
//! for them. Not laid out: `dx`, `dy`, `rotate`, lists of positions past the first, `textPath`
//! (such an SVG stays refused, as before), vertical and right-to-left text, ligatures and other
//! shaping: a glyph each, as a simple label is drawn.

use ab_glyph::{Font, FontRef, GlyphId, OutlineCurve};
use resvg::usvg::roxmltree;
use std::fmt::Write as _;

use super::svg::Refusal;

/// The most glyphs an SVG's text may come to: a marker's few words, with room to spare.
pub(super) const MAX_GLYPHS: usize = 2_000;

/// The size usvg gives text that sets none (its default `font-size`).
const DEFAULT_SIZE: f32 = 12.0;

/// How far a face slanted by hand leans: about 11°, as an oblique face does.
const SLANT: f32 = 0.2;

/// SVG `text` with each `<text>` drawn as paths (see the module); `None` when it has none to draw
/// so (none, or each with a `textPath`, which stays and is refused as before).
pub(super) fn outline(text: &str, doc: &roxmltree::Document) -> Result<Option<String>, Refusal> {
    let texts: Vec<roxmltree::Node> = doc
        .descendants()
        .filter(|n| n.has_tag_name((SVG_NS, "text")) && !n.ancestors().skip(1).any(|a| a.has_tag_name((SVG_NS, "text"))))
        .filter(|n| !n.descendants().any(|d| d.has_tag_name((SVG_NS, "textPath"))))
        .collect();
    if texts.is_empty() {
        return Ok(None);
    }
    let mut glyphs = 0;
    let (mut out, mut at) = (String::with_capacity(text.len()), 0);
    for n in texts {
        let range = n.range();
        out.push_str(&text[at..range.start]);
        out.push_str(&group(n, &mut glyphs)?);
        at = range.end;
    }
    out.push_str(&text[at..]);
    Ok(Some(out))
}

const SVG_NS: &str = "http://www.w3.org/2000/svg";

/// Attributes of a `<text>` that lay it out, left off the group that stands for it.
const LAYOUT: [&str; 14] = [
    "x",
    "y",
    "dx",
    "dy",
    "rotate",
    "textLength",
    "lengthAdjust",
    "font-family",
    "font-size",
    "font-weight",
    "font-style",
    "font-variant",
    "text-anchor",
    "letter-spacing",
];

/// `<text>` `n` as a group of its outlines.
fn group(n: roxmltree::Node, glyphs: &mut usize) -> Result<String, Refusal> {
    let mut g = String::from("<g");
    for a in n.attributes() {
        if a.namespace().is_some() || LAYOUT.contains(&a.name()) {
            continue;
        }
        let _ = write!(g, " {}=\"{}\"", a.name(), escape(a.value()));
    }
    let d = path(n, glyphs)?;
    if d.is_empty() {
        g.push_str("/>");
    } else {
        let _ = write!(g, "><path d=\"{d}\"/></g>");
    }
    Ok(g)
}

fn escape(v: &str) -> String {
    v.replace('&', "&amp;").replace('<', "&lt;").replace('"', "&quot;")
}

/// A run of text set from one place: its start and its characters.
struct Run {
    x: f32,
    y: f32,
    chars: Vec<char>,
}

/// The outlines of `<text>` `n`'s glyphs, as a path's `d`.
fn path(n: roxmltree::Node, glyphs: &mut usize) -> Result<String, Refusal> {
    let size = prop(n, "font-size").and_then(|v| length(&v)).filter(|s| s.is_finite() && *s > 0.0).unwrap_or(DEFAULT_SIZE);
    let bold = prop(n, "font-weight").is_some_and(|w| {
        let w = w.trim();
        w == "bold" || w == "bolder" || w.parse::<u16>().is_ok_and(|w| w >= 600)
    });
    let italic = prop(n, "font-style").is_some_and(|s| matches!(s.trim(), "italic" | "oblique"));
    let anchor = prop(n, "text-anchor").unwrap_or_default();
    let Some((font, slanted)) = face(&prop(n, "font-family").unwrap_or_default(), bold, italic) else { return Ok(String::new()) };
    let scale = size / font.units_per_em().unwrap_or(1000.0);
    let slant = if slanted { SLANT } else { 0.0 };

    let mut d = String::new();
    for run in runs(n) {
        let ids: Vec<GlyphId> = run.chars.iter().map(|c| font.glyph_id(*c)).collect();
        *glyphs += ids.len();
        if *glyphs > MAX_GLYPHS {
            return Err(Refusal::TooMuch);
        }
        // The run's advance first, to place it by its anchor.
        let mut pen = Vec::with_capacity(ids.len());
        let mut x = 0.0;
        for (i, id) in ids.iter().enumerate() {
            if i > 0 {
                x += font.kern_unscaled(ids[i - 1], *id) * scale;
            }
            pen.push(x);
            x += font.h_advance_unscaled(*id) * scale;
        }
        let shift = match anchor.trim() {
            "middle" => -x / 2.0,
            "end" => -x,
            _ => 0.0,
        };
        for (id, px) in ids.iter().zip(pen) {
            let Some(outline) = font.outline(*id) else { continue };
            let ox = run.x + shift + px;
            let at = |p: ab_glyph::Point| {
                let (gx, gy) = (p.x * scale, p.y * scale);
                (ox + gx + gy * slant, run.y - gy)
            };
            let mut last: Option<(f32, f32)> = None;
            for curve in &outline.curves {
                let (start, rest): ((f32, f32), Vec<(f32, f32)>) = match curve {
                    OutlineCurve::Line(a, b) => (at(*a), vec![at(*b)]),
                    OutlineCurve::Quad(a, b, c) => (at(*a), vec![at(*b), at(*c)]),
                    OutlineCurve::Cubic(a, b, c, e) => (at(*a), vec![at(*b), at(*c), at(*e)]),
                };
                if last.is_none_or(|l| (l.0 - start.0).abs() > 1e-4 || (l.1 - start.1).abs() > 1e-4) {
                    if last.is_some() {
                        d.push('Z');
                    }
                    let _ = write!(d, "M{} {}", num(start.0), num(start.1));
                }
                d.push(match rest.len() {
                    1 => 'L',
                    2 => 'Q',
                    _ => 'C',
                });
                for (i, p) in rest.iter().enumerate() {
                    let _ = write!(d, "{}{} {}", if i > 0 { " " } else { "" }, num(p.0), num(p.1));
                }
                last = rest.last().copied();
            }
            if last.is_some() {
                d.push('Z');
            }
        }
    }
    Ok(d)
}

/// A coordinate as few digits as a marker needs.
fn num(v: f32) -> String {
    let s = format!("{v:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s == "-0" { "0".into() } else { s.into() }
}

/// `<text>` `n`'s runs: one from its own `x`/`y`, and a new one at each `<tspan>` that sets either;
/// spaces collapsed as SVG's default `xml:space` does, the text's first and last trimmed.
fn runs(n: roxmltree::Node) -> Vec<Run> {
    let first = |e: roxmltree::Node, a: &str| e.attribute(a).and_then(|v| v.split([' ', ',']).find(|s| !s.is_empty())).and_then(length);
    let mut runs = Vec::new();
    let mut run = Run { x: first(n, "x").unwrap_or(0.0), y: first(n, "y").unwrap_or(0.0), chars: Vec::new() };
    let mut space = true;
    for d in n.descendants().skip(1) {
        if d.is_element() && d.has_tag_name((SVG_NS, "tspan")) && (d.has_attribute("x") || d.has_attribute("y")) {
            // Where the last run ended isn't worked out: a tspan setting one of them keeps the
            // other of the run before it.
            let (x, y) = (first(d, "x").unwrap_or(run.x), first(d, "y").unwrap_or(run.y));
            runs.push(run);
            run = Run { x, y, chars: Vec::new() };
        }
        if let Some(t) = d.text().filter(|_| d.is_text()) {
            for c in t.chars() {
                let c = if c.is_whitespace() { ' ' } else { c };
                if c == ' ' && space {
                    continue;
                }
                space = c == ' ';
                run.chars.push(c);
            }
        }
    }
    runs.push(run);
    if let Some(r) = runs.iter_mut().rev().find(|r| !r.chars.is_empty()) {
        while r.chars.last() == Some(&' ') {
            r.chars.pop();
        }
    }
    runs.retain(|r| !r.chars.is_empty());
    runs
}

/// A length in user units: a number, `px`, or `pt` (4/3 px).
fn length(v: &str) -> Option<f32> {
    let v = v.trim();
    let (num, k) = if let Some(n) = v.strip_suffix("px") {
        (n, 1.0)
    } else if let Some(n) = v.strip_suffix("pt") {
        (n, 4.0 / 3.0)
    } else {
        (v, 1.0)
    };
    num.trim().parse::<f32>().ok().map(|n| n * k).filter(|n| n.is_finite())
}

/// Property `name` of `n`: its attribute, or its `style`'s, else the nearest element around it
/// that sets it.
fn prop(n: roxmltree::Node, name: &str) -> Option<String> {
    n.ancestors().filter(roxmltree::Node::is_element).find_map(|e| {
        let in_style = e.attribute("style").and_then(|s| {
            s.split(';').filter_map(|d| d.split_once(':')).find(|(k, _)| k.trim() == name).map(|(_, v)| v.trim().to_string())
        });
        in_style.or_else(|| e.attribute(name).map(str::to_string))
    })
}

/// The face to draw `families` (a `font-family` list) in, `bold` and `italic`, and whether it is to
/// be slanted by hand: the first installed family of the list, else the label fonts.
fn face(families: &str, bold: bool, italic: bool) -> Option<(FontRef<'static>, bool)> {
    let installed = crate::families::available();
    for name in families.split(',').map(|f| f.trim().trim_matches(['"', '\''])) {
        let Some(list) = installed else { break };
        let Some(i) = crate::families::find_ready(name) else { continue };
        let Some(family) = list.get(usize::from(i)) else { continue };
        let Some((f, slanted)) = crate::families::pick(family, bold, italic) else { continue };
        if let Some(font) = crate::families::bytes(f).and_then(|b| FontRef::try_from_slice_and_index(b, f.index).ok()) {
            return Some((font, slanted));
        }
    }
    let ui = crate::fonts::ui_fonts();
    let bytes: &'static [u8] = if bold { &ui.semibold } else { &ui.regular };
    FontRef::try_from_slice(bytes).ok().map(|f| (f, italic))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc_of(text: &str) -> roxmltree::Document<'_> {
        roxmltree::Document::parse(text).unwrap()
    }

    /// A `<text>` becomes a group of its outlines, keeping its paint and transform.
    #[test]
    fn text_becomes_a_group_of_its_outlines() {
        let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 40 20"><text x="2" y="15" font-size="12" fill="#c00" transform="rotate(5)">Ab</text></svg>"##;
        let out = outline(svg, &doc_of(svg)).unwrap().unwrap();
        assert!(!out.contains("<text"), "{out}");
        assert!(out.contains(r##"<g fill="#c00" transform="rotate(5)"><path d="M"##), "{out}");
        assert!(!out.contains(" x=\"2\""), "layout attributes left off: {out}");
    }

    /// Text that sets no font is drawn in the label font; nothing to draw is an empty group.
    #[test]
    fn empty_text_is_an_empty_group() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg"><text x="1" y="1">   </text></svg>"#;
        assert_eq!(outline(svg, &doc_of(svg)).unwrap().as_deref(), Some(r#"<svg xmlns="http://www.w3.org/2000/svg"><g/></svg>"#));
    }

    /// An anchor in the middle centres the run on its x.
    #[test]
    fn text_anchor_middle_centres_the_run() {
        let bounds = |anchor: &str| {
            let svg = format!(
                r#"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 100 40"><text x="50" y="30" font-size="20" text-anchor="{anchor}">HHH</text></svg>"#
            );
            let out = outline(&svg, &doc_of(&svg)).unwrap().unwrap();
            let tree = super::super::svg::read(&out, super::super::svg::CSS_STEPS, &mut 0).unwrap();
            tree.root().abs_bounding_box().unwrap()
        };
        let mid = bounds("middle");
        assert!(((mid.left() + mid.right()) / 2.0 - 50.0).abs() < 1.0, "{mid:?}");
        let end = bounds("end");
        assert!((end.right() - 50.0).abs() < 2.0, "{end:?}");
        let start = bounds("start");
        assert!((start.left() - 50.0).abs() < 3.0, "{start:?}");
    }

    #[test]
    fn an_empty_positioned_span_keeps_its_coordinate_for_the_next_run() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg"><text><tspan x="4"/><tspan y="7">A</tspan>B</text></svg>"#;
        let doc = doc_of(svg);
        let text = doc.descendants().find(|n| n.has_tag_name((SVG_NS, "text"))).unwrap();
        let r = runs(text);
        assert_eq!(r.len(), 1);
        assert_eq!((r[0].x, r[0].y, r[0].chars.as_slice()), (4.0, 7.0, &['A', 'B'][..]));
    }

    /// A `<tspan>` that sets its place starts a run there.
    #[test]
    fn a_tspan_with_a_place_starts_a_run() {
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg"><text x="0" y="10">A<tspan x="0" y="30">B</tspan></text></svg>"#;
        let doc = doc_of(svg);
        let text = doc.descendants().find(|n| n.has_tag_name((SVG_NS, "text"))).unwrap();
        let r = runs(text);
        assert_eq!(
            r.iter().map(|r| (r.x, r.y, r.chars.iter().collect::<String>())).collect::<Vec<_>>(),
            [(0.0, 10.0, "A".to_string()), (0.0, 30.0, "B".to_string())]
        );
    }

    /// Text along a path isn't laid out: left as it is (and refused, as before).
    #[test]
    fn text_on_a_path_is_left() {
        let svg =
            r##"<svg xmlns="http://www.w3.org/2000/svg"><path id="p" d="M0 0H9"/><text><textPath href="#p">A</textPath></text></svg>"##;
        assert_eq!(outline(svg, &doc_of(svg)).unwrap(), None);
    }

    /// Past the glyphs a marker may have, the SVG is refused.
    #[test]
    fn too_much_text_is_refused() {
        let svg = format!(r#"<svg xmlns="http://www.w3.org/2000/svg"><text y="9">{}</text></svg>"#, "a".repeat(MAX_GLYPHS + 1));
        assert!(matches!(outline(&svg, &doc_of(&svg)), Err(Refusal::TooMuch)));
    }
}

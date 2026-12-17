//! An SVG picture marker kept as vectors for a vector export (PDF, SVG): its paths, with their
//! fills, strokes, gradients, group opacities and clips, become a [`Drawing`], placed at each
//! point in place of the marker's pixels, so a printed icon stays sharp at any size.
//!
//! What a [`Drawing`] can't hold as the SVG means it isn't taken: a mask, a pattern, an image,
//! text, a blend mode, a filter (refused on reading anyway), a gradient that repeats or reflects
//! past its ends, a clip path clipped again or holding more than paths. Such an SVG is drawn as
//! its pixels, as before.

use resvg::usvg;
use rustgis_map::effects::Blend;
use tiny_skia::{Color, FillRule, LineCap, LineJoin, Path, PathBuilder, Transform};

use crate::vector::{Brush, Clip, Drawing, Stroke};

/// SVG `tree` as a drawing in its own units (0..width, 0..height, as `tree.size()` gives them);
/// `None` where it holds something a drawing can't keep (see the module).
pub(super) fn record(tree: &usvg::Tree) -> Option<Drawing> {
    let size = tree.size();
    let mut d = Drawing::new(size.width(), size.height());
    group_items(&mut d, tree.root())?;
    (!d.overflowed()).then_some(d)
}

/// `g`'s children drawn into `d`, in `g`'s own space.
fn group_items(d: &mut Drawing, g: &usvg::Group) -> Option<()> {
    for node in g.children() {
        match node {
            usvg::Node::Group(child) => group(d, child)?,
            usvg::Node::Path(p) => path(d, p)?,
            usvg::Node::Image(_) | usvg::Node::Text(_) => return None,
        }
    }
    Some(())
}

/// Group `g` placed in `d`: its items in a drawing of their own, moved by its transform, with
/// its opacity and clip.
fn group(d: &mut Drawing, g: &usvg::Group) -> Option<()> {
    if g.mask().is_some() || !g.filters().is_empty() || g.blend_mode() != usvg::BlendMode::Normal {
        return None;
    }
    let clip = match g.clip_path() {
        Some(c) => Some(clip(c)?),
        None => None,
    };
    let mut child = Drawing::new(d.width, d.height);
    group_items(&mut child, g)?;
    if child.overflowed() {
        return None;
    }
    // The clip is in the group's parent's space, as an SVG's `clip-path` is with the group's
    // transform applied: usvg gives it in the group's own space, so it is moved with it.
    let clip = clip.map(|c| Clip { transform: g.transform().pre_concat(c.transform), ..c });
    d.place(child, g.transform(), g.opacity().get(), Blend::Normal, clip);
    Some(())
}

/// Clip path `c` as one path: its paths together, in the space of the element it clips.
fn clip(c: &usvg::ClipPath) -> Option<Clip> {
    if c.clip_path().is_some() {
        return None;
    }
    let mut b = PathBuilder::new();
    let mut rule = None;
    collect_clip(c.root(), Transform::identity(), &mut b, &mut rule)?;
    Some(Clip { path: b.finish()?, rule: rule.unwrap_or(FillRule::Winding), transform: c.transform() })
}

/// The paths of clip group `g` (moved by `ts`) added to `b`; their `clip-rule`s must agree.
fn collect_clip(g: &usvg::Group, ts: Transform, b: &mut PathBuilder, rule: &mut Option<FillRule>) -> Option<()> {
    for node in g.children() {
        match node {
            usvg::Node::Path(p) => {
                if !p.is_visible() {
                    continue;
                }
                let r = fill_rule(p.fill().map_or(usvg::FillRule::NonZero, usvg::Fill::rule));
                if rule.is_some_and(|had| had != r) {
                    return None;
                }
                *rule = Some(r);
                b.push_path(&p.data().clone().transform(ts)?);
            }
            usvg::Node::Group(child) => {
                if child.clip_path().is_some() || child.mask().is_some() || !child.filters().is_empty() {
                    return None;
                }
                collect_clip(child, ts.pre_concat(child.transform()), b, rule)?;
            }
            usvg::Node::Image(_) | usvg::Node::Text(_) => return None,
        }
    }
    Some(())
}

/// Path `p` drawn into `d`: its fill and stroke in its paint order.
fn path(d: &mut Drawing, p: &usvg::Path) -> Option<()> {
    if !p.is_visible() {
        return Some(());
    }
    let fill = |d: &mut Drawing| -> Option<()> {
        if let Some(f) = p.fill() {
            let brush = brush(f.paint(), f.opacity().get())?;
            d.fill(p.data().clone(), brush, fill_rule(f.rule()), Transform::identity());
        }
        Some(())
    };
    let stroke = |d: &mut Drawing| -> Option<()> { if let Some(s) = p.stroke() { stroke(d, p.data(), s) } else { Some(()) } };
    match p.paint_order() {
        usvg::PaintOrder::FillAndStroke => {
            fill(d)?;
            stroke(d)
        }
        usvg::PaintOrder::StrokeAndFill => {
            stroke(d)?;
            fill(d)
        }
    }
}

/// Stroke `s` of `data` drawn into `d`: kept as a stroke in a plain colour, its dashes cut first;
/// in a gradient, filled as the outline it makes.
fn stroke(d: &mut Drawing, data: &Path, s: &usvg::Stroke) -> Option<()> {
    let dashed = match s.dasharray() {
        Some(dashes) => {
            let dash = tiny_skia::StrokeDash::new(dashes.to_vec(), s.dashoffset())?;
            match data.dash(&dash, 1.0) {
                Some(p) => p,
                // Dashes too fine to cut leave nothing to draw, as the rasterizer does.
                None => return Some(()),
            }
        }
        None => data.clone(),
    };
    let style = Stroke {
        width: s.width().get(),
        cap: match s.linecap() {
            usvg::LineCap::Butt => LineCap::Butt,
            usvg::LineCap::Round => LineCap::Round,
            usvg::LineCap::Square => LineCap::Square,
        },
        join: match s.linejoin() {
            usvg::LineJoin::Miter | usvg::LineJoin::MiterClip => LineJoin::Miter,
            usvg::LineJoin::Round => LineJoin::Round,
            usvg::LineJoin::Bevel => LineJoin::Bevel,
        },
        miter_limit: s.miterlimit().get(),
    };
    match s.paint() {
        usvg::Paint::Color(c) => {
            d.stroke(dashed, color(*c, s.opacity().get()), style, Transform::identity());
        }
        paint => {
            let mut ts = s.to_tiny_skia();
            ts.dash = None;
            let outline = dashed.stroke(&ts, 1.0)?;
            d.fill(outline, brush(paint, s.opacity().get())?, FillRule::Winding, Transform::identity());
        }
    }
    Some(())
}

/// What `paint` at `opacity` fills with; `None` for a pattern, or a gradient that doesn't pad.
fn brush(paint: &usvg::Paint, opacity: f32) -> Option<Brush> {
    let stops = |g: &usvg::BaseGradient| -> Option<Vec<(f32, Color)>> {
        if g.spread_method() != usvg::SpreadMethod::Pad {
            return None;
        }
        Some(g.stops().iter().map(|s| (s.offset().get(), color(s.color(), s.opacity().get() * opacity))).collect())
    };
    Some(match paint {
        usvg::Paint::Color(c) => Brush::Solid(color(*c, opacity)),
        usvg::Paint::LinearGradient(g) => {
            Brush::Linear { start: (g.x1(), g.y1()), end: (g.x2(), g.y2()), stops: stops(g)?, transform: g.transform() }
        }
        usvg::Paint::RadialGradient(g) => Brush::Radial {
            start: (g.fx(), g.fy()),
            r0: g.fr().get(),
            end: (g.cx(), g.cy()),
            r1: g.r().get(),
            stops: stops(g)?,
            transform: g.transform(),
        },
        usvg::Paint::Pattern(_) => return None,
    })
}

fn color(c: usvg::Color, opacity: f32) -> Color {
    Color::from_rgba8(c.red, c.green, c.blue, (opacity.clamp(0.0, 1.0) * 255.0).round() as u8)
}

fn fill_rule(r: usvg::FillRule) -> FillRule {
    match r {
        usvg::FillRule::NonZero => FillRule::Winding,
        usvg::FillRule::EvenOdd => FillRule::EvenOdd,
    }
}

//! Dashes fitted to their line, as QGIS aligns a dash pattern to a line's length and, when asked,
//! to its sharp corners: every stretch begins and ends with a whole dash.

use rustgis_map::symbology::DashFit;
use tiny_skia::{Path, PathBuilder, PathSegment};

/// The dashes of `path`, as lines to stroke solid: `steps` (dash and gap in turn, device pixels)
/// squeezed or stretched so that each line begins and ends with a dash. With [`DashFit::Corners`]
/// a line is fitted between its sharp corners, the dashes on both sides of one joined over it.
/// `None` when the path isn't of straight lines or nothing is left of it.
pub(crate) fn fitted(path: &Path, steps: &[f32], fit: DashFit) -> Option<Path> {
    let mut pb = PathBuilder::new();
    let mut run: Vec<(f32, f32)> = Vec::new();
    for seg in path.segments() {
        match seg {
            PathSegment::MoveTo(p) => {
                dash_run(&mut pb, &run, steps, fit);
                run.clear();
                run.push((p.x, p.y));
            }
            // A point drawn twice has no direction to turn from.
            PathSegment::LineTo(p) => {
                if run.last() != Some(&(p.x, p.y)) {
                    run.push((p.x, p.y));
                }
            }
            PathSegment::Close => {
                if let Some(first) = run.first().copied().filter(|p| run.last() != Some(p)) {
                    run.push(first);
                }
            }
            PathSegment::QuadTo(..) | PathSegment::CubicTo(..) => return None,
        }
    }
    dash_run(&mut pb, &run, steps, fit);
    pb.finish()
}

/// Adds the dashes of one line (`run`, no point twice in a row) to `pb`.
fn dash_run(pb: &mut PathBuilder, run: &[(f32, f32)], steps: &[f32], fit: DashFit) {
    // How far along the line each vertex is.
    let mut along = 0.0f64;
    let mut at = vec![0.0f64];
    at.extend(run.windows(2).map(|w| {
        if let [a, b] = w {
            along += f64::from(b.0 - a.0).hypot(f64::from(b.1 - a.1));
        }
        along
    }));
    if along <= 0.0 {
        return;
    }
    let mut ends: Vec<f64> = Vec::new();
    if fit == DashFit::Corners {
        ends.extend(run.windows(3).zip(at.iter().skip(1)).filter(|(w, _)| sharp(w)).map(|(_, d)| *d));
    }
    ends.push(along);
    let mut dashes: Vec<(f64, f64)> = Vec::new();
    let (mut from, mut first) = (0.0, 0);
    for end in ends {
        let (stretch, last) = fit_stretch(end - from, steps, first);
        for (i, (a, b)) in stretch.into_iter().enumerate() {
            match dashes.last_mut() {
                // The dash that ended at the corner goes on over it.
                Some(before) if i == 0 => before.1 = from + b,
                _ => dashes.push((from + a, from + b)),
            }
        }
        (from, first) = (end, last);
    }
    // The vertices are walked once: the dashes follow one another.
    let mut v = 1;
    for (a, b) in dashes {
        while at.get(v).is_some_and(|d| *d <= a) && v + 1 < at.len() {
            v += 1;
        }
        let Some(start) = point_at(run, &at, v, a) else { return };
        pb.move_to(start.0, start.1);
        while let (Some(d), Some(p)) = (at.get(v), run.get(v)) {
            if *d >= b || v + 1 == at.len() {
                break;
            }
            pb.line_to(p.0, p.1);
            v += 1;
        }
        let Some(stop) = point_at(run, &at, v, b) else { return };
        pb.line_to(stop.0, stop.1);
    }
}

/// The dashes along a stretch `length` long, from its start, and the step the last of them is: the
/// pattern from its step `first` on, up to the dash that reaches the end or the last one before a
/// gap that does, scaled so that dash ends where the stretch does.
fn fit_stretch(length: f64, steps: &[f32], first: usize) -> (Vec<(f64, f64)>, usize) {
    let step = |i: usize| steps.get(i % steps.len().max(1)).copied().map_or(0.0, f64::from);
    let (mut i, mut total) = (first, 0.0);
    let mut dashes = Vec::new();
    loop {
        dashes.push((total, total + step(i)));
        total += step(i);
        let gap = step(i + 1);
        if total + gap >= length {
            break;
        }
        total += gap;
        i += 2;
    }
    if total > 0.0 {
        let k = length / total;
        dashes.iter_mut().for_each(|(a, b)| (*a, *b) = (*a * k, *b * k));
    }
    (dashes, i % steps.len().max(1))
}

/// The point `d` along `run`, on the piece that ends at vertex `v`.
fn point_at(run: &[(f32, f32)], at: &[f64], v: usize, d: f64) -> Option<(f32, f32)> {
    let (p, q) = (run.get(v.checked_sub(1)?)?, run.get(v)?);
    let (a, b) = (at.get(v - 1)?, at.get(v)?);
    let t = if b > a { ((d - a) / (b - a)).clamp(0.0, 1.0) as f32 } else { 0.0 };
    Some((p.0 + (q.0 - p.0) * t, p.1 + (q.1 - p.1) * t))
}

/// Whether a line turns by more than 45° at the middle one of three points, as QGIS tells a sharp
/// corner.
fn sharp(w: &[(f32, f32)]) -> bool {
    let [a, b, c] = w else { return false };
    let turn = (c.1 - b.1).atan2(c.0 - b.0) - (b.1 - a.1).atan2(b.0 - a.0);
    let turn = turn.rem_euclid(std::f32::consts::TAU);
    turn > std::f32::consts::FRAC_PI_4 && turn < std::f32::consts::TAU - std::f32::consts::FRAC_PI_4
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(pts: &[(f32, f32)], close: bool) -> Path {
        let mut pb = PathBuilder::new();
        pb.move_to(pts[0].0, pts[0].1);
        pts[1..].iter().for_each(|p| pb.line_to(p.0, p.1));
        if close {
            pb.close();
        }
        pb.finish().unwrap()
    }

    fn lines(path: &Path) -> Vec<Vec<(f32, f32)>> {
        let mut out: Vec<Vec<(f32, f32)>> = Vec::new();
        for s in path.segments() {
            match s {
                PathSegment::MoveTo(p) => out.push(vec![(p.x, p.y)]),
                PathSegment::LineTo(p) => out.last_mut().unwrap().push((p.x, p.y)),
                _ => panic!("only lines"),
            }
        }
        out
    }

    fn near(a: &[Vec<(f32, f32)>], b: &[Vec<(f32, f32)>]) -> bool {
        a.len() == b.len()
            && a.iter()
                .zip(b)
                .all(|(a, b)| a.len() == b.len() && a.iter().zip(b).all(|(p, q)| (p.0 - q.0).abs() < 1e-3 && (p.1 - q.1).abs() < 1e-3))
    }

    #[test]
    fn a_line_begins_and_ends_with_a_dash() {
        // 6 + 4 + 6 = 16 fills a line of 18 (its next gap reaches the end), stretched by 18/16.
        let got = lines(&fitted(&line(&[(0.0, 0.0), (18.0, 0.0)], false), &[6.0, 4.0], DashFit::Ends).unwrap());
        assert!(near(&got, &[vec![(0.0, 0.0), (6.75, 0.0)], vec![(11.25, 0.0), (18.0, 0.0)]]), "{got:?}");
        // A dash begun is finished: 26 squeezed into 22.
        let got = lines(&fitted(&line(&[(0.0, 0.0), (22.0, 0.0)], false), &[6.0, 4.0], DashFit::Ends).unwrap());
        assert_eq!(got.len(), 3);
        assert!((got[2][1].0 - 22.0).abs() < 1e-3 && (got[0][1].0 - 6.0 * 22.0 / 26.0).abs() < 1e-3, "{got:?}");
        // Shorter than a dash: solid.
        let got = lines(&fitted(&line(&[(0.0, 0.0), (3.0, 0.0)], false), &[6.0, 4.0], DashFit::Ends).unwrap());
        assert!(near(&got, &[vec![(0.0, 0.0), (3.0, 0.0)]]), "{got:?}");
    }

    #[test]
    fn a_dash_goes_over_each_sharp_corner_only_when_asked() {
        let ring = line(&[(0.0, 0.0), (16.0, 0.0), (16.0, 16.0), (0.0, 16.0)], true);
        let got = lines(&fitted(&ring, &[6.0, 4.0], DashFit::Corners).unwrap());
        let want = [
            vec![(0.0, 0.0), (6.0, 0.0)],
            vec![(10.0, 0.0), (16.0, 0.0), (16.0, 6.0)],
            vec![(16.0, 10.0), (16.0, 16.0), (10.0, 16.0)],
            vec![(6.0, 16.0), (0.0, 16.0), (0.0, 10.0)],
            vec![(0.0, 6.0), (0.0, 0.0)],
        ];
        assert!(near(&got, &want), "{got:?}");
        // Fitted at its ends only, the pattern runs on past the corners: 64 long, 7 dashes of 66.
        let got = lines(&fitted(&ring, &[6.0, 4.0], DashFit::Ends).unwrap());
        assert_eq!(got.len(), 7);
        assert!((got[0][1].0 - 6.0 * 64.0 / 66.0).abs() < 1e-3, "{got:?}");
        // A bend of 45° or less is no corner.
        let bend = line(&[(0.0, 0.0), (16.0, 0.0), (32.0, 8.0)], false);
        let (a, b) = (fitted(&bend, &[6.0, 4.0], DashFit::Corners).unwrap(), fitted(&bend, &[6.0, 4.0], DashFit::Ends).unwrap());
        assert!(near(&lines(&a), &lines(&b)));
    }
}

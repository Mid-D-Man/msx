// render/msx-render-gpu/src/dash.rs
// ============================================================================
// NOTICE: Full documentation for this file lives in
// docs/guide/rendering-backends.md, section "GPU strokes"
// ============================================================================
//! Stroke dashes for the vector pass. Lyon strokes whole paths only, so a
//! dashed stroke is cut into its dashes first: each dash is a piece of the
//! path, curves kept, and is stroked with the caps and joins of the style.

use lyon::algorithms::measure::{PathMeasurements, SampleType};
use lyon::path::{Event, Path as LyonPath};

/// Flattening tolerance for measuring a curve, in path units.
const TOLERANCE: f32 = 0.05;
/// Dashes made for one path before the rest is left solid. A pattern a few
/// thousand times shorter than the path is an author mistake, not a style.
const MAX_DASHES: usize = 20_000;
/// Half the length of the sliver that stands for a zero length dash.
const DOT: f32 = 0.0005;

/// The dash lengths and the start offset of a style, or `None` when the
/// stroke is solid: no array, a negative or non finite entry, or all zeros.
/// An odd array is repeated, as in SVG.
pub(crate) fn pattern(array: &[f64], offset: f64) -> Option<(Vec<f32>, f32)> {
    if array.is_empty() || array.iter().any(|v| !v.is_finite() || *v < 0.0) {
        return None;
    }
    let mut lengths: Vec<f32> = array.iter().map(|&v| v as f32).collect();
    if lengths.len() % 2 == 1 {
        lengths.extend_from_within(..);
    }
    let sum: f32 = lengths.iter().sum();
    if sum <= 0.0 || !sum.is_finite() {
        return None;
    }
    let offset = if offset.is_finite() { (offset as f32).rem_euclid(sum) } else { 0.0 };
    Some((lengths, offset))
}

/// `path` cut into dashes. The pattern starts again at the start of each
/// subpath, as in SVG.
pub(crate) fn dash_path(path: &LyonPath, lengths: &[f32], offset: f32) -> LyonPath {
    let mut out = LyonPath::builder();
    let mut budget = MAX_DASHES;
    for subpath in subpaths(path) {
        dash_subpath(&subpath, lengths, offset, &mut out, &mut budget);
    }
    out.build()
}

fn subpaths(path: &LyonPath) -> Vec<LyonPath> {
    let mut out = Vec::new();
    let mut current = LyonPath::builder();
    for event in path.iter() {
        match event {
            Event::Begin { at } => {
                current = LyonPath::builder();
                current.begin(at);
            }
            Event::Line { to, .. } => {
                current.line_to(to);
            }
            Event::Quadratic { ctrl, to, .. } => {
                current.quadratic_bezier_to(ctrl, to);
            }
            Event::Cubic { ctrl1, ctrl2, to, .. } => {
                current.cubic_bezier_to(ctrl1, ctrl2, to);
            }
            Event::End { close, .. } => {
                current.end(close);
                out.push(std::mem::replace(&mut current, LyonPath::builder()).build());
            }
        }
    }
    out
}

fn dash_subpath(
    subpath: &LyonPath,
    lengths: &[f32],
    offset: f32,
    out: &mut lyon::path::path::Builder,
    budget: &mut usize,
) {
    let measured = PathMeasurements::from_path(subpath, TOLERANCE);
    let total = measured.length();
    if total.is_nan() || total <= 0.0 {
        return;
    }
    let mut sampler = measured.create_sampler(subpath, SampleType::Distance);

    // Walk the pattern forward to where the offset lands.
    let n = lengths.len();
    let mut index = 0;
    let mut skip = offset;
    while skip > 0.0 && skip >= lengths[index] {
        skip -= lengths[index];
        index = (index + 1) % n;
    }
    let mut remaining = lengths[index] - skip;

    let mut at = 0.0_f32;
    while at < total && *budget > 0 {
        let end = (at + remaining).min(total);
        if index % 2 == 0 {
            if end > at {
                sampler.split_range(at..end, out);
            } else {
                // A zero length dash is a dot with round caps and a square with square
                // caps: a sliver along the path stands for it.
                let s = sampler.sample(at);
                let (p, t) = (s.position(), s.tangent());
                out.begin(p - t * DOT);
                out.line_to(p + t * DOT);
                out.end(false);
            }
            *budget -= 1;
        }
        at = end;
        index = (index + 1) % n;
        remaining = lengths[index];
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lyon::math::point;

    fn line(len: f32) -> LyonPath {
        let mut b = LyonPath::builder();
        b.begin(point(0.0, 0.0));
        b.line_to(point(len, 0.0));
        b.end(false);
        b.build()
    }

    /// The pieces of a dashed line as (start x, end x).
    fn pieces(path: &LyonPath) -> Vec<(f32, f32)> {
        let mut out = Vec::new();
        let mut start = 0.0;
        for e in path.iter() {
            match e {
                Event::Begin { at } => start = at.x,
                Event::End { last, .. } => out.push((start, last.x)),
                _ => {}
            }
        }
        out
    }

    #[test]
    fn a_pattern_needs_positive_lengths() {
        assert!(pattern(&[], 0.0).is_none());
        assert!(pattern(&[0.0, 0.0], 0.0).is_none());
        assert!(pattern(&[4.0, -1.0], 0.0).is_none());
        assert!(pattern(&[f64::NAN], 0.0).is_none());
        assert_eq!(pattern(&[4.0], 1.0).unwrap(), (vec![4.0, 4.0], 1.0));
        assert_eq!(pattern(&[3.0, 1.0], -1.0).unwrap().1, 3.0);
        assert_eq!(pattern(&[3.0, 1.0], 9.0).unwrap().1, 1.0);
    }

    #[test]
    fn dashes_follow_the_pattern() {
        let got = pieces(&dash_path(&line(20.0), &[4.0, 2.0], 0.0));
        let want = [(0.0, 4.0), (6.0, 10.0), (12.0, 16.0), (18.0, 20.0)];
        assert_eq!(got.len(), want.len());
        for (g, w) in got.iter().zip(want) {
            assert!((g.0 - w.0).abs() < 1e-3 && (g.1 - w.1).abs() < 1e-3, "{g:?} vs {w:?}");
        }
    }

    #[test]
    fn the_offset_moves_the_pattern_back() {
        let got = pieces(&dash_path(&line(10.0), &[4.0, 2.0], 1.0));
        assert!((got[0].0 - 0.0).abs() < 1e-3 && (got[0].1 - 3.0).abs() < 1e-3, "{got:?}");
        assert!((got[1].0 - 5.0).abs() < 1e-3 && (got[1].1 - 9.0).abs() < 1e-3, "{got:?}");
        // An offset into a gap starts with the rest of the gap.
        let got = pieces(&dash_path(&line(10.0), &[4.0, 2.0], 5.0));
        assert!((got[0].0 - 1.0).abs() < 1e-3, "{got:?}");
    }

    #[test]
    fn each_subpath_starts_the_pattern_again() {
        let mut b = LyonPath::builder();
        for y in [0.0, 5.0] {
            b.begin(point(0.0, y));
            b.line_to(point(7.0, y));
            b.end(false);
        }
        let got = pieces(&dash_path(&b.build(), &[4.0, 2.0], 0.0));
        assert_eq!(got.len(), 4, "{got:?}");
    }

    #[test]
    fn a_zero_length_dash_leaves_a_dot() {
        let got = dash_path(&line(10.0), &[0.0, 5.0], 0.0);
        assert_eq!(pieces(&got).len(), 2);
    }

    #[test]
    fn a_curve_stays_a_curve() {
        let mut b = LyonPath::builder();
        b.begin(point(0.0, 0.0));
        b.cubic_bezier_to(point(10.0, 20.0), point(30.0, 20.0), point(40.0, 0.0));
        b.end(false);
        let dashed = dash_path(&b.build(), &[15.0, 10.0], 0.0);
        let curves = dashed.iter().filter(|e| matches!(e, Event::Cubic { .. })).count();
        assert!(curves >= 1, "the dashes keep their curves");
    }

    #[test]
    fn a_tiny_pattern_stops_at_the_budget() {
        let dashed = dash_path(&line(1.0e6), &[1.0, 1.0], 0.0);
        assert_eq!(pieces(&dashed).len(), MAX_DASHES);
    }

    mod rendering {
        use crate::GpuRenderer;
        use msx_ast::{Canvas, Circle, Color, Element, Line, LineCap, LineJoin, Paint, Point, Polyline, Rect, Scene, Style};
        use msx_render_core::{RenderTarget, Renderer};

        const W: u32 = 96;
        const H: u32 = 64;

        fn stroke(width: f64) -> Style {
            Style { fill: Some(Paint::None), stroke: Some(Paint::Color(Color::rgb(20, 40, 160))), stroke_width: Some(width), opacity: Some(1.0), ..Default::default() }
        }

        fn scene(elements: Vec<Element>) -> Scene {
            let mut scene = Scene::new(Canvas::new(f64::from(W), f64::from(H), Color::rgb(250, 250, 245)));
            scene.elements = elements;
            scene
        }

        /// Mean channel difference and the share of pixels changed by more than 64
        /// levels, GPU against CPU. Four samples give coverage in steps of a
        /// quarter, so a soft edge differs from the CPU by up to 32 levels and
        /// only a missing dash, cap or join moves a pixel further than that.
        fn compare(scene: &Scene) -> Option<(f64, f64)> {
            let Ok(renderer) = GpuRenderer::new() else {
                eprintln!("skipping: no GPU adapter available in this environment");
                return None;
            };
            let mut gpu = RenderTarget::new(W, H);
            renderer.render(scene, &mut gpu);
            let cpu = msx_render_cpu::render_to_pixmap(scene);
            let (mut sum, mut changed) = (0u64, 0u32);
            for y in 0..H {
                for x in 0..W {
                    let c = cpu.pixels()[(y * W + x) as usize].demultiply();
                    let mut worst = 0;
                    for (a, b) in gpu.get_pixel(x, y).iter().zip([c.red(), c.green(), c.blue(), c.alpha()]) {
                        let d = a.abs_diff(b);
                        sum += u64::from(d);
                        worst = worst.max(d);
                    }
                    changed += u32::from(worst > 64);
                }
            }
            Some((sum as f64 / f64::from(W * H * 4), f64::from(changed) / f64::from(W * H)))
        }

        fn check(name: &str, elements: Vec<Element>) {
            let Some((mean, changed)) = compare(&scene(elements)) else { return };
            // The CPU measures the length of a curve coarsely, so dashes on a ring can
            // sit up to a pixel from the exact angle the GPU draws them at; that is the
            // largest difference here. A missing dash, cap or join is far more.
            assert!(mean < 1.2 && changed < 0.01, "{name}: mean {mean:.2}, changed {:.2}%", changed * 100.0);
        }

        fn dashed(width: f64, array: &[f64], offset: f64, cap: LineCap) -> Style {
            Style { stroke_dasharray: Some(array.to_vec()), stroke_dashoffset: Some(offset), stroke_linecap: Some(cap), ..stroke(width) }
        }

        #[test]
        fn dashed_lines_match_the_cpu() {
            check("butt", vec![Element::Line(Line::new(6.0, 14.0, 90.0, 14.0, dashed(5.0, &[12.0, 7.0], 0.0, LineCap::Butt)))]);
            check("offset", vec![Element::Line(Line::new(6.0, 14.0, 90.0, 14.0, dashed(5.0, &[12.0, 7.0], 5.0, LineCap::Butt)))]);
            check("round caps", vec![Element::Line(Line::new(6.0, 30.0, 90.0, 30.0, dashed(8.0, &[10.0, 12.0], 0.0, LineCap::Round)))]);
            check("square caps", vec![Element::Line(Line::new(6.0, 48.0, 90.0, 48.0, dashed(8.0, &[10.0, 12.0], 0.0, LineCap::Square)))]);
        }

        #[test]
        fn a_dashed_ring_and_rect_match_the_cpu() {
            check("ring", vec![Element::Circle(Circle::new(48.0, 32.0, 24.0, dashed(5.0, &[14.0, 9.0], 0.0, LineCap::Butt)))]);
            check("ring offset", vec![Element::Circle(Circle::new(48.0, 32.0, 24.0, dashed(5.0, &[14.0, 9.0], 11.0, LineCap::Butt)))]);
            check("rect", vec![Element::Rect(Rect::new(12.0, 10.0, 70.0, 40.0, dashed(4.0, &[9.0, 5.0, 3.0], 0.0, LineCap::Butt)))]);
        }

        #[test]
        fn dotted_lines_match_the_cpu() {
            check("dots", vec![Element::Line(Line::new(8.0, 32.0, 88.0, 32.0, dashed(7.0, &[0.0, 12.0], 0.0, LineCap::Round)))]);
        }

        #[test]
        fn caps_joins_and_the_miter_limit_match_the_cpu() {
            let zigzag = |style: Style| {
                Element::Polyline(Polyline {
                    points: vec![Point::new(10.0, 50.0), Point::new(34.0, 12.0), Point::new(52.0, 50.0), Point::new(86.0, 14.0)],
                    closed: false,
                    id: None,
                    transform: None,
                    style,
                })
            };
            let with = |cap, join, limit: f64| Style { stroke_linecap: Some(cap), stroke_linejoin: Some(join), stroke_miterlimit: Some(limit), ..stroke(9.0) };
            check("miter", vec![zigzag(with(LineCap::Butt, LineJoin::Miter, 10.0))]);
            check("miter limit gives a bevel", vec![zigzag(with(LineCap::Butt, LineJoin::Miter, 1.2))]);
            check("a limit just below the join", vec![zigzag(with(LineCap::Butt, LineJoin::Miter, 2.1))]);
            check("a limit just above the join", vec![zigzag(with(LineCap::Butt, LineJoin::Miter, 2.4))]);
            check("round", vec![zigzag(with(LineCap::Round, LineJoin::Round, 4.0))]);
            check("bevel and square", vec![zigzag(with(LineCap::Square, LineJoin::Bevel, 4.0))]);
        }
    }
}

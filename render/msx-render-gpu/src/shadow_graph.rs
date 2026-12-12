// render/msx-render-gpu/src/shadow_graph.rs
// ============================================================================
// NOTICE: Full documentation for this file lives in
// docs/guide/rendering-backends.md, section "GPU shadows and glows"
// ============================================================================
//! `DropShadow`, `InnerShadow`, `OuterGlow` and `InnerGlow` as filter graphs,
//! so the GPU draws them with the graph pipeline. Each graph follows the steps
//! of the CPU effect in `msx-render-cpu/src/effects.rs`, in sRGB.

use msx_ast::{Color, CompositeOp, Effect, FilterGraph, FilterInput, FilterNode, FilterOp};

/// The graph for a shadow or glow effect, `None` for any other effect.
pub(crate) fn shadow_graph(effect: &Effect) -> Option<FilterGraph> {
    let g = match *effect {
        Effect::DropShadow { offset_x, offset_y, blur_radius, color, opacity } => {
            let mut g = Builder::default();
            let moved = g.add(FilterOp::Offset { input: FilterInput::SourceAlpha, dx: offset_x.round(), dy: offset_y.round() });
            let shadow = g.tint(color, opacity, moved);
            let shadow = g.blur(shadow, blur_radius);
            g.add(FilterOp::Merge { inputs: vec![shadow, FilterInput::SourceGraphic] });
            g
        }
        Effect::OuterGlow { color, blur_radius, spread, opacity } => {
            let mut g = Builder::default();
            let mut glow = g.tint(color, opacity, FilterInput::SourceAlpha);
            let r = spread.round();
            if r > 0.0 {
                // The graph window runs from r before the pixel to r - 1 after
                // it. One more pixel after, then a move back by one, gives the
                // CPU window from r before to r after.
                glow = g.add(FilterOp::Morphology { input: glow, dilate: true, rx: r, ry: r });
                glow = g.add(FilterOp::Morphology { input: glow, dilate: true, rx: 1.0, ry: 1.0 });
                glow = g.add(FilterOp::Offset { input: glow, dx: -1.0, dy: -1.0 });
            }
            let glow = g.blur(glow, blur_radius);
            g.add(FilterOp::Merge { inputs: vec![glow, FilterInput::SourceGraphic] });
            g
        }
        Effect::InnerShadow { offset_x, offset_y, blur_radius, color, opacity } => {
            let mut g = Builder::default();
            let outside = g.outside();
            let moved = g.add(FilterOp::Offset { input: outside, dx: offset_x.round(), dy: offset_y.round() });
            g.inside(moved, blur_radius, color, opacity);
            g
        }
        Effect::InnerGlow { color, blur_radius, opacity } => {
            let mut g = Builder::default();
            let outside = g.outside();
            g.inside(outside, blur_radius, color, opacity);
            g
        }
        _ => return None,
    };
    Some(FilterGraph { nodes: g.nodes })
}

#[derive(Default)]
struct Builder {
    nodes: Vec<FilterNode>,
}

impl Builder {
    fn add(&mut self, op: FilterOp) -> FilterInput {
        self.nodes.push(FilterNode::new(op));
        FilterInput::Node((self.nodes.len() - 1) as u16)
    }

    /// The effect color at `opacity`, kept where `mask` has alpha.
    fn tint(&mut self, color: Color, opacity: f64, mask: FilterInput) -> FilterInput {
        let alpha = (opacity.clamp(0.0, 1.0) * 255.0).round() as u8;
        let flood = self.add(FilterOp::Flood { color: Color::rgba(color.r, color.g, color.b, alpha) });
        self.add(FilterOp::Composite { a: flood, b: mask, op: CompositeOp::In })
    }

    /// A blur, left out when the radius blurs nothing.
    fn blur(&mut self, input: FilterInput, radius: f64) -> FilterInput {
        if radius > 0.0 {
            self.add(FilterOp::Blur { input, rx: radius, ry: radius })
        } else {
            input
        }
    }

    /// White where the layer is transparent: alpha becomes one minus alpha.
    fn outside(&mut self) -> FilterInput {
        let mut values = [0.0; 20];
        for row in 0..3 {
            values[row * 5 + 4] = 1.0;
        }
        values[18] = -1.0;
        values[19] = 1.0;
        self.add(FilterOp::ColorMatrix { input: FilterInput::SourceAlpha, values })
    }

    /// Blurs `outside`, tints it, keeps it inside the layer and draws it over
    /// the layer, as the inner effects of the CPU do.
    fn inside(&mut self, outside: FilterInput, radius: f64, color: Color, opacity: f64) {
        let soft = self.blur(outside, radius);
        let tinted = self.tint(color, opacity, soft);
        let clipped = self.add(FilterOp::Composite { a: tinted, b: FilterInput::SourceAlpha, op: CompositeOp::In });
        self.add(FilterOp::Merge { inputs: vec![FilterInput::SourceGraphic, clipped] });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::GpuRenderer;
    use msx_ast::{Canvas, Element, Layer, Paint, Rect, Scene, Style};
    use msx_render_core::{RenderTarget, Renderer};

    const SIZE: u32 = 64;

    fn fill(color: Color) -> Style {
        Style { fill: Some(Paint::Color(color)), stroke: Some(Paint::None), stroke_width: Some(0.0), opacity: Some(1.0), ..Default::default() }
    }

    fn scene_with(effect: Effect) -> Scene {
        let mut layer = Layer::new(vec![
            Element::Rect(Rect { x: 16.0, y: 16.0, width: 24.0, height: 20.0, rx: None, ry: None, id: None, transform: None, style: fill(Color::rgb(220, 40, 30)) }),
            Element::Rect(Rect { x: 30.0, y: 28.0, width: 18.0, height: 18.0, rx: None, ry: None, id: None, transform: None, style: fill(Color::rgba(30, 60, 220, 160)) }),
        ]);
        layer.effects = vec![effect];
        let mut scene = Scene::new(Canvas::new(f64::from(SIZE), f64::from(SIZE), Color::rgb(235, 235, 235)));
        scene.elements.push(Element::Layer(layer));
        scene
    }

    /// Worst and mean channel difference between the GPU and the CPU picture.
    fn compare(effect: Effect) -> Option<(u8, f64)> {
        let Ok(renderer) = GpuRenderer::new() else {
            eprintln!("skipping: no GPU adapter available in this environment");
            return None;
        };
        let scene = scene_with(effect);
        let mut gpu = RenderTarget::new(SIZE, SIZE);
        renderer.render(&scene, &mut gpu);
        let cpu = msx_render_cpu::render_to_pixmap(&scene);
        let (mut worst, mut sum) = (0u8, 0u64);
        for y in 0..SIZE {
            for x in 0..SIZE {
                let g = gpu.get_pixel(x, y);
                let c = cpu.pixels()[(y * SIZE + x) as usize].demultiply();
                for (a, b) in g.iter().zip([c.red(), c.green(), c.blue(), c.alpha()]) {
                    let d = a.abs_diff(b);
                    sum += u64::from(d);
                    worst = worst.max(d);
                }
            }
        }
        Some((worst, sum as f64 / f64::from(SIZE * SIZE * 4)))
    }

    fn check(name: &str, effect: Effect, max: u8, mean: f64) {
        let Some((worst, m)) = compare(effect) else { return };
        assert!(worst <= max && m <= mean, "{name}: worst {worst}, mean {m:.3} (limits {max}, {mean})");
    }

    const SHADOW: Color = Color { r: 10, g: 20, b: 60, a: 255 };

    #[test]
    fn sharp_shadows_and_glows_match_the_cpu() {
        check("drop shadow", Effect::DropShadow { offset_x: 4.0, offset_y: 3.0, blur_radius: 0.0, color: SHADOW, opacity: 0.7 }, 2, 0.05);
        check("inner shadow", Effect::InnerShadow { offset_x: 3.0, offset_y: 2.0, blur_radius: 0.0, color: SHADOW, opacity: 0.8 }, 2, 0.05);
        check("outer glow", Effect::OuterGlow { color: Color::rgb(255, 200, 40), blur_radius: 0.0, spread: 0.0, opacity: 0.9 }, 2, 0.05);
        check("inner glow", Effect::InnerGlow { color: Color::rgb(255, 200, 40), blur_radius: 0.0, opacity: 0.9 }, 2, 0.05);
        check("outer glow with a spread", Effect::OuterGlow { color: Color::rgb(255, 200, 40), blur_radius: 0.0, spread: 3.0, opacity: 0.9 }, 2, 0.05);
    }

    #[test]
    fn blurred_shadows_and_glows_stay_close_to_the_cpu() {
        // The CPU blurs with three box passes from a deviation of 2 up and the
        // GPU with a true Gaussian, so the soft edges differ a little.
        check("drop shadow", Effect::DropShadow { offset_x: 4.0, offset_y: 3.0, blur_radius: 3.0, color: SHADOW, opacity: 0.7 }, 8, 0.4);
        check("inner shadow", Effect::InnerShadow { offset_x: -2.0, offset_y: 3.0, blur_radius: 2.5, color: SHADOW, opacity: 0.8 }, 8, 0.4);
        check("outer glow", Effect::OuterGlow { color: Color::rgb(255, 200, 40), blur_radius: 4.0, spread: 2.0, opacity: 0.9 }, 8, 0.4);
        check("inner glow", Effect::InnerGlow { color: Color::rgb(255, 200, 40), blur_radius: 1.5, opacity: 0.9 }, 8, 0.4);
    }

    #[test]
    fn other_effects_have_no_graph() {
        assert!(shadow_graph(&Effect::Blur { radius: 2.0 }).is_none());
        let g = shadow_graph(&Effect::InnerGlow { color: SHADOW, blur_radius: 0.0, opacity: 1.0 }).unwrap();
        assert!(g.validate().is_ok());
        assert!(!g.nodes.iter().any(|n| matches!(n.op, FilterOp::Blur { .. })), "a zero radius adds no blur");
    }
}

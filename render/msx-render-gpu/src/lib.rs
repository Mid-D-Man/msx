// render/msx-render-gpu/src/lib.rs
//! GPU renderer — wgpu-backed, offscreen-only (no window `Surface`; that's
//! `apps/msx-viewer`'s job once it wires up a GPU path).
//!
//! ## Honesty about scope and risk
//!
//! This is the highest API-risk crate in the project, by a wide margin.
//! wgpu ships a breaking release roughly every three months. Every wgpu
//! signature in this crate (`context.rs`, `pipeline.rs`, `sdf.rs`,
//! `splat.rs`, `layer.rs`, `target.rs`, `shader.rs`) has been checked
//! directly against the published wgpu 26.0.1 source (`gfx-rs/wgpu`, tag
//! `wgpu-v26.0.1`) — not docs, not training-data memory, the actual
//! struct definitions — after the first version of this crate, written
//! against an aspirational/incorrect guess at the 26.x API, failed to
//! build with 19 distinct errors. Notably this API generation renamed the
//! texture/buffer copy descriptors (`ImageCopyTexture` → `TexelCopyTextureInfo`,
//! etc., see `target.rs`), uses `Device::poll(PollType) -> Result<PollStatus,
//! PollError>` rather than an older `Maintain`-based signature, dropped
//! `PipelineLayoutDescriptor::immediate_size`/`push_constant_ranges`
//! confusion in favor of just `push_constant_ranges`, and added a
//! mandatory `depth_slice` field to `RenderPassColorAttachment` and
//! mandatory `occlusion_query_set`/`timestamp_writes` fields to
//! `RenderPassDescriptor`. `lyon`'s tessellation API needed one similar
//! fix: `StrokeOptions` is `#[non_exhaustive]`, so it has to be built via
//! its `.with_line_width()` builder method, not struct-update syntax.
//! `begin_render_pass<'encoder>(&'encoder mut self, desc:
//! &RenderPassDescriptor<'_>) -> RenderPass<'encoder>` is worth flagging
//! specifically: the descriptor's own lifetime is independent of
//! `'encoder` (`RenderPass` only guards reuse of the parent encoder, it
//! never borrows from the descriptor's contents) — get this wrong the
//! other way (tying them together) and every one of this crate's
//! ordinary inline `color_attachments: &[Some(RenderPassColorAttachment
//! { .. })]` call sites spuriously fails to borrow-check, even though
//! that exact pattern is completely standard, correct wgpu usage.
//!
//! `Vector`, `Sdf`, `Splat`, and `Layer` (opacity + isolated buffering;
//! Normal blend only — see `layer.rs`) are all wired up now. Rendering
//! order for `Layer`s is sibling-scoped (a `Layer` only trades
//! paint-order places with another `Layer` in the SAME sibling list, a
//! non-`Layer` sibling's own position is always respected) via
//! `layer::render_ordered` — see `layer.rs`'s module doc for the full
//! reasoning and the two deliberate remaining scope boundaries
//! (Group-nested Layers, nested Layers). Ordering WITHIN one contiguous
//! non-`Layer` run follows document order as well: the walk starts a new
//! draw whenever the kind of element changes (see `layer::paint_order`).
//! `Text` is drawn as glyph outlines from `msx-text` through the vector
//! pipeline, and gradients are evaluated per fragment (see
//! `gradient.rs`).
//!
//! `shader.rs` executes real WGSL for `Def::Shader` fills — on both
//! top-level shapes and shapes inside a `Layer` now (`layer.rs` is given
//! the real scene `defs` and the same shader pipeline/composite the
//! top-level path uses; see `layer.rs`'s module doc). See `shader.rs`'s
//! module doc for the full contract and the gaps still scoped out
//! (stroke fills, opacity, and graceful handling of
//! syntactically-invalid-but-readable WGSL — none of these are
//! Layer-specific, they're gaps everywhere in this crate).

mod context;
mod effects;
mod filter_graph;
mod gradient;
mod image;
mod layer;
mod masked_shader_composite;
#[cfg(test)]
mod paint_tests;
mod pipeline;
mod sdf;
mod sdf_shader;
mod shader;
mod splat;
mod splat_shader;
mod target;
mod vector;

pub use context::GpuContext;
pub use effects::GpuEffects;
pub use layer::LayerCompositor;
pub use pipeline::VectorPipeline;
pub use shader::{clear_shader_sources, register_shader_source};
pub use sdf::SdfPipeline;
pub use splat::SplatPipeline;
pub use target::OffscreenTarget;
pub use gradient::GradientDesc;
pub use vector::{tessellate_elements, tessellate_scene, Vertex, VectorGeometry};

use std::path::Path;

use msx_ast::{Matrix2D, Scene};
use msx_render_core::{RenderTarget, Renderer};
use crate::image::ImagePipeline;
use masked_shader_composite::MaskedShaderComposite;
use shader::ShaderFillPipeline;

pub struct GpuRenderer {
    context: GpuContext,
    vector_pipeline: VectorPipeline,
    sdf_pipeline: SdfPipeline,
    splat_pipeline: SplatPipeline,
    shader_pipeline: ShaderFillPipeline,
    masked_shader_composite: MaskedShaderComposite,
    layer_compositor: LayerCompositor,
    image_pipeline: ImagePipeline,
    gpu_effects: GpuEffects,
}

/// A finished frame, still on the GPU: `Rgba8Unorm`, usable as a copy source.
pub struct GpuFrame {
    target: OffscreenTarget,
}

impl GpuFrame {
    pub fn texture(&self) -> &wgpu::Texture {
        self.target.texture()
    }

    pub fn width(&self) -> u32 {
        self.target.width()
    }

    pub fn height(&self) -> u32 {
        self.target.height()
    }
}

impl GpuRenderer {
    pub fn new() -> Result<Self, String> {
        Ok(Self::with_context(GpuContext::new()?))
    }

    /// The same renderer, built with `await` so it can run where nothing may
    /// block, which is a browser. It asks for the native APIs and for the
    /// browser's WebGPU, whichever the platform has.
    pub async fn new_async() -> Result<Self, String> {
        Ok(Self::with_context(GpuContext::new_async().await?))
    }

    /// A renderer on a device and queue the caller made.
    pub fn from_device(device: wgpu::Device, queue: wgpu::Queue) -> Self {
        Self::with_context(GpuContext::from_parts(device, queue))
    }

    pub fn device(&self) -> &wgpu::Device {
        &self.context.device
    }

    pub fn queue(&self) -> &wgpu::Queue {
        &self.context.queue
    }

    fn with_context(context: GpuContext) -> Self {
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let vector_pipeline = VectorPipeline::new(&context.device, format);
        let sdf_pipeline = SdfPipeline::new(&context.device, format);
        let splat_pipeline = SplatPipeline::new(&context.device, format);
        let shader_pipeline = ShaderFillPipeline::new(&context.device, format);
        let masked_shader_composite = MaskedShaderComposite::new(&context.device, format);
        let layer_compositor = LayerCompositor::new(&context.device, format);
        let image_pipeline = ImagePipeline::new(&context.device, format);
        let gpu_effects = GpuEffects::new(&context.device, format);
        GpuRenderer { context, vector_pipeline, sdf_pipeline, splat_pipeline, shader_pipeline, masked_shader_composite, layer_compositor, image_pipeline, gpu_effects }
    }

    /// Renders exactly like the `Renderer` trait's `render`, but with
    /// real WGSL execution for any top-level shape whose fill references
    /// a `Def::Shader` — `shader_base_dir` is the directory `source_ref`
    /// paths are resolved relative to (the original `.msx` source file's
    /// own directory, matching `msx-cli`'s already-existing
    /// `validate_shader_refs` convention), and `time` drives every
    /// shader-def's free-running `time: f32` uniform (see `shader.rs`'s
    /// module doc for the full layout contract). Kept separate from the
    /// `Renderer` trait itself since that shared trait (used identically
    /// by the CPU/SVG backends) has no way to pass either of these
    /// through — the trait impl below calls this with the current
    /// working directory and `time = 0.0` as a reasonable default for
    /// callers that don't have anything more specific.
    pub fn render_with_shader_dir(&self, scene: &Scene, target: &mut RenderTarget, shader_base_dir: &Path, time: f32) {
        let frame = self.render_to_frame(scene, shader_base_dir, time);
        *target = frame.target.read_back(&self.context.device, &self.context.queue);
    }

    /// Draws the scene and leaves it on the GPU, with no read back. That is
    /// what a page wants, which copies the frame to its canvas, and the only
    /// way to render where the CPU may not wait for the GPU. The arguments
    /// are those of `render_with_shader_dir`.
    pub fn render_to_frame(&self, scene: &Scene, shader_base_dir: &Path, time: f32) -> GpuFrame {
        let width  = scene.canvas.width.round().max(1.0) as u32;
        let height = scene.canvas.height.round().max(1.0) as u32;

        // RENDER_ATTACHMENT so every pipeline in this crate can draw into
        // it, COPY_SRC so read_back can copy it out to a buffer for CPU
        // readback — nothing ever samples the top-level target itself
        // (unlike layer.rs's per-layer buffer below), so no
        // TEXTURE_BINDING here.
        let offscreen = OffscreenTarget::new(&self.context.device, width, height, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC);

        let bg = scene.canvas.background;
        let clear_color = wgpu::Color {
            r: bg.r as f64 / 255.0,
            g: bg.g as f64 / 255.0,
            b: bg.b as f64 / 255.0,
            a: bg.a as f64 / 255.0,
        };

        let defs = vector::Defs::build(&scene.defs);
        let canvas_f = (width as f32, height as f32);

        // Every element — vector, shader fills, SDF, splat, and now
        // Layer — walked in real document order via
        // `layer::render_ordered`, instead of the old "every non-layer
        // element first, then every Layer anywhere, sorted globally,
        // always last" split. Layer paint order is sibling-scoped at
        // every nesting level, including a Layer nested inside a Group
        // and a Layer nested inside another Layer — both now resolve
        // locally at their own nesting level before the level containing
        // them does, matching `msx-render-svg`/`msx-render-cpu`'s own
        // recursive-dispatch behavior. See `layer.rs`'s module doc and
        // `render_ordered`'s own doc comment for the full reasoning.
        // Elements of different kinds inside one non-Layer run also keep
        // document order, because `paint_order` starts a new run where
        // the kind changes.
        layer::render_ordered(
            &self.context.device,
            &self.context.queue,
            &offscreen,
            &scene.elements,
            Matrix2D::identity(),
            canvas_f,
            clear_color,
            &self.layer_compositor,
            &self.vector_pipeline,
            &self.sdf_pipeline,
            &self.splat_pipeline,
            &self.shader_pipeline,
            &self.masked_shader_composite,
            &self.image_pipeline,
            &self.gpu_effects,
            &defs,
            &scene.defs,
            shader_base_dir,
            time,
        );

        GpuFrame { target: offscreen }
    }
}

impl Renderer for GpuRenderer {
    fn render(&self, scene: &Scene, target: &mut RenderTarget) {
        let cwd = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
        self.render_with_shader_dir(scene, target, &cwd, 0.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use msx_ast::{BlendMode, Canvas, Circle, Color, Def, Element, GaussianSplat, Layer, Paint, Rect, SdfNode, SdfTree, ShaderDef, Style};

    /// Writes a minimal, deterministic fragment-only WGSL shader (always
    /// returns solid green, ignores `u.time` entirely) to a fresh file in
    /// the OS temp dir, following the exact contract `shader.rs`'s module
    /// doc describes (`Uniforms { time: f32 }` at `@group(0) @binding(0)`,
    /// `fs_main(@builtin(position) ...) -> @location(0) vec4<f32>`, no
    /// vertex stage of its own). Solid green is deliberately never used as
    /// a `fallback_color` in any of these tests, so a passing pixel
    /// assertion can only mean the real shader ran — a silent fallback
    /// would read as the def's own (different) fallback color instead.
    /// `tag` plus a nanosecond timestamp keep concurrently-running tests
    /// from colliding on the same filename. Returns `(shader_base_dir,
    /// filename)` — pass the former as `render_with_shader_dir`'s
    /// `shader_base_dir` and the latter as the `ShaderDef`'s `source_ref`.
    fn write_solid_green_test_shader(tag: &str) -> (std::path::PathBuf, String) {
        let wgsl = "\
struct Uniforms { time: f32 }
@group(0) @binding(0) var<uniform> u: Uniforms;
@fragment
fn fs_main(@builtin(position) frag_coord: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(0.0, 1.0, 0.0, 1.0);
}
";
        let nanos = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap().as_nanos();
        let filename = format!("msx_test_{tag}_{nanos}.wgsl");
        let dir = std::env::temp_dir();
        std::fs::write(dir.join(&filename), wgsl).expect("failed to write temp test shader");
        (dir, filename)
    }

    #[test]
    fn renders_a_filled_rect_if_a_gpu_adapter_is_available() {
        let Ok(renderer) = GpuRenderer::new() else {
            eprintln!("skipping: no GPU adapter available in this environment");
            return;
        };

        let style = Style {
            fill: Some(Paint::Color(Color::rgb(10, 20, 30))),
            stroke: Some(Paint::None),
            stroke_width: Some(0.0),
            opacity: Some(1.0),
            ..Default::default()
        };

        let mut scene = Scene::new(Canvas::new(20.0, 20.0, Color::WHITE));
        scene.elements.push(Element::Rect(Rect {
            x: 0.0, y: 0.0, width: 20.0, height: 20.0, rx: None, ry: None,
            id: None, transform: None, style,
        }));

        let mut target = RenderTarget::new(20, 20);
        renderer.render(&scene, &mut target);

        assert_eq!(target.get_pixel(10, 10), [10, 20, 30, 255]);
    }

    #[test]
    fn renders_an_sdf_circle_if_a_gpu_adapter_is_available() {
        let Ok(renderer) = GpuRenderer::new() else {
            eprintln!("skipping: no GPU adapter available in this environment");
            return;
        };

        let mut scene = Scene::new(Canvas::new(40.0, 40.0, Color::BLACK));
        scene.elements.push(Element::Sdf(SdfNode::new(
            SdfTree::Circle { cx: 20.0, cy: 20.0, r: 15.0 },
            Paint::Color(Color::rgb(220, 80, 40)),
        )));

        let mut target = RenderTarget::new(40, 40);
        renderer.render(&scene, &mut target);

        assert_eq!(target.get_pixel(20, 20), [220, 80, 40, 255]);
        assert_eq!(target.get_pixel(1, 1), [0, 0, 0, 255]);
    }

    /// `renders_a_filled_rect`/`renders_an_sdf_circle`/
    /// `renders_a_layer_at_half_opacity` cover vector, SDF, and layer
    /// compositing against a real adapter — splat had no equivalent test
    /// at all, meaning `splat.rs`'s GPU path (its own pipeline, its own
    /// `CanvasParams` uniform, its own instanced-vertex-buffer setup) had
    /// never actually run against real validation. The other three found
    /// two real bugs (`TEXTURE_BINDING`, `CompositeParams`'s size) that
    /// no amount of type-checking caught — worth closing this specific
    /// gap rather than assuming splat is fine just because it wasn't
    /// hand-audited to have the exact same vec3-alignment mistake.
    #[test]
    fn renders_a_splat_if_a_gpu_adapter_is_available() {
        // A true Gaussian (`GaussianSplat::evaluate_at` is a plain
        // `exp(-dist²/(2σ²))`, no cutoff) never reaches exactly zero at
        // any finite distance — only asymptotically approaches it. An
        // earlier version of this test used sigma=10 with the "far"
        // corner only ~2.7σ away, which is close enough for a real,
        // correct ~2.7% contribution ([1,6,4] out of 255) — that was this
        // test's own wrong assumption, not a rendering bug. sigma=5 here
        // instead, checked against the splat's own `effective_radius`
        // rather than trusted by eye, so this margin is a property of the
        // math, not a coincidence of these particular numbers. Checked
        // ahead of the GPU-adapter skip below since it's pure arithmetic
        // — no reason to hide a math assertion behind "only runs if this
        // machine happens to have a GPU".
        let splat = GaussianSplat::new(20.0, 20.0, 5.0, 5.0, Color::rgb(30, 200, 120), 1.0);
        let corner_distance = ((19.0_f64).powi(2) * 2.0).sqrt(); // (20,20) to (1,1)
        let far_radius = splat.effective_radius(0.0001); // radius where contribution < 0.01%
        assert!(
            far_radius < corner_distance,
            "test's own safety margin is broken (far_radius {far_radius} >= corner_distance {corner_distance}) — \
             the corner pixel checked below is no longer guaranteed to read as background"
        );

        let Ok(renderer) = GpuRenderer::new() else {
            eprintln!("skipping: no GPU adapter available in this environment");
            return;
        };

        let mut scene = Scene::new(Canvas::new(40.0, 40.0, Color::BLACK));
        scene.elements.push(Element::Splat(splat));

        let mut target = RenderTarget::new(40, 40);
        renderer.render(&scene, &mut target);

        // Dead center of an opacity-1.0 splat should read very close to
        // the splat's own peak color, not the black background — a loose
        // tolerance here since this is checking "the pipeline actually
        // drew something recognizable", not re-deriving the gaussian
        // falloff math (already covered by splat.rs's own unit tests).
        // Unaffected by the sigma change above: distance 0 evaluates to
        // the same peak value regardless of sigma.
        let px = target.get_pixel(20, 20);
        assert!(px[0] < 60 && px[1] > 160 && px[2] > 90, "expected something close to (30,200,120) at the splat center, got {:?}", px);
        // Far corner, now genuinely (not just apparently) outside the
        // splat's meaningful contribution — see far_radius check above.
        assert_eq!(target.get_pixel(1, 1), [0, 0, 0, 255]);
    }

    #[test]
    fn renders_a_layer_at_half_opacity_if_a_gpu_adapter_is_available() {
        let Ok(renderer) = GpuRenderer::new() else {
            eprintln!("skipping: no GPU adapter available in this environment");
            return;
        };

        let style = Style {
            fill: Some(Paint::Color(Color::rgb(255, 0, 0))),
            stroke: Some(Paint::None),
            stroke_width: Some(0.0),
            opacity: Some(1.0),
            ..Default::default()
        };

        let circle = Element::Circle(Circle { cx: 10.0, cy: 10.0, r: 8.0, id: None, transform: None, style });
        let mut layer = Layer::new(vec![circle]);
        layer.blend_mode = BlendMode::Normal;
        layer.opacity = 0.5;

        let mut scene = Scene::new(Canvas::new(20.0, 20.0, Color::BLACK));
        scene.elements.push(Element::Layer(layer));

        let mut target = RenderTarget::new(20, 20);
        renderer.render(&scene, &mut target);

        // Half-opacity red over black background → roughly half red.
        let px = target.get_pixel(10, 10);
        assert!(px[0] > 100 && px[0] < 180, "expected a half-strength red, got {:?}", px);
        assert_eq!(px[3], 255);
    }

    /// The core fix for GPU parity item (2) — non-Normal blend modes
    /// used to always composite as Normal regardless of what the scene
    /// specified (see `layer.rs`'s module doc, pre-fix). A red backdrop
    /// times a fully-opaque green layer is deliberately chosen because
    /// Normal and Multiply give MAXIMALLY different answers for it:
    /// Normal would just replace the backdrop outright (opaque source),
    /// landing on pure green; Multiply is genuinely `backdrop x source`
    /// per channel, and red (1,0,0) has a zero in every channel green
    /// (0,1,0) doesn't and vice versa, so the product is exactly black
    /// in every channel — (0,0,0,255). If this regressed back to the
    /// old "everything composites as Normal" behavior, this test would
    /// read green, not black, and fail loudly rather than passing by
    /// coincidence. Hand-derivation of this exact expected value is in
    /// `shaders/backdrop_blend.wgsl`'s own module doc.
    #[test]
    fn multiply_blend_mode_actually_multiplies_if_a_gpu_adapter_is_available() {
        let Ok(renderer) = GpuRenderer::new() else {
            eprintln!("skipping: no GPU adapter available in this environment");
            return;
        };

        let style = Style {
            fill: Some(Paint::Color(Color::rgb(0, 255, 0))),
            stroke: Some(Paint::None),
            stroke_width: Some(0.0),
            opacity: Some(1.0),
            ..Default::default()
        };
        let rect = Element::Rect(Rect { x: 0.0, y: 0.0, width: 20.0, height: 20.0, rx: None, ry: None, id: None, transform: None, style });
        let mut layer = Layer::new(vec![rect]);
        layer.blend_mode = BlendMode::Multiply;
        layer.opacity = 1.0;

        let mut scene = Scene::new(Canvas::new(20.0, 20.0, Color::rgb(255, 0, 0)));
        scene.elements.push(Element::Layer(layer));

        let mut target = RenderTarget::new(20, 20);
        renderer.render(&scene, &mut target);

        assert_eq!(target.get_pixel(10, 10), [0, 0, 0, 255], "red backdrop x green source should multiply to black, not just replace it (Normal behavior)");
    }

    /// `Darken` at less-than-full opacity — covers opacity attenuation
    /// interacting with a non-Normal blend, not just Multiply at full
    /// strength (the test above). Backdrop white (1,1,1), source black
    /// (0,0,0) at 50% opacity: full-strength `darken(1,0) = 0` in every
    /// channel, but at half opacity the source only partially covers the
    /// backdrop, so the correct result sits halfway between white and
    /// that fully-blended black — mid-gray, not full black. Loose bounds
    /// (100..155 of 255) rather than an exact value leave room for
    /// filtering/rounding without leaving room for "opacity wasn't
    /// applied at all" (black, 0) or "blending didn't happen at all,
    /// just the untouched backdrop" (white, 255) to slip through as a
    /// pass.
    #[test]
    fn darken_blend_mode_at_half_opacity_only_partially_darkens_if_a_gpu_adapter_is_available() {
        let Ok(renderer) = GpuRenderer::new() else {
            eprintln!("skipping: no GPU adapter available in this environment");
            return;
        };

        let style = Style {
            fill: Some(Paint::Color(Color::rgb(0, 0, 0))),
            stroke: Some(Paint::None),
            stroke_width: Some(0.0),
            opacity: Some(1.0),
            ..Default::default()
        };
        let rect = Element::Rect(Rect { x: 0.0, y: 0.0, width: 20.0, height: 20.0, rx: None, ry: None, id: None, transform: None, style });
        let mut layer = Layer::new(vec![rect]);
        layer.blend_mode = BlendMode::Darken;
        layer.opacity = 0.5;

        let mut scene = Scene::new(Canvas::new(20.0, 20.0, Color::rgb(255, 255, 255)));
        scene.elements.push(Element::Layer(layer));

        let mut target = RenderTarget::new(20, 20);
        renderer.render(&scene, &mut target);

        let px = target.get_pixel(10, 10);
        assert!(px[0] > 100 && px[0] < 155, "expected mid-gray from a half-opacity full darken, got {:?}", px);
        assert_eq!(px[3], 255);
    }

    /// The seven modes added after `Divide`, drawn on the GPU over an opaque
    /// backdrop at 80% layer opacity and compared with
    /// `msx_render_core::composite`, the reference the CPU renderer uses.
    /// The tolerance covers 8-bit rounding in the offscreen buffers.
    #[test]
    fn new_blend_modes_match_the_core_reference_if_a_gpu_adapter_is_available() {
        let Ok(renderer) = GpuRenderer::new() else {
            eprintln!("skipping: no GPU adapter available in this environment");
            return;
        };

        let backdrop = [180u8, 100, 60];
        let source = [60u8, 200, 120];
        let opacity = 0.8f32;
        let unit = |c: [u8; 3]| (c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0);

        for mode in [
            BlendMode::ColorDodge,
            BlendMode::ColorBurn,
            BlendMode::Hue,
            BlendMode::Saturation,
            BlendMode::Color,
            BlendMode::Luminosity,
            BlendMode::PlusLighter,
        ] {
            let style = Style {
                fill: Some(Paint::Color(Color::rgb(source[0], source[1], source[2]))),
                stroke: Some(Paint::None),
                stroke_width: Some(0.0),
                opacity: Some(1.0),
                ..Default::default()
            };
            let rect = Element::Rect(Rect { x: 0.0, y: 0.0, width: 20.0, height: 20.0, rx: None, ry: None, id: None, transform: None, style });
            let mut layer = Layer::new(vec![rect]);
            layer.blend_mode = mode;
            layer.opacity = opacity as f64;

            let mut scene = Scene::new(Canvas::new(20.0, 20.0, Color::rgb(backdrop[0], backdrop[1], backdrop[2])));
            scene.elements.push(Element::Layer(layer));

            let mut target = RenderTarget::new(20, 20);
            renderer.render(&scene, &mut target);

            let (br, bg, bb) = unit(backdrop);
            let (sr, sg, sb) = unit(source);
            let want = msx_render_core::composite(mode, (br, bg, bb, 1.0), (sr, sg, sb, opacity));
            let px = target.get_pixel(10, 10);
            for (i, w) in [want.0, want.1, want.2].into_iter().enumerate() {
                let w = (w * 255.0).round() as i32;
                assert!((px[i] as i32 - w).abs() <= 4, "{mode:?} channel {i}: gpu {} vs reference {w}", px[i]);
            }
            assert_eq!(px[3], 255, "{mode:?}");
        }
    }

    /// The core fix this session: `render_layer` used to call the plain
    /// `tessellate_elements` with an empty `Defs`, so a shader-ref fill on
    /// a shape inside a `Layer` could never resolve its `Def::Shader` and
    /// silently painted `fallback_color` instead. Solid green is used
    /// nowhere else in this test (the def's own `fallback_color` is red)
    /// specifically so a pass can only mean the real shader executed —
    /// if this regressed back to the old flat-fallback behavior, this
    /// test would read red at the center, not green, and fail loudly
    /// rather than passing by coincidence.
    #[test]
    fn layer_shader_fill_executes_for_a_vector_shape_inside_a_layer_if_a_gpu_adapter_is_available() {
        let Ok(renderer) = GpuRenderer::new() else {
            eprintln!("skipping: no GPU adapter available in this environment");
            return;
        };

        let (shader_dir, filename) = write_solid_green_test_shader("layer_vector");

        let style = Style {
            fill: Some(Paint::Ref("url(#solid_green)".to_string())),
            stroke: Some(Paint::None),
            stroke_width: Some(0.0),
            opacity: Some(1.0),
            ..Default::default()
        };
        let rect = Element::Rect(Rect { x: 0.0, y: 0.0, width: 20.0, height: 20.0, rx: None, ry: None, id: None, transform: None, style });
        let layer = Layer::new(vec![rect]);

        let mut scene = Scene::new(Canvas::new(20.0, 20.0, Color::BLACK));
        scene.defs.push(Def::Shader(ShaderDef::new("solid_green", filename, Color::rgb(255, 0, 0))));
        scene.elements.push(Element::Layer(layer));

        let mut target = RenderTarget::new(20, 20);
        renderer.render_with_shader_dir(&scene, &mut target, &shader_dir, 0.0);

        assert_eq!(target.get_pixel(10, 10), [0, 255, 0, 255], "expected the real shader's solid green, not the def's red fallback_color");
    }

    const GREEN_WGSL: &str = "\
struct Uniforms { time: f32 }
@group(0) @binding(0) var<uniform> u: Uniforms;
@fragment
fn fs_main(@builtin(position) frag_coord: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(0.0, 1.0, 0.0, 1.0);
}
";

    fn shader_scene(source_ref: &str) -> Scene {
        let style = Style { fill: Some(Paint::Ref("url(#solid_green)".to_string())), stroke: Some(Paint::None), stroke_width: Some(0.0), opacity: Some(1.0), ..Default::default() };
        let rect = Element::Rect(Rect { x: 0.0, y: 0.0, width: 20.0, height: 20.0, rx: None, ry: None, id: None, transform: None, style });
        let mut scene = Scene::new(Canvas::new(20.0, 20.0, Color::BLACK));
        scene.defs.push(Def::Shader(ShaderDef::new("solid_green", source_ref, Color::rgb(255, 0, 0))));
        scene.elements.push(rect);
        scene
    }

    /// A page has no files, so it registers the WGSL it fetched. The def points at a path that
    /// does not exist on disk, which can only draw green if the registered text was used.
    #[test]
    fn a_registered_shader_source_runs_without_a_file_if_a_gpu_adapter_is_available() {
        let Ok(renderer) = GpuRenderer::new() else {
            eprintln!("skipping: no GPU adapter available in this environment");
            return;
        };
        let scene = shader_scene("msx_registered_only_shader.wgsl");
        let mut missing = RenderTarget::new(20, 20);
        renderer.render_with_shader_dir(&scene, &mut missing, Path::new(""), 0.0);
        assert_eq!(missing.get_pixel(10, 10), [255, 0, 0, 255], "without a source the def paints its fallback color");

        register_shader_source("msx_registered_only_shader.wgsl", GREEN_WGSL);
        let mut found = RenderTarget::new(20, 20);
        renderer.render_with_shader_dir(&scene, &mut found, Path::new(""), 0.0);
        assert_eq!(found.get_pixel(10, 10), [0, 255, 0, 255]);
        clear_shader_sources();
    }

    /// The frame left on the GPU is the frame `render` reads back, and a renderer built from a
    /// device it was handed, or with `await`, draws the same.
    #[test]
    fn a_frame_kept_on_the_gpu_and_a_renderer_built_another_way_draw_the_same_if_a_gpu_adapter_is_available() {
        let Ok(renderer) = GpuRenderer::new() else {
            eprintln!("skipping: no GPU adapter available in this environment");
            return;
        };
        let scene = shader_scene("not_used.wgsl");
        let mut plain = RenderTarget::new(20, 20);
        renderer.render(&scene, &mut plain);

        let frame = renderer.render_to_frame(&scene, Path::new(""), 0.0);
        assert_eq!((frame.width(), frame.height()), (20, 20));
        let kept = frame.target.read_back(renderer.device(), renderer.queue());
        assert_eq!(kept.get_pixel(10, 10), plain.get_pixel(10, 10));

        let handed = GpuRenderer::from_device(renderer.device().clone(), renderer.queue().clone());
        let mut from_device = RenderTarget::new(20, 20);
        handed.render(&scene, &mut from_device);
        assert_eq!(from_device.get_pixel(10, 10), plain.get_pixel(10, 10));

        let awaited = pollster::block_on(GpuRenderer::new_async()).expect("an adapter was available a moment ago");
        let mut from_async = RenderTarget::new(20, 20);
        awaited.render(&scene, &mut from_async);
        assert_eq!(from_async.get_pixel(10, 10), plain.get_pixel(10, 10));
    }

    /// Same fix, SDF family: `draw_all_elements`'s `Option<&SdfShaderContext>`
    /// parameter was already fully generic — `render_layer` just always
    /// passed `None`. Same red-fallback-vs-green-real-shader signal as
    /// the vector test above.
    #[test]
    fn layer_shader_fill_executes_for_an_sdf_node_inside_a_layer_if_a_gpu_adapter_is_available() {
        let Ok(renderer) = GpuRenderer::new() else {
            eprintln!("skipping: no GPU adapter available in this environment");
            return;
        };

        let (shader_dir, filename) = write_solid_green_test_shader("layer_sdf");

        let sdf_node = SdfNode::new(SdfTree::Circle { cx: 10.0, cy: 10.0, r: 8.0 }, Paint::Ref("url(#solid_green)".to_string()));
        let layer = Layer::new(vec![Element::Sdf(sdf_node)]);

        let mut scene = Scene::new(Canvas::new(20.0, 20.0, Color::BLACK));
        scene.defs.push(Def::Shader(ShaderDef::new("solid_green", filename, Color::rgb(255, 0, 0))));
        scene.elements.push(Element::Layer(layer));

        let mut target = RenderTarget::new(20, 20);
        renderer.render_with_shader_dir(&scene, &mut target, &shader_dir, 0.0);

        assert_eq!(target.get_pixel(10, 10), [0, 255, 0, 255], "expected the real shader's solid green, not the def's red fallback_color");
    }

    /// Same fix, splat family: `SplatShaderContext` was already fully
    /// generic in `splat.rs`'s `draw_all_elements` — `render_layer` just
    /// always passed `None`. `sigma` kept small (5.0) relative to a
    /// 20x20 canvas so the whole canvas reads solidly whatever color the
    /// mask+shader+composite technique actually produced, no falloff
    /// ambiguity at the center pixel checked below.
    ///
    /// This test also caught a second, independent bug while it was
    /// being written: `LayerCompositor::composite` was blending the
    /// (implicitly premultiplied-alpha — see `layer.rs`'s module doc)
    /// layer buffer with non-premultiplied `ALPHA_BLENDING`, silently
    /// darkening any partial-alpha pixel via a double alpha
    /// multiplication. Every earlier GPU-adapter test in this file
    /// happened to sample a pixel with source alpha exactly 1.0 (dead
    /// center of an opaque fill, or well inside an SDF/vector shape's
    /// antialiased-free interior), where premultiplied and
    /// non-premultiplied reads are numerically identical — invisible
    /// there. A splat is different: pixel (10, 10)'s fragment is
    /// evaluated at its *pixel center*, continuous position (10.5, 10.5)
    /// under wgpu's (and D3D/Vulkan/Metal's) standard rasterization
    /// convention — 0.5px off this splat's mathematical center at world
    /// (10.0, 10.0) — so its true coverage is `exp(-0.5² / (2·5²)) ≈
    /// 0.9901`, never exactly 1.0 no matter how the compositing is done.
    /// Now fixed (see `layer.rs`'s `LayerCompositor::new` and
    /// `composite.wgsl`), that ~0.99 survives as ~0.99 instead of being
    /// squared to ~0.977 (255 vs. the 249 this test used to fail with).
    /// Still not exactly 255 — a continuous Gaussian sampled off its
    /// exact peak fundamentally can't be — so red/blue/alpha are checked
    /// exactly (unaffected by any of this: they're either always 0 or,
    /// for alpha, algebraically exact — see the composite math in
    /// `layer.rs`) while green gets a tolerance loose enough to fail
    /// loudly if the old double-multiplication regresses (249 is well
    /// outside it) but tight enough to mean "the real shader ran, at
    /// very close to full coverage," not just "something green happened."
    #[test]
    fn layer_shader_fill_executes_for_a_splat_inside_a_layer_if_a_gpu_adapter_is_available() {
        let Ok(renderer) = GpuRenderer::new() else {
            eprintln!("skipping: no GPU adapter available in this environment");
            return;
        };

        let (shader_dir, filename) = write_solid_green_test_shader("layer_splat");

        let mut splat = GaussianSplat::new(10.0, 10.0, 5.0, 5.0, Color::rgb(30, 200, 120), 1.0);
        splat.fill = Some(Paint::Ref("url(#solid_green)".to_string()));
        let layer = Layer::new(vec![Element::Splat(splat)]);

        let mut scene = Scene::new(Canvas::new(20.0, 20.0, Color::BLACK));
        scene.defs.push(Def::Shader(ShaderDef::new("solid_green", filename, Color::rgb(255, 0, 0))));
        scene.elements.push(Element::Layer(layer));

        let mut target = RenderTarget::new(20, 20);
        renderer.render_with_shader_dir(&scene, &mut target, &shader_dir, 0.0);

        let px = target.get_pixel(10, 10);
        assert_eq!([px[0], px[2], px[3]], [0, 0, 255], "expected zero red/blue and full alpha, got {:?}", px);
        assert!(px[1] > 250, "expected very close to the real shader's solid green (not the def's red fallback_color, and not the pre-fix double-alpha-darkened ~249), got {:?}", px);
    }

    /// `Effect::Blur` end-to-end. A `Layer` containing an opaque red
    /// rect covering only the LEFT HALF of the canvas, over an opaque
    /// black scene background: before any blur, a pixel just to the
    /// RIGHT of the rect's edge would read pure black (the layer's own
    /// buffer is transparent there, so premultiplied compositing leaves
    /// the black backdrop untouched). After a real blur, the red edge
    /// bleeds across that boundary — the same pixel should show a
    /// nonzero-but-not-255 RED channel, neither the un-blurred "still
    /// pure black" (0) nor "fully red" (255) value. Deliberately does
    /// NOT assert on alpha: the scene background is fully opaque, and
    /// premultiplied-over-opaque compositing (`a_new = a_src + a_dst *
    /// (1 - a_src)`) always lands back at 255 regardless of how blurred
    /// `a_src` itself is — asserting alpha == 255 here would pass
    /// whether or not blur actually ran, so it isn't the signal that
    /// matters for this test (unlike the RED channel, which genuinely
    /// can't move off 0 without a real, working blur pass).
    #[test]
    fn layer_blur_effect_bleeds_color_across_a_hard_edge_if_a_gpu_adapter_is_available() {
        let Ok(renderer) = GpuRenderer::new() else {
            eprintln!("skipping: no GPU adapter available in this environment");
            return;
        };

        let style = Style {
            fill: Some(Paint::Color(Color::rgb(255, 0, 0))),
            stroke: Some(Paint::None),
            stroke_width: Some(0.0),
            opacity: Some(1.0),
            ..Default::default()
        };
        // Left half only (x: 0..10 of a 20-wide canvas) — the hard edge
        // this test blurs across sits at x=10.
        let rect = Element::Rect(Rect { x: 0.0, y: 0.0, width: 10.0, height: 20.0, rx: None, ry: None, id: None, transform: None, style });
        let mut layer = Layer::new(vec![rect]);
        layer.effects = vec![msx_ast::Effect::Blur { radius: 6.0 }];

        let mut scene = Scene::new(Canvas::new(20.0, 20.0, Color::BLACK));
        scene.elements.push(Element::Layer(layer));

        let mut target = RenderTarget::new(20, 20);
        renderer.render(&scene, &mut target);

        // A few pixels right of the edge, still well inside the 20-wide
        // canvas — close enough for a radius-6 blur to visibly reach,
        // far enough from x=19 to avoid any canvas-edge sampling
        // artifact muddying the assertion.
        let px = target.get_pixel(13, 10);
        assert!(px[0] > 0 && px[0] < 255, "expected a blurred (partial) red channel past the edge, got {:?} — 0 means blur didn't run at all, 255 means the edge itself moved", px);
    }

    /// A blur radius is in the units of the layer, so a layer scaled by 2 with a
    /// radius of 3 must look like an unscaled layer of twice the size with a
    /// radius of 6.
    #[test]
    fn blur_radius_follows_the_layer_transform_if_a_gpu_adapter_is_available() {
        let Ok(renderer) = GpuRenderer::new() else {
            eprintln!("skipping: no GPU adapter available in this environment");
            return;
        };
        let red = || Style { fill: Some(Paint::Color(Color::rgb(255, 0, 0))), stroke: Some(Paint::None), stroke_width: Some(0.0), opacity: Some(1.0), ..Default::default() };
        let render = |x: f64, w: f64, radius: f64, scale: f64| {
            let rect = Element::Rect(Rect { x, y: 0.0, width: w, height: 60.0, rx: None, ry: None, id: None, transform: None, style: red() });
            let mut layer = Layer::new(vec![rect]);
            layer.effects = vec![msx_ast::Effect::Blur { radius }];
            layer.transform = Some(msx_ast::Transform::Scale { x: scale, y: scale });
            let mut scene = Scene::new(Canvas::new(60.0, 60.0, Color::BLACK));
            scene.elements.push(Element::Layer(layer));
            let mut target = RenderTarget::new(60, 60);
            renderer.render(&scene, &mut target);
            target
        };
        let scaled = render(0.0, 15.0, 3.0, 2.0);
        let plain = render(0.0, 30.0, 6.0, 1.0);
        for x in [24u32, 28, 30, 32, 36] {
            let (a, b) = (scaled.get_pixel(x, 30)[0] as i32, plain.get_pixel(x, 30)[0] as i32);
            assert!((a - b).abs() <= 6, "x={x}: scaled layer {a} vs plain {b}");
        }
        let unscaled_radius = render(0.0, 15.0, 3.0, 1.0);
        let far = (scaled.get_pixel(36, 30)[0] as i32 - unscaled_radius.get_pixel(36, 30)[0] as i32).abs();
        assert!(far < 255, "sanity: the renders are comparable");
    }

    /// One opaque rect of `color` in a layer with `effects`, over a black 20 by
    /// 20 canvas.
    fn render_effect_layer(renderer: &GpuRenderer, x: f64, y: f64, w: f64, h: f64, color: Color, effects: Vec<msx_ast::Effect>) -> RenderTarget {
        let style = Style { fill: Some(Paint::Color(color)), stroke: Some(Paint::None), stroke_width: Some(0.0), opacity: Some(1.0), ..Default::default() };
        let rect = Element::Rect(Rect { x, y, width: w, height: h, rx: None, ry: None, id: None, transform: None, style });
        let mut layer = Layer::new(vec![rect]);
        layer.effects = effects;
        let mut scene = Scene::new(Canvas::new(20.0, 20.0, Color::BLACK));
        scene.elements.push(Element::Layer(layer));
        let mut target = RenderTarget::new(20, 20);
        renderer.render(&scene, &mut target);
        target
    }

    fn matrix_rows(rows: [[f64; 5]; 4]) -> [f64; 20] {
        let mut out = [0.0; 20];
        for (i, row) in rows.iter().enumerate() {
            out[i * 5..i * 5 + 5].copy_from_slice(row);
        }
        out
    }

    /// `Effect::ColorMatrix` end-to-end: a matrix that swaps red and blue turns
    /// an opaque red layer blue, and the neighbouring black backdrop stays.
    #[test]
    fn layer_color_matrix_swaps_channels_if_a_gpu_adapter_is_available() {
        let Ok(renderer) = GpuRenderer::new() else {
            eprintln!("skipping: no GPU adapter available in this environment");
            return;
        };
        let swap = matrix_rows([[0.0, 0.0, 1.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0, 0.0], [1.0, 0.0, 0.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0, 0.0]]);
        let t = render_effect_layer(&renderer, 0.0, 0.0, 10.0, 20.0, Color::rgb(255, 0, 0), vec![msx_ast::Effect::ColorMatrix { values: swap, linear: false }]);
        let inside = t.get_pixel(4, 10);
        assert!(inside[0] <= 2 && inside[1] <= 2 && inside[2] >= 253, "red became blue, got {inside:?}");
        let outside = t.get_pixel(15, 10);
        assert_eq!([outside[0], outside[1], outside[2]], [0, 0, 0], "the backdrop is not touched");
    }

    /// The matrix can run on linear light: half of the red moved to green is
    /// 128 in sRGB values and about 188 in linear light.
    #[test]
    fn layer_color_matrix_linear_flag_changes_the_result_if_a_gpu_adapter_is_available() {
        let Ok(renderer) = GpuRenderer::new() else {
            eprintln!("skipping: no GPU adapter available in this environment");
            return;
        };
        let half = matrix_rows([[1.0, 0.0, 0.0, 0.0, 0.0], [0.5, 0.5, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 0.0, 1.0, 0.0]]);
        let green_of = |linear: bool| {
            let t = render_effect_layer(&renderer, 0.0, 0.0, 20.0, 20.0, Color::rgb(255, 0, 0), vec![msx_ast::Effect::ColorMatrix { values: half, linear }]);
            t.get_pixel(10, 10)[1] as i32
        };
        let (srgb, lin) = (green_of(false), green_of(true));
        assert!((srgb - 128).abs() <= 3, "sRGB: {srgb}");
        assert!((lin - 188).abs() <= 4, "linear light: {lin}");
    }

    /// The constant column can create color and alpha where the layer is empty
    /// and the alpha row works on the straight alpha.
    #[test]
    fn layer_color_matrix_halves_alpha_if_a_gpu_adapter_is_available() {
        let Ok(renderer) = GpuRenderer::new() else {
            eprintln!("skipping: no GPU adapter available in this environment");
            return;
        };
        let half_alpha = matrix_rows([[1.0, 0.0, 0.0, 0.0, 0.0], [0.0, 1.0, 0.0, 0.0, 0.0], [0.0, 0.0, 1.0, 0.0, 0.0], [0.0, 0.0, 0.0, 0.5, 0.0]]);
        let t = render_effect_layer(&renderer, 0.0, 0.0, 20.0, 20.0, Color::rgb(255, 0, 0), vec![msx_ast::Effect::ColorMatrix { values: half_alpha, linear: false }]);
        let px = t.get_pixel(10, 10);
        assert!((px[0] as i32 - 128).abs() <= 3 && px[1] == 0 && px[2] == 0, "red at half alpha over black, got {px:?}");
    }

    /// `Effect::BlurXY` with a zero axis blurs only the other one.
    #[test]
    fn layer_blur_xy_blurs_only_the_axis_with_an_amount_if_a_gpu_adapter_is_available() {
        let Ok(renderer) = GpuRenderer::new() else {
            eprintln!("skipping: no GPU adapter available in this environment");
            return;
        };
        let red = Color::rgb(255, 0, 0);
        // Left half only: the edge at x = 10 bleeds along x, a horizontal blur.
        let t = render_effect_layer(&renderer, 0.0, 0.0, 10.0, 20.0, red, vec![msx_ast::Effect::BlurXY { rx: 4.0, ry: 0.0 }]);
        let past = t.get_pixel(12, 10)[0];
        assert!(past > 0 && past < 255, "bled along x: {past}");
        // The same layer blurred only along y keeps its vertical edge sharp.
        let t = render_effect_layer(&renderer, 0.0, 0.0, 10.0, 20.0, red, vec![msx_ast::Effect::BlurXY { rx: 0.0, ry: 4.0 }]);
        assert!(t.get_pixel(12, 10)[0] <= 1, "no bleed along x: {}", t.get_pixel(12, 10)[0]);
        assert!(t.get_pixel(8, 10)[0] >= 254, "inside stays red: {}", t.get_pixel(8, 10)[0]);
        // Top half only: the horizontal edge bleeds along y.
        let t = render_effect_layer(&renderer, 0.0, 0.0, 20.0, 10.0, red, vec![msx_ast::Effect::BlurXY { rx: 0.0, ry: 4.0 }]);
        let below = t.get_pixel(10, 12)[0];
        assert!(below > 0 && below < 255, "bled along y: {below}");
        // Both zero: nothing runs and the layer is unchanged.
        let t = render_effect_layer(&renderer, 0.0, 0.0, 10.0, 20.0, red, vec![msx_ast::Effect::BlurXY { rx: 0.0, ry: 0.0 }]);
        assert!(t.get_pixel(12, 10)[0] <= 1 && t.get_pixel(8, 10)[0] >= 254);
    }

    /// A flood node covers the layer on the GPU path, and a graph with noise or lighting, which
    /// has no GPU version yet, is left out so the layer shows as if it had none.
    #[test]
    fn layer_filter_graph_runs_and_one_without_a_gpu_version_is_left_out_if_a_gpu_adapter_is_available() {
        let Ok(renderer) = GpuRenderer::new() else {
            eprintln!("skipping: no GPU adapter available in this environment");
            return;
        };
        let flood = msx_ast::FilterGraph {
            nodes: vec![msx_ast::FilterNode::new(msx_ast::FilterOp::Flood { color: Color::rgb(0, 255, 0) })],
        };
        let t = render_effect_layer(&renderer, 0.0, 0.0, 10.0, 20.0, Color::rgb(255, 0, 0), vec![msx_ast::Effect::Graph(flood)]);
        let inside = t.get_pixel(4, 10);
        assert!(inside[1] >= 253 && inside[0] <= 2, "the flood replaces the layer, got {inside:?}");
        let noise = msx_ast::FilterGraph {
            nodes: vec![msx_ast::FilterNode::new(msx_ast::FilterOp::Turbulence { fractal: false, base_x: 0.05, base_y: 0.05, octaves: 1, seed: 0, stitch: false, origin: (0.0, 0.0) })],
        };
        let t = render_effect_layer(&renderer, 0.0, 0.0, 10.0, 20.0, Color::rgb(255, 0, 0), vec![msx_ast::Effect::Graph(noise)]);
        let inside = t.get_pixel(4, 10);
        assert!(inside[0] >= 253 && inside[1] <= 2, "the layer is drawn as it is, got {inside:?}");
    }

    fn clip_rect(x: f64, y: f64, w: f64, h: f64, color: Color) -> Element {
        let style = Style { fill: Some(Paint::Color(color)), stroke: Some(Paint::None), stroke_width: Some(0.0), opacity: Some(1.0), ..Default::default() };
        Element::Rect(Rect { x, y, width: w, height: h, rx: None, ry: None, id: None, transform: None, style })
    }

    /// 40 by 40 blue backdrop, a full red layer clipped by `clip`.
    fn render_clipped_red(clip: Option<Vec<Element>>, transform: Option<msx_ast::Transform>) -> Option<RenderTarget> {
        let Ok(renderer) = GpuRenderer::new() else {
            eprintln!("skipping: no GPU adapter available in this environment");
            return None;
        };
        let mut layer = Layer::new(vec![clip_rect(-20.0, -20.0, 80.0, 80.0, Color::rgb(255, 0, 0))]);
        layer.clip_path = clip;
        layer.transform = transform;
        let mut scene = Scene::new(Canvas::new(40.0, 40.0, Color::rgb(0, 0, 255)));
        scene.elements.push(Element::Layer(layer));
        let mut target = RenderTarget::new(40, 40);
        renderer.render(&scene, &mut target);
        Some(target)
    }

    #[test]
    fn layer_clip_path_keeps_only_the_covered_part_if_a_gpu_adapter_is_available() {
        let Some(t) = render_clipped_red(Some(vec![clip_rect(10.0, 10.0, 20.0, 20.0, Color::BLACK)]), None) else { return };
        assert_eq!(t.get_pixel(20, 20), [255, 0, 0, 255], "inside the clip the layer shows");
        assert_eq!(t.get_pixel(5, 5), [0, 0, 255, 255], "outside the clip the backdrop shows");
        assert_eq!(t.get_pixel(35, 20), [0, 0, 255, 255]);
    }

    #[test]
    fn layer_clip_path_shapes_union_and_the_gap_stays_clipped_if_a_gpu_adapter_is_available() {
        let clip = vec![clip_rect(0.0, 0.0, 10.0, 10.0, Color::BLACK), clip_rect(25.0, 0.0, 10.0, 10.0, Color::BLACK)];
        let Some(t) = render_clipped_red(Some(clip), None) else { return };
        assert_eq!(t.get_pixel(5, 5), [255, 0, 0, 255]);
        assert_eq!(t.get_pixel(30, 5), [255, 0, 0, 255]);
        assert_eq!(t.get_pixel(17, 5), [0, 0, 255, 255], "the gap between the shapes is clipped");
    }

    #[test]
    fn empty_layer_clip_path_clips_everything_if_a_gpu_adapter_is_available() {
        let Some(t) = render_clipped_red(Some(vec![]), None) else { return };
        assert_eq!(t.get_pixel(20, 20), [0, 0, 255, 255]);
        assert_eq!(t.get_pixel(0, 0), [0, 0, 255, 255]);
    }

    #[test]
    fn layer_without_a_clip_path_is_unchanged_if_a_gpu_adapter_is_available() {
        let Some(t) = render_clipped_red(None, None) else { return };
        assert_eq!(t.get_pixel(0, 0), [255, 0, 0, 255]);
        assert_eq!(t.get_pixel(39, 39), [255, 0, 0, 255]);
    }

    #[test]
    fn layer_clip_path_follows_the_layer_transform_if_a_gpu_adapter_is_available() {
        // The clip square sits at (0, 0) to (10, 10) in layer space, and the layer moves by (20, 20).
        let Some(t) = render_clipped_red(Some(vec![clip_rect(0.0, 0.0, 10.0, 10.0, Color::BLACK)]), Some(msx_ast::Transform::Translate { x: 20.0, y: 20.0 })) else { return };
        assert_eq!(t.get_pixel(25, 25), [255, 0, 0, 255]);
        assert_eq!(t.get_pixel(5, 5), [0, 0, 255, 255], "the untransformed spot is outside the moved clip");
    }

    /// 40 by 40 blue backdrop, a full red layer under `mask`.
    fn render_masked_red(mask: Vec<Element>, kind: msx_ast::MaskType) -> Option<RenderTarget> {
        let Ok(renderer) = GpuRenderer::new() else {
            eprintln!("skipping: no GPU adapter available in this environment");
            return None;
        };
        let layer = Layer::new(vec![clip_rect(-20.0, -20.0, 80.0, 80.0, Color::rgb(255, 0, 0))]).with_mask(mask, kind);
        let mut scene = Scene::new(Canvas::new(40.0, 40.0, Color::rgb(0, 0, 255)));
        scene.elements.push(Element::Layer(layer));
        let mut target = RenderTarget::new(40, 40);
        renderer.render(&scene, &mut target);
        Some(target)
    }

    #[test]
    fn luminance_mask_keeps_white_and_hides_black_if_a_gpu_adapter_is_available() {
        let mask = vec![clip_rect(0.0, 0.0, 20.0, 40.0, Color::WHITE), clip_rect(20.0, 0.0, 20.0, 40.0, Color::BLACK)];
        let Some(t) = render_masked_red(mask, msx_ast::MaskType::Luminance) else { return };
        assert_eq!(t.get_pixel(10, 20), [255, 0, 0, 255], "white keeps the layer");
        assert_eq!(t.get_pixel(30, 20), [0, 0, 255, 255], "opaque black hides it, the backdrop shows");
    }

    #[test]
    fn luminance_mask_scales_with_gray_if_a_gpu_adapter_is_available() {
        let Some(t) = render_masked_red(vec![clip_rect(0.0, 0.0, 40.0, 40.0, Color::rgb(128, 128, 128))], msx_ast::MaskType::Luminance) else { return };
        let [r, _, b, _] = t.get_pixel(20, 20);
        assert!((120..=135).contains(&r) && (120..=135).contains(&b), "about half red over half blue, got r={r} b={b}");
    }

    #[test]
    fn alpha_mask_ignores_color_and_empty_mask_hides_everything_if_a_gpu_adapter_is_available() {
        let Some(t) = render_masked_red(vec![clip_rect(0.0, 0.0, 20.0, 40.0, Color::BLACK)], msx_ast::MaskType::Alpha) else { return };
        assert_eq!(t.get_pixel(10, 20), [255, 0, 0, 255], "black still has full alpha");
        assert_eq!(t.get_pixel(30, 20), [0, 0, 255, 255]);
        let Some(none) = render_masked_red(vec![], msx_ast::MaskType::Luminance) else { return };
        assert_eq!(none.get_pixel(20, 20), [0, 0, 255, 255]);
    }
}

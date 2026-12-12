// render/msx-render-gpu/src/msaa.rs
// ============================================================================
// NOTICE: Full documentation for this file lives in
// docs/guide/rendering-backends.md, section "GPU edge antialiasing"
// ============================================================================
//! Multisampling for passes that draw into a single sample target. A pass
//! copies the target into a multisampled scratch texture, draws there, and
//! resolves back into the target, so pixels no shape touches come back
//! unchanged and edges get partial coverage.

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Mutex;

/// Samples per pixel. Every format that can be drawn into supports four.
pub(crate) const SAMPLES: u32 = 4;

pub(crate) struct Msaa {
    blit: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
    scratch: Mutex<Option<Scratch>>,
    enabled: AtomicBool,
}

struct Scratch {
    size: (u32, u32),
    view: wgpu::TextureView,
}

impl Msaa {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("msx msaa blit shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/msaa_blit.wgsl").into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("msx msaa blit layout"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("msx msaa blit pipeline layout"),
            bind_group_layouts: &[&layout],
            push_constant_ranges: &[],
        });
        let blit = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("msx msaa blit pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState { module: &shader, entry_point: Some("vs_main"), buffers: &[], compilation_options: wgpu::PipelineCompilationOptions::default() },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL })],
                compilation_options: wgpu::PipelineCompilationOptions::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState { count: SAMPLES, mask: !0, alpha_to_coverage_enabled: false },
            multiview: None,
            cache: None,
        });
        Msaa { blit, layout, format, scratch: Mutex::new(None), enabled: AtomicBool::new(true) }
    }

    /// Whether passes multisample. On by default.
    pub fn enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    pub fn set_enabled(&self, on: bool) {
        self.enabled.store(on, Ordering::Relaxed);
    }

    /// The multisampled scratch texture for a target of this size. Passes of
    /// one encoder run one after the other, so they share it.
    pub fn scratch(&self, device: &wgpu::Device, size: (u32, u32)) -> wgpu::TextureView {
        let mut slot = self.scratch.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(s) = slot.as_ref() {
            if s.size == size {
                return s.view.clone();
            }
        }
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("msx msaa scratch"),
            size: wgpu::Extent3d { width: size.0.max(1), height: size.1.max(1), depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: SAMPLES,
            dimension: wgpu::TextureDimension::D2,
            format: self.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        *slot = Some(Scratch { size, view: view.clone() });
        view
    }

    /// Copies `src` into every sample of `dst`.
    pub fn copy_in(&self, device: &wgpu::Device, encoder: &mut wgpu::CommandEncoder, src: &wgpu::TextureView, dst: &wgpu::TextureView) {
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("msx msaa blit group"),
            layout: &self.layout,
            entries: &[wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(src) }],
        });
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("msx msaa copy in"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: dst,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
        });
        pass.set_pipeline(&self.blit);
        pass.set_bind_group(0, &group, &[]);
        pass.draw(0..3, 0..1);
    }
}

#[cfg(test)]
mod tests {
    use crate::GpuRenderer;
    use msx_ast::{Canvas, Circle, Color, Element, Layer, Paint, Scene, Style};
    use msx_render_core::{RenderTarget, Renderer};

    const SIZE: u32 = 40;

    fn black() -> Style {
        Style { fill: Some(Paint::Color(Color::rgb(0, 0, 0))), stroke: Some(Paint::None), stroke_width: Some(0.0), opacity: Some(1.0), ..Default::default() }
    }

    fn scene(in_layer: bool) -> Scene {
        let circle = Element::Circle(Circle::new(20.0, 20.0, 14.3, black()));
        let mut scene = Scene::new(Canvas::new(f64::from(SIZE), f64::from(SIZE), Color::rgb(255, 255, 255)));
        scene.elements.push(if in_layer { Element::Layer(Layer::new(vec![circle])) } else { circle });
        scene
    }

    fn draw(scene: &Scene, antialias: bool) -> Option<RenderTarget> {
        let Ok(mut renderer) = GpuRenderer::new() else {
            eprintln!("skipping: no GPU adapter available in this environment");
            return None;
        };
        renderer.set_antialiasing(antialias);
        let mut target = RenderTarget::new(SIZE, SIZE);
        renderer.render(scene, &mut target);
        Some(target)
    }

    fn partial(t: &RenderTarget) -> usize {
        (0..SIZE).flat_map(|y| (0..SIZE).map(move |x| (x, y))).filter(|&(x, y)| !matches!(t.get_pixel(x, y)[0], 0 | 255)).count()
    }

    /// Mean channel difference from the CPU picture, which antialiases.
    fn from_cpu(t: &RenderTarget, scene: &Scene) -> f64 {
        let cpu = msx_render_cpu::render_to_pixmap(scene);
        let mut sum = 0u64;
        for y in 0..SIZE {
            for x in 0..SIZE {
                let c = cpu.pixels()[(y * SIZE + x) as usize];
                let g = t.get_pixel(x, y);
                sum += g.iter().zip([c.red(), c.green(), c.blue(), c.alpha()]).map(|(a, b)| u64::from(a.abs_diff(b))).sum::<u64>();
            }
        }
        sum as f64 / f64::from(SIZE * SIZE * 4)
    }

    #[test]
    fn edges_get_partial_coverage_and_the_rest_is_untouched() {
        for in_layer in [false, true] {
            let s = scene(in_layer);
            let (Some(on), Some(off)) = (draw(&s, true), draw(&s, false)) else { return };
            assert_eq!(partial(&off), 0, "without antialiasing the edge is hard (layer {in_layer})");
            assert!(partial(&on) >= 20, "the edge has partial pixels (layer {in_layer}): {}", partial(&on));
            // The center and the corners do not change.
            for (x, y) in [(20, 20), (18, 22), (0, 0), (39, 0), (0, 39), (39, 39), (3, 20)] {
                assert_eq!(on.get_pixel(x, y), off.get_pixel(x, y), "pixel {x},{y} (layer {in_layer})");
            }
            assert!(from_cpu(&on, &s) < from_cpu(&off, &s), "antialiasing moves the picture toward the CPU one (layer {in_layer})");
        }
    }

    #[test]
    fn a_later_pass_keeps_what_was_drawn_before() {
        // A layer ends the first run, so the last circle is drawn by a pass
        // that starts from the picture so far.
        let mut s = scene(false);
        let mut green = black();
        green.fill = Some(Paint::Color(Color::rgb(0, 160, 0)));
        s.elements.push(Element::Layer(Layer::new(vec![Element::Circle(Circle::new(7.0, 33.0, 4.0, green))])));
        let mut red = black();
        red.fill = Some(Paint::Color(Color::rgb(200, 0, 0)));
        s.elements.push(Element::Circle(Circle::new(34.0, 6.0, 4.5, red)));
        let (Some(on), Some(off)) = (draw(&s, true), draw(&s, false)) else { return };
        assert_eq!(on.get_pixel(20, 20), [0, 0, 0, 255]);
        assert_eq!(on.get_pixel(7, 33), [0, 160, 0, 255]);
        assert_eq!(on.get_pixel(34, 6), [200, 0, 0, 255]);
        assert_eq!(on.get_pixel(1, 1), [255, 255, 255, 255]);
        // The edge of the first circle keeps its soft pixels after the later passes.
        let edge = (6..34).flat_map(|y| (6..34).map(move |x| (x, y))).filter(|&(x, y)| on.get_pixel(x, y)[0] != off.get_pixel(x, y)[0]).count();
        assert!(edge >= 20, "the first circle keeps its soft edge: {edge}");
    }

    const GREEN_WGSL: &str = "\
struct Uniforms { time: f32 }
@group(0) @binding(0) var<uniform> u: Uniforms;
@fragment
fn fs_main(@builtin(position) frag_coord: vec4<f32>) -> @location(0) vec4<f32> {
    return vec4<f32>(0.0, 1.0, 0.0, 1.0);
}
";

    #[test]
    fn a_shader_filled_shape_gets_soft_edges_too() {
        use msx_ast::{Def, ShaderDef};
        let style = Style { fill: Some(Paint::Ref("url(#green)".to_string())), stroke: Some(Paint::None), stroke_width: Some(0.0), opacity: Some(1.0), ..Default::default() };
        let mut s = Scene::new(Canvas::new(f64::from(SIZE), f64::from(SIZE), Color::rgb(255, 255, 255)));
        s.defs.push(Def::Shader(ShaderDef::new("green", "msx_msaa_shader.wgsl", Color::rgb(255, 0, 0))));
        s.elements.push(Element::Circle(Circle::new(20.0, 20.0, 14.3, style)));
        crate::register_shader_source("msx_msaa_shader.wgsl", GREEN_WGSL);
        let Ok(mut renderer) = GpuRenderer::new() else {
            eprintln!("skipping: no GPU adapter available in this environment");
            crate::clear_shader_sources();
            return;
        };
        let mut hard = RenderTarget::new(SIZE, SIZE);
        let mut soft = RenderTarget::new(SIZE, SIZE);
        renderer.set_antialiasing(false);
        renderer.render_with_shader_dir(&s, &mut hard, std::path::Path::new(""), 0.0);
        renderer.set_antialiasing(true);
        renderer.render_with_shader_dir(&s, &mut soft, std::path::Path::new(""), 0.0);
        crate::clear_shader_sources();
        assert_eq!(hard.get_pixel(20, 20), [0, 255, 0, 255], "the shader ran");
        assert_eq!(soft.get_pixel(20, 20), [0, 255, 0, 255]);
        assert_eq!(soft.get_pixel(1, 1), [255, 255, 255, 255]);
        let edge = |t: &RenderTarget| (0..SIZE).flat_map(|y| (0..SIZE).map(move |x| (x, y))).filter(|&(x, y)| !matches!(t.get_pixel(x, y)[0], 0 | 255)).count();
        assert_eq!(edge(&hard), 0);
        assert!(edge(&soft) >= 20, "the shader fill has soft edge pixels: {}", edge(&soft));
    }
}

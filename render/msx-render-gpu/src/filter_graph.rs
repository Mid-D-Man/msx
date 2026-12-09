// render/msx-render-gpu/src/filter_graph.rs
// ============================================================================
// NOTICE: Full documentation, design decisions, and fix history for this file
// live in docs/guide/rendering-backends.md, section "The GPU filter graph"
// ============================================================================
//! The filter graph of a `Layer`, run on the GPU.
//!
//! Each node is one or more passes of `shaders/filter_graph.wgsl` over
//! textures the size of the layer. Intermediate results are `Rgba16Float`,
//! the last pass writes the 8 bit target the layer pipeline expects. The
//! order of the nodes, the color space a node works in, the regions and the
//! way each operation treats its inputs follow `msx-render-cpu`.
//!
//! The noise and the lighting nodes run here too. Their tables and constants
//! are made on the CPU, as `msx-render-cpu` makes them, and the shader does the
//! per pixel work.

use std::rc::Rc;

use bytemuck::{Pod, Zeroable};
use msx_ast::{Color, CompositeOp, ConvolveEdge, FilterGraph, FilterInput, FilterNode, FilterOp, FilterRegion, LightSource, Reflection, TransferFn};
use wgpu::util::DeviceExt;

use crate::target::OffscreenTarget;

const OP_COPY: u32 = 0;
const OP_FLOOD: u32 = 1;
const OP_COMPOSITE: u32 = 2;
const OP_BLEND: u32 = 3;
const OP_OFFSET: u32 = 4;
const OP_BLUR: u32 = 5;
const OP_MATRIX: u32 = 6;
const OP_TRANSFER: u32 = 7;
const OP_MORPH: u32 = 8;
const OP_TILE: u32 = 9;
const OP_CONVOLVE: u32 = 10;
const OP_DISPLACE: u32 = 11;
const OP_ALPHA: u32 = 12;
const OP_NOISE: u32 = 13;
const OP_LIGHT: u32 = 14;

const A_LINEAR: u32 = 1;
const B_LINEAR: u32 = 2;
const CLIP: u32 = 4;
const FINAL: u32 = 8;

/// The uniform block of `filter_graph.wgsl`, field for field.
#[repr(C)]
#[derive(Clone, Copy, Default, Pod, Zeroable)]
struct Params {
    op: u32,
    flags: u32,
    want_lin: u32,
    mode: u32,
    size: [i32; 2],
    dir: [i32; 2],
    rect: [i32; 4],
    tile: [i32; 4],
    f: [[f32; 4]; 5],
    i0: [i32; 4],
    i1: [i32; 4],
}

/// One intermediate picture and the space its color is in.
struct Image {
    _texture: wgpu::Texture,
    view: wgpu::TextureView,
    linear: bool,
}

/// An input of a pass: the layer itself or a picture made here.
#[derive(Clone)]
enum Tex<'a> {
    Source(&'a wgpu::TextureView),
    Own(Rc<Image>),
}

impl Tex<'_> {
    fn view(&self) -> &wgpu::TextureView {
        match self {
            Tex::Source(v) => v,
            Tex::Own(i) => &i.view,
        }
    }

    fn linear(&self) -> bool {
        matches!(self, Tex::Own(i) if i.linear)
    }
}

pub struct GpuFilterGraph {
    layout: wgpu::BindGroupLayout,
    half: wgpu::RenderPipeline,
    byte: wgpu::RenderPipeline,
}

impl GpuFilterGraph {
    pub fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("msx filter graph shader"),
            source: wgpu::ShaderSource::Wgsl(include_str!("shaders/filter_graph.wgsl").into()),
        });
        let texture = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture { sample_type: wgpu::TextureSampleType::Float { filterable: false }, view_dimension: wgpu::TextureViewDimension::D2, multisampled: false },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("msx filter graph bind group layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Uniform, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
                texture(1),
                texture(2),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer { ty: wgpu::BufferBindingType::Storage { read_only: true }, has_dynamic_offset: false, min_binding_size: None },
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor { label: Some("msx filter graph pipeline layout"), bind_group_layouts: &[&layout], push_constant_ranges: &[] });
        let make = |format: wgpu::TextureFormat| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("msx filter graph pipeline"),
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
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            })
        };
        GpuFilterGraph { layout, half: make(wgpu::TextureFormat::Rgba16Float), byte: make(wgpu::TextureFormat::Rgba8Unorm) }
    }

    /// Runs the graph on `src`. `None` for an empty or invalid graph, which
    /// the caller then skips.
    pub fn apply(&self, device: &wgpu::Device, queue: &wgpu::Queue, src: &OffscreenTarget, graph: &FilterGraph) -> Option<OffscreenTarget> {
        if graph.nodes.is_empty() || graph.validate().is_err() {
            return None;
        }
        let mut run = Run {
            gpu: self,
            device,
            queue,
            width: src.width(),
            height: src.height(),
            source: &src.view,
            alpha: None,
            regions: graph.nodes.iter().map(|n| n.region).collect(),
        };
        let mut last_use = vec![0usize; graph.nodes.len()];
        for (i, node) in graph.nodes.iter().enumerate() {
            for input in node.op.inputs() {
                if let FilterInput::Node(j) = input {
                    last_use[usize::from(j)] = i;
                }
            }
        }
        let mut results: Vec<Option<Tex>> = Vec::with_capacity(graph.nodes.len());
        for (i, node) in graph.nodes.iter().enumerate() {
            let (mut tex, clipped) = run.eval(node, &results);
            if node.region.is_some() && !clipped {
                tex = run.clip_copy(&tex, node);
            }
            results.push(Some(tex));
            for j in 0..i {
                if last_use[j] <= i {
                    results[j] = None;
                }
            }
        }
        let last = results.pop().flatten()?;
        let target = OffscreenTarget::new(device, run.width, run.height, wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING);
        let mut p = run.base(false, (0, 0, run.width as usize, run.height as usize), FINAL);
        p.op = OP_COPY;
        p.flags |= if last.linear() { A_LINEAR } else { 0 };
        run.draw(&target.view, true, &p, &last, &last, &[]);
        Some(target)
    }
}

fn device_rect(width: u32, height: u32, region: Option<FilterRegion>) -> (usize, usize, usize, usize) {
    let (w, h) = (width as usize, height as usize);
    let Some(region) = region else { return (0, 0, w, h) };
    let x0 = region.x.floor().clamp(0.0, w as f64) as usize;
    let y0 = region.y.floor().clamp(0.0, h as f64) as usize;
    let x1 = (region.x.floor() + region.width.ceil()).clamp(0.0, w as f64) as usize;
    let y1 = (region.y.floor() + region.height.ceil()).clamp(0.0, h as f64) as usize;
    (x0, y0, x1.max(x0), y1.max(y0))
}

struct Run<'a> {
    gpu: &'a GpuFilterGraph,
    device: &'a wgpu::Device,
    queue: &'a wgpu::Queue,
    width: u32,
    height: u32,
    source: &'a wgpu::TextureView,
    alpha: Option<Tex<'a>>,
    regions: Vec<Option<FilterRegion>>,
}

impl<'a> Run<'a> {
    fn base(&self, linear: bool, rect: (usize, usize, usize, usize), flags: u32) -> Params {
        Params {
            want_lin: u32::from(linear),
            size: [self.width as i32, self.height as i32],
            rect: [rect.0 as i32, rect.1 as i32, rect.2 as i32, rect.3 as i32],
            flags,
            ..Params::default()
        }
    }

    fn image(&self, linear: bool) -> Image {
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("msx filter graph image"),
            size: wgpu::Extent3d { width: self.width, height: self.height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        Image { _texture: texture, view, linear }
    }

    /// One pass into a new picture that is in `linear` space.
    fn pass(&self, linear: bool, p: &Params, a: &Tex, b: &Tex, extra: &[f32]) -> Tex<'a> {
        let out = self.image(linear);
        self.draw(&out.view, false, p, a, b, extra);
        Tex::Own(Rc::new(out))
    }

    fn draw(&self, out: &wgpu::TextureView, byte: bool, p: &Params, a: &Tex, b: &Tex, extra: &[f32]) {
        let params = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("msx filter graph params"), contents: bytemuck::bytes_of(p), usage: wgpu::BufferUsages::UNIFORM });
        let zeros = [0.0f32; 4];
        let data: &[f32] = if extra.is_empty() { &zeros } else { extra };
        let storage = self.device.create_buffer_init(&wgpu::util::BufferInitDescriptor { label: Some("msx filter graph data"), contents: bytemuck::cast_slice(data), usage: wgpu::BufferUsages::STORAGE });
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("msx filter graph bind group"),
            layout: &self.gpu.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: params.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::TextureView(a.view()) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::TextureView(b.view()) },
                wgpu::BindGroupEntry { binding: 3, resource: storage.as_entire_binding() },
            ],
        });
        let mut encoder = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("msx filter graph encoder") });
        {
            let mut rp = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("msx filter graph pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment { view: out, depth_slice: None, resolve_target: None, ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT), store: wgpu::StoreOp::Store } })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            rp.set_pipeline(if byte { &self.gpu.byte } else { &self.gpu.half });
            rp.set_bind_group(0, &group, &[]);
            rp.draw(0..3, 0..1);
        }
        self.queue.submit(std::iter::once(encoder.finish()));
    }

    /// Copies a picture, keeping only what is inside the region of the node.
    fn clip_copy(&self, t: &Tex<'a>, node: &FilterNode) -> Tex<'a> {
        let mut p = self.base(t.linear(), device_rect(self.width, self.height, node.region), CLIP);
        p.op = OP_COPY;
        p.flags |= if t.linear() { A_LINEAR } else { 0 };
        self.pass(t.linear(), &p, t, t, &[])
    }

    fn input(&mut self, input: FilterInput, results: &[Option<Tex<'a>>]) -> Tex<'a> {
        match input {
            FilterInput::SourceGraphic => Tex::Source(self.source),
            FilterInput::SourceAlpha => {
                if self.alpha.is_none() {
                    let src = Tex::Source(self.source);
                    let mut p = self.base(false, (0, 0, self.width as usize, self.height as usize), 0);
                    p.op = OP_ALPHA;
                    self.alpha = Some(self.pass(false, &p, &src, &src, &[]));
                }
                self.alpha.clone().unwrap_or(Tex::Source(self.source))
            }
            FilterInput::Node(j) => results.get(usize::from(j)).cloned().flatten().unwrap_or_else(|| {
                // A node nobody reads any more cannot come back, this is an empty picture.
                let src = Tex::Source(self.source);
                let mut p = self.base(false, (0, 0, self.width as usize, self.height as usize), 0);
                p.op = OP_FLOOD;
                self.pass(false, &p, &src, &src, &[])
            }),
        }
    }

    /// The picture in `linear` space, as it is when it already is.
    fn in_space(&self, t: Tex<'a>, linear: bool) -> Tex<'a> {
        if t.linear() == linear {
            return t;
        }
        let mut p = self.base(linear, (0, 0, self.width as usize, self.height as usize), if t.linear() { A_LINEAR } else { 0 });
        p.op = OP_COPY;
        self.pass(linear, &p, &t, &t, &[])
    }

    fn flags_of(a: &Tex, b: &Tex, clip: u32) -> u32 {
        clip | if a.linear() { A_LINEAR } else { 0 } | if b.linear() { B_LINEAR } else { 0 }
    }

    /// Evaluates a node. The flag says that the last pass already cut the
    /// result to the region.
    fn eval(&mut self, node: &FilterNode, results: &[Option<Tex<'a>>]) -> (Tex<'a>, bool) {
        let linear = node.linear;
        let rect = device_rect(self.width, self.height, node.region);
        let clip = if node.region.is_some() { CLIP } else { 0 };
        let src = Tex::Source(self.source);
        let mut p = self.base(linear, rect, clip);
        match &node.op {
            FilterOp::Flood { color } => {
                let a = f32::from(color.a) / 255.0;
                p.op = OP_FLOOD;
                p.f[0] = [f32::from(color.r) / 255.0 * a, f32::from(color.g) / 255.0 * a, f32::from(color.b) / 255.0 * a, a];
                (self.pass(false, &p, &src, &src, &[]), true)
            }
            FilterOp::Composite { a, b, op } => {
                let (ta, tb) = (self.input(*a, results), self.input(*b, results));
                p.op = OP_COMPOSITE;
                p.flags = Self::flags_of(&ta, &tb, clip);
                match op {
                    CompositeOp::Over => p.mode = 0,
                    CompositeOp::In => p.mode = 1,
                    CompositeOp::Out => p.mode = 2,
                    CompositeOp::Atop => p.mode = 3,
                    CompositeOp::Xor => p.mode = 4,
                    CompositeOp::Arithmetic { k1, k2, k3, k4 } => {
                        p.mode = 5;
                        p.f[0] = [*k1 as f32, *k2 as f32, *k3 as f32, *k4 as f32];
                    }
                }
                (self.pass(linear, &p, &ta, &tb, &[]), true)
            }
            FilterOp::Merge { inputs } => {
                // Each input goes over what the earlier ones made.
                p.op = OP_FLOOD;
                let mut acc = self.pass(linear, &p, &src, &src, &[]);
                let count = inputs.len();
                for (n, input) in inputs.iter().enumerate() {
                    let top = self.input(*input, results);
                    let mut q = self.base(linear, rect, if n + 1 == count { clip } else { 0 });
                    q.op = OP_COMPOSITE;
                    q.mode = 0;
                    q.flags |= Self::flags_of(&top, &acc, 0);
                    acc = self.pass(linear, &q, &top, &acc, &[]);
                }
                (acc, count > 0 && clip != 0)
            }
            FilterOp::Blend { a, b, mode } => {
                let (top, base) = (self.input(*a, results), self.input(*b, results));
                p.op = OP_BLEND;
                p.mode = *mode as u32;
                p.flags = Self::flags_of(&top, &base, clip);
                (self.pass(linear, &p, &top, &base, &[]), true)
            }
            FilterOp::Offset { input, dx, dy } => {
                // Whole pixels, cut toward zero, in the space the picture has.
                let t = self.input(*input, results);
                p.op = OP_OFFSET;
                p.i0 = [*dx as i32, *dy as i32, 0, 0];
                p.want_lin = u32::from(t.linear());
                p.flags = Self::flags_of(&t, &t, clip);
                let space = t.linear();
                (self.pass(space, &p, &t, &t, &[]), true)
            }
            FilterOp::Blur { input, rx, ry } => {
                let t = self.input(*input, results);
                let mut t = self.in_space(t, linear);
                let axes: Vec<(f64, [i32; 2])> = [(*rx, [1, 0]), (*ry, [0, 1])].into_iter().filter(|(r, _)| *r > 0.0 && r.is_finite()).collect();
                let count = axes.len();
                for (n, (sigma, dir)) in axes.into_iter().enumerate() {
                    let mut q = self.base(linear, rect, if n + 1 == count { clip } else { 0 });
                    q.op = OP_BLUR;
                    q.dir = dir;
                    q.f[0][0] = sigma as f32;
                    q.flags |= if t.linear() { A_LINEAR } else { 0 };
                    t = self.pass(linear, &q, &t, &t, &[]);
                }
                (t, count > 0 && clip != 0)
            }
            FilterOp::ColorMatrix { input, values } => {
                let t = self.input(*input, results);
                let m: [f32; 20] = values.map(|v| v as f32);
                p.op = OP_MATRIX;
                p.flags = Self::flags_of(&t, &t, clip);
                p.f[0] = [m[0], m[1], m[2], m[3]];
                p.f[1] = [m[5], m[6], m[7], m[8]];
                p.f[2] = [m[10], m[11], m[12], m[13]];
                p.f[3] = [m[15], m[16], m[17], m[18]];
                p.f[4] = [m[4], m[9], m[14], m[19]];
                (self.pass(linear, &p, &t, &t, &[]), true)
            }
            FilterOp::ComponentTransfer { input, funcs } => {
                let t = self.input(*input, results);
                let mut data = vec![0.0f32; 32];
                for (c, func) in funcs.iter().enumerate() {
                    let at = c * 8;
                    let table = |values: &[f64], kind: f32, data: &mut Vec<f32>| {
                        data[at] = kind;
                        data[at + 4] = data.len() as f32;
                        data[at + 5] = values.len() as f32;
                        data.extend(values.iter().map(|v| *v as f32));
                    };
                    match func {
                        TransferFn::Identity => {}
                        TransferFn::Table(v) => table(v, 1.0, &mut data),
                        TransferFn::Discrete(v) => table(v, 2.0, &mut data),
                        TransferFn::Linear { slope, intercept } => {
                            data[at] = 3.0;
                            data[at + 1] = *slope as f32;
                            data[at + 2] = *intercept as f32;
                        }
                        TransferFn::Gamma { amplitude, exponent, offset } => {
                            data[at] = 4.0;
                            data[at + 1] = *amplitude as f32;
                            data[at + 2] = *exponent as f32;
                            data[at + 3] = *offset as f32;
                        }
                    }
                }
                p.op = OP_TRANSFER;
                p.flags = Self::flags_of(&t, &t, clip);
                (self.pass(linear, &p, &t, &t, &data), true)
            }
            FilterOp::Morphology { input, dilate, rx, ry } => {
                let t = self.input(*input, results);
                let mut t = self.in_space(t, linear);
                let (w, h) = (rect.2 - rect.0, rect.3 - rect.1);
                let axis = |r: f64, n: usize| -> Option<i32> { (!(r.is_nan() || r <= 0.0 || n == 0)).then(|| r.ceil().min(n as f64) as i32) };
                let axes: Vec<(i32, [i32; 2])> = [(axis(*rx, w), [1, 0]), (axis(*ry, h), [0, 1])].into_iter().filter_map(|(b, d)| b.map(|b| (b, d))).collect();
                if w == 0 || h == 0 {
                    return (t, false);
                }
                let count = axes.len();
                for (n, (back, dir)) in axes.into_iter().enumerate() {
                    let mut q = self.base(linear, rect, if n + 1 == count { clip } else { 0 });
                    q.op = OP_MORPH;
                    q.dir = dir;
                    q.mode = u32::from(*dilate);
                    q.i0 = [back, 0, 0, 0];
                    q.flags |= if t.linear() { A_LINEAR } else { 0 };
                    t = self.pass(linear, &q, &t, &t, &[]);
                }
                (t, count > 0 && clip != 0)
            }
            FilterOp::Tile { input } => {
                // The tile is the region of the input node, and the input is read as it is.
                let tile = match input {
                    FilterInput::Node(j) => device_rect(self.width, self.height, self.regions.get(usize::from(*j)).copied().flatten()),
                    _ => (0, 0, self.width as usize, self.height as usize),
                };
                let t = self.input(*input, results);
                p.op = OP_TILE;
                p.tile = [tile.0 as i32, tile.1 as i32, tile.2 as i32, tile.3 as i32];
                p.want_lin = u32::from(t.linear());
                p.flags = Self::flags_of(&t, &t, clip);
                let space = t.linear();
                (self.pass(space, &p, &t, &t, &[]), true)
            }
            FilterOp::ConvolveMatrix { input, columns, rows, kernel, divisor, bias, target_x, target_y, edge, preserve_alpha } => {
                let t = self.input(*input, results);
                let t = self.in_space(t, linear);
                if rect.2 == rect.0 || rect.3 == rect.1 {
                    return (t, false);
                }
                let kernel: Vec<f32> = kernel.iter().map(|v| *v as f32).collect();
                p.op = OP_CONVOLVE;
                p.i0 = [i32::from(*columns), i32::from(*rows), i32::from(*target_x), i32::from(*target_y)];
                p.i1 = [
                    match edge {
                        ConvolveEdge::None => 0,
                        ConvolveEdge::Duplicate => 1,
                        ConvolveEdge::Wrap => 2,
                    },
                    i32::from(*preserve_alpha),
                    0,
                    0,
                ];
                p.f[0] = [*divisor as f32, *bias as f32, 0.0, 0.0];
                p.flags = Self::flags_of(&t, &t, clip);
                (self.pass(linear, &p, &t, &t, &kernel), true)
            }
            FilterOp::DisplacementMap { input, map, scale_x, scale_y, x, y } => {
                let (src_tex, map_tex) = (self.input(*input, results), self.input(*map, results));
                p.op = OP_DISPLACE;
                p.f[0] = [*scale_x as f32, *scale_y as f32, 0.0, 0.0];
                p.i0 = [x.index() as i32, y.index() as i32, 0, 0];
                p.flags = Self::flags_of(&src_tex, &map_tex, clip);
                let space = src_tex.linear();
                (self.pass(space, &p, &src_tex, &map_tex, &[]), true)
            }
            FilterOp::Turbulence { fractal, base_x, base_y, octaves, seed, stitch, origin } => {
                // The tile of stitched noise is the whole region, also where it leaves the buffer.
                let tile = stitch.then(|| node.region.map_or((0, 0, i64::from(self.width), i64::from(self.height)), covered_pixels));
                let octaves = (*octaves).min(MAX_OCTAVES);
                let (data, frequency, stitched) = noise_tables(*seed, usize::from(octaves), (*base_x, *base_y), *origin, tile);
                p.op = OP_NOISE;
                p.f[0] = [frequency.0 as f32, frequency.1 as f32, origin.0 as f32, origin.1 as f32];
                p.i0 = [i32::from(octaves), i32::from(*fractal), i32::from(stitched), 0];
                (self.pass(linear, &p, &src, &src, &data), true)
            }
            FilterOp::Lighting { input, reflection, surface_scale, light, color, scale, origin } => {
                // Only the alpha is read, which no color space changes.
                let t = self.input(*input, results);
                if scale.0 == 0.0 || scale.1 == 0.0 {
                    p.op = OP_FLOOD;
                    return (self.pass(linear, &p, &src, &src, &[]), true);
                }
                p.op = OP_LIGHT;
                light_params(&mut p, reflection, light, *surface_scale, *color, *scale, *origin, linear);
                (self.pass(linear, &p, &t, &t, &[]), true)
            }
        }
    }
}

// ---- noise tables -----------------------------------------------------------

const MAX_OCTAVES: u8 = 24;
const LATTICE: usize = 256;
const PERLIN_N: f64 = 4096.0;
const RAND_M: i64 = 2_147_483_647;
const RAND_A: i64 = 16_807;
const RAND_Q: i64 = 127_773;
const RAND_R: i64 = 2_836;

fn setup_seed(seed: i64) -> i64 {
    let seed = if seed <= 0 { -(seed % (RAND_M - 1)) + 1 } else { seed };
    seed.min(RAND_M - 1)
}

fn random(seed: i64) -> i64 {
    let result = RAND_A * (seed % RAND_Q) - RAND_R * (seed / RAND_Q);
    if result <= 0 {
        result + RAND_M
    } else {
        result
    }
}

/// The selector and the gradients of the reference code for a seed, as the
/// shader reads them: 256 selector entries as bits, then 256 gradients of the
/// x components of the four channels and then their y components.
fn lattice(seed: i32) -> Vec<f32> {
    let mut state = setup_seed(i64::from(seed));
    let mut next = || {
        state = random(state);
        state
    };
    let mut component = || ((next() % (2 * LATTICE as i64)) - LATTICE as i64) as f64 / LATTICE as f64;
    let mut gradients = vec![[0.0f32; 8]; LATTICE];
    for channel in 0..4 {
        for gradient in &mut gradients {
            let (x, y) = (component(), component());
            let length = (x * x + y * y).sqrt();
            let (x, y) = if length > 0.0 { (x / length, y / length) } else { (x, y) };
            gradient[channel] = x as f32;
            gradient[channel + 4] = y as f32;
        }
    }
    let mut selector: Vec<u8> = (0..=255u8).collect();
    for i in (1..LATTICE).rev() {
        let j = (next() % LATTICE as i64) as usize;
        selector.swap(i, j);
    }
    let mut out: Vec<f32> = selector.iter().map(|s| f32::from_bits(u32::from(*s))).collect();
    out.extend(gradients.iter().flatten());
    out
}

#[derive(Clone, Copy)]
struct Stitch {
    width: i64,
    height: i64,
    wrap_x: i64,
    wrap_y: i64,
}

/// The frequency, next to the one given, that fits a whole number of cycles in `size`.
fn stitch_frequency(frequency: f64, size: f64) -> f64 {
    if frequency == 0.0 {
        return frequency;
    }
    let low = (size * frequency).floor() / size;
    let high = (size * frequency).ceil() / size;
    if frequency / low < high / frequency {
        low
    } else {
        high
    }
}

/// The lattice and the stitch values of every octave for the shader, the
/// frequencies after stitching, and whether the noise is stitched.
fn noise_tables(seed: i32, octaves: usize, frequency: (f64, f64), origin: (f64, f64), tile: Option<(i64, i64, i64, i64)>) -> (Vec<f32>, (f64, f64), bool) {
    let mut data = lattice(seed);
    let mut frequency = frequency;
    let mut stitched = false;
    let mut per_octave = vec![[0i32; 4]; MAX_OCTAVES as usize];
    if let Some((x0, y0, x1, y1)) = tile {
        let (w, h) = ((x1 - x0) as f64, (y1 - y0) as f64);
        if w > 0.0 && h > 0.0 {
            stitched = true;
            frequency = (stitch_frequency(frequency.0.abs(), w), stitch_frequency(frequency.1.abs(), h));
            let start_x = (x0 as f64 - origin.0) * frequency.0;
            let start_y = (y0 as f64 - origin.1) * frequency.1;
            let (width, height) = ((w * frequency.0 + 0.5) as i64, (h * frequency.1 + 0.5) as i64);
            let mut stitch = Stitch { width, height, wrap_x: (start_x + PERLIN_N + width as f64) as i64, wrap_y: (start_y + PERLIN_N + height as f64) as i64 };
            for slot in per_octave.iter_mut().take(octaves) {
                *slot = [stitch.width as i32, stitch.height as i32, stitch.wrap_x as i32, stitch.wrap_y as i32];
                stitch = Stitch {
                    width: stitch.width.wrapping_mul(2),
                    height: stitch.height.wrapping_mul(2),
                    wrap_x: stitch.wrap_x.wrapping_mul(2).wrapping_sub(PERLIN_N as i64),
                    wrap_y: stitch.wrap_y.wrapping_mul(2).wrapping_sub(PERLIN_N as i64),
                };
            }
        }
    }
    data.extend(per_octave.iter().flatten().map(|v| f32::from_bits(*v as u32)));
    (data, frequency, stitched)
}

/// The pixels a region touches, from the floor of its start to the ceil of its
/// end. Not cut to the buffer.
fn covered_pixels(region: FilterRegion) -> (i64, i64, i64, i64) {
    (region.x.floor() as i64, region.y.floor() as i64, (region.x + region.width).ceil() as i64, (region.y + region.height).ceil() as i64)
}

// ---- lighting ---------------------------------------------------------------

fn to_linear(c: f32) -> f32 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

/// The lighting of a node as the constants the shader reads.
#[allow(clippy::too_many_arguments)]
fn light_params(p: &mut Params, reflection: &Reflection, light: &LightSource, surface_scale: f64, color: Color, scale: (f64, f64), origin: (f64, f64), linear: bool) {
    match *reflection {
        Reflection::Diffuse { constant } => {
            p.i0[0] = 0;
            p.f[0][0] = constant as f32;
        }
        Reflection::Specular { constant, exponent } => {
            p.i0[0] = 1;
            p.f[0][0] = constant as f32;
            p.f[0][1] = exponent as f32;
        }
    }
    p.f[0][2] = surface_scale as f32;
    match *light {
        LightSource::Distant { azimuth, elevation } => {
            let (azimuth, elevation) = ((azimuth as f32).to_radians(), (elevation as f32).to_radians());
            p.i0[1] = 0;
            p.f[3] = [azimuth.cos() * elevation.cos(), azimuth.sin() * elevation.cos(), elevation.sin(), 0.0];
        }
        LightSource::Point { x, y, z } => {
            p.i0[1] = 1;
            p.f[4] = [x as f32, y as f32, z as f32, 0.0];
        }
        LightSource::Spot { x, y, z, at_x, at_y, at_z, focus, cone } => {
            let axis = [(at_x - x) as f32, (at_y - y) as f32, (at_z - z) as f32];
            let length = axis.iter().map(|v| v * v).sum::<f32>().sqrt();
            p.i0[1] = 2;
            p.i0[2] = i32::from(cone.is_some());
            p.f[4] = [x as f32, y as f32, z as f32, 0.0];
            // A light that points at itself has no direction and lights nothing.
            let d = if length == 0.0 { [0.0; 3] } else { axis.map(|v| v / length) };
            p.f[3] = [d[0], d[1], d[2], 0.0];
            p.f[0][3] = focus as f32;
            p.f[1][3] = cone.map_or(0.0, |angle| (angle as f32).to_radians().cos());
        }
    }
    let channel = |c: u8| {
        let c = f32::from(c) / 255.0;
        if linear {
            to_linear(c)
        } else {
            c
        }
    };
    p.f[1][0] = channel(color.r);
    p.f[1][1] = channel(color.g);
    p.f[1][2] = channel(color.b);
    // Each pixel is lit at its corner with the smallest coordinates in the layer.
    p.f[2] = [scale.0 as f32, scale.1 as f32, origin.0 as f32 - if scale.0 < 0.0 { 1.0 } else { 0.0 }, origin.1 as f32 - if scale.1 < 0.0 { 1.0 } else { 0.0 }];
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::GpuRenderer;
    use msx_render_core::{RenderTarget, Renderer};
    use msx_ast::{BlendMode, Canvas, Color, ColorChannel, Effect, Element, Layer, Paint, Rect, Scene, Style};

    const SIZE: u32 = 48;

    fn fill(color: Color) -> Style {
        Style { fill: Some(Paint::Color(color)), stroke: Some(Paint::None), stroke_width: Some(0.0), opacity: Some(1.0), ..Default::default() }
    }

    /// A red and a translucent blue rectangle on whole pixels, so there are hard edges and partial
    /// alpha and the two renderers draw the same source.
    fn content() -> Vec<Element> {
        vec![
            Element::Rect(Rect { x: 8.0, y: 8.0, width: 24.0, height: 20.0, rx: None, ry: None, id: None, transform: None, style: fill(Color::rgb(220, 40, 30)) }),
            Element::Rect(Rect { x: 22.0, y: 20.0, width: 18.0, height: 18.0, rx: None, ry: None, id: None, transform: None, style: fill(Color::rgba(30, 60, 220, 160)) }),
        ]
    }

    fn node(op: FilterOp, linear: bool) -> FilterNode {
        FilterNode { op, region: None, linear }
    }

    fn scene_with(graph: FilterGraph) -> Scene {
        let mut layer = Layer::new(content());
        layer.effects = vec![Effect::Graph(graph)];
        let mut scene = Scene::new(Canvas::new(SIZE as f64, SIZE as f64, Color::rgb(235, 235, 235)));
        scene.elements.push(Element::Layer(layer));
        scene
    }

    /// How far the GPU picture is from the CPU one.
    struct Diff {
        worst: u8,
        mean: f64,
        at: (u32, u32),
        gpu: [u8; 4],
        cpu: [u8; 4],
    }

    /// Largest and mean channel difference between the GPU and the CPU picture.
    fn compare(graph: FilterGraph) -> Option<Diff> {
        let Ok(renderer) = GpuRenderer::new() else {
            eprintln!("skipping: no GPU adapter available in this environment");
            return None;
        };
        let scene = scene_with(graph);
        let mut gpu = RenderTarget::new(SIZE, SIZE);
        renderer.render(&scene, &mut gpu);
        let cpu = msx_render_cpu::render_to_pixmap(&scene);
        let (mut worst, mut at, mut sum, mut pair) = (0u8, (0, 0), 0u64, ([0u8; 4], [0u8; 4]));
        for y in 0..SIZE {
            for x in 0..SIZE {
                let g = gpu.get_pixel(x, y);
                let c = cpu.pixels()[(y * SIZE + x) as usize];
                let c = [c.red(), c.green(), c.blue(), c.alpha()];
                for k in 0..4 {
                    let d = g[k].abs_diff(c[k]);
                    sum += u64::from(d);
                    if d > worst {
                        worst = d;
                        at = (x, y);
                        pair = (g, c);
                    }
                }
            }
        }
        Some(Diff { worst, mean: sum as f64 / f64::from(SIZE * SIZE * 4), at, gpu: pair.0, cpu: pair.1 })
    }

    fn check(name: &str, graph: FilterGraph, max: u8, mean: f64) {
        let Some(d) = compare(graph) else { return };
        assert!(d.worst <= max && d.mean <= mean, "{name}: worst {} at {:?} gpu {:?} cpu {:?}, mean {:.3} (limits {max}, {mean})", d.worst, d.at, d.gpu, d.cpu, d.mean);
    }

    fn one(op: FilterOp, linear: bool) -> FilterGraph {
        FilterGraph { nodes: vec![node(op, linear)] }
    }

    fn with_flood(op: FilterOp, linear: bool) -> FilterGraph {
        let flood = FilterNode::new(FilterOp::Flood { color: Color::rgba(40, 200, 90, 180) });
        FilterGraph { nodes: vec![flood, node(op, linear)] }
    }

    #[test]
    fn flood_and_offset_match_the_cpu() {
        let region = FilterRegion { x: 6.0, y: 6.0, width: 20.0, height: 18.0 };
        let flood = FilterNode { op: FilterOp::Flood { color: Color::rgba(10, 200, 40, 200) }, region: Some(region), linear: false };
        check("flood with a region", FilterGraph { nodes: vec![flood] }, 3, 0.2);
        for linear in [false, true] {
            check("offset", one(FilterOp::Offset { input: FilterInput::SourceGraphic, dx: 5.4, dy: -3.9 }, linear), 3, 0.2);
        }
    }

    #[test]
    fn color_matrix_and_component_transfer_match_the_cpu() {
        let sepia = [0.393, 0.769, 0.189, 0.0, 0.0, 0.349, 0.686, 0.168, 0.0, 0.0, 0.272, 0.534, 0.131, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0];
        let fade = [1.0, 0.0, 0.0, 0.0, 0.1, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.7, 0.0];
        for linear in [false, true] {
            check("sepia", one(FilterOp::ColorMatrix { input: FilterInput::SourceGraphic, values: sepia }, linear), 4, 0.3);
            check("fade", one(FilterOp::ColorMatrix { input: FilterInput::SourceGraphic, values: fade }, linear), 4, 0.3);
        }
        let funcs = [
            TransferFn::Table(vec![0.0, 0.8, 0.3, 1.0]),
            TransferFn::Discrete(vec![0.1, 0.5, 0.9]),
            TransferFn::Linear { slope: 0.7, intercept: 0.2 },
            TransferFn::Gamma { amplitude: 1.0, exponent: 0.8, offset: 0.0 },
        ];
        for linear in [false, true] {
            check("transfer", one(FilterOp::ComponentTransfer { input: FilterInput::SourceGraphic, funcs: funcs.clone() }, linear), 4, 0.3);
        }
    }

    #[test]
    fn composite_blend_and_merge_match_the_cpu() {
        let ops = [
            CompositeOp::Over,
            CompositeOp::In,
            CompositeOp::Out,
            CompositeOp::Atop,
            CompositeOp::Xor,
            CompositeOp::Arithmetic { k1: 0.3, k2: 0.6, k3: 0.4, k4: 0.0 },
        ];
        for op in ops {
            for linear in [false, true] {
                check("composite", with_flood(FilterOp::Composite { a: FilterInput::SourceGraphic, b: FilterInput::Node(0), op }, linear), 4, 0.3);
            }
        }
        for mode in [BlendMode::Normal, BlendMode::Multiply, BlendMode::Screen, BlendMode::Overlay, BlendMode::Difference] {
            check("blend", with_flood(FilterOp::Blend { a: FilterInput::SourceGraphic, b: FilterInput::Node(0), mode }, true), 6, 0.4);
        }
        check("merge", with_flood(FilterOp::Merge { inputs: vec![FilterInput::Node(0), FilterInput::SourceGraphic] }, true), 4, 0.3);
    }

    #[test]
    fn blur_matches_the_cpu_closely_and_the_window_operations_exactly() {
        for linear in [false, true] {
            check("blur", one(FilterOp::Blur { input: FilterInput::SourceGraphic, rx: 2.0, ry: 2.0 }, linear), 40, 3.0);
            check("blur x only", one(FilterOp::Blur { input: FilterInput::SourceGraphic, rx: 3.0, ry: 0.0 }, linear), 40, 3.0);
        }
        for dilate in [false, true] {
            check("morphology", one(FilterOp::Morphology { input: FilterInput::SourceGraphic, dilate, rx: 2.0, ry: 1.0 }, true), 4, 0.3);
        }
    }

    #[test]
    fn tile_convolve_and_displacement_match_the_cpu() {
        let region = FilterRegion { x: 6.0, y: 6.0, width: 14.0, height: 12.0 };
        let cut = FilterNode { op: FilterOp::Offset { input: FilterInput::SourceGraphic, dx: 0.0, dy: 0.0 }, region: Some(region), linear: false };
        let tile = node(FilterOp::Tile { input: FilterInput::Node(0) }, false);
        check("tile", FilterGraph { nodes: vec![cut, tile] }, 4, 0.3);

        // A box blur has a gain of one, so it shows the filter and not the layer: the two
        // renderers draw the layer within one level of each other. The sharpening kernel
        // multiplies that level by up to nine, and more in dark linear values.
        let box_blur = (vec![1.0; 9], 9.0, 2, 0.1);
        let sharpen = (vec![0.0, -1.0, 0.0, -1.0, 5.0, -1.0, 0.0, -1.0, 0.0], 1.0, 26, 0.2);
        for edge in [ConvolveEdge::None, ConvolveEdge::Duplicate, ConvolveEdge::Wrap] {
            for (preserve_alpha, linear) in [(false, false), (true, false), (false, true), (true, true)] {
                for (name, (kernel, divisor, max, mean)) in [("box", box_blur.clone()), ("sharpen", sharpen.clone())] {
                    let op = FilterOp::ConvolveMatrix { input: FilterInput::SourceGraphic, columns: 3, rows: 3, kernel, divisor, bias: 0.0, target_x: 1, target_y: 1, edge, preserve_alpha };
                    check(&format!("convolve {name} {edge:?} alpha kept {preserve_alpha} linear {linear}"), one(op, linear), max, mean);
                }
            }
        }

        let flood = FilterNode::new(FilterOp::Flood { color: Color::rgba(200, 40, 220, 255) });
        let map = FilterNode::new(FilterOp::Offset { input: FilterInput::SourceGraphic, dx: 3.0, dy: 2.0 });
        let displace = node(FilterOp::DisplacementMap { input: FilterInput::SourceGraphic, map: FilterInput::Node(1), scale_x: 9.0, scale_y: -7.0, x: ColorChannel::R, y: ColorChannel::A }, true);
        check("displacement", FilterGraph { nodes: vec![flood, map, displace] }, 6, 0.4);
    }

    #[test]
    fn turbulence_matches_the_cpu() {
        for (fractal, octaves, seed, linear) in [(false, 1, 3, false), (true, 2, 7, false), (false, 3, 11, true), (true, 4, 5, true)] {
            let op = FilterOp::Turbulence { fractal, base_x: 0.06, base_y: 0.09, octaves, seed, stitch: false, origin: (0.0, 0.0) };
            check(&format!("turbulence fractal {fractal} octaves {octaves} seed {seed} linear {linear}"), one(op, linear), 3, 0.2);
        }
        let region = FilterRegion { x: 5.0, y: 4.0, width: 30.0, height: 26.0 };
        let stitched = FilterNode { op: FilterOp::Turbulence { fractal: false, base_x: 0.083, base_y: 0.071, octaves: 2, seed: 4, stitch: true, origin: (0.0, 0.0) }, region: Some(region), linear: false };
        check("stitched turbulence in a region", FilterGraph { nodes: vec![stitched] }, 3, 0.2);
        let moved = FilterOp::Turbulence { fractal: true, base_x: 0.05, base_y: 0.05, octaves: 2, seed: 9, stitch: false, origin: (-7.0, 3.5) };
        check("turbulence with an origin", one(moved, false), 3, 0.2);
        let seeded_zero = FilterOp::Turbulence { fractal: true, base_x: 0.1, base_y: 0.1, octaves: 1, seed: 0, stitch: false, origin: (0.0, 0.0) };
        check("turbulence with seed zero", one(seeded_zero, false), 3, 0.2);
    }

    #[test]
    fn lighting_matches_the_cpu() {
        let white = Color::rgb(255, 255, 255);
        let amber = Color::rgb(255, 190, 60);
        let diffuse = Reflection::Diffuse { constant: 1.0 };
        let specular = Reflection::Specular { constant: 1.2, exponent: 12.0 };
        let lights = [
            ("distant", LightSource::Distant { azimuth: 35.0, elevation: 40.0 }),
            ("point", LightSource::Point { x: 14.0, y: 10.0, z: 18.0 }),
            ("spot", LightSource::Spot { x: 10.0, y: 6.0, z: 30.0, at_x: 26.0, at_y: 26.0, at_z: 0.0, focus: 2.0, cone: None }),
            ("spot with a cone", LightSource::Spot { x: 10.0, y: 6.0, z: 30.0, at_x: 26.0, at_y: 26.0, at_z: 0.0, focus: 1.0, cone: Some(28.0) }),
        ];
        for (name, light) in lights {
            for (model, reflection) in [("diffuse", diffuse), ("specular", specular)] {
                for linear in [false, true] {
                    let op = FilterOp::Lighting { input: FilterInput::SourceGraphic, reflection, surface_scale: 3.0, light, color: if linear { amber } else { white }, scale: (1.0, 1.0), origin: (0.0, 0.0) };
                    check(&format!("{model} {name} light, linear {linear}"), one(op, linear), 4, 0.3);
                }
            }
        }
        let op = FilterOp::Lighting { input: FilterInput::SourceGraphic, reflection: specular, surface_scale: 2.0, light: LightSource::Point { x: 20.0, y: 12.0, z: 15.0 }, color: white, scale: (-1.5, 2.0), origin: (4.0, -3.0) };
        check("lighting with a flipped scale", one(op, false), 4, 0.3);
        let region = FilterRegion { x: 6.0, y: 5.0, width: 28.0, height: 24.0 };
        let cut = FilterNode { op: FilterOp::Lighting { input: FilterInput::SourceGraphic, reflection: diffuse, surface_scale: 4.0, light: LightSource::Distant { azimuth: 200.0, elevation: 55.0 }, color: white, scale: (1.0, 1.0), origin: (0.0, 0.0) }, region: Some(region), linear: false };
        check("lighting in a region", FilterGraph { nodes: vec![cut] }, 4, 0.3);
        let spot_at_itself = FilterOp::Lighting { input: FilterInput::SourceGraphic, reflection: diffuse, surface_scale: 2.0, light: LightSource::Spot { x: 8.0, y: 8.0, z: 8.0, at_x: 8.0, at_y: 8.0, at_z: 8.0, focus: 1.0, cone: None }, color: white, scale: (1.0, 1.0), origin: (0.0, 0.0) };
        check("a spot that points at itself", one(spot_at_itself, false), 4, 0.3);
    }
}

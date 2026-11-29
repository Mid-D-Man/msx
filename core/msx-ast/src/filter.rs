// core/msx-ast/src/filter.rs
//! The filter graph of `Effect::Graph`: a list of primitives where each reads
//! the layer pixels, or the result of an earlier primitive.
//!
//! NOTICE: see docs/guide/layers.md, section "Filter graph". A graph is the
//! form of an SVG `<filter>` that a chain of single input effects cannot say:
//! `feFlood`, `feComposite`, `feMerge`, `feBlend`, `feComponentTransfer`,
//! `feMorphology`, `feTile`, `feConvolveMatrix`, `feTurbulence`,
//! `feDisplacementMap`, `feDiffuseLighting`, `feSpecularLighting`, named results
//! and primitive regions. Wire version 3.
//!
//! The result of the graph is the result of its last node. A node can only
//! read nodes before it, so a graph has no cycles and is evaluated in order.

use crate::{BlendMode, Color, Matrix2D, Point};

/// Most nodes a graph can hold. A file with more is refused when it is read.
pub const MAX_FILTER_NODES: usize = 256;
/// Most entries in a `Table` or `Discrete` transfer function.
pub const MAX_TRANSFER_VALUES: usize = 1024;
/// Most inputs of a `Merge`.
pub const MAX_MERGE_INPUTS: usize = 64;
/// Most values in the kernel of a `ConvolveMatrix`, which is `columns * rows`.
pub const MAX_KERNEL_VALUES: usize = 1024;

/// Where a primitive reads from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FilterInput {
    /// The pixels of the layer, before any effect.
    SourceGraphic,
    /// The alpha of the layer with the color set to black.
    SourceAlpha,
    /// The result of an earlier node, by index.
    Node(u16),
}

impl FilterInput {
    /// The name used in `.msx` source: `source`, `alpha`, or the index.
    pub fn source_name(self) -> String {
        match self {
            FilterInput::SourceGraphic => "source".to_string(),
            FilterInput::SourceAlpha => "alpha".to_string(),
            FilterInput::Node(i) => i.to_string(),
        }
    }

    /// The inverse of `source_name`.
    pub fn from_source_name(s: &str) -> Option<FilterInput> {
        match s.trim() {
            "source" => Some(FilterInput::SourceGraphic),
            "alpha" => Some(FilterInput::SourceAlpha),
            n => n.parse::<u16>().ok().map(FilterInput::Node),
        }
    }
}

/// How `feComposite` combines two inputs. `a` is `in` and `b` is `in2`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum CompositeOp {
    /// `a` over `b`.
    Over,
    /// The part of `a` that is inside `b`.
    In,
    /// The part of `a` that is outside `b`.
    Out,
    /// `a` where `b` is, and `b` elsewhere.
    Atop,
    /// `a` and `b` where the other is not.
    Xor,
    /// `k1 a b + k2 a + k3 b + k4` on every premultiplied channel, held to 0 to 1.
    Arithmetic { k1: f64, k2: f64, k3: f64, k4: f64 },
}

impl CompositeOp {
    pub fn source_name(self) -> &'static str {
        match self {
            CompositeOp::Over => "over",
            CompositeOp::In => "in",
            CompositeOp::Out => "out",
            CompositeOp::Atop => "atop",
            CompositeOp::Xor => "xor",
            CompositeOp::Arithmetic { .. } => "arithmetic",
        }
    }
}

/// What `feConvolveMatrix` reads for a pixel outside the region it works on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConvolveEdge {
    /// The nearest pixel inside the region.
    Duplicate,
    /// The region repeated in every direction.
    Wrap,
    /// Transparent black.
    None,
}

impl ConvolveEdge {
    pub fn source_name(self) -> &'static str {
        match self {
            ConvolveEdge::Duplicate => "duplicate",
            ConvolveEdge::Wrap => "wrap",
            ConvolveEdge::None => "none",
        }
    }

    /// The inverse of `source_name`.
    pub fn from_source_name(s: &str) -> Option<ConvolveEdge> {
        match s.trim() {
            "duplicate" => Some(ConvolveEdge::Duplicate),
            "wrap" => Some(ConvolveEdge::Wrap),
            "none" => Some(ConvolveEdge::None),
            _ => Option::None,
        }
    }
}

/// A color channel, the one `feDisplacementMap` reads for an axis.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ColorChannel {
    R,
    G,
    B,
    A,
}

impl ColorChannel {
    /// The name used in `.msx` source: `r`, `g`, `b` or `a`.
    pub fn source_name(self) -> &'static str {
        match self {
            ColorChannel::R => "r",
            ColorChannel::G => "g",
            ColorChannel::B => "b",
            ColorChannel::A => "a",
        }
    }

    /// The inverse of `source_name`, in either case.
    pub fn from_source_name(s: &str) -> Option<ColorChannel> {
        match s.trim().to_ascii_lowercase().as_str() {
            "r" => Some(ColorChannel::R),
            "g" => Some(ColorChannel::G),
            "b" => Some(ColorChannel::B),
            "a" => Some(ColorChannel::A),
            _ => Option::None,
        }
    }

    /// The channel as a number from 0 (red) to 3 (alpha).
    pub fn index(self) -> usize {
        self as usize
    }
}

/// The light of a lighting primitive, in the units of the layer. Angles are in
/// degrees.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum LightSource {
    /// A light infinitely far away, from the direction `azimuth` in the plane
    /// of the layer and `elevation` above it.
    Distant { azimuth: f64, elevation: f64 },
    Point { x: f64, y: f64, z: f64 },
    /// A positional light that points at `(at_x, at_y, at_z)`. `focus` is the
    /// exponent that narrows the beam and `cone` the half angle outside of which
    /// nothing is lit.
    Spot { x: f64, y: f64, z: f64, at_x: f64, at_y: f64, at_z: f64, focus: f64, cone: Option<f64> },
}

/// How a lighting primitive reflects the light.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Reflection {
    /// `feDiffuseLighting`: opaque.
    Diffuse { constant: f64 },
    /// `feSpecularLighting`: the alpha is the largest of the three colors.
    Specular { constant: f64, exponent: f64 },
}

/// One channel of `feComponentTransfer`, on straight values in 0 to 1.
#[derive(Debug, Clone, PartialEq)]
pub enum TransferFn {
    Identity,
    /// Linear interpolation between the values, evenly spaced.
    Table(Vec<f64>),
    /// A staircase with one step per value.
    Discrete(Vec<f64>),
    /// `slope * c + intercept`.
    Linear { slope: f64, intercept: f64 },
    /// `amplitude * c ^ exponent + offset`.
    Gamma { amplitude: f64, exponent: f64, offset: f64 },
}

impl TransferFn {
    /// The value for the channel value `c` in 0 to 1, held to 0 to 1.
    pub fn apply(&self, c: f64) -> f64 {
        let v = match self {
            TransferFn::Identity => c,
            TransferFn::Table(t) if t.is_empty() => c,
            TransferFn::Table(t) => {
                let n = t.len() - 1;
                if n == 0 {
                    t[0]
                } else {
                    let k = ((c * n as f64).floor() as usize).min(n - 1);
                    let (v0, v1) = (t[k], t[k + 1]);
                    v0 + (c - k as f64 / n as f64) * n as f64 * (v1 - v0)
                }
            }
            TransferFn::Discrete(t) if t.is_empty() => c,
            TransferFn::Discrete(t) => {
                let n = t.len();
                t[((c * n as f64).floor() as usize).min(n - 1)]
            }
            TransferFn::Linear { slope, intercept } => slope * c + intercept,
            TransferFn::Gamma { amplitude, exponent, offset } => amplitude * c.powf(*exponent) + offset,
        };
        v.clamp(0.0, 1.0)
    }

    pub fn source_name(&self) -> &'static str {
        match self {
            TransferFn::Identity => "identity",
            TransferFn::Table(_) => "table",
            TransferFn::Discrete(_) => "discrete",
            TransferFn::Linear { .. } => "linear",
            TransferFn::Gamma { .. } => "gamma",
        }
    }
}

/// What a node does.
#[derive(Debug, Clone, PartialEq)]
pub enum FilterOp {
    /// Fills the region with a color. The alpha of the color is the flood opacity.
    Flood { color: Color },
    Composite { a: FilterInput, b: FilterInput, op: CompositeOp },
    /// The inputs painted over each other, the first at the bottom.
    Merge { inputs: Vec<FilterInput> },
    /// `a` drawn over `b` with a blend mode.
    Blend { a: FilterInput, b: FilterInput, mode: BlendMode },
    /// Moves the input by whole pixels (the amount is cut toward zero).
    Offset { input: FilterInput, dx: f64, dy: f64 },
    /// Gaussian blur with a standard deviation per axis.
    Blur { input: FilterInput, rx: f64, ry: f64 },
    /// A 4x5 matrix, row major, as in `Effect::ColorMatrix`.
    ColorMatrix { input: FilterInput, values: [f64; 20] },
    /// One function each for red, green, blue and alpha.
    ComponentTransfer { input: FilterInput, funcs: [TransferFn; 4] },
    /// `feMorphology`: every pixel takes the smallest (erode) or the largest
    /// (dilate) value of each premultiplied channel in a window of the input,
    /// `2 * ceil(r)` pixels wide and high from `r` before the pixel to `r - 1`
    /// after it. A radius of zero or less leaves its axis alone. The window
    /// stops at the edge of the region, and what is beyond it counts for nothing.
    Morphology { input: FilterInput, dilate: bool, rx: f64, ry: f64 },
    /// `feTile`: the region of the input node, repeated over the whole layer.
    /// An input without a region is the whole layer, which tiles to itself.
    Tile { input: FilterInput },
    /// `feConvolveMatrix` on a kernel of `columns` by `rows` values, row major.
    /// Each output channel is the sum of the kernel (turned half a turn, as in a
    /// convolution) times the neighbors, divided by `divisor` plus `bias`.
    /// `target_x` and `target_y` are the kernel cell that sits on the pixel.
    /// With `preserve_alpha` the alpha is kept and the colors are convolved
    /// on straight values.
    ConvolveMatrix {
        input: FilterInput,
        columns: u16,
        rows: u16,
        kernel: Vec<f64>,
        divisor: f64,
        bias: f64,
        target_x: u16,
        target_y: u16,
        edge: ConvolveEdge,
        preserve_alpha: bool,
    },
    /// `feTurbulence`: Perlin noise of the SVG reference code, in the four
    /// channels. `fractal` sums the octaves (`fractalNoise`) instead of their
    /// absolute values. The frequencies are cycles per unit of the layer. With
    /// `stitch` the noise tiles over the region of the node. `origin` is where
    /// the layer origin lies in pixels, `(0, 0)` in a stored graph. `scaled`
    /// turns the frequencies into cycles per pixel and sets it.
    Turbulence { fractal: bool, base_x: f64, base_y: f64, octaves: u8, seed: i32, stitch: bool, origin: (f64, f64) },
    /// `feDisplacementMap`: each pixel of `input` is read from the place that
    /// the channel `x` and `y` of `map` (on straight values) point to, up to
    /// half of `scale_x` and `scale_y` away. A place outside the buffer reads
    /// as transparent. The map is read in the space of the node and the result
    /// keeps the space of `input`.
    DisplacementMap { input: FilterInput, map: FilterInput, scale_x: f64, scale_y: f64, x: ColorChannel, y: ColorChannel },
    /// `feDiffuseLighting` and `feSpecularLighting`: the alpha of `input` is a
    /// surface that is `surface_scale` units high where it is opaque, lit by
    /// `light` in `color` (read in the space of the node). `scale` is the
    /// pixels per unit of the layer on each axis, negative where the layer is
    /// flipped, and `origin` where the layer origin lies in pixels. They are
    /// `(1, 1)` and `(0, 0)` in a stored graph, and `scaled` sets them.
    Lighting { input: FilterInput, reflection: Reflection, surface_scale: f64, light: LightSource, color: Color, scale: (f64, f64), origin: (f64, f64) },
}

impl FilterOp {
    /// Every input the op reads.
    pub fn inputs(&self) -> Vec<FilterInput> {
        match self {
            FilterOp::Flood { .. } | FilterOp::Turbulence { .. } => Vec::new(),
            FilterOp::Lighting { input, .. } => vec![*input],
            FilterOp::Composite { a, b, .. } | FilterOp::Blend { a, b, .. } => vec![*a, *b],
            FilterOp::DisplacementMap { input, map, .. } => vec![*input, *map],
            FilterOp::Merge { inputs } => inputs.clone(),
            FilterOp::Offset { input, .. }
            | FilterOp::Blur { input, .. }
            | FilterOp::ColorMatrix { input, .. }
            | FilterOp::ComponentTransfer { input, .. }
            | FilterOp::Morphology { input, .. }
            | FilterOp::Tile { input }
            | FilterOp::ConvolveMatrix { input, .. } => vec![*input],
        }
    }

    pub fn source_name(&self) -> &'static str {
        match self {
            FilterOp::Flood { .. } => "flood",
            FilterOp::Composite { .. } => "composite",
            FilterOp::Merge { .. } => "merge",
            FilterOp::Blend { .. } => "blend",
            FilterOp::Offset { .. } => "offset",
            FilterOp::Blur { .. } => "blur",
            FilterOp::ColorMatrix { .. } => "color_matrix",
            FilterOp::ComponentTransfer { .. } => "component_transfer",
            FilterOp::Morphology { .. } => "morphology",
            FilterOp::Tile { .. } => "tile",
            FilterOp::ConvolveMatrix { .. } => "convolve_matrix",
            FilterOp::Turbulence { .. } => "turbulence",
            FilterOp::DisplacementMap { .. } => "displacement_map",
            FilterOp::Lighting { .. } => "lighting",
        }
    }
}

/// The rectangle a node paints in, in the units of the layer. Outside it the
/// result of the node is transparent.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FilterRegion {
    pub x: f64,
    pub y: f64,
    pub width: f64,
    pub height: f64,
}

impl FilterRegion {
    /// The box that holds this region after `m`, which is the region itself for
    /// a scale or a translation.
    pub fn transformed(&self, m: &Matrix2D) -> FilterRegion {
        let corners = [
            (self.x, self.y),
            (self.x + self.width, self.y),
            (self.x, self.y + self.height),
            (self.x + self.width, self.y + self.height),
        ]
        .map(|(x, y)| m.transform_point(Point { x, y }));
        let min_x = corners.iter().map(|p| p.x).fold(f64::INFINITY, f64::min);
        let max_x = corners.iter().map(|p| p.x).fold(f64::NEG_INFINITY, f64::max);
        let min_y = corners.iter().map(|p| p.y).fold(f64::INFINITY, f64::min);
        let max_y = corners.iter().map(|p| p.y).fold(f64::NEG_INFINITY, f64::max);
        FilterRegion { x: min_x, y: min_y, width: max_x - min_x, height: max_y - min_y }
    }
}

/// One primitive of the graph.
#[derive(Debug, Clone, PartialEq)]
pub struct FilterNode {
    pub op: FilterOp,
    /// `None` is the whole layer. A node paints nothing outside its region.
    pub region: Option<FilterRegion>,
    /// Whether the node works on linear light instead of sRGB values, which
    /// is what `color-interpolation-filters` sets. `Flood` and `Offset` keep
    /// the space of what they read, so the flag does nothing for them.
    pub linear: bool,
}

impl FilterNode {
    pub fn new(op: FilterOp) -> Self {
        FilterNode { op, region: None, linear: false }
    }
}

/// A filter graph. The result is the last node.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct FilterGraph {
    pub nodes: Vec<FilterNode>,
}

impl FilterGraph {
    /// Checks what the readers rely on: at most `MAX_FILTER_NODES` nodes, every
    /// node input an earlier node, finite numbers, regions with an area, and
    /// the list sizes of merges and transfer tables within their limits.
    pub fn validate(&self) -> Result<(), String> {
        if self.nodes.len() > MAX_FILTER_NODES {
            return Err(format!("a filter graph has at most {MAX_FILTER_NODES} nodes, found {}", self.nodes.len()));
        }
        for (i, node) in self.nodes.iter().enumerate() {
            for input in node.op.inputs() {
                if let FilterInput::Node(j) = input {
                    if usize::from(j) >= i {
                        return Err(format!("filter node {i} reads node {j}, which is not before it"));
                    }
                }
            }
            if let Some(r) = node.region {
                if ![r.x, r.y, r.width, r.height].iter().all(|v| v.is_finite()) || r.width <= 0.0 || r.height <= 0.0 {
                    return Err(format!("filter node {i} has a region without a finite area"));
                }
            }
            let finite = |vs: &[f64]| vs.iter().all(|v| v.is_finite());
            let ok = match &node.op {
                FilterOp::Flood { .. } => true,
                FilterOp::Composite { op: CompositeOp::Arithmetic { k1, k2, k3, k4 }, .. } => finite(&[*k1, *k2, *k3, *k4]),
                FilterOp::Composite { .. } | FilterOp::Blend { .. } => true,
                FilterOp::Merge { inputs } => inputs.len() <= MAX_MERGE_INPUTS,
                FilterOp::Offset { dx, dy, .. } => finite(&[*dx, *dy]),
                FilterOp::Blur { rx, ry, .. } => finite(&[*rx, *ry]),
                FilterOp::ColorMatrix { values, .. } => finite(values),
                FilterOp::Morphology { rx, ry, .. } => finite(&[*rx, *ry]) && *rx >= 0.0 && *ry >= 0.0,
                FilterOp::Tile { .. } => true,
                FilterOp::Turbulence { base_x, base_y, origin, .. } => finite(&[*base_x, *base_y, origin.0, origin.1]) && *base_x >= 0.0 && *base_y >= 0.0,
                FilterOp::DisplacementMap { scale_x, scale_y, .. } => finite(&[*scale_x, *scale_y]),
                FilterOp::Lighting { reflection, surface_scale, light, scale, origin, .. } => {
                    let reflection_ok = match reflection {
                        Reflection::Diffuse { constant } => finite(&[*constant]),
                        Reflection::Specular { constant, exponent } => finite(&[*constant, *exponent]),
                    };
                    let light_ok = match light {
                        LightSource::Distant { azimuth, elevation } => finite(&[*azimuth, *elevation]),
                        LightSource::Point { x, y, z } => finite(&[*x, *y, *z]),
                        LightSource::Spot { x, y, z, at_x, at_y, at_z, focus, cone } => finite(&[*x, *y, *z, *at_x, *at_y, *at_z, *focus]) && cone.is_none_or(|c| c.is_finite()),
                    };
                    reflection_ok && light_ok && finite(&[*surface_scale, scale.0, scale.1, origin.0, origin.1])
                }
                FilterOp::ConvolveMatrix { columns, rows, kernel, divisor, bias, target_x, target_y, .. } => {
                    *columns >= 1
                        && *rows >= 1
                        && usize::from(*columns) * usize::from(*rows) <= MAX_KERNEL_VALUES
                        && kernel.len() == usize::from(*columns) * usize::from(*rows)
                        && finite(kernel)
                        && finite(&[*divisor, *bias])
                        && *divisor != 0.0
                        && target_x < columns
                        && target_y < rows
                }
                FilterOp::ComponentTransfer { funcs, .. } => funcs.iter().all(|f| match f {
                    TransferFn::Identity => true,
                    TransferFn::Table(t) | TransferFn::Discrete(t) => t.len() <= MAX_TRANSFER_VALUES && finite(t),
                    TransferFn::Linear { slope, intercept } => finite(&[*slope, *intercept]),
                    TransferFn::Gamma { amplitude, exponent, offset } => finite(&[*amplitude, *exponent, *offset]),
                }),
            };
            if !ok {
                return Err(format!("filter node {i} ({}) has a value that is not finite, a list that is too long, or a size that does not fit", node.op.source_name()));
            }
        }
        Ok(())
    }

    /// The graph as the renderer sees it under `m`: blur amounts, offsets and
    /// regions follow the matrix the way the other effects do.
    pub fn scaled(&self, m: &Matrix2D) -> FilterGraph {
        let nodes = self
            .nodes
            .iter()
            .map(|node| {
                let op = match &node.op {
                    FilterOp::Offset { input, dx, dy } => {
                        FilterOp::Offset { input: *input, dx: m.a * dx + m.c * dy, dy: m.b * dx + m.d * dy }
                    }
                    FilterOp::Blur { input, rx, ry } => {
                        let (rx, ry) = scale_blur(*rx, *ry, m);
                        FilterOp::Blur { input: *input, rx, ry }
                    }
                    FilterOp::Morphology { input, dilate, rx, ry } => {
                        let (rx, ry) = scale_blur(*rx, *ry, m);
                        FilterOp::Morphology { input: *input, dilate: *dilate, rx, ry }
                    }
                    FilterOp::Turbulence { fractal, base_x, base_y, octaves, seed, stitch, .. } => {
                        // The scale is the length of each row of the matrix, so the noise
                        // follows the layer the way a resampled picture would.
                        let (sx, sy) = (m.a.hypot(m.c), m.b.hypot(m.d));
                        let (base_x, base_y) = if sx > 0.0 && sy > 0.0 { (base_x / sx, base_y / sy) } else { (0.0, 0.0) };
                        FilterOp::Turbulence { fractal: *fractal, base_x, base_y, octaves: *octaves, seed: *seed, stitch: *stitch, origin: (m.e, m.f) }
                    }
                    FilterOp::DisplacementMap { input, map, scale_x, scale_y, x, y } => {
                        FilterOp::DisplacementMap { input: *input, map: *map, scale_x: scale_x * m.a.hypot(m.c), scale_y: scale_y * m.b.hypot(m.d), x: *x, y: *y }
                    }
                    FilterOp::Lighting { input, reflection, surface_scale, light, color, .. } => {
                        let scale = (m.a.hypot(m.c).copysign(m.a), m.b.hypot(m.d).copysign(m.d));
                        FilterOp::Lighting { input: *input, reflection: *reflection, surface_scale: *surface_scale, light: *light, color: *color, scale, origin: (m.e, m.f) }
                    }
                    other => other.clone(),
                };
                FilterNode { op, region: node.region.map(|r| r.transformed(m)), linear: node.linear }
            })
            .collect();
        FilterGraph { nodes }
    }

    /// How far the graph can move or spread pixels, for sizing a buffer.
    pub fn max_extent(&self) -> f64 {
        self.nodes
            .iter()
            .map(|n| match &n.op {
                FilterOp::Blur { rx, ry, .. } => rx.max(*ry).max(0.0) * 3.0,
                FilterOp::Offset { dx, dy, .. } => dx.abs().max(dy.abs()),
                FilterOp::Morphology { dilate: true, rx, ry, .. } => rx.max(*ry).max(0.0),
                FilterOp::ConvolveMatrix { columns, rows, .. } => f64::from(*columns.max(rows)),
                FilterOp::DisplacementMap { scale_x, scale_y, .. } => scale_x.abs().max(scale_y.abs()) * 0.5,
                _ => 0.0,
            })
            .sum()
    }
}

/// A blur with an amount for each axis under the matrix `m`. A matrix that
/// keeps the axes (scale, flip, quarter turn) scales each amount by the
/// length of the axis it lands on. Any other matrix has no axis aligned
/// answer, so both amounts use the mean scale.
pub(crate) fn scale_blur(rx: f64, ry: f64, m: &Matrix2D) -> (f64, f64) {
    let s = (m.a * m.d - m.b * m.c).abs().sqrt();
    let (sx, sy) = (m.a.hypot(m.b), m.c.hypot(m.d));
    let keeps_axes = (m.b.abs() < 1e-9 && m.c.abs() < 1e-9) || (m.a.abs() < 1e-9 && m.d.abs() < 1e-9);
    if !keeps_axes {
        (rx * s, ry * s)
    } else if m.b.abs() < 1e-9 {
        (rx * sx, ry * sy)
    } else {
        (ry * sy, rx * sx)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    fn flood() -> FilterNode {
        FilterNode::new(FilterOp::Flood { color: Color::rgb(255, 0, 0) })
    }

    #[test]
    fn inputs_have_a_source_name_that_reads_back() {
        for i in [FilterInput::SourceGraphic, FilterInput::SourceAlpha, FilterInput::Node(0), FilterInput::Node(41)] {
            assert_eq!(FilterInput::from_source_name(&i.source_name()), Some(i));
        }
        assert_eq!(FilterInput::from_source_name(" source "), Some(FilterInput::SourceGraphic));
        assert_eq!(FilterInput::from_source_name("-1"), None);
        assert_eq!(FilterInput::from_source_name("fill"), None);
        assert_eq!(FilterInput::from_source_name("70000"), None);
    }

    #[test]
    fn a_node_can_only_read_nodes_before_it() {
        let read = |i| FilterNode::new(FilterOp::Offset { input: FilterInput::Node(i), dx: 1.0, dy: 0.0 });
        let ok = FilterGraph { nodes: vec![flood(), read(0)] };
        assert!(ok.validate().is_ok());
        let forward = FilterGraph { nodes: vec![flood(), read(1)] };
        assert!(forward.validate().unwrap_err().contains("not before it"));
        let first = FilterGraph { nodes: vec![read(0)] };
        assert!(first.validate().is_err());
        assert!(FilterGraph::default().validate().is_ok());
    }

    #[test]
    fn limits_and_non_finite_numbers_are_refused() {
        let many = FilterGraph { nodes: vec![flood(); MAX_FILTER_NODES + 1] };
        assert!(many.validate().is_err());
        assert!(FilterGraph { nodes: vec![flood(); MAX_FILTER_NODES] }.validate().is_ok());

        let mut n = flood();
        n.region = Some(FilterRegion { x: 0.0, y: 0.0, width: 0.0, height: 5.0 });
        assert!(FilterGraph { nodes: vec![n.clone()] }.validate().unwrap_err().contains("region"));
        n.region = Some(FilterRegion { x: f64::NAN, y: 0.0, width: 1.0, height: 5.0 });
        assert!(FilterGraph { nodes: vec![n] }.validate().is_err());

        let blur = FilterNode::new(FilterOp::Blur { input: FilterInput::SourceGraphic, rx: f64::INFINITY, ry: 1.0 });
        assert!(FilterGraph { nodes: vec![blur] }.validate().is_err());
        let merge = FilterNode::new(FilterOp::Merge { inputs: vec![FilterInput::SourceGraphic; MAX_MERGE_INPUTS + 1] });
        assert!(FilterGraph { nodes: vec![merge] }.validate().is_err());
        let table = FilterNode::new(FilterOp::ComponentTransfer {
            input: FilterInput::SourceGraphic,
            funcs: [TransferFn::Table(vec![0.0; MAX_TRANSFER_VALUES + 1]), TransferFn::Identity, TransferFn::Identity, TransferFn::Identity],
        });
        assert!(FilterGraph { nodes: vec![table] }.validate().is_err());
    }

    #[test]
    fn transfer_functions_follow_the_specification() {
        let id = TransferFn::Identity;
        assert!(close(id.apply(0.3), 0.3));
        let lin = TransferFn::Linear { slope: 2.0, intercept: -0.5 };
        assert!(close(lin.apply(0.5), 0.5) && close(lin.apply(0.0), 0.0) && close(lin.apply(1.0), 1.0), "held to 0 to 1");
        let gamma = TransferFn::Gamma { amplitude: 1.0, exponent: 2.0, offset: 0.0 };
        assert!(close(gamma.apply(0.5), 0.25));
        // Table: values 0, 1, 0 over three evenly spaced stops.
        let table = TransferFn::Table(vec![0.0, 1.0, 0.0]);
        assert!(close(table.apply(0.25), 0.5) && close(table.apply(0.5), 1.0) && close(table.apply(1.0), 0.0));
        assert!(close(TransferFn::Table(vec![0.4]).apply(0.9), 0.4));
        assert!(close(TransferFn::Table(vec![]).apply(0.9), 0.9));
        // Discrete: three steps.
        let steps = TransferFn::Discrete(vec![0.1, 0.5, 0.9]);
        assert!(close(steps.apply(0.0), 0.1) && close(steps.apply(0.34), 0.5) && close(steps.apply(0.67), 0.9) && close(steps.apply(1.0), 0.9));
        assert!(close(TransferFn::Discrete(vec![]).apply(0.2), 0.2));
    }

    fn convolve(columns: u16, rows: u16, kernel: Vec<f64>) -> FilterOp {
        FilterOp::ConvolveMatrix {
            input: FilterInput::SourceGraphic,
            columns,
            rows,
            kernel,
            divisor: 1.0,
            bias: 0.0,
            target_x: columns / 2,
            target_y: rows / 2,
            edge: ConvolveEdge::Duplicate,
            preserve_alpha: false,
        }
    }

    #[test]
    fn a_convolve_matrix_needs_a_kernel_that_fits_its_order() {
        let ok = |op: FilterOp| FilterGraph { nodes: vec![FilterNode::new(op)] }.validate();
        assert!(ok(convolve(3, 3, vec![0.0; 9])).is_ok());
        assert!(ok(convolve(4, 2, vec![0.0; 8])).is_ok());
        assert!(ok(convolve(3, 3, vec![0.0; 8])).is_err(), "too few values");
        assert!(ok(convolve(3, 3, vec![0.0; 10])).is_err(), "too many values");
        assert!(ok(convolve(0, 3, vec![])).is_err(), "no columns");
        assert!(ok(convolve(33, 33, vec![0.0; 33 * 33])).is_err(), "more than the limit");
        assert!(ok(convolve(32, 32, vec![0.0; 1024])).is_ok());
        assert!(ok(convolve(3, 3, vec![f64::NAN; 9])).is_err());
        let FilterOp::ConvolveMatrix { columns, rows, kernel, edge, preserve_alpha, .. } = convolve(3, 3, vec![0.0; 9]) else { unreachable!() };
        let with = |divisor: f64, bias: f64, target_x: u16, target_y: u16| FilterOp::ConvolveMatrix {
            input: FilterInput::SourceGraphic, columns, rows, kernel: kernel.clone(), divisor, bias, target_x, target_y, edge, preserve_alpha,
        };
        assert!(ok(with(0.0, 0.0, 1, 1)).is_err(), "a divisor of zero");
        assert!(ok(with(1.0, f64::INFINITY, 1, 1)).is_err());
        assert!(ok(with(1.0, 0.0, 3, 1)).is_err(), "a target outside the kernel");
        assert!(ok(with(1.0, 0.0, 1, 3)).is_err());
        assert!(ok(with(1.0, 0.0, 2, 2)).is_ok());
    }

    #[test]
    fn a_morphology_radius_is_finite_and_not_negative() {
        let m = |rx: f64, ry: f64| FilterGraph { nodes: vec![FilterNode::new(FilterOp::Morphology { input: FilterInput::SourceGraphic, dilate: false, rx, ry })] }.validate();
        assert!(m(0.0, 0.0).is_ok() && m(3.0, 0.5).is_ok());
        assert!(m(-1.0, 1.0).is_err() && m(1.0, f64::NAN).is_err() && m(f64::INFINITY, 1.0).is_err());
    }

    #[test]
    fn tile_reads_one_input_and_the_new_ops_have_names() {
        let tile = FilterOp::Tile { input: FilterInput::Node(0) };
        assert_eq!(tile.inputs(), vec![FilterInput::Node(0)]);
        assert_eq!((tile.source_name(), convolve(3, 3, vec![0.0; 9]).source_name()), ("tile", "convolve_matrix"));
        assert_eq!(FilterOp::Morphology { input: FilterInput::SourceGraphic, dilate: true, rx: 1.0, ry: 1.0 }.source_name(), "morphology");
        for e in [ConvolveEdge::Duplicate, ConvolveEdge::Wrap, ConvolveEdge::None] {
            assert_eq!(ConvolveEdge::from_source_name(e.source_name()), Some(e));
        }
        assert_eq!(ConvolveEdge::from_source_name("mirror"), None);
    }

    #[test]
    fn scaling_moves_morphology_radii_by_axis() {
        let g = FilterGraph { nodes: vec![FilterNode::new(FilterOp::Morphology { input: FilterInput::SourceGraphic, dilate: true, rx: 2.0, ry: 5.0 })] };
        let s = g.scaled(&Matrix2D { a: 3.0, b: 0.0, c: 0.0, d: 2.0, e: 0.0, f: 0.0 });
        let FilterOp::Morphology { rx, ry, dilate, .. } = &s.nodes[0].op else { unreachable!() };
        assert!(*dilate && close(*rx, 6.0) && close(*ry, 10.0));
        assert!(g.max_extent() >= 5.0);
    }

    #[test]
    fn scaling_moves_offsets_regions_and_blurs() {
        let mut offset = FilterNode::new(FilterOp::Offset { input: FilterInput::SourceGraphic, dx: 2.0, dy: 1.0 });
        offset.region = Some(FilterRegion { x: 1.0, y: 2.0, width: 10.0, height: 20.0 });
        let blur = FilterNode::new(FilterOp::Blur { input: FilterInput::Node(0), rx: 2.0, ry: 5.0 });
        let g = FilterGraph { nodes: vec![offset, blur] };
        let m = Matrix2D { a: 3.0, b: 0.0, c: 0.0, d: 2.0, e: 10.0, f: 20.0 };
        let s = g.scaled(&m);
        let FilterOp::Offset { dx, dy, .. } = &s.nodes[0].op else { unreachable!() };
        assert!(close(*dx, 6.0) && close(*dy, 2.0));
        let r = s.nodes[0].region.unwrap();
        assert!(close(r.x, 13.0) && close(r.y, 24.0) && close(r.width, 30.0) && close(r.height, 40.0), "{r:?}");
        let FilterOp::Blur { rx, ry, .. } = &s.nodes[1].op else { unreachable!() };
        assert!(close(*rx, 6.0) && close(*ry, 10.0));
        // A quarter turn swaps the blur axes and the region keeps its box.
        let q = g.scaled(&Matrix2D::rotate_deg(90.0));
        let FilterOp::Blur { rx, ry, .. } = &q.nodes[1].op else { unreachable!() };
        assert!(close(*rx, 5.0) && close(*ry, 2.0), "{rx} {ry}");
        assert_eq!(s.nodes[1].region, None);
        assert!(g.max_extent() > 15.0);
    }

    fn noise(base_x: f64, base_y: f64) -> FilterOp {
        FilterOp::Turbulence { fractal: false, base_x, base_y, octaves: 2, seed: 7, stitch: false, origin: (0.0, 0.0) }
    }

    #[test]
    fn channels_have_a_source_name_that_reads_back() {
        for c in [ColorChannel::R, ColorChannel::G, ColorChannel::B, ColorChannel::A] {
            assert_eq!(ColorChannel::from_source_name(c.source_name()), Some(c));
            assert_eq!(ColorChannel::from_source_name(&c.source_name().to_uppercase()), Some(c));
        }
        assert_eq!(ColorChannel::from_source_name(" g "), Some(ColorChannel::G));
        assert_eq!(ColorChannel::from_source_name("x"), None);
        assert_eq!((ColorChannel::R.index(), ColorChannel::A.index()), (0, 3));
    }

    #[test]
    fn turbulence_has_no_input_and_displacement_reads_two() {
        assert!(noise(0.1, 0.1).inputs().is_empty());
        let d = FilterOp::DisplacementMap { input: FilterInput::SourceGraphic, map: FilterInput::Node(0), scale_x: 4.0, scale_y: 4.0, x: ColorChannel::R, y: ColorChannel::G };
        assert_eq!(d.inputs(), vec![FilterInput::SourceGraphic, FilterInput::Node(0)]);
        assert_eq!((noise(0.0, 0.0).source_name(), d.source_name()), ("turbulence", "displacement_map"));
        // The map is an input like any other: it has to be an earlier node.
        let late = FilterOp::DisplacementMap { input: FilterInput::SourceGraphic, map: FilterInput::Node(1), scale_x: 1.0, scale_y: 1.0, x: ColorChannel::A, y: ColorChannel::A };
        let g = FilterGraph { nodes: vec![flood(), FilterNode::new(late)] };
        assert!(g.validate().unwrap_err().contains("not before it"));
    }

    #[test]
    fn noise_frequencies_and_displacement_scales_are_finite_and_not_negative() {
        let ok = |op: FilterOp| FilterGraph { nodes: vec![FilterNode::new(op)] }.validate();
        assert!(ok(noise(0.0, 0.0)).is_ok() && ok(noise(0.05, 2.0)).is_ok());
        assert!(ok(noise(-0.1, 0.1)).is_err() && ok(noise(0.1, f64::NAN)).is_err());
        let disp = |scale_x: f64, scale_y: f64| FilterOp::DisplacementMap { input: FilterInput::SourceGraphic, map: FilterInput::SourceGraphic, scale_x, scale_y, x: ColorChannel::R, y: ColorChannel::G };
        assert!(ok(disp(-20.0, 3.0)).is_ok(), "a negative scale flips the direction");
        assert!(ok(disp(f64::INFINITY, 3.0)).is_err());
    }

    #[test]
    fn scaling_turns_noise_frequencies_into_cycles_per_pixel_and_sets_the_origin() {
        let g = FilterGraph { nodes: vec![FilterNode::new(noise(0.2, 0.1))] };
        let s = g.scaled(&Matrix2D { a: 4.0, b: 0.0, c: 0.0, d: 2.0, e: 10.0, f: 20.0 });
        let FilterOp::Turbulence { base_x, base_y, origin, octaves, seed, .. } = &s.nodes[0].op else { unreachable!() };
        assert!(close(*base_x, 0.05) && close(*base_y, 0.05), "{base_x} {base_y}");
        assert_eq!((*origin, *octaves, *seed), ((10.0, 20.0), 2, 7));
        // A matrix that flattens the layer has no noise to show.
        let flat = g.scaled(&Matrix2D { a: 0.0, b: 0.0, c: 0.0, d: 0.0, e: 0.0, f: 0.0 });
        assert!(matches!(flat.nodes[0].op, FilterOp::Turbulence { base_x, base_y, .. } if base_x == 0.0 && base_y == 0.0));
    }

    #[test]
    fn scaling_moves_displacement_by_axis_and_the_extent_is_half_the_scale() {
        let d = FilterOp::DisplacementMap { input: FilterInput::SourceGraphic, map: FilterInput::SourceGraphic, scale_x: 10.0, scale_y: -6.0, x: ColorChannel::R, y: ColorChannel::B };
        let g = FilterGraph { nodes: vec![FilterNode::new(d)] };
        let s = g.scaled(&Matrix2D { a: 2.0, b: 0.0, c: 0.0, d: 3.0, e: 5.0, f: 5.0 });
        let FilterOp::DisplacementMap { scale_x, scale_y, x, y, .. } = &s.nodes[0].op else { unreachable!() };
        assert!(close(*scale_x, 20.0) && close(*scale_y, -18.0));
        assert_eq!((*x, *y), (ColorChannel::R, ColorChannel::B));
        assert!(close(g.max_extent(), 5.0) && close(s.max_extent(), 10.0));
    }
}

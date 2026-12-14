// core/msx-binary/src/filter_codec.rs
//! Binary encode/decode for the filter graph of `Effect::Graph` (effect tag 0x07,
//! wire version 3).
//!
//! NOTICE: see docs/format-spec.md, section "Layer effects". The layout is
//! `[u16 node count]` and then each node as `[u8 op] [u8 flags] [4 x f32 region
//! when flag bit 1] [op payload]`. Flag bit 0 is the linear light flag.
//! An input is `[u8 kind]` (0 source graphic, 1 source alpha, 2 node) and for a
//! node `[u16 index]`. The reader checks the result with `FilterGraph::validate`,
//! so a node that reads a later node, too many nodes and lists that are too
//! long are refused here and not in the renderers.
//!
//! Ops 8 to 10 are `feMorphology` (`[input] [u8 operator, 0 erode 1 dilate]
//! [f32 rx] [f32 ry]`), `feTile` (`[input]`) and `feConvolveMatrix` (`[input]
//! [u16 columns] [u16 rows] [f32 x columns * rows kernel] [f32 divisor]
//! [f32 bias] [u16 target x] [u16 target y] [u8 flags]`, flag bits 0 and 1 the
//! edge mode, 0 duplicate 1 wrap 2 none, and bit 2 preserve alpha).
//!
//! Ops 11 and 12 are `feTurbulence` (`[u8 flags, bit 0 fractal noise and bit 1
//! stitch] [f32 base x] [f32 base y] [u8 octaves] [u32 seed as two's
//! complement]`, no input) and `feDisplacementMap` (`[input] [input map] [f32
//! scale x] [f32 scale y] [u8 channels, bits 0 and 1 the x channel and bits 2
//! and 3 the y channel, 0 red 1 green 2 blue 3 alpha]`).
//!
//! Op 13 is the lighting of `feDiffuseLighting` and `feSpecularLighting`:
//! `[input] [u8 flags, bit 0 specular, bits 1 and 2 the light 0 distant 1 point
//! 2 spot, bit 3 a spot has a cone] [u8 r] [u8 g] [u8 b] [f32 surface scale]
//! [f32 constant] [f32 exponent, specular only]` and the light: distant `[f32
//! azimuth] [f32 elevation]`, point `[f32 x] [f32 y] [f32 z]`, spot `[f32 x] [f32
//! y] [f32 z] [f32 at x] [f32 at y] [f32 at z] [f32 focus] [f32 cone, with the
//! cone bit]`. The pixel scale and origin are not stored.

use std::io;

use msx_ast::{BlendMode, Color, ColorChannel, CompositeOp, LightSource, Reflection, ConvolveEdge, FilterGraph, FilterInput, FilterNode, FilterOp, FilterRegion, TransferFn, MAX_FILTER_NODES, MAX_KERNEL_VALUES, MAX_MERGE_INPUTS, MAX_TRANSFER_VALUES};

use crate::decoder::{read_f32, read_u16, read_u32, read_u8};
use crate::encoder::{write_f32, write_u16, write_u32, write_u8};

const OP_FLOOD: u8 = 0;
const OP_COMPOSITE: u8 = 1;
const OP_MERGE: u8 = 2;
const OP_BLEND: u8 = 3;
const OP_OFFSET: u8 = 4;
const OP_BLUR: u8 = 5;
const OP_COLOR_MATRIX: u8 = 6;
const OP_COMPONENT_TRANSFER: u8 = 7;
const OP_MORPHOLOGY: u8 = 8;
const OP_TILE: u8 = 9;
const OP_CONVOLVE_MATRIX: u8 = 10;
const OP_TURBULENCE: u8 = 11;
const OP_DISPLACEMENT_MAP: u8 = 12;
const OP_LIGHTING: u8 = 13;

const FLAG_LINEAR: u8 = 1;
const FLAG_REGION: u8 = 2;

fn bad(msg: String) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, msg)
}

fn write_input(out: &mut Vec<u8>, input: FilterInput) {
    match input {
        FilterInput::SourceGraphic => write_u8(out, 0),
        FilterInput::SourceAlpha => write_u8(out, 1),
        FilterInput::Node(i) => {
            write_u8(out, 2);
            write_u16(out, i);
        }
    }
}

fn read_input(data: &[u8], cursor: &mut usize) -> io::Result<FilterInput> {
    match read_u8(data, cursor)? {
        0 => Ok(FilterInput::SourceGraphic),
        1 => Ok(FilterInput::SourceAlpha),
        2 => Ok(FilterInput::Node(read_u16(data, cursor)?)),
        other => Err(crate::frame::unknown(format!("unknown filter input kind {other}"))),
    }
}

fn write_fn(out: &mut Vec<u8>, f: &TransferFn) {
    match f {
        TransferFn::Identity => write_u8(out, 0),
        TransferFn::Table(t) | TransferFn::Discrete(t) => {
            write_u8(out, if matches!(f, TransferFn::Table(_)) { 1 } else { 2 });
            write_u16(out, t.len().min(MAX_TRANSFER_VALUES) as u16);
            for v in t.iter().take(MAX_TRANSFER_VALUES) {
                write_f32(out, *v);
            }
        }
        TransferFn::Linear { slope, intercept } => {
            write_u8(out, 3);
            write_f32(out, *slope);
            write_f32(out, *intercept);
        }
        TransferFn::Gamma { amplitude, exponent, offset } => {
            write_u8(out, 4);
            write_f32(out, *amplitude);
            write_f32(out, *exponent);
            write_f32(out, *offset);
        }
    }
}

fn read_fn(data: &[u8], cursor: &mut usize) -> io::Result<TransferFn> {
    match read_u8(data, cursor)? {
        0 => Ok(TransferFn::Identity),
        tag @ (1 | 2) => {
            let n = read_u16(data, cursor)? as usize;
            if n > MAX_TRANSFER_VALUES {
                return Err(bad(format!("a transfer table has {n} values, the limit is {MAX_TRANSFER_VALUES}")));
            }
            let mut v = Vec::with_capacity(crate::decoder::cap(n));
            for _ in 0..n {
                v.push(read_f32(data, cursor)?);
            }
            Ok(if tag == 1 { TransferFn::Table(v) } else { TransferFn::Discrete(v) })
        }
        3 => Ok(TransferFn::Linear { slope: read_f32(data, cursor)?, intercept: read_f32(data, cursor)? }),
        4 => Ok(TransferFn::Gamma { amplitude: read_f32(data, cursor)?, exponent: read_f32(data, cursor)?, offset: read_f32(data, cursor)? }),
        other => Err(crate::frame::unknown(format!("unknown transfer function tag {other}"))),
    }
}

pub fn write_graph(out: &mut Vec<u8>, graph: &FilterGraph) {
    write_u16(out, graph.nodes.len().min(MAX_FILTER_NODES) as u16);
    for node in graph.nodes.iter().take(MAX_FILTER_NODES) {
        let op = match &node.op {
            FilterOp::Flood { .. } => OP_FLOOD,
            FilterOp::Composite { .. } => OP_COMPOSITE,
            FilterOp::Merge { .. } => OP_MERGE,
            FilterOp::Blend { .. } => OP_BLEND,
            FilterOp::Offset { .. } => OP_OFFSET,
            FilterOp::Blur { .. } => OP_BLUR,
            FilterOp::ColorMatrix { .. } => OP_COLOR_MATRIX,
            FilterOp::ComponentTransfer { .. } => OP_COMPONENT_TRANSFER,
            FilterOp::Morphology { .. } => OP_MORPHOLOGY,
            FilterOp::Tile { .. } => OP_TILE,
            FilterOp::ConvolveMatrix { .. } => OP_CONVOLVE_MATRIX,
            FilterOp::Turbulence { .. } => OP_TURBULENCE,
            FilterOp::DisplacementMap { .. } => OP_DISPLACEMENT_MAP,
            FilterOp::Lighting { .. } => OP_LIGHTING,
        };
        write_u8(out, op);
        write_u8(out, if node.linear { FLAG_LINEAR } else { 0 } | if node.region.is_some() { FLAG_REGION } else { 0 });
        if let Some(r) = node.region {
            for v in [r.x, r.y, r.width, r.height] {
                write_f32(out, v);
            }
        }
        match &node.op {
            FilterOp::Flood { color } => out.extend_from_slice(&[color.r, color.g, color.b, color.a]),
            FilterOp::Composite { a, b, op } => {
                write_input(out, *a);
                write_input(out, *b);
                match op {
                    CompositeOp::Over => write_u8(out, 0),
                    CompositeOp::In => write_u8(out, 1),
                    CompositeOp::Out => write_u8(out, 2),
                    CompositeOp::Atop => write_u8(out, 3),
                    CompositeOp::Xor => write_u8(out, 4),
                    CompositeOp::Arithmetic { k1, k2, k3, k4 } => {
                        write_u8(out, 5);
                        for k in [k1, k2, k3, k4] {
                            write_f32(out, *k);
                        }
                    }
                }
            }
            FilterOp::Merge { inputs } => {
                write_u8(out, inputs.len().min(MAX_MERGE_INPUTS) as u8);
                for i in inputs.iter().take(MAX_MERGE_INPUTS) {
                    write_input(out, *i);
                }
            }
            FilterOp::Blend { a, b, mode } => {
                write_input(out, *a);
                write_input(out, *b);
                write_u8(out, mode.to_byte());
            }
            FilterOp::Offset { input, dx, dy } => {
                write_input(out, *input);
                write_f32(out, *dx);
                write_f32(out, *dy);
            }
            FilterOp::Blur { input, rx, ry } => {
                write_input(out, *input);
                write_f32(out, *rx);
                write_f32(out, *ry);
            }
            FilterOp::ColorMatrix { input, values } => {
                write_input(out, *input);
                for v in values {
                    write_f32(out, *v);
                }
            }
            FilterOp::ComponentTransfer { input, funcs } => {
                write_input(out, *input);
                for f in funcs {
                    write_fn(out, f);
                }
            }
            FilterOp::Morphology { input, dilate, rx, ry } => {
                write_input(out, *input);
                write_u8(out, u8::from(*dilate));
                write_f32(out, *rx);
                write_f32(out, *ry);
            }
            FilterOp::Tile { input } => write_input(out, *input),
            FilterOp::ConvolveMatrix { input, columns, rows, kernel, divisor, bias, target_x, target_y, edge, preserve_alpha } => {
                write_input(out, *input);
                write_u16(out, *columns);
                write_u16(out, *rows);
                for v in kernel.iter().take(MAX_KERNEL_VALUES) {
                    write_f32(out, *v);
                }
                write_f32(out, *divisor);
                write_f32(out, *bias);
                write_u16(out, *target_x);
                write_u16(out, *target_y);
                let edge = match edge {
                    ConvolveEdge::Duplicate => 0,
                    ConvolveEdge::Wrap => 1,
                    ConvolveEdge::None => 2,
                };
                write_u8(out, edge | if *preserve_alpha { 4 } else { 0 });
            }
            FilterOp::Turbulence { fractal, base_x, base_y, octaves, seed, stitch, .. } => {
                write_u8(out, u8::from(*fractal) | if *stitch { 2 } else { 0 });
                write_f32(out, *base_x);
                write_f32(out, *base_y);
                write_u8(out, *octaves);
                write_u32(out, *seed as u32);
            }
            FilterOp::DisplacementMap { input, map, scale_x, scale_y, x, y } => {
                write_input(out, *input);
                write_input(out, *map);
                write_f32(out, *scale_x);
                write_f32(out, *scale_y);
                write_u8(out, x.index() as u8 | (y.index() as u8) << 2);
            }
            FilterOp::Lighting { input, reflection, surface_scale, light, color, .. } => {
                write_input(out, *input);
                let (kind, cone) = match light {
                    LightSource::Distant { .. } => (0u8, false),
                    LightSource::Point { .. } => (1, false),
                    LightSource::Spot { cone, .. } => (2, cone.is_some()),
                };
                let specular = matches!(reflection, Reflection::Specular { .. });
                write_u8(out, u8::from(specular) | kind << 1 | u8::from(cone) << 3);
                out.extend_from_slice(&[color.r, color.g, color.b]);
                write_f32(out, *surface_scale);
                match reflection {
                    Reflection::Diffuse { constant } => write_f32(out, *constant),
                    Reflection::Specular { constant, exponent } => {
                        write_f32(out, *constant);
                        write_f32(out, *exponent);
                    }
                }
                let numbers: Vec<f64> = match light {
                    LightSource::Distant { azimuth, elevation } => vec![*azimuth, *elevation],
                    LightSource::Point { x, y, z } => vec![*x, *y, *z],
                    LightSource::Spot { x, y, z, at_x, at_y, at_z, focus, cone } => {
                        let mut v = vec![*x, *y, *z, *at_x, *at_y, *at_z, *focus];
                        v.extend(*cone);
                        v
                    }
                };
                for n in numbers {
                    write_f32(out, n);
                }
            }
        }
    }
}

pub fn read_graph(data: &[u8], cursor: &mut usize) -> io::Result<FilterGraph> {
    let count = read_u16(data, cursor)? as usize;
    if count > MAX_FILTER_NODES {
        return Err(bad(format!("a filter graph has {count} nodes, the limit is {MAX_FILTER_NODES}")));
    }
    let mut nodes = Vec::with_capacity(crate::decoder::cap(count));
    for _ in 0..count {
        let op = read_u8(data, cursor)?;
        let flags = read_u8(data, cursor)?;
        if flags & !(FLAG_LINEAR | FLAG_REGION) != 0 {
            return Err(crate::frame::unknown(format!("unknown filter node flags 0x{flags:02x}")));
        }
        let region = if flags & FLAG_REGION != 0 {
            Some(FilterRegion { x: read_f32(data, cursor)?, y: read_f32(data, cursor)?, width: read_f32(data, cursor)?, height: read_f32(data, cursor)? })
        } else {
            None
        };
        let op = match op {
            OP_FLOOD => {
                let r = read_u8(data, cursor)?;
                let g = read_u8(data, cursor)?;
                let b = read_u8(data, cursor)?;
                let a = read_u8(data, cursor)?;
                FilterOp::Flood { color: Color::rgba(r, g, b, a) }
            }
            OP_COMPOSITE => {
                let a = read_input(data, cursor)?;
                let b = read_input(data, cursor)?;
                let op = match read_u8(data, cursor)? {
                    0 => CompositeOp::Over,
                    1 => CompositeOp::In,
                    2 => CompositeOp::Out,
                    3 => CompositeOp::Atop,
                    4 => CompositeOp::Xor,
                    5 => CompositeOp::Arithmetic { k1: read_f32(data, cursor)?, k2: read_f32(data, cursor)?, k3: read_f32(data, cursor)?, k4: read_f32(data, cursor)? },
                    other => return Err(crate::frame::unknown(format!("unknown composite operator {other}"))),
                };
                FilterOp::Composite { a, b, op }
            }
            OP_MERGE => {
                let n = read_u8(data, cursor)? as usize;
                if n > MAX_MERGE_INPUTS {
                    return Err(bad(format!("a merge has {n} inputs, the limit is {MAX_MERGE_INPUTS}")));
                }
                let mut inputs = Vec::with_capacity(crate::decoder::cap(n));
                for _ in 0..n {
                    inputs.push(read_input(data, cursor)?);
                }
                FilterOp::Merge { inputs }
            }
            OP_BLEND => {
                let a = read_input(data, cursor)?;
                let b = read_input(data, cursor)?;
                FilterOp::Blend { a, b, mode: BlendMode::from_byte(read_u8(data, cursor)?) }
            }
            OP_OFFSET => FilterOp::Offset { input: read_input(data, cursor)?, dx: read_f32(data, cursor)?, dy: read_f32(data, cursor)? },
            OP_BLUR => FilterOp::Blur { input: read_input(data, cursor)?, rx: read_f32(data, cursor)?, ry: read_f32(data, cursor)? },
            OP_COLOR_MATRIX => {
                let input = read_input(data, cursor)?;
                let mut values = [0.0; 20];
                for v in values.iter_mut() {
                    *v = read_f32(data, cursor)?;
                }
                FilterOp::ColorMatrix { input, values }
            }
            OP_COMPONENT_TRANSFER => {
                let input = read_input(data, cursor)?;
                let funcs = [read_fn(data, cursor)?, read_fn(data, cursor)?, read_fn(data, cursor)?, read_fn(data, cursor)?];
                FilterOp::ComponentTransfer { input, funcs }
            }
            OP_MORPHOLOGY => {
                let input = read_input(data, cursor)?;
                let dilate = match read_u8(data, cursor)? {
                    0 => false,
                    1 => true,
                    other => return Err(crate::frame::unknown(format!("unknown morphology operator {other}"))),
                };
                FilterOp::Morphology { input, dilate, rx: read_f32(data, cursor)?, ry: read_f32(data, cursor)? }
            }
            OP_TILE => FilterOp::Tile { input: read_input(data, cursor)? },
            OP_CONVOLVE_MATRIX => {
                let input = read_input(data, cursor)?;
                let columns = read_u16(data, cursor)?;
                let rows = read_u16(data, cursor)?;
                let n = usize::from(columns) * usize::from(rows);
                if n == 0 || n > MAX_KERNEL_VALUES {
                    return Err(bad(format!("a convolve matrix of {columns} by {rows} values is outside 1 to {MAX_KERNEL_VALUES}")));
                }
                let mut kernel = Vec::with_capacity(crate::decoder::cap(n));
                for _ in 0..n {
                    kernel.push(read_f32(data, cursor)?);
                }
                let divisor = read_f32(data, cursor)?;
                let bias = read_f32(data, cursor)?;
                let target_x = read_u16(data, cursor)?;
                let target_y = read_u16(data, cursor)?;
                let flags = read_u8(data, cursor)?;
                let edge = match flags & 3 {
                    0 => ConvolveEdge::Duplicate,
                    1 => ConvolveEdge::Wrap,
                    2 => ConvolveEdge::None,
                    other => return Err(crate::frame::unknown(format!("unknown convolve edge mode {other}"))),
                };
                if flags & !7 != 0 {
                    return Err(crate::frame::unknown(format!("unknown convolve flags 0x{flags:02x}")));
                }
                FilterOp::ConvolveMatrix { input, columns, rows, kernel, divisor, bias, target_x, target_y, edge, preserve_alpha: flags & 4 != 0 }
            }
            OP_TURBULENCE => {
                let flags = read_u8(data, cursor)?;
                if flags & !3 != 0 {
                    return Err(crate::frame::unknown(format!("unknown turbulence flags 0x{flags:02x}")));
                }
                let base_x = read_f32(data, cursor)?;
                let base_y = read_f32(data, cursor)?;
                let octaves = read_u8(data, cursor)?;
                let seed = read_u32(data, cursor)? as i32;
                FilterOp::Turbulence { fractal: flags & 1 != 0, base_x, base_y, octaves, seed, stitch: flags & 2 != 0, origin: (0.0, 0.0) }
            }
            OP_DISPLACEMENT_MAP => {
                let input = read_input(data, cursor)?;
                let map = read_input(data, cursor)?;
                let scale_x = read_f32(data, cursor)?;
                let scale_y = read_f32(data, cursor)?;
                let channels = read_u8(data, cursor)?;
                if channels & !15 != 0 {
                    return Err(crate::frame::unknown(format!("unknown displacement channels 0x{channels:02x}")));
                }
                let channel = |bits: u8| [ColorChannel::R, ColorChannel::G, ColorChannel::B, ColorChannel::A][usize::from(bits & 3)];
                FilterOp::DisplacementMap { input, map, scale_x, scale_y, x: channel(channels), y: channel(channels >> 2) }
            }
            OP_LIGHTING => {
                let input = read_input(data, cursor)?;
                let flags = read_u8(data, cursor)?;
                if flags & !15 != 0 || (flags >> 1) & 3 == 3 || (flags & 8 != 0 && (flags >> 1) & 3 != 2) {
                    return Err(crate::frame::unknown(format!("unknown lighting flags 0x{flags:02x}")));
                }
                let color = Color::rgb(read_u8(data, cursor)?, read_u8(data, cursor)?, read_u8(data, cursor)?);
                let surface_scale = read_f32(data, cursor)?;
                let constant = read_f32(data, cursor)?;
                let reflection = if flags & 1 != 0 {
                    Reflection::Specular { constant, exponent: read_f32(data, cursor)? }
                } else {
                    Reflection::Diffuse { constant }
                };
                let mut number = || read_f32(data, cursor);
                let light = match (flags >> 1) & 3 {
                    0 => LightSource::Distant { azimuth: number()?, elevation: number()? },
                    1 => LightSource::Point { x: number()?, y: number()?, z: number()? },
                    _ => {
                        let (x, y, z) = (number()?, number()?, number()?);
                        let (at_x, at_y, at_z) = (number()?, number()?, number()?);
                        let focus = number()?;
                        let cone = if flags & 8 != 0 { Some(number()?) } else { None };
                        LightSource::Spot { x, y, z, at_x, at_y, at_z, focus, cone }
                    }
                };
                FilterOp::Lighting { input, reflection, surface_scale, light, color, scale: (1.0, 1.0), origin: (0.0, 0.0) }
            }
            other => return Err(crate::frame::unknown(format!("unknown filter op {other}"))),
        };
        nodes.push(FilterNode { op, region, linear: flags & FLAG_LINEAR != 0 });
    }
    let graph = FilterGraph { nodes };
    graph.validate().map_err(bad)?;
    Ok(graph)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lit(reflection: Reflection, light: LightSource) -> FilterNode {
        FilterNode::new(FilterOp::Lighting { input: FilterInput::Node(0), reflection, surface_scale: 2.5, light, color: Color::rgb(200, 100, 50), scale: (1.0, 1.0), origin: (0.0, 0.0) })
    }

    fn sample() -> FilterGraph {
        let mut values = [0.0; 20];
        for (i, v) in values.iter_mut().enumerate() {
            *v = i as f64 * 0.5 - 4.0;
        }
        let mut flood = FilterNode::new(FilterOp::Flood { color: Color::rgba(10, 20, 30, 128) });
        flood.region = Some(FilterRegion { x: 1.5, y: 2.0, width: 30.0, height: 40.0 });
        let mut comp = FilterNode::new(FilterOp::Composite { a: FilterInput::Node(0), b: FilterInput::SourceAlpha, op: CompositeOp::Arithmetic { k1: 0.0, k2: 1.0, k3: 0.5, k4: -0.25 } });
        comp.linear = true;
        FilterGraph {
            nodes: vec![
                flood,
                comp,
                FilterNode::new(FilterOp::Composite { a: FilterInput::SourceGraphic, b: FilterInput::Node(1), op: CompositeOp::Xor }),
                FilterNode::new(FilterOp::Merge { inputs: vec![FilterInput::Node(1), FilterInput::Node(2), FilterInput::SourceGraphic] }),
                FilterNode::new(FilterOp::Blend { a: FilterInput::Node(3), b: FilterInput::SourceGraphic, mode: BlendMode::Multiply }),
                FilterNode::new(FilterOp::Offset { input: FilterInput::Node(4), dx: 3.0, dy: -2.5 }),
                FilterNode::new(FilterOp::Blur { input: FilterInput::Node(5), rx: 2.0, ry: 0.0 }),
                FilterNode::new(FilterOp::ColorMatrix { input: FilterInput::Node(6), values }),
                FilterNode::new(FilterOp::ComponentTransfer {
                    input: FilterInput::Node(7),
                    funcs: [
                        TransferFn::Identity,
                        TransferFn::Table(vec![0.0, 0.5, 1.0]),
                        TransferFn::Discrete(vec![0.25, 0.75]),
                        TransferFn::Linear { slope: 0.5, intercept: 0.25 },
                    ],
                }),
                FilterNode::new(FilterOp::ComponentTransfer {
                    input: FilterInput::SourceGraphic,
                    funcs: [TransferFn::Gamma { amplitude: 1.0, exponent: 2.0, offset: 0.0 }, TransferFn::Identity, TransferFn::Identity, TransferFn::Identity],
                }),
                FilterNode::new(FilterOp::Morphology { input: FilterInput::Node(8), dilate: true, rx: 2.5, ry: 0.0 }),
                FilterNode::new(FilterOp::Morphology { input: FilterInput::SourceAlpha, dilate: false, rx: 1.0, ry: 3.0 }),
                FilterNode::new(FilterOp::Tile { input: FilterInput::Node(0) }),
                FilterNode::new(FilterOp::ConvolveMatrix {
                    input: FilterInput::Node(9),
                    columns: 3,
                    rows: 2,
                    kernel: vec![0.5, -1.0, 0.25, 0.0, 2.0, 1.0],
                    divisor: 2.0,
                    bias: -0.5,
                    target_x: 2,
                    target_y: 1,
                    edge: ConvolveEdge::Wrap,
                    preserve_alpha: true,
                }),
                FilterNode::new(FilterOp::ConvolveMatrix {
                    input: FilterInput::SourceGraphic,
                    columns: 1,
                    rows: 1,
                    kernel: vec![1.0],
                    divisor: 1.0,
                    bias: 0.0,
                    target_x: 0,
                    target_y: 0,
                    edge: ConvolveEdge::None,
                    preserve_alpha: false,
                }),
                FilterNode::new(FilterOp::Turbulence { fractal: true, base_x: 0.0625, base_y: 0.25, octaves: 4, seed: -20, stitch: true, origin: (0.0, 0.0) }),
                FilterNode::new(FilterOp::Turbulence { fractal: false, base_x: 0.0, base_y: 0.0, octaves: 0, seed: 2_000_000_000, stitch: false, origin: (0.0, 0.0) }),
                FilterNode::new(FilterOp::DisplacementMap { input: FilterInput::Node(13), map: FilterInput::Node(14), scale_x: 30.0, scale_y: -12.5, x: ColorChannel::R, y: ColorChannel::A }),
                FilterNode::new(FilterOp::DisplacementMap { input: FilterInput::SourceGraphic, map: FilterInput::SourceAlpha, scale_x: 0.0, scale_y: 4.0, x: ColorChannel::B, y: ColorChannel::G }),
                lit(Reflection::Diffuse { constant: 0.75 }, LightSource::Distant { azimuth: 45.0, elevation: 30.5 }),
                lit(Reflection::Specular { constant: 1.5, exponent: 20.0 }, LightSource::Point { x: 10.0, y: -20.0, z: 30.25 }),
                lit(Reflection::Diffuse { constant: 1.0 }, LightSource::Spot { x: 1.0, y: 2.0, z: 3.0, at_x: 4.0, at_y: 5.0, at_z: 0.0, focus: 2.0, cone: Some(30.0) }),
                lit(Reflection::Specular { constant: 1.0, exponent: 1.0 }, LightSource::Spot { x: 0.0, y: 0.0, z: 5.0, at_x: 0.0, at_y: 0.0, at_z: 0.0, focus: 1.0, cone: None }),
            ],
        }
    }

    #[test]
    fn every_op_roundtrips() {
        let g = sample();
        let mut buf = Vec::new();
        write_graph(&mut buf, &g);
        let mut cursor = 0;
        let back = read_graph(&buf, &mut cursor).unwrap();
        assert_eq!(cursor, buf.len());
        assert_eq!(back, g, "all values here are exact in f32");
    }

    #[test]
    fn an_empty_graph_is_two_bytes() {
        let mut buf = Vec::new();
        write_graph(&mut buf, &FilterGraph::default());
        assert_eq!(buf, vec![0, 0]);
        assert_eq!(read_graph(&buf, &mut 0).unwrap(), FilterGraph::default());
    }

    #[test]
    fn a_reader_refuses_what_the_validator_refuses() {
        // Node 0 reads node 0.
        let mut buf = Vec::new();
        write_u16(&mut buf, 1);
        write_u8(&mut buf, OP_OFFSET);
        write_u8(&mut buf, 0);
        write_input(&mut buf, FilterInput::Node(0));
        write_f32(&mut buf, 1.0);
        write_f32(&mut buf, 1.0);
        assert!(read_graph(&buf, &mut 0).is_err());
        // Too many nodes, before anything is allocated for them.
        let mut many = Vec::new();
        write_u16(&mut many, (MAX_FILTER_NODES + 1) as u16);
        assert!(read_graph(&many, &mut 0).is_err());
        // A convolve matrix with no values, too many values, an unknown edge or flag.
        let conv = |columns: u16, rows: u16, flags: u8| {
            let mut b = Vec::new();
            write_u16(&mut b, 1);
            write_u8(&mut b, OP_CONVOLVE_MATRIX);
            write_u8(&mut b, 0);
            write_input(&mut b, FilterInput::SourceGraphic);
            write_u16(&mut b, columns);
            write_u16(&mut b, rows);
            for _ in 0..(usize::from(columns) * usize::from(rows)).min(MAX_KERNEL_VALUES) {
                write_f32(&mut b, 1.0);
            }
            write_f32(&mut b, 1.0);
            write_f32(&mut b, 0.0);
            write_u16(&mut b, 0);
            write_u16(&mut b, 0);
            write_u8(&mut b, flags);
            b
        };
        assert!(read_graph(&conv(1, 1, 0), &mut 0).is_ok());
        assert!(read_graph(&conv(0, 3, 0), &mut 0).is_err(), "no columns");
        assert!(read_graph(&conv(33, 33, 0), &mut 0).is_err(), "over the limit");
        assert!(read_graph(&conv(1, 1, 3), &mut 0).is_err(), "edge mode 3");
        assert!(read_graph(&conv(1, 1, 8), &mut 0).is_err(), "an unknown flag");
        // Turbulence flags and displacement channels with bits that mean nothing.
        let mut noise = vec![1, 0, OP_TURBULENCE, 0, 0];
        for v in [0.1, 0.1] {
            write_f32(&mut noise, v);
        }
        noise.extend_from_slice(&[3, 0, 0, 0, 0]);
        assert!(read_graph(&noise, &mut 0).is_ok());
        noise[4] = 4;
        assert!(read_graph(&noise, &mut 0).is_err(), "turbulence flag bit 2");
        let displace = |channels: u8| {
            let mut b = vec![1, 0, OP_DISPLACEMENT_MAP, 0, 0, 0];
            write_f32(&mut b, 1.0);
            write_f32(&mut b, 1.0);
            b.push(channels);
            b
        };
        assert!(read_graph(&displace(0b1110), &mut 0).is_ok());
        assert!(read_graph(&displace(0b1_0000), &mut 0).is_err(), "channel bits above the second pair");
        // A morphology operator that is neither erode nor dilate.
        assert!(read_graph(&[1, 0, OP_MORPHOLOGY, 0, 0, 7], &mut 0).is_err());
        // Unknown op, flags, input kind and transfer tag.
        assert!(read_graph(&[1, 0, 99, 0], &mut 0).is_err());
        assert!(read_graph(&[1, 0, OP_FLOOD, 0x80, 0, 0, 0, 0], &mut 0).is_err());
        assert!(read_graph(&[1, 0, OP_OFFSET, 0, 9], &mut 0).is_err());
        assert!(read_graph(&[1, 0, OP_COMPONENT_TRANSFER, 0, 0, 9], &mut 0).is_err());
        // A region without area.
        let mut flat = Vec::new();
        write_u16(&mut flat, 1);
        write_u8(&mut flat, OP_FLOOD);
        write_u8(&mut flat, FLAG_REGION);
        for v in [0.0, 0.0, 0.0, 5.0] {
            write_f32(&mut flat, v);
        }
        flat.extend_from_slice(&[1, 2, 3, 4]);
        assert!(read_graph(&flat, &mut 0).is_err());
        // Cut short.
        let mut full = Vec::new();
        write_graph(&mut full, &sample());
        for cut in [1, 5, full.len() / 2, full.len() - 1] {
            assert!(read_graph(&full[..cut], &mut 0).is_err(), "cut at {cut}");
        }
    }

    #[test]
    fn noise_and_displacement_keep_their_numbers_and_the_origin_is_not_stored() {
        let mut g = FilterGraph {
            nodes: vec![FilterNode::new(FilterOp::Turbulence { fractal: false, base_x: 0.5, base_y: 0.125, octaves: 255, seed: i32::MIN, stitch: false, origin: (33.0, 44.0) })],
        };
        let mut buf = Vec::new();
        write_graph(&mut buf, &g);
        assert_eq!(buf.len(), 2 + 2 + 1 + 4 + 4 + 1 + 4, "count, op, flags, flags byte, two f32, octaves, seed");
        let back = read_graph(&buf, &mut 0).unwrap();
        g.nodes[0].op = FilterOp::Turbulence { fractal: false, base_x: 0.5, base_y: 0.125, octaves: 255, seed: i32::MIN, stitch: false, origin: (0.0, 0.0) };
        assert_eq!(back, g);
    }

    #[test]
    fn lighting_keeps_its_light_and_drops_the_pixel_frame() {
        let op = FilterOp::Lighting {
            input: FilterInput::SourceAlpha,
            reflection: Reflection::Specular { constant: 0.5, exponent: 8.0 },
            surface_scale: -3.0,
            light: LightSource::Spot { x: 1.5, y: 2.5, z: 3.5, at_x: 0.0, at_y: 0.0, at_z: 0.0, focus: 4.0, cone: Some(15.0) },
            color: Color::rgb(1, 2, 3),
            scale: (4.0, -4.0),
            origin: (7.0, 9.0),
        };
        let mut buf = Vec::new();
        write_graph(&mut buf, &FilterGraph { nodes: vec![FilterNode::new(op)] });
        let back = read_graph(&buf, &mut 0).unwrap();
        let FilterOp::Lighting { scale, origin, reflection, light, .. } = back.nodes[0].op else { panic!() };
        assert_eq!((scale, origin), ((1.0, 1.0), (0.0, 0.0)), "the frame is set by scaled, not stored");
        assert_eq!(reflection, Reflection::Specular { constant: 0.5, exponent: 8.0 });
        assert!(matches!(light, LightSource::Spot { cone: Some(c), focus, .. } if c == 15.0 && focus == 4.0));
    }

    #[test]
    fn lighting_refuses_flags_that_mean_nothing() {
        let node = |flags: u8| {
            let mut b = vec![1, 0, OP_LIGHTING, 0, 0, flags, 1, 2, 3];
            for _ in 0..12 {
                write_f32(&mut b, 1.0);
            }
            b
        };
        assert!(read_graph(&node(0b0000), &mut 0).is_ok(), "diffuse distant");
        assert!(read_graph(&node(0b0011), &mut 0).is_ok(), "specular point");
        assert!(read_graph(&node(0b0100), &mut 0).is_ok(), "diffuse spot");
        assert!(read_graph(&node(0b1100), &mut 0).is_ok(), "diffuse spot with a cone");
        assert!(read_graph(&node(0b1010), &mut 0).is_err(), "a cone on a point light");
        assert!(read_graph(&node(0b1000), &mut 0).is_err(), "a cone on a distant light");
        assert!(read_graph(&node(0b0110), &mut 0).is_err(), "light kind 3");
        assert!(read_graph(&node(0b1_0000), &mut 0).is_err(), "a flag bit above the cone");
    }
}

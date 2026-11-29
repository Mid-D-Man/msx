// core/msx-svg-import/src/filter.rs
//! Filters by mapping onto layer effects.
//!
//! NOTICE: see docs/guide/svg-import.md, section "Filters". MSX has no filter
//! graph. A layer can carry blur, shadow and color matrix effects, so the
//! importer reads the filters that are a chain of `feGaussianBlur`,
//! `feColorMatrix`, `feDropShadow` and `feOffset` primitives (and the CSS
//! functions `blur()`, `drop-shadow()`, `grayscale()`, `sepia()`,
//! `saturate()`, `hue-rotate()`, `brightness()`, `contrast()`, `invert()` and
//! `opacity()`) and turns
//! each filter of the `filter` list into one layer: the effects, a clip to the
//! filter region, and the content inside. Everything else is reported and the
//! element is drawn without that filter.
//!
//! The layer sits inside the layer or group that carries the element
//! transform, so effect distances are in the element's own units and every
//! renderer scales them with the transform.

use std::collections::HashMap;

use msx_ast::{BlendMode, Color, ColorChannel, CompositeOp, LightSource, Reflection, ConvolveEdge, Effect, Element, FilterGraph, FilterInput, FilterNode, FilterOp, FilterRegion, Group, Layer, TransferFn, Transform};
use roxmltree::Node;

use crate::color_matrix as cm;
use crate::geom::BBox;
use crate::parse::{number_list, parse_color, parse_length, Unit};
use crate::style::Props;
use crate::{obb_fraction, parse_url_id, plain_rect, Importer, XLINK_NS};

/// One entry of a `filter` list, ready to wrap content.
#[derive(Debug, Clone)]
pub(crate) struct Step {
    pub effects: Vec<Effect>,
    /// The sum of the `feOffset` primitives. The content moves by this before
    /// the effects run, which gives the same picture as moving it in between.
    pub offset: (f64, f64),
    /// The filter region as a clip, `None` when the filter has no region.
    pub region: Option<Element>,
    /// The filter gives its region, so the content is cut to it before the
    /// effects run, as resvg does. A region left at its default holds the
    /// content nearly always, and the cut costs a layer.
    pub clip_source: bool,
}

impl Step {
    /// `kids` inside one layer with this filter applied.
    pub fn wrap(self, kids: Vec<Element>) -> Element {
        let mut kids = kids;
        if self.offset != (0.0, 0.0) {
            let transform = Some(Transform::Translate { x: self.offset.0, y: self.offset.1 });
            kids = vec![Element::Group(Group { children: kids, id: None, transform, style: None })];
        }
        // An effect at the edge of a small region sees nothing outside it.
        if let (Some(region), true) = (&self.region, self.clip_source && !kids.is_empty()) {
            let mut inner = Layer::new(kids);
            inner.clip_path = Some(vec![region.clone()]);
            kids = vec![Element::Layer(inner)];
        }
        let mut layer = Layer::new(kids);
        layer.effects = self.effects;
        layer.clip_path = self.region.map(|r| vec![r]);
        Element::Layer(layer)
    }
}

/// Why a `url()` of a `filter` list gave no filter.
#[derive(Debug)]
enum Bad {
    /// The element is not drawn, and the warning is already given.
    Hidden,
    /// The link points at nothing or at something that is not a filter. The
    /// text finishes "<element> ...". Such a link is skipped when other
    /// filters of the list work, as resvg does, and hides the element when it
    /// is all there is.
    Link(String),
}

/// What the `filter` property of one element comes to.
#[derive(Debug, Default)]
pub(crate) struct Resolved {
    /// The filters to apply, the first one innermost.
    pub steps: Vec<Step>,
    /// The element is not drawn at all (a filter that does not exist, an empty
    /// filter, a region without area).
    pub hidden: bool,
}

/// Wraps `kids` in the layers of `steps`, the first step innermost.
pub(crate) fn wrap_all(steps: Vec<Step>, kids: Vec<Element>) -> Vec<Element> {
    let mut kids = kids;
    for step in steps {
        kids = vec![step.wrap(kids)];
    }
    kids
}

/// How one blur primitive reads its `stdDeviation`.
#[derive(Debug, PartialEq)]
enum Deviation {
    /// Nothing to blur: empty, negative, zero, or more than two values. The
    /// input passes through.
    Skip,
    Even(f64),
    /// Different amounts per axis (x, y), one of them possibly 0.
    Uneven(f64, f64),
}

fn deviation(raw: Option<&str>, default: Option<f64>, scale: (f64, f64)) -> Deviation {
    let values = match raw {
        Some(s) => number_list(s),
        None => match default {
            Some(d) => vec![d],
            None => return Deviation::Skip,
        },
    };
    let (sx, sy) = match values.as_slice() {
        [v] => (*v, *v),
        [x, y] => (*x, *y),
        _ => return Deviation::Skip,
    };
    if sx < 0.0 || sy < 0.0 || (sx == 0.0 && sy == 0.0) {
        return Deviation::Skip;
    }
    let (sx, sy) = (sx * scale.0, sy * scale.1);
    if (sx - sy).abs() < 1e-9 {
        Deviation::Even(sx)
    } else {
        Deviation::Uneven(sx, sy)
    }
}

/// Splits on white space outside parentheses.
fn split_top_level(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0i32;
    let mut cur = String::new();
    for ch in s.chars() {
        match ch {
            '(' => {
                depth += 1;
                cur.push(ch);
            }
            ')' => {
                depth -= 1;
                cur.push(ch);
            }
            c if c.is_whitespace() && depth <= 0 => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(ch),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// `name(args)` as the lower case name and the text between the parentheses.
fn function(item: &str) -> Option<(String, &str)> {
    let open = item.find('(')?;
    let inner = item[open + 1..].strip_suffix(')')?;
    Some((item[..open].trim().to_ascii_lowercase(), inner))
}

/// One `feFuncR`, `feFuncG`, `feFuncB` or `feFuncA`. A `table` or `discrete`
/// without values, and an unknown `type`, leave the channel as it is.
fn transfer_function(node: &Node) -> TransferFn {
    let number = |name: &str, default: f64| number_attr(node, name).unwrap_or(default);
    // A list with a token that is not a number is no list at all.
    let values = || -> Vec<f64> {
        let raw = node.attribute("tableValues").unwrap_or("");
        let parsed: Option<Vec<f64>> = raw.split(|c: char| c == ',' || c.is_whitespace()).filter(|t| !t.is_empty()).map(|t| t.parse::<f64>().ok().filter(|v| v.is_finite())).collect();
        parsed.unwrap_or_default()
    };
    match node.attribute("type").map(str::trim) {
        Some("table") => match values() {
            v if v.is_empty() => TransferFn::Identity,
            v => TransferFn::Table(v),
        },
        Some("discrete") => match values() {
            v if v.is_empty() => TransferFn::Identity,
            v => TransferFn::Discrete(v),
        },
        Some("linear") => TransferFn::Linear { slope: number("slope", 1.0), intercept: number("intercept", 0.0) },
        Some("gamma") => TransferFn::Gamma { amplitude: number("amplitude", 1.0), exponent: number("exponent", 1.0), offset: number("offset", 0.0) },
        _ => TransferFn::Identity,
    }
}

fn split_color_opacity(color: Color, opacity: f64) -> (Color, f64) {
    let alpha = f64::from(color.a) / 255.0;
    (Color { a: 255, ..color }, (opacity * alpha).clamp(0.0, 1.0))
}

fn flood_opacity(v: Option<&String>) -> f64 {
    match v.map(|s| s.trim()) {
        Some(s) => obb_fraction(s).map(|o| o.clamp(0.0, 1.0)).unwrap_or(1.0),
        None => 1.0,
    }
}

impl<'a, 'i> Importer<'a, 'i> {
    /// The filters that apply to `node`, from its `filter` property.
    pub(crate) fn resolve_filter(&mut self, node: &Node<'a, 'i>, props: &Props, bbox: Option<BBox>) -> Resolved {
        let Some(value) = props.get("filter").map(|v| v.trim().to_string()).filter(|v| !v.is_empty() && v != "none") else {
            return Resolved::default();
        };
        let label = Self::label(node);
        let mut steps = Vec::new();
        // Filters that resolved, drawable here or not, and links that did not.
        let mut valid = 0usize;
        let mut bad_links = Vec::new();
        for item in split_top_level(&value) {
            if let Some(id) = parse_url_id(&item) {
                match self.filter_by_url(&label, &id, bbox) {
                    Ok(Some(step)) => {
                        valid += 1;
                        steps.push(step);
                    }
                    Ok(None) => valid += 1,
                    Err(Bad::Hidden) => return Resolved { steps: Vec::new(), hidden: true },
                    Err(Bad::Link(why)) => bad_links.push(why),
                }
            } else if let Some((name, args)) = function(&item) {
                match self.filter_function(node, &name, args) {
                    Ok(Some(step)) => {
                        valid += 1;
                        steps.push(step);
                    }
                    Ok(None) => valid += 1,
                    Err(why) => {
                        self.warn(format!("{label} uses filter: {item}, which is not supported ({why}); the filter property is ignored"));
                        return Resolved::default();
                    }
                }
            } else {
                self.warn(format!("{label} uses filter: {item}, which is not supported; the filter property is ignored"));
                return Resolved::default();
            }
        }
        if !bad_links.is_empty() && valid == 0 {
            for why in bad_links {
                self.warn(format!("{label} {why}; the element is not drawn"));
            }
            return Resolved { steps: Vec::new(), hidden: true };
        }
        for why in bad_links {
            self.warn(format!("{label} {why}; that entry of the list is skipped"));
        }
        Resolved { steps, hidden: false }
    }

    // ── CSS filter functions ─────────────────────────────────────────────────

    fn filter_function(&mut self, node: &Node<'a, 'i>, name: &str, args: &str) -> Result<Option<Step>, String> {
        // `em` in a filter function is the font size of the element.
        let font_size = self
            .inherited_prop(*node, "font-size")
            .and_then(|v| parse_length(&v))
            .map(|l| l.to_px(16.0, 16.0))
            .filter(|v| *v > 0.0)
            .unwrap_or(16.0);
        match name {
            "blur" => {
                let tokens = split_top_level(args);
                let radius = match tokens.as_slice() {
                    [] => 0.0,
                    [one] => length_px(one, font_size).ok_or("the radius must be a length")?,
                    _ => return Err("blur takes one length".into()),
                };
                if radius < 0.0 {
                    return Err("the radius must not be negative".into());
                }
                if radius == 0.0 {
                    return Ok(None);
                }
                Ok(Some(Step { effects: vec![Effect::Blur { radius }], offset: (0.0, 0.0), region: None, clip_source: false }))
            }
            "drop-shadow" => {
                if has_top_level_comma(args) {
                    return Err("the values must not be separated by commas".into());
                }
                let mut lengths = Vec::new();
                let mut color = None;
                for tok in split_top_level(args) {
                    if let Some(l) = parse_length(&tok).filter(|l| l.unit != Unit::Percent) {
                        lengths.push(l.to_px(font_size, 0.0));
                    } else if tok.eq_ignore_ascii_case("currentcolor") && color.is_none() {
                        color = Some(self.color_of(*node));
                    } else if let Some(c) = parse_color(&tok).filter(|_| color.is_none()) {
                        color = Some(c);
                    } else {
                        return Err(format!("cannot read {tok}"));
                    }
                }
                if !(2..=3).contains(&lengths.len()) {
                    return Err("drop-shadow needs two or three lengths".into());
                }
                let blur = lengths.get(2).copied().unwrap_or(0.0);
                if blur < 0.0 {
                    return Err("the blur must not be negative".into());
                }
                let (color, opacity) = split_color_opacity(color.unwrap_or_else(|| self.color_of(*node)), 1.0);
                let effect = Effect::DropShadow { offset_x: lengths[0], offset_y: lengths[1], blur_radius: blur, color, opacity };
                Ok(Some(Step { effects: vec![effect], offset: (0.0, 0.0), region: None, clip_source: false }))
            }
            "grayscale" | "sepia" | "saturate" | "brightness" | "contrast" | "invert" | "opacity" => {
                let amount = color_amount(args)?;
                let values = match name {
                    "grayscale" => cm::grayscale(amount),
                    "sepia" => cm::sepia(amount),
                    "saturate" => cm::saturate(amount),
                    "brightness" => cm::brightness(amount),
                    "contrast" => cm::contrast(amount),
                    "invert" => cm::invert(amount),
                    _ => cm::opacity(amount),
                };
                Ok(color_step(values))
            }
            "hue-rotate" => Ok(color_step(cm::hue_rotate(hue_angle(args)?))),
            other => Err(format!("{other}() has no layer effect")),
        }
    }

    /// Whether the primitives of a filter work in linear light, which is the
    /// default. `color-interpolation-filters` is inherited, so it can sit on
    /// the primitive, the filter or an ancestor.
    fn filters_in_linear_light(&self, prim: Node<'a, 'i>) -> bool {
        let mut cur = Some(prim);
        while let Some(n) = cur {
            // The attribute is not in the table of presentation attributes the
            // style code reads, so it is taken from the node, and a style
            // rule or a `style` attribute still wins over it.
            let from_style = self.props_for(n).get("color-interpolation-filters").cloned();
            let value = from_style.or_else(|| n.attribute("color-interpolation-filters").map(str::to_string));
            match value.as_deref().map(str::trim) {
                Some("sRGB") => return false,
                Some("linearRGB") => return true,
                _ => {}
            }
            cur = n.parent().filter(|p| p.is_element());
        }
        true
    }

    // ── Filter elements ──────────────────────────────────────────────────────

    /// `Ok(None)` when the filter cannot be used and the element is drawn
    /// without it, `Err` when the element is not drawn.
    fn filter_by_url(&mut self, label: &str, id: &str, bbox: Option<BBox>) -> Result<Option<Step>, Bad> {
        let Some(start) = self.ids.get(id).copied() else {
            return Err(Bad::Link(format!("uses the filter #{id}, which does not exist")));
        };
        if start.tag_name().name() != "filter" {
            return Err(Bad::Link(format!("uses #{id} as a filter, but it is a <{}>", start.tag_name().name())));
        }
        let chain = self.filter_chain(start);
        let attr = |name: &str| chain.iter().find_map(|n| n.attribute(name)).map(str::trim);

        let user_space = attr("filterUnits") == Some("userSpaceOnUse");
        let clip_source = ["x", "y", "width", "height"].iter().any(|name| attr(name).is_some());
        let region = if user_space {
            let (vw, vh) = self.vp;
            let get = |name: &str, base: f64, default: f64| attr(name).and_then(parse_length).map(|l| l.to_px(16.0, base)).unwrap_or(default);
            (get("x", vw, -0.1 * vw), get("y", vh, -0.1 * vh), get("width", vw, 1.2 * vw), get("height", vh, 1.2 * vh))
        } else {
            let Some(b) = bbox.filter(|b| b.w > 0.0 && b.h > 0.0) else {
                self.warn(format!("{label} uses the filter #{id} on something without area; the element is not drawn"));
                return Err(Bad::Hidden);
            };
            let f = |name: &str, default: f64| attr(name).and_then(obb_fraction).unwrap_or(default);
            (b.x + f("x", -0.1) * b.w, b.y + f("y", -0.1) * b.h, f("width", 1.2) * b.w, f("height", 1.2) * b.h)
        };
        if region.2 <= 0.0 || region.3 <= 0.0 {
            self.warn(format!("{label} uses the filter #{id}, whose region has no area; the element is not drawn"));
            return Err(Bad::Hidden);
        }

        let prims: Vec<Node<'a, 'i>> = chain
            .iter()
            .map(|n| n.children().filter(|c| c.is_element() && c.tag_name().name().starts_with("fe")).collect::<Vec<_>>())
            .find(|kids| !kids.is_empty())
            .unwrap_or_default();
        if prims.is_empty() {
            self.warn(format!("{label} uses the filter #{id}, which has no primitives; the element is not drawn"));
            return Err(Bad::Hidden);
        }

        let primitive_scale = if attr("primitiveUnits") == Some("objectBoundingBox") {
            match bbox.filter(|b| b.w > 0.0 && b.h > 0.0) {
                Some(b) => (b.w, b.h),
                None => return Err(Bad::Hidden),
            }
        } else {
            (1.0, 1.0)
        };

        let (x, y, w, h) = region;
        match self.filter_primitives(&prims, primitive_scale) {
            Ok((effects, offset)) => Ok(Some(Step { effects, offset, region: Some(plain_rect(x, y, x + w, y + h)), clip_source })),
            // A filter that is not a chain of single input effects becomes a graph.
            Err(chain_why) => {
                let object_units = attr("primitiveUnits") == Some("objectBoundingBox");
                match self.filter_graph(&prims, object_units, region, bbox) {
                    Ok(graph) => Ok(Some(Step { effects: vec![Effect::Graph(graph)], offset: (0.0, 0.0), region: Some(plain_rect(x, y, x + w, y + h)), clip_source })),
                    Err(graph_why) => {
                        // The graph reports the primitive it could not take. The chain
                        // reason is the better one when the graph failed on the same.
                        let why = if graph_why.is_empty() { chain_why } else { graph_why };
                        self.warn(format!("{label} uses the filter #{id}, which is not supported ({why}); drawn without it"));
                        Ok(None)
                    }
                }
            }
        }
    }

    /// The input a primitive reads. A name that no earlier primitive gave to
    /// its result falls back to the previous result (or the source graphic for
    /// the first primitive), and the standard inputs MSX has no layer for
    /// (`BackgroundImage`, `BackgroundAlpha`, `FillPaint`, `StrokePaint`) read the
    /// source graphic, as resvg does.
    fn graph_input(raw: Option<&str>, names: &HashMap<String, u16>, previous: FilterInput) -> FilterInput {
        match raw.map(str::trim) {
            Some("SourceGraphic") | Some("BackgroundImage") | Some("BackgroundAlpha") | Some("FillPaint") | Some("StrokePaint") => FilterInput::SourceGraphic,
            Some("SourceAlpha") => FilterInput::SourceAlpha,
            Some(name) if !name.is_empty() => names.get(name).map(|i| FilterInput::Node(*i)).unwrap_or(previous),
            _ => previous,
        }
    }

    /// The color of a `feFlood` with its opacity in the alpha.
    fn flood_color_of(&self, prim: Node<'a, 'i>) -> Color {
        let color = match self.flood_property(prim, "flood-color").as_deref().map(str::trim) {
            Some(s) if s.eq_ignore_ascii_case("currentcolor") => self.color_of(prim),
            Some(s) => parse_color(s).unwrap_or(Color::BLACK),
            None => Color::BLACK,
        };
        let opacity = flood_opacity(self.flood_property(prim, "flood-opacity").as_ref());
        let (color, opacity) = split_color_opacity(color, opacity);
        Color { a: (opacity * 255.0).round() as u8, ..color }
    }

    /// `feDiffuseLighting` and `feSpecularLighting`, as resvg reads them. The
    /// first light source child is the light, and a primitive without one is
    /// transparent black. `surfaceScale` and the constants are 1 when missing,
    /// `lighting-color` is white, and `kernelUnitLength` is not read. The
    /// positions of the light are in the user space of the filtered element,
    /// whatever `primitiveUnits` says.
    fn lighting_op(&self, prim: Node<'a, 'i>, input: FilterInput) -> FilterOp {
        let light_node = prim.children().find(|n| n.is_element() && matches!(n.tag_name().name(), "feDistantLight" | "fePointLight" | "feSpotLight"));
        let Some(light_node) = light_node else {
            return FilterOp::Flood { color: Color::rgba(0, 0, 0, 0) };
        };
        let num = |node: &Node, name: &str, default: f64| number_attr(node, name).unwrap_or(default);
        let light = match light_node.tag_name().name() {
            "feDistantLight" => LightSource::Distant { azimuth: num(&light_node, "azimuth", 0.0), elevation: num(&light_node, "elevation", 0.0) },
            "fePointLight" => LightSource::Point { x: num(&light_node, "x", 0.0), y: num(&light_node, "y", 0.0), z: num(&light_node, "z", 0.0) },
            _ => LightSource::Spot {
                x: num(&light_node, "x", 0.0),
                y: num(&light_node, "y", 0.0),
                z: num(&light_node, "z", 0.0),
                at_x: num(&light_node, "pointsAtX", 0.0),
                at_y: num(&light_node, "pointsAtY", 0.0),
                at_z: num(&light_node, "pointsAtZ", 0.0),
                focus: num(&light_node, "specularExponent", 1.0),
                cone: number_attr(&light_node, "limitingConeAngle"),
            },
        };
        let reflection = if prim.tag_name().name() == "feDiffuseLighting" {
            Reflection::Diffuse { constant: num(&prim, "diffuseConstant", 1.0) }
        } else {
            Reflection::Specular { constant: num(&prim, "specularConstant", 1.0), exponent: num(&prim, "specularExponent", 1.0) }
        };
        let color = match self.flood_property(prim, "lighting-color").as_deref().map(str::trim) {
            Some(s) if s.eq_ignore_ascii_case("currentcolor") => self.color_of(prim),
            Some(s) => parse_color(s).unwrap_or(Color::WHITE),
            None => Color::WHITE,
        };
        FilterOp::Lighting { input, reflection, surface_scale: num(&prim, "surfaceScale", 1.0), light, color: Color { a: 255, ..color }, scale: (1.0, 1.0), origin: (0.0, 0.0) }
    }

    /// `flood-color`, `flood-opacity` or `lighting-color` of a primitive. These
    /// are not inherited properties, so only the keyword `inherit` looks at the
    /// parent.
    fn flood_property(&self, prim: Node<'a, 'i>, name: &str) -> Option<String> {
        let mut cur = Some(prim);
        while let Some(n) = cur {
            match self.props_for(n).get(name).map(|v| v.trim().to_string()) {
                Some(v) if v == "inherit" => cur = n.parent().filter(|p| p.is_element()),
                other => return other,
            }
        }
        None
    }

    /// The region of a primitive, or `None` for the whole filter region. A
    /// value that is not given is the filter region's. In `objectBoundingBox`
    /// units `x` and `y` are fractions of the box measured from its corner, and
    /// `width` and `height` are fractions of its size.
    fn graph_region(&self, prim: Node<'a, 'i>, object_units: bool, filter_region: (f64, f64, f64, f64), bbox: Option<BBox>) -> Result<Option<FilterRegion>, String> {
        let any = ["x", "y", "width", "height"].iter().any(|a| prim.attribute(*a).is_some());
        if !any {
            return Ok(None);
        }
        let (vw, vh) = self.vp;
        let read = |name: &str, base: f64| -> Option<f64> {
            let raw = prim.attribute(name)?;
            if object_units { obb_fraction(raw) } else { parse_length(raw).map(|l| l.to_px(16.0, base)) }
        };
        let (x, y, w, h) = (read("x", vw), read("y", vh), read("width", vw), read("height", vh));
        let (fx, fy, fw, fh) = filter_region;
        let rect = if object_units {
            let b = bbox.filter(|b| b.w > 0.0 && b.h > 0.0).ok_or_else(|| "a primitive region in object units needs a box".to_string())?;
            (x.map_or(fx, |v| b.x + v * b.w), y.map_or(fy, |v| b.y + v * b.h), w.map_or(fw, |v| v * b.w), h.map_or(fh, |v| v * b.h))
        } else {
            (x.unwrap_or(fx), y.unwrap_or(fy), w.unwrap_or(fw), h.unwrap_or(fh))
        };
        if !(rect.2 > 0.0 && rect.3 > 0.0 && [rect.0, rect.1, rect.2, rect.3].iter().all(|v| v.is_finite())) {
            return Err(format!("{} has a region without area", prim.tag_name().name()));
        }
        Ok(Some(FilterRegion { x: rect.0, y: rect.1, width: rect.2, height: rect.3 }))
    }

    /// The primitives of a filter as a graph: every primitive MSX has a node
    /// for, with named results, standard inputs and primitive regions. An
    /// empty `Err` means the graph could not be built for the same reason the
    /// chain could not.
    fn filter_graph(&mut self, prims: &[Node<'a, 'i>], object_units: bool, region: (f64, f64, f64, f64), bbox: Option<BBox>) -> Result<FilterGraph, String> {
        let scale = if object_units {
            match bbox.filter(|b| b.w > 0.0 && b.h > 0.0) {
                Some(b) => (b.w, b.h),
                None => return Err(String::new()),
            }
        } else {
            (1.0, 1.0)
        };
        let mut nodes: Vec<FilterNode> = Vec::new();
        let mut names: HashMap<String, u16> = HashMap::new();
        for prim in prims {
            let tag = prim.tag_name().name();
            let previous = match nodes.len().checked_sub(1) {
                Some(i) => FilterInput::Node(i as u16),
                None => FilterInput::SourceGraphic,
            };
            let input = |attr: &str| Self::graph_input(prim.attribute(attr), &names, previous);
            let linear = self.filters_in_linear_light(*prim);
            let passthrough = |input: FilterInput| FilterOp::Offset { input, dx: 0.0, dy: 0.0 };
            // Primitives that make more than one node give the region and the
            // space to the last, which is the one the result name points at.
            let mut extra: Vec<FilterNode> = Vec::new();
            let op = match tag {
                "feGaussianBlur" => match deviation(prim.attribute("stdDeviation"), None, scale) {
                    Deviation::Skip => passthrough(input("in")),
                    Deviation::Even(r) => FilterOp::Blur { input: input("in"), rx: r, ry: r },
                    Deviation::Uneven(rx, ry) => FilterOp::Blur { input: input("in"), rx, ry },
                },
                "feOffset" => FilterOp::Offset { input: input("in"), dx: number_attr(prim, "dx").unwrap_or(0.0) * scale.0, dy: number_attr(prim, "dy").unwrap_or(0.0) * scale.1 },
                "feColorMatrix" => {
                    let values = prim.attribute("values").map(number_list);
                    let values = cm::from_primitive(prim.attribute("type"), values.as_deref());
                    if cm::is_identity(&values) {
                        passthrough(input("in"))
                    } else {
                        FilterOp::ColorMatrix { input: input("in"), values: cm::tidy(values) }
                    }
                }
                "feFlood" => FilterOp::Flood { color: self.flood_color_of(*prim) },
                "feComposite" => {
                    let op = match prim.attribute("operator").map(str::trim) {
                        Some("in") => CompositeOp::In,
                        Some("out") => CompositeOp::Out,
                        Some("atop") => CompositeOp::Atop,
                        Some("xor") => CompositeOp::Xor,
                        Some("arithmetic") => CompositeOp::Arithmetic {
                            k1: number_attr(prim, "k1").unwrap_or(0.0),
                            k2: number_attr(prim, "k2").unwrap_or(0.0),
                            k3: number_attr(prim, "k3").unwrap_or(0.0),
                            k4: number_attr(prim, "k4").unwrap_or(0.0),
                        },
                        _ => CompositeOp::Over,
                    };
                    FilterOp::Composite { a: input("in"), b: input("in2"), op }
                }
                "feMerge" => FilterOp::Merge {
                    inputs: prim
                        .children()
                        .filter(|c| c.is_element() && c.tag_name().name() == "feMergeNode")
                        .map(|c| Self::graph_input(c.attribute("in"), &names, previous))
                        .collect(),
                },
                "feBlend" => FilterOp::Blend {
                    a: input("in"),
                    b: input("in2"),
                    // `plus-lighter` is a compositing operator, not a blend mode of `feBlend`.
                    mode: prim.attribute("mode").map(str::trim).filter(|m| *m != "plus-lighter").and_then(BlendMode::from_css_name).unwrap_or(BlendMode::Normal),
                },
                "feComponentTransfer" => {
                    let mut funcs = [TransferFn::Identity, TransferFn::Identity, TransferFn::Identity, TransferFn::Identity];
                    for child in prim.children().filter(|c| c.is_element()) {
                        let slot = match child.tag_name().name() {
                            "feFuncR" => 0,
                            "feFuncG" => 1,
                            "feFuncB" => 2,
                            "feFuncA" => 3,
                            _ => continue,
                        };
                        // The last function of a channel wins.
                        funcs[slot] = transfer_function(&child);
                    }
                    FilterOp::ComponentTransfer { input: input("in"), funcs }
                }
                "feMorphology" => morphology_op(prim, input("in"), scale),
                "feTile" => FilterOp::Tile { input: input("in") },
                // A convolve matrix with a value that cannot work is skipped, as resvg does.
                "feConvolveMatrix" => convolve_op(prim, input("in")).unwrap_or_else(|| passthrough(input("in"))),
                "feTurbulence" => turbulence_op(prim),
                "feDiffuseLighting" | "feSpecularLighting" => self.lighting_op(*prim, input("in")),
                "feDisplacementMap" => displacement_op(prim, input("in"), input("in2"), scale),
                "feDropShadow" => {
                    // blur and offset the alpha of the input, color it, and put the input over it
                    let src = input("in");
                    let blur = match deviation(prim.attribute("stdDeviation"), Some(2.0), scale) {
                        Deviation::Skip => (0.0, 0.0),
                        Deviation::Even(r) => (r, r),
                        Deviation::Uneven(rx, ry) => (rx, ry),
                    };
                    let base = nodes.len() as u16;
                    let mut alpha = [0.0; 20];
                    alpha[18] = 1.0;
                    let mut n = vec![
                        FilterNode { op: FilterOp::ColorMatrix { input: src, values: alpha }, region: None, linear: false },
                        FilterNode { op: FilterOp::Blur { input: FilterInput::Node(base), rx: blur.0, ry: blur.1 }, region: None, linear },
                        FilterNode { op: FilterOp::Offset { input: FilterInput::Node(base + 1), dx: number_attr(prim, "dx").unwrap_or(2.0) * scale.0, dy: number_attr(prim, "dy").unwrap_or(2.0) * scale.1 }, region: None, linear },
                        FilterNode { op: FilterOp::Flood { color: self.flood_color_of(*prim) }, region: None, linear: false },
                        FilterNode { op: FilterOp::Composite { a: FilterInput::Node(base + 3), b: FilterInput::Node(base + 2), op: CompositeOp::In }, region: None, linear },
                    ];
                    let last = FilterOp::Merge { inputs: vec![FilterInput::Node(base + 4), src] };
                    extra.append(&mut n);
                    last
                }
                other => return Err(format!("{other} has no filter graph node")),
            };
            let mut region_of = self.graph_region(*prim, object_units, region, bbox)?;
            // A region is cut to the filter region, and one with nothing left gives a transparent node.
            let mut op = op;
            if let Some(r) = region_of {
                region_of = clip_region(r, region);
                if region_of.is_none() {
                    op = FilterOp::Flood { color: Color::rgba(0, 0, 0, 0) };
                }
            }
            if region_of.is_none() {
                match (tag, &op) {
                    // An offset without a region of its own takes the region of what it reads.
                    ("feOffset", FilterOp::Offset { input: FilterInput::Node(j), .. }) => {
                        region_of = nodes.get(usize::from(*j)).and_then(|n| n.region);
                    }
                    // These work on the pixels of their region, so they get the filter region
                    // and its edge is where the window stops. Stitched noise tiles over it.
                    ("feMorphology" | "feConvolveMatrix" | "feTurbulence" | "feDiffuseLighting" | "feSpecularLighting", _) => {
                        region_of = Some(FilterRegion { x: region.0, y: region.1, width: region.2, height: region.3 });
                    }
                    _ => {}
                }
            }
            nodes.append(&mut extra);
            nodes.push(FilterNode { op, region: region_of, linear });
            if nodes.len() > msx_ast::MAX_FILTER_NODES {
                return Err(format!("the filter has more than {} nodes", msx_ast::MAX_FILTER_NODES));
            }
            if let Some(r) = prim.attribute("result").map(str::trim).filter(|r| !r.is_empty()) {
                names.insert(r.to_string(), (nodes.len() - 1) as u16);
            }
        }
        let graph = FilterGraph { nodes };
        graph.validate().map_err(|e| e.to_string())?;
        Ok(graph)
    }

    /// The filter element and the filters it refers to through `href`, nearest first.
    fn filter_chain(&self, start: Node<'a, 'i>) -> Vec<Node<'a, 'i>> {
        let mut chain = vec![start];
        let mut cur = start;
        while chain.len() < 16 {
            let Some(next) = cur
                .attribute("href")
                .or_else(|| cur.attribute((XLINK_NS, "href")))
                .and_then(|h| h.trim().strip_prefix('#'))
                .and_then(|id| self.ids.get(id).copied())
                .filter(|n| n.tag_name().name() == "filter")
            else {
                break;
            };
            if chain.iter().any(|n| n.id() == next.id()) {
                break;
            }
            chain.push(next);
            cur = next;
        }
        chain
    }

    /// The effects and the offset of a primitive chain, or why it cannot be one.
    fn filter_primitives(&mut self, prims: &[Node<'a, 'i>], scale: (f64, f64)) -> Result<(Vec<Effect>, (f64, f64)), String> {
        let mut effects = Vec::new();
        let mut offset = (0.0, 0.0);
        let mut previous: Option<String> = None;
        for (index, prim) in prims.iter().enumerate() {
            let tag = prim.tag_name().name();
            let input = prim.attribute("in").map(str::trim);
            let from_source = index == 0 && matches!(input, None | Some("SourceGraphic"));
            let from_previous = index > 0 && (input.is_none() || (input.is_some() && input == previous.as_deref()));
            if !from_source && !from_previous {
                return Err(format!("{tag} reads {}", input.unwrap_or("an earlier result")));
            }
            if ["x", "y", "width", "height"].iter().any(|a| prim.attribute(*a).is_some()) {
                return Err(format!("{tag} has its own region"));
            }
            match tag {
                "feGaussianBlur" => match deviation(prim.attribute("stdDeviation"), None, scale) {
                    Deviation::Skip => {}
                    Deviation::Even(radius) => effects.push(Effect::Blur { radius }),
                    Deviation::Uneven(rx, ry) => effects.push(Effect::BlurXY { rx, ry }),
                },
                "feColorMatrix" => {
                    let values = prim.attribute("values").map(number_list);
                    let values = cm::from_primitive(prim.attribute("type"), values.as_deref());
                    if !cm::is_identity(&values) {
                        effects.push(Effect::ColorMatrix { values: cm::tidy(values), linear: self.filters_in_linear_light(*prim) });
                    }
                }
                "feOffset" => {
                    offset.0 += number_attr(prim, "dx").unwrap_or(0.0) * scale.0;
                    offset.1 += number_attr(prim, "dy").unwrap_or(0.0) * scale.1;
                }
                "feDropShadow" => {
                    let blur = match deviation(prim.attribute("stdDeviation"), Some(2.0), scale) {
                        Deviation::Skip => 0.0,
                        Deviation::Even(radius) => radius,
                        Deviation::Uneven(..) => return Err("a shadow with a different blur for each axis".into()),
                    };
                    let props = self.props_for(*prim);
                    let color = match props.get("flood-color").map(|s| s.trim()) {
                        Some(s) if s.eq_ignore_ascii_case("currentcolor") => self.color_of(*prim),
                        Some(s) => parse_color(s).unwrap_or(Color::BLACK),
                        None => Color::BLACK,
                    };
                    let (color, opacity) = split_color_opacity(color, flood_opacity(props.get("flood-opacity")));
                    effects.push(Effect::DropShadow {
                        offset_x: number_attr(prim, "dx").unwrap_or(2.0) * scale.0,
                        offset_y: number_attr(prim, "dy").unwrap_or(2.0) * scale.1,
                        blur_radius: blur,
                        color,
                        opacity,
                    });
                }
                other => return Err(format!("{other} has no layer effect")),
            }
            previous = prim.attribute("result").map(|r| r.trim().to_string());
        }
        Ok((effects, offset))
    }
}

/// `r` cut to the filter region `(x, y, width, height)`, or `None` when nothing is left.
fn clip_region(r: FilterRegion, f: (f64, f64, f64, f64)) -> Option<FilterRegion> {
    let (x0, y0) = (r.x.max(f.0), r.y.max(f.1));
    let (x1, y1) = ((r.x + r.width).min(f.0 + f.2), (r.y + r.height).min(f.1 + f.3));
    (x1 > x0 && y1 > y0).then_some(FilterRegion { x: x0, y: y0, width: x1 - x0, height: y1 - y0 })
}

/// `feMorphology`. The radius is one number or two, in user units. Like resvg,
/// a missing radius, an empty one and one with more than two numbers act as a
/// radius of 1, a zero in one place becomes 1, and a negative radius is not
/// read, so the default of 1 stays.
fn morphology_op(prim: &Node, input: FilterInput, scale: (f64, f64)) -> FilterOp {
    let dilate = prim.attribute("operator").map(str::trim) == Some("dilate");
    let (mut rx, mut ry) = (1.0, 1.0);
    if let Some(raw) = prim.attribute("radius") {
        let list = number_list(raw);
        let (mut a, mut b) = match list.as_slice() {
            [one] => (*one, *one),
            [x, y] => (*x, *y),
            _ => (0.0, 0.0),
        };
        if a == 0.0 {
            a = 1.0;
        }
        if b == 0.0 {
            b = 1.0;
        }
        if a >= 0.0 && b >= 0.0 {
            (rx, ry) = (a, b);
        }
    }
    FilterOp::Morphology { input, dilate, rx: rx * scale.0, ry: ry * scale.1 }
}

/// `feConvolveMatrix`, or `None` when its attributes cannot work: an `order`
/// that is not a whole number above zero, or a kernel with another count of
/// values than the order says. A `divisor` of zero and a target outside the
/// kernel are not errors, they fall back to the default, as in resvg.
/// `kernelUnitLength` is not read. The default divisor is the sum of the
/// kernel, or 1 when that is zero.
fn convolve_op(prim: &Node, input: FilterInput) -> Option<FilterOp> {
    let whole = |v: f64| (v.fract() == 0.0 && (1.0..=65535.0).contains(&v)).then_some(v as u16);
    let (columns, rows) = match prim.attribute("order") {
        None => (3, 3),
        Some(raw) => match number_list(raw).as_slice() {
            [n] => (whole(*n)?, whole(*n)?),
            [x, y] => (whole(*x)?, whole(*y)?),
            _ => return None,
        },
    };
    if usize::from(columns) * usize::from(rows) > msx_ast::MAX_KERNEL_VALUES {
        return None;
    }
    let kernel = number_list(prim.attribute("kernelMatrix")?);
    if kernel.len() != usize::from(columns) * usize::from(rows) {
        return None;
    }
    let sum = (kernel.iter().sum::<f64>() * 1000.0).round() / 1000.0;
    let default_divisor = if sum == 0.0 { 1.0 } else { sum };
    let divisor = number_attr(prim, "divisor").filter(|d| *d != 0.0).unwrap_or(default_divisor);
    let target = |name: &str, order: u16| -> u16 {
        let t = number_attr(prim, name).map_or(i32::from(order / 2), |v| v as i32);
        if (0..i32::from(order)).contains(&t) { t as u16 } else { order / 2 }
    };
    let edge = match prim.attribute("edgeMode").map(str::trim) {
        Some("none") => ConvolveEdge::None,
        Some("wrap") => ConvolveEdge::Wrap,
        _ => ConvolveEdge::Duplicate,
    };
    Some(FilterOp::ConvolveMatrix {
        input,
        columns,
        rows,
        kernel,
        divisor,
        bias: number_attr(prim, "bias").unwrap_or(0.0),
        target_x: target("targetX", columns),
        target_y: target("targetY", rows),
        edge,
        preserve_alpha: prim.attribute("preserveAlpha").map(str::trim) == Some("true"),
    })
}

/// `feTurbulence`. Like resvg, `baseFrequency` is one number or two and is 0 0
/// when it is missing, malformed or negative in either place (the whole
/// attribute is then not valid), `numOctaves` is rounded and a negative count
/// is 1, `seed` is cut to a whole number, and a `type` other than
/// `fractalNoise` is `turbulence`. The frequency does not follow
/// `primitiveUnits`.
fn turbulence_op(prim: &Node) -> FilterOp {
    let fractal = prim.attribute("type").map(str::trim) == Some("fractalNoise");
    let (mut base_x, mut base_y) = match prim.attribute("baseFrequency").map(number_list).as_deref() {
        Some([n]) => (*n, *n),
        Some([x, y]) => (*x, *y),
        _ => (0.0, 0.0),
    };
    if base_x < 0.0 || base_y < 0.0 {
        (base_x, base_y) = (0.0, 0.0);
    }
    let octaves = match number_attr(prim, "numOctaves").map(f64::round) {
        None => 1,
        Some(n) if n < 0.0 => 1,
        Some(n) => n.min(255.0) as u8,
    };
    let seed = number_attr(prim, "seed").map_or(0, |v| v.trunc().clamp(f64::from(i32::MIN), f64::from(i32::MAX)) as i32);
    FilterOp::Turbulence { fractal, base_x, base_y, octaves, seed, stitch: prim.attribute("stitchTiles").map(str::trim) == Some("stitch"), origin: (0.0, 0.0) }
}

/// `feDisplacementMap`. The scale is in user units, and in `objectBoundingBox`
/// units it is multiplied by the mean of the box sides, as resvg does. A
/// channel selector other than `R`, `G` or `B` is `A`.
fn displacement_op(prim: &Node, input: FilterInput, map: FilterInput, scale: (f64, f64)) -> FilterOp {
    let channel = |name: &str| match prim.attribute(name).map(str::trim) {
        Some("R") => ColorChannel::R,
        Some("G") => ColorChannel::G,
        Some("B") => ColorChannel::B,
        _ => ColorChannel::A,
    };
    let amount = number_attr(prim, "scale").unwrap_or(0.0) * (scale.0 + scale.1) / 2.0;
    FilterOp::DisplacementMap { input, map, scale_x: amount, scale_y: amount, x: channel("xChannelSelector"), y: channel("yChannelSelector") }
}

/// The one amount of a color function, a number or a percentage, 1 when there
/// is none. A negative amount is an error, as in the Filter Effects
/// specification.
fn color_amount(args: &str) -> Result<f64, String> {
    let tokens = split_top_level(args);
    let value = match tokens.as_slice() {
        [] => return Ok(1.0),
        [one] => match one.strip_suffix('%') {
            Some(p) => p.trim().parse::<f64>().map(|v| v / 100.0),
            None => one.parse::<f64>(),
        },
        _ => return Err("a color function takes one amount".into()),
    };
    match value {
        Ok(v) if v.is_finite() && v >= 0.0 => Ok(v),
        Ok(_) => Err("the amount must not be negative".into()),
        Err(_) => Err("the amount must be a number or a percentage".into()),
    }
}

/// The angle of `hue-rotate()` in degrees, 0 when there is none. A number
/// without a unit is degrees.
fn hue_angle(args: &str) -> Result<f64, String> {
    let tokens = split_top_level(args);
    let one = match tokens.as_slice() {
        [] => return Ok(0.0),
        [one] => one.as_str(),
        _ => return Err("hue-rotate takes one angle".into()),
    };
    let (number, scale) = if let Some(n) = one.strip_suffix("deg") {
        (n, 1.0)
    } else if let Some(n) = one.strip_suffix("grad") {
        (n, 0.9)
    } else if let Some(n) = one.strip_suffix("rad") {
        (n, 180.0 / std::f64::consts::PI)
    } else if let Some(n) = one.strip_suffix("turn") {
        (n, 360.0)
    } else {
        (one, 1.0)
    };
    match number.trim().parse::<f64>() {
        Ok(v) if v.is_finite() => Ok(v * scale),
        _ => Err("the angle must be a number with deg, grad, rad or turn".into()),
    }
}

/// A color function as a step, or nothing when the matrix changes no color.
/// The CSS functions work on sRGB values.
fn color_step(values: cm::Matrix) -> Option<Step> {
    if cm::is_identity(&values) {
        return None;
    }
    Some(Step { effects: vec![Effect::ColorMatrix { values: cm::tidy(values), linear: false }], offset: (0.0, 0.0), region: None, clip_source: false })
}

fn has_top_level_comma(s: &str) -> bool {
    let mut depth = 0i32;
    for ch in s.chars() {
        match ch {
            '(' => depth += 1,
            ')' => depth -= 1,
            ',' if depth <= 0 => return true,
            _ => {}
        }
    }
    false
}

fn number_attr(node: &Node, name: &str) -> Option<f64> {
    node.attribute(name).and_then(|s| s.trim().parse::<f64>().ok()).filter(|v| v.is_finite())
}

fn length_px(s: &str, font_size: f64) -> Option<f64> {
    parse_length(s).filter(|l| l.unit != Unit::Percent).map(|l| l.to_px(font_size, 0.0))
}

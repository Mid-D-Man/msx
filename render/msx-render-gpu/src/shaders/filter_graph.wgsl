// render/msx-render-gpu/src/shaders/filter_graph.wgsl
// ============================================================================
// NOTICE: Full documentation, design decisions, and fix history for this file
// live in docs/guide/rendering-backends.md, section "The GPU filter graph"
// ============================================================================
//
// One pass of a filter graph node. A single entry point runs the operation in
// `params.op` on `tex_a` (and `tex_b`) with `textureLoad`, so every pixel is
// read exactly and nothing is filtered by a sampler. Every texture is
// premultiplied RGBA and the same size as the layer.

struct Params {
    op: u32,
    // 1: `a` holds linear light, 2: `b` holds linear light, 4: clip to `rect`,
    // 8: final pass (color held to alpha).
    flags: u32,
    want_lin: u32,
    mode: u32,
    size: vec2<i32>,
    dir: vec2<i32>,
    rect: vec4<i32>,
    tile: vec4<i32>,
    f0: vec4<f32>,
    f1: vec4<f32>,
    f2: vec4<f32>,
    f3: vec4<f32>,
    f4: vec4<f32>,
    i0: vec4<i32>,
    i1: vec4<i32>,
};

@group(0) @binding(0) var<uniform> p: Params;
@group(0) @binding(1) var tex_a: texture_2d<f32>;
@group(0) @binding(2) var tex_b: texture_2d<f32>;
@group(0) @binding(3) var<storage, read> extra: array<f32>;

const OP_COPY: u32 = 0u;
const OP_FLOOD: u32 = 1u;
const OP_COMPOSITE: u32 = 2u;
const OP_BLEND: u32 = 3u;
const OP_OFFSET: u32 = 4u;
const OP_BLUR: u32 = 5u;
const OP_MATRIX: u32 = 6u;
const OP_TRANSFER: u32 = 7u;
const OP_MORPH: u32 = 8u;
const OP_TILE: u32 = 9u;
const OP_CONVOLVE: u32 = 10u;
const OP_DISPLACE: u32 = 11u;
const OP_ALPHA: u32 = 12u;
const OP_NOISE: u32 = 13u;
const OP_LIGHT: u32 = 14u;

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> @builtin(position) vec4<f32> {
    // One triangle that covers the target.
    let x = f32(i32(i & 1u) * 4 - 1);
    let y = f32(i32(i >> 1u) * 4 - 1);
    return vec4<f32>(x, y, 0.0, 1.0);
}

fn to_linear1(c: f32) -> f32 {
    if (c <= 0.04045) { return c / 12.92; }
    return pow((c + 0.055) / 1.055, 2.4);
}

fn to_srgb1(c: f32) -> f32 {
    if (c <= 0.0031308) { return c * 12.92; }
    return 1.055 * pow(c, 1.0 / 2.4) - 0.055;
}

// The color of `px` in linear light or sRGB values. A pixel with no alpha is
// left as it is.
fn convert(px: vec4<f32>, from_lin: bool, to_lin: bool) -> vec4<f32> {
    if (from_lin == to_lin || px.a <= 0.0) { return px; }
    let c = clamp(px.rgb / px.a, vec3<f32>(0.0), vec3<f32>(1.0));
    var o: vec3<f32>;
    if (to_lin) {
        o = vec3<f32>(to_linear1(c.r), to_linear1(c.g), to_linear1(c.b));
    } else {
        o = vec3<f32>(to_srgb1(c.r), to_srgb1(c.g), to_srgb1(c.b));
    }
    return vec4<f32>(o * px.a, px.a);
}

fn inside(x: i32, y: i32) -> bool {
    return x >= 0 && y >= 0 && x < p.size.x && y < p.size.y;
}

fn load_a(x: i32, y: i32) -> vec4<f32> {
    if (!inside(x, y)) { return vec4<f32>(0.0); }
    return textureLoad(tex_a, vec2<i32>(x, y), 0);
}

fn load_b(x: i32, y: i32) -> vec4<f32> {
    if (!inside(x, y)) { return vec4<f32>(0.0); }
    return textureLoad(tex_b, vec2<i32>(x, y), 0);
}

fn read_a(x: i32, y: i32) -> vec4<f32> {
    return convert(load_a(x, y), (p.flags & 1u) != 0u, p.want_lin != 0u);
}

fn read_b(x: i32, y: i32) -> vec4<f32> {
    return convert(load_b(x, y), (p.flags & 2u) != 0u, p.want_lin != 0u);
}

fn straight(px: vec4<f32>) -> vec4<f32> {
    if (px.a > 0.0) {
        return vec4<f32>(clamp(px.rgb / px.a, vec3<f32>(0.0), vec3<f32>(1.0)), px.a);
    }
    return vec4<f32>(0.0);
}

fn premul(s: vec4<f32>) -> vec4<f32> {
    let a = clamp(s.a, 0.0, 1.0);
    return vec4<f32>(clamp(s.rgb, vec3<f32>(0.0), vec3<f32>(1.0)) * a, a);
}

fn rem_euclid(v: i32, m: i32) -> i32 {
    return ((v % m) + m) % m;
}

// Round half away from zero, as Rust does. WGSL `round` goes to even.
fn round_away(v: f32) -> f32 {
    return sign(v) * floor(abs(v) + 0.5);
}

fn in_rect(x: i32, y: i32) -> bool {
    return x >= p.rect.x && x < p.rect.z && y >= p.rect.y && y < p.rect.w;
}

// Mirrors `hard_light` in core/msx-render-core/src/blend.rs exactly:
// `if cs <= 0.5 { multiply(cb, 2*cs) } else { screen(cb, 2*cs-1) }`,
// inlined rather than calling separate multiply/screen functions since
// WGSL has no operator overloading to keep them one-liners the way the
// Rust versions are.
fn hard_light(cb: f32, cs: f32) -> f32 {
    if (cs <= 0.5) {
        return cb * (2.0 * cs);
    }
    let s = 2.0 * cs - 1.0;
    return cb + s - cb * s;
}

// Mirrors `soft_light` in blend.rs exactly, including its own
// `cb <= 0.25` split for the `d` term.
fn soft_light(cb: f32, cs: f32) -> f32 {
    if (cs <= 0.5) {
        return cb - (1.0 - 2.0 * cs) * cb * (1.0 - cb);
    }
    var d: f32;
    if (cb <= 0.25) {
        d = ((16.0 * cb - 12.0) * cb + 4.0) * cb;
    } else {
        d = sqrt(cb);
    }
    return cb + (2.0 * cs - 1.0) * (d - cb);
}

// `mode` values match `msx_ast::BlendMode`'s own `#[repr(u8)]`
// discriminants exactly (`layer.rs` passes `layer.blend_mode as u32`
// straight through, no remapping table) — Normal (0) is never actually
// routed to this shader (see layer.rs's `composite`), so `default`
// falling back to plain `cs` only matters if that invariant is ever
// broken, not a case this shader is expected to hit in practice.
fn blend_channel(cb: f32, cs: f32, mode: u32) -> f32 {
    switch mode {
        case 1u: { return cb * cs; }                         // Multiply
        case 2u: { return cb + cs - cb * cs; }                // Screen
        case 3u: { return hard_light(cs, cb); }               // Overlay = HardLight(Cs,Cb)
        case 4u: { return min(cb + cs, 1.0); }                // Add
        case 5u: { return soft_light(cb, cs); }               // SoftLight
        case 6u: { return hard_light(cb, cs); }               // HardLight
        case 7u: { return abs(cb - cs); }                     // Difference
        case 8u: { return cb + cs - 2.0 * cb * cs; }          // Exclusion
        case 9u: { return min(cb, cs); }                      // Darken
        case 10u: { return max(cb, cs); }                     // Lighten
        case 11u: { return max(cb - cs, 0.0); }               // Subtract
        case 12u: {                                           // Divide
            if (cs <= 0.0) { return 1.0; }
            return min(cb / cs, 1.0);
        }
        case 13u: {                                           // ColorDodge
            if (cb <= 0.0) { return 0.0; }
            if (cs >= 1.0) { return 1.0; }
            return min(cb / (1.0 - cs), 1.0);
        }
        case 14u: {                                           // ColorBurn
            if (cb >= 1.0) { return 1.0; }
            if (cs <= 0.0) { return 0.0; }
            return 1.0 - min((1.0 - cb) / cs, 1.0);
        }
        default: { return cs; }
    }
}

// Non-separable helpers. They mirror `lum`, `clip_color`, `set_lum` and
// `set_sat` in msx-render-core/src/blend.rs (the W3C formulas).
fn lum(c: vec3<f32>) -> f32 {
    return 0.3 * c.r + 0.59 * c.g + 0.11 * c.b;
}

fn sat(c: vec3<f32>) -> f32 {
    return max(c.r, max(c.g, c.b)) - min(c.r, min(c.g, c.b));
}

fn clip_color(c: vec3<f32>) -> vec3<f32> {
    let l = lum(c);
    let n = min(c.r, min(c.g, c.b));
    let x = max(c.r, max(c.g, c.b));
    var out = c;
    if (n < 0.0) {
        out = vec3<f32>(l) + (out - vec3<f32>(l)) * l / (l - n);
    }
    if (x > 1.0) {
        out = vec3<f32>(l) + (out - vec3<f32>(l)) * (1.0 - l) / (x - l);
    }
    return out;
}

fn set_lum(c: vec3<f32>, l: f32) -> vec3<f32> {
    let d = l - lum(c);
    return clip_color(c + vec3<f32>(d));
}

fn set_sat(c: vec3<f32>, s: f32) -> vec3<f32> {
    let mx = max(c.r, max(c.g, c.b));
    let mn = min(c.r, min(c.g, c.b));
    if (mx > mn) {
        let k = s / (mx - mn);
        return (c - vec3<f32>(mn)) * k;
    }
    return vec3<f32>(0.0);
}

// The blend function on all three channels. Modes 15 to 18 (Hue,
// Saturation, Color, Luminosity) need the whole color, everything else
// goes channel by channel through `blend_channel`.
fn blend_rgb(cb: vec3<f32>, cs: vec3<f32>, mode: u32) -> vec3<f32> {
    switch mode {
        case 15u: { return set_lum(set_sat(cs, sat(cb)), lum(cb)); }   // Hue
        case 16u: { return set_lum(set_sat(cb, sat(cs)), lum(cb)); }   // Saturation
        case 17u: { return set_lum(cs, lum(cb)); }                     // Color
        case 18u: { return set_lum(cb, lum(cs)); }                     // Luminosity
        default: {
            return vec3<f32>(
                blend_channel(cb.r, cs.r, mode),
                blend_channel(cb.g, cs.g, mode),
                blend_channel(cb.b, cs.b, mode),
            );
        }
    }
}

fn transfer(c: f32, channel: i32) -> f32 {
    let base = u32(channel) * 8u;
    let kind = u32(extra[base]);
    let p0 = extra[base + 1u];
    let p1 = extra[base + 2u];
    let p2 = extra[base + 3u];
    let off = u32(extra[base + 4u]);
    let len = i32(extra[base + 5u]);
    var v = c;
    if (kind == 1u && len > 0) {
        let n = len - 1;
        if (n == 0) {
            v = extra[off];
        } else {
            let k = min(i32(floor(c * f32(n))), n - 1);
            let v0 = extra[off + u32(k)];
            let v1 = extra[off + u32(k) + 1u];
            v = v0 + (c - f32(k) / f32(n)) * f32(n) * (v1 - v0);
        }
    } else if (kind == 2u && len > 0) {
        v = extra[off + u32(min(i32(floor(c * f32(len))), len - 1))];
    } else if (kind == 3u) {
        v = p0 * c + p1;
    } else if (kind == 4u) {
        v = p0 * pow(c, p1) + p2;
    }
    return clamp(v, 0.0, 1.0);
}

fn composite_op(x: vec4<f32>, y: vec4<f32>) -> vec4<f32> {
    let aa = x.a;
    let ba = y.a;
    switch (p.mode) {
        case 0u: { return x + y * (1.0 - aa); }
        case 1u: { return x * ba; }
        case 2u: { return x * (1.0 - ba); }
        case 3u: { return x * ba + y * (1.0 - aa); }
        case 4u: { return x * (1.0 - ba) + y * (1.0 - aa); }
        default: {
            let r = clamp(p.f0.x * x * y + p.f0.y * x + p.f0.z * y + vec4<f32>(p.f0.w), vec4<f32>(0.0), vec4<f32>(1.0));
            return vec4<f32>(min(r.rgb, vec3<f32>(r.a)), r.a);
        }
    }
}

fn blend_op(top: vec4<f32>, base: vec4<f32>) -> vec4<f32> {
    let asrc = top.a;
    let ab = base.a;
    if (asrc <= 0.0) { return base; }
    if (p.mode == 19u) { return min(base + top, vec4<f32>(1.0)); }
    let cs = top.rgb / max(asrc, 0.0001);
    let cb = base.rgb / max(ab, 0.0001);
    let blended = blend_rgb(cb, cs, p.mode);
    let rgb = (1.0 - asrc) * base.rgb + (1.0 - ab) * top.rgb + asrc * ab * blended;
    let a = asrc + ab * (1.0 - asrc);
    return premul(vec4<f32>(rgb / max(a, 0.0001), a));
}

fn blur_op(x: i32, y: i32) -> vec4<f32> {
    let sigma = p.f0.x;
    let radius = min(i32(ceil(sigma * 3.0)), 128);
    var sum = vec4<f32>(0.0);
    var total = 0.0;
    for (var i: i32 = -radius; i <= radius; i = i + 1) {
        let w = exp(-f32(i * i) / (2.0 * sigma * sigma));
        sum = sum + load_a(x + p.dir.x * i, y + p.dir.y * i) * w;
        total = total + w;
    }
    return sum / total;
}

fn morph_op(x: i32, y: i32) -> vec4<f32> {
    if (!in_rect(x, y)) { return load_a(x, y); }
    let back = p.i0.x;
    let dilate = p.mode == 1u;
    var lo: i32;
    var hi: i32;
    var at: i32;
    if (p.dir.x != 0) { lo = p.rect.x; hi = p.rect.z; at = x; } else { lo = p.rect.y; hi = p.rect.w; at = y; }
    let first = max(at - back, lo);
    let last = min(at + back - 1, hi - 1);
    var best = load_a(x + p.dir.x * (first - at), y + p.dir.y * (first - at));
    for (var i: i32 = first + 1; i <= last; i = i + 1) {
        let v = load_a(x + p.dir.x * (i - at), y + p.dir.y * (i - at));
        if (dilate) { best = max(best, v); } else { best = min(best, v); }
    }
    return best;
}

fn convolve_op(x: i32, y: i32) -> vec4<f32> {
    if (!in_rect(x, y)) { return load_a(x, y); }
    let cols = p.i0.x;
    let rows = p.i0.y;
    let tx = p.i0.z;
    let ty = p.i0.w;
    let edge = p.i1.x;
    let keep_alpha = p.i1.y != 0;
    let w = p.rect.z - p.rect.x;
    let h = p.rect.w - p.rect.y;
    let rx = x - p.rect.x;
    let ry = y - p.rect.y;
    var sum = vec4<f32>(0.0);
    for (var oy: i32 = 0; oy < rows; oy = oy + 1) {
        for (var ox: i32 = 0; ox < cols; ox = ox + 1) {
            var px = rx - tx + ox;
            var py = ry - ty + oy;
            if (edge == 0) {
                if (px < 0 || px >= w || py < 0 || py >= h) { continue; }
            } else if (edge == 1) {
                px = clamp(px, 0, w - 1);
                py = clamp(py, 0, h - 1);
            } else {
                px = rem_euclid(px, w);
                py = rem_euclid(py, h);
            }
            let k = extra[u32((rows - 1 - oy) * cols + (cols - 1 - ox))];
            var s = read_a(px + p.rect.x, py + p.rect.y);
            if (keep_alpha) {
                s = vec4<f32>(straight(s).rgb, s.a);
            }
            sum = sum + s * k;
        }
    }
    let divisor = p.f0.x;
    let bias = p.f0.y;
    var raw = sum.a / divisor + bias;
    if (keep_alpha) {
        let own = read_a(x, y);
        raw = own.a;
    }
    let a = clamp(raw, 0.0, 1.0);
    var rgb = sum.rgb / divisor + vec3<f32>(bias * raw);
    if (keep_alpha) {
        rgb = clamp(rgb, vec3<f32>(0.0), vec3<f32>(1.0)) * a;
    } else {
        rgb = clamp(rgb, vec3<f32>(0.0), vec3<f32>(a));
    }
    return vec4<f32>(rgb, a);
}

fn channel_of(m: vec4<f32>, c: i32) -> f32 {
    let alpha = m.a;
    if (c == 3) { return alpha; }
    if (alpha <= 0.0) { return 0.0; }
    return clamp(m[c] / alpha, 0.0, 1.0);
}

fn displace_op(x: i32, y: i32) -> vec4<f32> {
    if (!in_rect(x, y)) { return vec4<f32>(0.0); }
    let m = read_b(x, y);
    let sx = i32(round_away(p.f0.x * (channel_of(m, p.i0.x) - 0.5)) + f32(x));
    let sy = i32(round_away(p.f0.y * (channel_of(m, p.i0.y) - 0.5)) + f32(y));
    return load_a(sx, sy);
}


// ---- feTurbulence ---------------------------------------------------------
// The Perlin code of the SVG 1.1 specification. `extra` holds the 256 selector
// entries as u32 bits, then 256 gradients of 8 floats (the x components of the
// four channels, then their y components), then four i32 per octave for the
// stitch (width, height, wrap x, wrap y). `p.f0` is (frequency x, frequency y,
// origin x, origin y) and `p.i0` is (octaves, fractal, stitch).

fn nz_sel(b: i32) -> i32 {
    return i32(bitcast<u32>(extra[u32(b & 255)]));
}

fn nz_grad(entry: i32, k: i32) -> f32 {
    return extra[256u + u32(entry) * 8u + u32(k)];
}

fn nz_stitch(octave: i32, field: u32) -> i32 {
    return bitcast<i32>(extra[2304u + u32(octave) * 4u + field]);
}

fn s_curve(t: f32) -> f32 {
    return t * t * (3.0 - 2.0 * t);
}

fn quantize(v: f32) -> f32 {
    return clamp(floor(v * 255.0 + 0.5) / 255.0, 0.0, 1.0);
}

fn nz_half(g00: i32, g10: i32, g01: i32, g11: i32, k: i32, r00: f32, r10: f32, r01: f32, r11: f32, sx: f32, sy: f32) -> f32 {
    let d00 = nz_grad(g00, k) * r00;
    let d10 = nz_grad(g10, k) * r10;
    let d01 = nz_grad(g01, k) * r01;
    let d11 = nz_grad(g11, k) * r11;
    let a = d00 + (d10 - d00) * sx;
    let b = d01 + (d11 - d01) * sx;
    return a + (b - a) * sy;
}

fn noise_op(x: i32, y: i32) -> vec4<f32> {
    if (!in_rect(x, y)) { return vec4<f32>(0.0); }
    let octaves = p.i0.x;
    let fractal = p.i0.y != 0;
    let stitch = p.i0.z != 0;
    let point = (vec2<f32>(f32(x), f32(y)) - p.f0.zw) * p.f0.xy;
    var sum = vec4<f32>(0.0);
    var factor = 1.0;
    for (var o: i32 = 0; o < octaves; o = o + 1) {
        // The cell is 4096 plus the floor and the offset is what is left, so the
        // 4096 does not cost the offset any bits.
        let uy = point.y * factor;
        let ux = point.x * factor;
        let fy = floor(uy);
        let fx = floor(ux);
        let ry0 = uy - fy;
        let rx0 = ux - fx;
        var by0 = 4096 + i32(fy);
        var by1 = by0 + 1;
        var bx0 = 4096 + i32(fx);
        var bx1 = bx0 + 1;
        if (stitch) {
            let sw = nz_stitch(o, 0u);
            let sh = nz_stitch(o, 1u);
            let wx = nz_stitch(o, 2u);
            let wy = nz_stitch(o, 3u);
            if (by0 >= wy) { by0 = by0 - sh; }
            if (by1 >= wy) { by1 = by1 - sh; }
            if (bx0 >= wx) { bx0 = bx0 - sw; }
            if (bx1 >= wx) { bx1 = bx1 - sw; }
        }
        let i = nz_sel(bx0);
        let j = nz_sel(bx1);
        let g00 = nz_sel(i + (by0 & 255));
        let g10 = nz_sel(j + (by0 & 255));
        let g01 = nz_sel(i + (by1 & 255));
        let g11 = nz_sel(j + (by1 & 255));
        let sx = s_curve(rx0);
        let sy = s_curve(ry0);
        let rx1 = rx0 - 1.0;
        let ry1 = ry0 - 1.0;
        let weight = 1.0 / factor;
        for (var c: i32 = 0; c < 4; c = c + 1) {
            var v = nz_half(g00, g10, g01, g11, c, rx0, rx1, rx0, rx1, sx, sy) + nz_half(g00, g10, g01, g11, c + 4, ry0, ry0, ry1, ry1, sx, sy);
            if (!fractal) { v = abs(v); }
            sum[c] = sum[c] + v * weight;
        }
        factor = factor * 2.0;
    }
    var v4 = sum;
    if (fractal) { v4 = (sum + vec4<f32>(1.0)) * 0.5; }
    let alpha = quantize(clamp(v4.a, 0.0, 1.0));
    let rgb = clamp(v4.rgb, vec3<f32>(0.0), vec3<f32>(1.0)) * alpha;
    return vec4<f32>(quantize(rgb.r), quantize(rgb.g), quantize(rgb.b), alpha);
}

// ---- feDiffuseLighting and feSpecularLighting -------------------------------
// The alpha of `tex_a` is a height map. `p.i0` is (model: 0 diffuse 1 specular,
// beam: 0 distant 1 point 2 spot, has cone), `p.f0` is (constant, exponent,
// surface scale, focus), `p.f1` is (color, cosine of the cone), `p.f2` is
// (scale x, scale y, origin x, origin y), `p.f3` is the unit direction of a
// distant light or of the axis of a spot, and `p.f4` the position of a point
// or spot light.

fn a_px(rx: i32, ry: i32) -> f32 {
    return load_a(p.rect.x + rx, p.rect.y + ry).a;
}

// A row of the node rectangle continued past its ends on a straight line.
fn a_ext(rx: i32, ry: i32, w: i32) -> f32 {
    if (rx >= 0 && rx < w) { return a_px(rx, ry); }
    if (w > 1) {
        if (rx < 0) { return 2.0 * a_px(0, ry) - a_px(1, ry); }
        return 2.0 * a_px(w - 1, ry) - a_px(w - 2, ry);
    }
    return a_px(0, ry);
}

fn unit(v: f32) -> f32 {
    if (v != v) { return 0.0; }
    return clamp(v, 0.0, 1.0);
}

fn pow0(base: f32, exponent: f32) -> f32 {
    if (exponent == 0.0) { return 1.0; }
    return pow(base, exponent);
}

fn light_op(x: i32, y: i32) -> vec4<f32> {
    if (!in_rect(x, y)) { return vec4<f32>(0.0); }
    let w = p.rect.z - p.rect.x;
    let h = p.rect.w - p.rect.y;
    let rx = x - p.rect.x;
    let ry = y - p.rect.y;

    let has_above = ry > 0;
    let has_below = ry + 1 < h;
    var wa = 0.0;
    if (has_above) { wa = 1.0; }
    var wb = 0.0;
    if (has_below) { wb = 1.0; }
    var ra = ry;
    if (has_above) { ra = ry - 1; }
    var rb = ry;
    if (has_below) { rb = ry + 1; }
    let rows_scale = 1.0 / (wa + 2.0 + wb);
    let span = wa + wb;
    var ds = 0.0;
    if (span > 0.0) { ds = 2.0 / span; }

    let slope_x = ((a_ext(rx + 1, ra, w) - a_ext(rx - 1, ra, w)) * wa
        + (a_ext(rx + 1, ry, w) - a_ext(rx - 1, ry, w)) * 2.0
        + (a_ext(rx + 1, rb, w) - a_ext(rx - 1, rb, w)) * wb) * rows_scale;
    var slope_y: f32;
    if (w == 1) {
        slope_y = ds * (a_ext(0, rb, w) - a_ext(0, ra, w));
    } else if (rx == 0) {
        slope_y = (2.0 * ds * (a_ext(0, rb, w) - a_ext(0, ra, w)) + ds * (a_ext(1, rb, w) - a_ext(1, ra, w))) / 3.0;
    } else if (rx == w - 1) {
        slope_y = (2.0 * ds * (a_ext(w - 1, rb, w) - a_ext(w - 1, ra, w)) + ds * (a_ext(w - 2, rb, w) - a_ext(w - 2, ra, w))) / 3.0;
    } else {
        slope_y = (ds * (a_ext(rx - 1, rb, w) - a_ext(rx - 1, ra, w))
            + ds * (a_ext(rx, rb, w) - a_ext(rx, ra, w)) * 2.0
            + ds * (a_ext(rx + 1, rb, w) - a_ext(rx + 1, ra, w))) * 0.25;
    }

    let surface_scale = p.f0.z;
    let scale = p.f2.xy;
    let nx = slope_x * (-surface_scale * scale.x);
    let ny = slope_y * (-surface_scale * scale.y);
    let nlen = 1.0 / sqrt(nx * nx + ny * ny + 1.0);
    let normal = vec3<f32>(nx * nlen, ny * nlen, nlen);
    let user = vec2<f32>((f32(x) - p.f2.z) / scale.x, (f32(y) - p.f2.w) / scale.y);
    let point = vec3<f32>(user, a_px(rx, ry) * surface_scale);

    var to_light = p.f3.xyz;
    var intensity = 1.0;
    if (p.i0.y != 0) {
        let d = p.f4.xyz - point;
        let inverse_distance = 1.0 / sqrt(dot(d, d));
        let l = d * inverse_distance;
        to_light = l;
        if (p.i0.y == 2) {
            let s = p.f3.xyz;
            let cosine = -dot(l, s);
            var lit_part = 0.0;
            if (cosine > 0.0) { lit_part = pow0(cosine, p.f0.w); }
            intensity = lit_part;
            if (p.i0.z != 0) {
                let dx = (cosine * l.x + s.x) * inverse_distance * (1.0 / scale.x);
                let dy = (cosine * l.y + s.y) * inverse_distance * (1.0 / scale.y);
                let change = sqrt(dx * dx + dy * dy);
                let coverage = unit((cosine - p.f1.w) / change + 0.5);
                intensity = lit_part * coverage;
            }
        }
    }

    let constant = p.f0.x;
    var rgba: vec4<f32>;
    if (p.i0.x == 0) {
        let factor = dot(normal, to_light) * intensity * constant;
        rgba = vec4<f32>(unit(factor * p.f1.x), unit(factor * p.f1.y), unit(factor * p.f1.z), 1.0);
    } else {
        let hz = to_light.z + 1.0;
        let hl = 1.0 / sqrt(to_light.x * to_light.x + to_light.y * to_light.y + hz * hz);
        let cosine = (normal.x * to_light.x + normal.y * to_light.y + normal.z * hz) * hl;
        let factor = pow0(max(cosine, 0.0), p.f0.y) * intensity * constant;
        let r = unit(factor * p.f1.x);
        let g = unit(factor * p.f1.y);
        let b = unit(factor * p.f1.z);
        rgba = vec4<f32>(r, g, b, max(r, max(g, b)));
    }
    return vec4<f32>(quantize(rgba.r), quantize(rgba.g), quantize(rgba.b), quantize(rgba.a));
}

@fragment
fn fs_main(@builtin(position) pos: vec4<f32>) -> @location(0) vec4<f32> {
    let x = i32(pos.x);
    let y = i32(pos.y);
    var out = vec4<f32>(0.0);
    switch (p.op) {
        case 0u: { out = read_a(x, y); }
        case 1u: { out = p.f0; }
        case 2u: { out = composite_op(read_a(x, y), read_b(x, y)); }
        case 3u: { out = blend_op(read_a(x, y), read_b(x, y)); }
        case 4u: { out = load_a(x - p.i0.x, y - p.i0.y); }
        case 5u: { out = blur_op(x, y); }
        case 6u: {
            let s = straight(read_a(x, y));
            out = premul(vec4<f32>(dot(p.f0, s) + p.f4.x, dot(p.f1, s) + p.f4.y, dot(p.f2, s) + p.f4.z, dot(p.f3, s) + p.f4.w));
        }
        case 7u: {
            let s = straight(read_a(x, y));
            out = premul(vec4<f32>(transfer(s.r, 0), transfer(s.g, 1), transfer(s.b, 2), transfer(s.a, 3)));
        }
        case 8u: { out = morph_op(x, y); }
        case 9u: {
            let tw = p.tile.z - p.tile.x;
            let th = p.tile.w - p.tile.y;
            if (tw > 0 && th > 0) {
                out = load_a(p.tile.x + rem_euclid(x - p.tile.x, tw), p.tile.y + rem_euclid(y - p.tile.y, th));
            }
        }
        case 10u: { out = convolve_op(x, y); }
        case 11u: { out = displace_op(x, y); }
        case 13u: { out = noise_op(x, y); }
        case 14u: { out = light_op(x, y); }
        default: { out = vec4<f32>(0.0, 0.0, 0.0, load_a(x, y).a); }
    }
    if ((p.flags & 4u) != 0u && !in_rect(x, y)) {
        out = vec4<f32>(0.0);
    }
    if ((p.flags & 8u) != 0u) {
        out = vec4<f32>(min(out.rgb, vec3<f32>(out.a)), out.a);
    }
    return out;
}

// examples/shaders/aurora.wgsl
// Referenced by examples/aurora_emblem.msx ("aurora" shader def). A night sky
// with two curtains of aurora and a field of twinkling stars.
//
// The uniforms match the def in the order it declares them: speed (f32),
// resolution (vec2), then the time that the renderer appends.
//
// Every use of time goes through the angle `t` below, as an offset that
// travels a circle (cos t, sin t) or as a phase of a sine, and every harmonic
// is a whole multiple of t. The picture therefore returns to its start after
// LOOP_SECONDS, which is what the 4 second GIF export of the examples needs.
struct Uniforms {
    speed:      f32,
    resolution: vec2<f32>,
    time:       f32,
}

@group(0) @binding(0) var<uniform> u: Uniforms;

const LOOP_SECONDS: f32 = 4.0;
const TAU: f32 = 6.283185307;

fn hash21(p: vec2<f32>) -> f32 {
    var q = fract(p * vec2<f32>(123.34, 456.21));
    q += dot(q, q + 45.32);
    return fract(q.x * q.y);
}

fn vnoise(p: vec2<f32>) -> f32 {
    let i = floor(p);
    let f = fract(p);
    let a = hash21(i);
    let b = hash21(i + vec2<f32>(1.0, 0.0));
    let c = hash21(i + vec2<f32>(0.0, 1.0));
    let d = hash21(i + vec2<f32>(1.0, 1.0));
    let w = f * f * (3.0 - 2.0 * f);
    return mix(mix(a, b, w.x), mix(c, d, w.x), w.y);
}

fn fbm(p: vec2<f32>) -> f32 {
    var v = 0.0;
    var a = 0.5;
    var q = p;
    for (var i = 0; i < 5; i = i + 1) {
        v = v + a * vnoise(q);
        q = q * 2.03 + vec2<f32>(17.1, 9.2);
        a = a * 0.5;
    }
    return v;
}

// One curtain: a band that waves across the sky and brightens in streaks.
fn curtain(p: vec2<f32>, uv: vec2<f32>, t: f32, seed: f32) -> f32 {
    let drift = vec2<f32>(cos(t + seed), sin(t + seed)) * 0.55;
    let w = fbm(p * vec2<f32>(0.8, 1.6) + drift + vec2<f32>(seed * 3.1, 0.0));
    let wave = uv.y + 0.28 * sin(p.x * 1.7 + w * 4.0 + seed) - (0.34 + 0.22 * seed);
    let band = exp(-wave * wave * 38.0);
    let rays = 0.55 + 0.45 * sin(p.x * 16.0 + w * 9.0 + 2.0 * t);
    return band * rays * smoothstep(0.0, 0.25, w);
}

@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = frag.xy / u.resolution;
    let aspect = u.resolution.x / u.resolution.y;
    let cycles = max(round(u.speed), 1.0);
    let t = u.time * cycles * (TAU / LOOP_SECONDS);

    let sky = mix(vec3<f32>(0.006, 0.010, 0.040), vec3<f32>(0.020, 0.085, 0.130), uv.y * uv.y);
    let p = vec2<f32>(uv.x * aspect * 2.0, uv.y * 2.0);

    let green  = vec3<f32>(0.10, 0.95, 0.55);
    let violet = vec3<f32>(0.60, 0.25, 1.00);
    let c1 = curtain(p, uv, t, 0.0);
    let c2 = curtain(p + vec2<f32>(3.7, 1.1), uv, t, 1.0);
    var col = sky + green * c1 * 0.8 + violet * c2 * 0.7 + vec3<f32>(0.10, 0.30, 0.45) * c1 * c2;

    // Stars: a soft round dot in the middle of some cells, each with its own twinkle phase.
    let cell = floor(frag.xy / 4.0);
    let s = hash21(cell);
    let phase = hash21(cell + vec2<f32>(7.0, 3.0)) * TAU;
    let off = fract(frag.xy / 4.0) - vec2<f32>(0.5, 0.5);
    let dot_mask = exp(-dot(off, off) * 22.0);
    let star = step(0.9935, s) * dot_mask * (0.55 + 0.45 * sin(t + phase)) * (1.0 - 0.7 * uv.y);
    col = col + vec3<f32>(0.85, 0.92, 1.0) * star * 1.2;

    col = vec3<f32>(1.0) - exp(-col * 1.5);
    return vec4<f32>(col, 1.0);
}

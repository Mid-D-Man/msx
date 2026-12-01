// examples/shaders/liquid_metal.wgsl
// Referenced by examples/aurora_emblem.msx ("metal" shader def), as the fill
// of the title text. Molten chrome: a flowing height field gives a normal, the
// normal reflects a small studio sky, and a thin film of rainbow colors rides
// on the grazing angles.
//
// The uniforms are speed (f32), resolution (vec2) and the appended time. The
// shader reads the position on the canvas, so one pattern runs across all of the
// letters instead of restarting in each glyph. Time enters only as circles of
// the angle `t`, so the picture closes over LOOP_SECONDS like the others.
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
    for (var i = 0; i < 3; i = i + 1) {
        v = v + a * vnoise(q);
        q = q * 2.07 + vec2<f32>(11.3, 4.7);
        a = a * 0.5;
    }
    return v;
}

fn height(p: vec2<f32>, t: f32) -> f32 {
    let o = vec2<f32>(cos(t), sin(t)) * 0.6;
    let w = fbm(p * 0.7 + o);
    return fbm(p * 1.15 + vec2<f32>(w, -w) * 1.4 + vec2<f32>(sin(2.0 * t), cos(2.0 * t)) * 0.25);
}

@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let uv = frag.xy / u.resolution;
    let aspect = u.resolution.x / u.resolution.y;
    let cycles = max(round(u.speed), 1.0);
    let t = u.time * cycles * (TAU / LOOP_SECONDS);

    let p = vec2<f32>(uv.x * aspect, uv.y) * 2.6;
    let e = 0.03;
    let h0 = height(p, t);
    let hx = height(p + vec2<f32>(e, 0.0), t);
    let hy = height(p + vec2<f32>(0.0, e), t);
    let n = normalize(vec3<f32>(-(hx - h0) / e * 0.55, -(hy - h0) / e * 0.55, 1.0));

    // The eye looks straight down the z axis.
    let view = vec3<f32>(0.0, 0.0, 1.0);
    let r = 2.0 * n.z * n - view;

    // A small studio: dark floor, bright horizon band, white softbox overhead.
    let up = r.y * 0.5 + 0.5;
    let horizon = smoothstep(0.30, 0.52, up + 0.12 * sin(r.x * 8.0)) - smoothstep(0.55, 0.78, up);
    var env = mix(vec3<f32>(0.04, 0.05, 0.09), vec3<f32>(0.55, 0.70, 0.95), up);
    env = env + vec3<f32>(1.0) * horizon * 0.9;
    env = env + vec3<f32>(1.0) * smoothstep(0.86, 0.97, up);

    let fres = pow(1.0 - n.z, 1.6);
    let film = 0.5 + 0.5 * cos(TAU * (vec3<f32>(0.0, 0.33, 0.67) + fres * 1.6 + h0 * 0.7));
    var col = env * 0.85 + film * (0.12 + fres * 1.0);

    let light = normalize(vec3<f32>(-0.45, -0.55, 0.70));
    let half_v = normalize(light + view);
    col = col + vec3<f32>(1.0, 0.97, 0.92) * pow(max(dot(n, half_v), 0.0), 70.0) * 1.1;

    return vec4<f32>(clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}

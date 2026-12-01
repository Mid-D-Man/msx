// examples/shaders/portal.wgsl
// Referenced by examples/aurora_emblem.msx ("portal" shader def), as the fill
// of the SDF ring. A swirl of three spiral arms in magenta and cyan, with a
// white-hot crest on every arm.
//
// The uniforms are speed (f32), resolution (vec2), center (vec2), radius (f32)
// and the appended time. The center and radius are in canvas pixels, so the
// swirl lines up with the ring however the scene moves it. The arms turn by a
// whole number of turns over LOOP_SECONDS, which closes the loop.
struct Uniforms {
    speed:      f32,
    resolution: vec2<f32>,
    center:     vec2<f32>,
    radius:     f32,
    time:       f32,
}

@group(0) @binding(0) var<uniform> u: Uniforms;

const LOOP_SECONDS: f32 = 4.0;
const TAU: f32 = 6.283185307;

@fragment
fn fs_main(@builtin(position) frag: vec4<f32>) -> @location(0) vec4<f32> {
    let d = frag.xy - u.center;
    let r = length(d) / u.radius;
    let a = atan2(d.y, d.x);
    let cycles = max(round(u.speed), 1.0);
    let t = u.time * cycles * (TAU / LOOP_SECONDS);

    // Three arms that wind outward and turn with time.
    let arms = 0.5 + 0.5 * sin(a * 3.0 - r * 11.0 + t);
    // A second, finer weave that turns the other way.
    let weave = 0.5 + 0.5 * sin(a * 9.0 + r * 5.0 - 2.0 * t);
    let v = clamp(arms * 0.75 + weave * 0.25, 0.0, 1.0);

    let magenta = vec3<f32>(0.95, 0.15, 0.70);
    let cyan = vec3<f32>(0.10, 0.90, 1.00);
    var col = mix(magenta, cyan, smoothstep(0.15, 0.85, v));
    col = col + vec3<f32>(1.0, 0.95, 1.0) * pow(arms, 8.0) * 0.8;
    col = col * (0.75 + 0.25 * sin(r * 20.0 - 2.0 * t));
    return vec4<f32>(clamp(col, vec3<f32>(0.0), vec3<f32>(1.0)), 1.0);
}

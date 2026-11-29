// render/msx-render-cpu/src/filter_noise.rs
//! The noise of `FilterOp::Turbulence`, on the Perlin code of the SVG 1.1
//! specification.
//!
//! NOTICE: see docs/guide/layers.md, section "Filter graph". The lattice is
//! built from the seed as the reference code does, with the redraw of
//! Filter Effects 1 left out, which is what the browsers and resvg do too. The
//! noise of a pixel is read at its top left corner. The result is straight
//! color and alpha held to 0 to 1, premultiplied and rounded to 8 bits.

use rayon::prelude::*;

/// Later octaves change the result by less than 2^-24, so a node stops here.
const MAX_OCTAVES: u8 = 24;
const B_SIZE: usize = 0x100;
const PERLIN_N: f64 = 4096.0;

const RAND_M: i64 = 2_147_483_647;
const RAND_A: i64 = 16_807;
const RAND_Q: i64 = 127_773;
const RAND_R: i64 = 2_836;

/// What `noise_cells` needs to know about a node. The frequencies are cycles
/// per pixel and the origin is where the layer origin lies in pixels.
pub(crate) struct Noise {
    pub fractal: bool,
    pub frequency: (f64, f64),
    pub octaves: u8,
    pub seed: i32,
    pub origin: (f64, f64),
    /// The pixels `(x0, y0, x1, y1)` the noise tiles, when it is stitched.
    pub stitch_tile: Option<(i64, i64, i64, i64)>,
}

struct Lattice {
    selector: [u8; B_SIZE],
    /// Per entry the x components of the four channels, then their y components.
    gradients: Vec<[f32; 8]>,
}

fn setup_seed(seed: i64) -> i64 {
    let seed = if seed <= 0 { -(seed % (RAND_M - 1)) + 1 } else { seed };
    seed.min(RAND_M - 1)
}

fn random(seed: i64) -> i64 {
    let result = RAND_A * (seed % RAND_Q) - RAND_R * (seed / RAND_Q);
    if result <= 0 { result + RAND_M } else { result }
}

impl Lattice {
    fn new(seed: i32) -> Lattice {
        let mut state = setup_seed(i64::from(seed));
        let mut next = || {
            state = random(state);
            state
        };
        let mut component = || ((next() % (2 * B_SIZE as i64)) - B_SIZE as i64) as f64 / B_SIZE as f64;
        let mut gradients = vec![[0.0f32; 8]; B_SIZE];
        for channel in 0..4 {
            for gradient in &mut gradients {
                let (x, y) = (component(), component());
                let length = (x * x + y * y).sqrt();
                // A zero vector stays zero, where the reference code divides by zero.
                let (x, y) = if length > 0.0 { (x / length, y / length) } else { (x, y) };
                gradient[channel] = x as f32;
                gradient[channel + 4] = y as f32;
            }
        }
        let mut selector = [0u8; B_SIZE];
        for (i, s) in selector.iter_mut().enumerate() {
            *s = i as u8;
        }
        for i in (1..B_SIZE).rev() {
            let j = (next() % B_SIZE as i64) as usize;
            selector.swap(i, j);
        }
        Lattice { selector, gradients }
    }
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
    if frequency / low < high / frequency { low } else { high }
}

/// The frequencies after stitching and the wrap values of every octave.
fn stitches(noise: &Noise, octaves: usize) -> ((f64, f64), Vec<Option<Stitch>>) {
    let mut frequency = noise.frequency;
    let mut out = vec![None; octaves];
    let Some((x0, y0, x1, y1)) = noise.stitch_tile else { return (frequency, out) };
    let (w, h) = ((x1 - x0) as f64, (y1 - y0) as f64);
    if w <= 0.0 || h <= 0.0 {
        return (frequency, out);
    }
    frequency = (stitch_frequency(frequency.0.abs(), w), stitch_frequency(frequency.1.abs(), h));
    let start_x = (x0 as f64 - noise.origin.0) * frequency.0;
    let start_y = (y0 as f64 - noise.origin.1) * frequency.1;
    let (width, height) = ((w * frequency.0 + 0.5) as i64, (h * frequency.1 + 0.5) as i64);
    let mut stitch = Stitch { width, height, wrap_x: (start_x + PERLIN_N + width as f64) as i64, wrap_y: (start_y + PERLIN_N + height as f64) as i64 };
    for slot in &mut out {
        *slot = Some(stitch);
        stitch = Stitch {
            width: stitch.width.wrapping_mul(2),
            height: stitch.height.wrapping_mul(2),
            wrap_x: stitch.wrap_x.wrapping_mul(2).wrapping_sub(PERLIN_N as i64),
            wrap_y: stitch.wrap_y.wrapping_mul(2).wrapping_sub(PERLIN_N as i64),
        };
    }
    (frequency, out)
}

/// The lattice cell of `t` and the offset inside it.
fn lattice_cell(t: f64) -> (i64, f32) {
    let cell = t.trunc();
    let offset = if t.is_finite() { t - cell } else { 0.0 };
    (cell as i64, offset as f32)
}

fn s_curve(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

fn wrap(b: i64, wrap: i64, size: i64) -> i64 {
    if b >= wrap { b.wrapping_sub(size) } else { b }
}

/// The noise for the pixels of `rect = (x0, y0, x1, y1)`: four premultiplied
/// `f32` per pixel in 0 to 1, row by row, in the space the caller tags it with.
pub(crate) fn noise_cells(rect: (usize, usize, usize, usize), noise: &Noise) -> Vec<f32> {
    let (x0, y0, x1, y1) = rect;
    let (w, h) = (x1 - x0, y1 - y0);
    let mut out = vec![0.0f32; w * h * 4];
    if w == 0 || h == 0 {
        return out;
    }
    let lattice = Lattice::new(noise.seed);
    let octaves = usize::from(noise.octaves.min(MAX_OCTAVES));
    let (frequency, stitches) = stitches(noise, octaves);
    let sel = |b: u8| lattice.selector[usize::from(b)];
    let points: Vec<f64> = (x0..x1).map(|x| (x as f64 - noise.origin.0) * frequency.0).collect();
    let quantize = |v: f32| ((v * 255.0 + 0.5).floor() / 255.0).clamp(0.0, 1.0);

    out.par_chunks_mut(w * 4).enumerate().for_each(|(row, line)| {
        let point_y = ((y0 + row) as f64 - noise.origin.1) * frequency.1;
        let mut sums = vec![[0.0f32; 4]; w];
        let mut factor = 1.0f64;
        for stitch in &stitches {
            let (mut by0, ry0) = lattice_cell(point_y * factor + PERLIN_N);
            let mut by1 = by0.wrapping_add(1);
            if let Some(s) = stitch {
                by0 = wrap(by0, s.wrap_y, s.height);
                by1 = wrap(by1, s.wrap_y, s.height);
            }
            let (by0, by1) = (by0 as u8, by1 as u8);
            let sy = s_curve(ry0);
            let ry1 = ry0 - 1.0;
            let weight = (1.0 / factor) as f32;
            for (point_x, sum) in points.iter().zip(sums.iter_mut()) {
                let (mut bx0, rx0) = lattice_cell(point_x * factor + PERLIN_N);
                let mut bx1 = bx0.wrapping_add(1);
                if let Some(s) = stitch {
                    bx0 = wrap(bx0, s.wrap_x, s.width);
                    bx1 = wrap(bx1, s.wrap_x, s.width);
                }
                let (i, j) = (sel(bx0 as u8), sel(bx1 as u8));
                let corner = |a: u8, b: u8| &lattice.gradients[usize::from(sel(a.wrapping_add(b)))];
                let (g00, g10, g01, g11) = (corner(i, by0), corner(j, by0), corner(i, by1), corner(j, by1));
                let sx = s_curve(rx0);
                let rx1 = rx0 - 1.0;
                for (c, total) in sum.iter_mut().enumerate() {
                    // The x and y products are interpolated apart, as the reference vectors do.
                    let half = |k: usize, (r00, r10, r01, r11): (f32, f32, f32, f32)| {
                        let (d00, d10, d01, d11) = (g00[k] * r00, g10[k] * r10, g01[k] * r01, g11[k] * r11);
                        let a = d00 + (d10 - d00) * sx;
                        let b = d01 + (d11 - d01) * sx;
                        a + (b - a) * sy
                    };
                    let value = half(c, (rx0, rx1, rx0, rx1)) + half(c + 4, (ry0, ry0, ry1, ry1));
                    let value = if noise.fractal { value } else { value.abs() };
                    *total += value * weight;
                }
            }
            factor *= 2.0;
        }
        for (sum, px) in sums.iter().zip(line.chunks_exact_mut(4)) {
            let channel = |v: f32| if noise.fractal { (v + 1.0) * 0.5 } else { v };
            let alpha = quantize(channel(sum[3]).clamp(0.0, 1.0));
            for k in 0..3 {
                px[k] = quantize(channel(sum[k]).clamp(0.0, 1.0) * alpha);
            }
            px[3] = alpha;
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn spec(fractal: bool, frequency: (f64, f64), octaves: u8, seed: i32) -> Noise {
        Noise { fractal, frequency, octaves, seed, origin: (0.0, 0.0), stitch_tile: None }
    }

    #[test]
    fn the_seed_gives_the_lattice_of_the_reference_code() {
        // The first draw of the generator for seed 1 is 16807 * 1, and the seed is held to 1 to 2147483646.
        assert_eq!(setup_seed(0), 1);
        assert_eq!(setup_seed(-20), 21);
        assert_eq!(setup_seed(i64::from(i32::MAX)), RAND_M - 1);
        assert_eq!(random(1), 16_807);
        assert_eq!(random(RAND_M - 1), RAND_M - 16_807, "a result at or below zero gets the modulus added");
        let a = Lattice::new(7);
        let b = Lattice::new(7);
        let c = Lattice::new(8);
        assert_eq!(a.selector, b.selector);
        assert_ne!(a.selector, c.selector);
        let mut seen = a.selector.to_vec();
        seen.sort_unstable();
        assert!(seen.iter().enumerate().all(|(i, v)| usize::from(*v) == i), "the selector is a permutation");
        for g in &a.gradients {
            for c in 0..4 {
                let len = g[c].hypot(g[c + 4]);
                assert!((len - 1.0).abs() < 1e-5 || len == 0.0, "{len}");
            }
        }
    }

    #[test]
    fn noise_is_the_same_every_time_and_follows_the_seed() {
        let rect = (0, 0, 16, 16);
        let a = noise_cells(rect, &spec(false, (0.1, 0.1), 2, 5));
        assert_eq!(a, noise_cells(rect, &spec(false, (0.1, 0.1), 2, 5)));
        assert_ne!(a, noise_cells(rect, &spec(false, (0.1, 0.1), 2, 6)));
        assert!(a.iter().all(|v| (0.0..=1.0).contains(v)));
        for px in a.chunks_exact(4) {
            assert!(px[0] <= px[3] + 1e-6 && px[1] <= px[3] + 1e-6 && px[2] <= px[3] + 1e-6, "premultiplied: {px:?}");
        }
    }

    #[test]
    fn no_frequency_and_no_octaves_give_the_flat_answers() {
        let rect = (0, 0, 4, 4);
        // No frequency reads the lattice at its corner: the noise is zero there.
        let turb = noise_cells(rect, &spec(false, (0.0, 0.0), 3, 0));
        assert!(turb.iter().all(|v| *v == 0.0), "turbulence is transparent black");
        let fractal = noise_cells(rect, &spec(true, (0.0, 0.0), 3, 0));
        let half = (0.5f32 * 255.0 + 0.5).floor() / 255.0;
        assert!(fractal.chunks_exact(4).all(|p| p[3] == half && (p[0] - half * half).abs() < 0.01), "fractal noise of nothing is half gray at half alpha");
        // Zero octaves sum nothing, the same as no noise.
        assert_eq!(noise_cells(rect, &spec(false, (0.3, 0.3), 0, 1)), turb);
        // More than the cap changes nothing.
        let capped = noise_cells(rect, &spec(true, (0.3, 0.3), MAX_OCTAVES, 1));
        assert_eq!(capped, noise_cells(rect, &spec(true, (0.3, 0.3), 200, 1)));
    }

    #[test]
    fn a_pixel_does_not_depend_on_the_rectangle_it_is_drawn_in() {
        let all = noise_cells((0, 0, 12, 9), &spec(true, (0.07, 0.11), 3, 3));
        let part = noise_cells((4, 2, 9, 7), &spec(true, (0.07, 0.11), 3, 3));
        for y in 2..7 {
            for x in 4..9 {
                assert_eq!(all[(y * 12 + x) * 4..(y * 12 + x) * 4 + 4], part[((y - 2) * 5 + (x - 4)) * 4..((y - 2) * 5 + (x - 4)) * 4 + 4], "({x}, {y})");
            }
        }
    }

    #[test]
    fn the_origin_moves_the_noise() {
        let base = spec(true, (0.1, 0.1), 2, 9);
        let shifted = Noise { origin: (-3.0, 0.0), ..spec(true, (0.1, 0.1), 2, 9) };
        let (a, b) = (noise_cells((0, 0, 20, 4), &base), noise_cells((0, 0, 20, 4), &shifted));
        // The noise at x of the shifted layer is the noise at x + 3 of the first.
        assert_eq!(a[(3 + 5) * 4..(3 + 5) * 4 + 4], b[5 * 4..5 * 4 + 4]);
    }

    #[test]
    fn stitching_makes_the_noise_continue_from_the_far_edge_of_the_tile() {
        let tile = (0, 0, 20, 20);
        let n = Noise { stitch_tile: Some(tile), ..spec(false, (0.083, 0.083), 1, 4) };
        let wide = noise_cells((0, 0, 30, 20), &n);
        // The frequency moves to whole cycles per tile, and the cells past the tile wrap to its first ones.
        for y in 0..20 {
            for x in 20..30 {
                assert_eq!(wide[(y * 30 + x) * 4..(y * 30 + x) * 4 + 4], wide[(y * 30 + x - 20) * 4..(y * 30 + x - 20) * 4 + 4], "({x}, {y})");
            }
        }
        let loose = noise_cells((0, 0, 30, 20), &spec(false, (0.083, 0.083), 1, 4));
        assert_ne!(loose, wide);
        assert_ne!(loose[20 * 4..30 * 4], loose[0..10 * 4], "without stitching the edge does not wrap");
        assert!(wide.iter().any(|v| *v > 0.0), "the comparison is not between blanks");
    }

    #[test]
    fn stitch_frequencies_keep_whole_cycles_and_zero_stays_zero() {
        assert_eq!(stitch_frequency(0.0, 20.0), 0.0);
        let f = stitch_frequency(0.083, 20.0);
        assert!(((f * 20.0).fract()).abs() < 1e-9 || (1.0 - (f * 20.0).fract()).abs() < 1e-9, "{f}");
        assert_eq!(stitch_frequency(0.05, 20.0), 0.05);
    }
}

// render/msx-render-cpu/src/filter_lighting.rs
//! The lighting of `FilterOp::Lighting`: the alpha of the input is a height
//! map that a light shades.
//!
//! NOTICE: see docs/guide/layers.md, section "Filter graph". The normals come
//! from the Sobel kernels of Filter Effects 1, with the edge kernels of the
//! rectangle of the node: a row is extended past the edge on a straight line,
//! and a missing row drops out of the weights. A pixel is lit at its corner
//! with the smallest coordinates in the layer. The result is rounded to 8
//! bits. Diffuse light is opaque, specular light has the largest color as its
//! alpha and its colors stay as they are (they are already premultiplied by it).

use rayon::prelude::*;

/// How the surface reflects: the constants of the Phong model.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Model {
    Diffuse { constant: f32 },
    Specular { constant: f32, exponent: f32 },
}

/// A light in the units of the layer.
#[derive(Debug, Clone, Copy)]
pub(crate) enum Beam {
    /// The unit vector that points to the light.
    Distant { direction: [f32; 3] },
    Point { position: [f32; 3] },
    Spot {
        position: [f32; 3],
        /// The unit vector the light points along, zero when it points at itself.
        direction: [f32; 3],
        focus: f32,
        /// The cosine of the half angle of the cone, if there is one.
        cone: Option<f32>,
    },
}

/// Everything `lighting_cells` needs to know about a node.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Lit {
    pub model: Model,
    pub beam: Beam,
    pub surface_scale: f32,
    /// The color of the light in the space of the node, 0 to 1.
    pub color: [f32; 3],
    /// Pixels per unit of the layer on each axis, negative when it is flipped.
    pub scale: [f32; 2],
    /// Where the layer origin lies in pixels.
    pub origin: [f32; 2],
}

/// A row of alphas of the rectangle with a pixel of padding on each side, which
/// continues the row on a straight line.
fn alpha_row(data: &[f32], width: usize, rect: (usize, usize, usize, usize), y: usize) -> Vec<f32> {
    let (x0, y0, x1, _) = rect;
    let w = x1 - x0;
    let mut row = vec![0.0f32; w + 2];
    for x in 0..w {
        row[x + 1] = data[((y0 + y) * width + x0 + x) * 4 + 3];
    }
    if w > 1 {
        row[0] = 2.0 * row[1] - row[2];
        row[w + 1] = 2.0 * row[w] - row[w - 1];
    } else {
        row[0] = row[1];
        row[2] = row[1];
    }
    row
}

/// The slopes of the alpha at each pixel of a row, from the rows around it.
fn slopes(above: Option<&[f32]>, center: &[f32], below: Option<&[f32]>, w: usize) -> (Vec<f32>, Vec<f32>) {
    let weight = |row: Option<&[f32]>| if row.is_some() { 1.0f32 } else { 0.0 };
    let (wa, wb) = (weight(above), weight(below));
    let rows_scale = 1.0 / (wa + 2.0 + wb);
    // A difference over one row instead of two counts twice.
    let span = wa + wb;
    let difference_scale = if span > 0.0 { 2.0 / span } else { 0.0 };
    let (above, below) = (above.unwrap_or(center), below.unwrap_or(center));
    let column_difference = |x: usize| difference_scale * (below[x + 1] - above[x + 1]);
    let (mut slope_x, mut slope_y) = (vec![0.0f32; w], vec![0.0f32; w]);
    for x in 0..w {
        let horizontal = |row: &[f32]| row[x + 2] - row[x];
        slope_x[x] = (horizontal(above) * wa + horizontal(center) * 2.0 + horizontal(below) * wb) * rows_scale;
        let vertical = |offset: usize| (below[x + offset] - above[x + offset]) * difference_scale;
        slope_y[x] = (vertical(0) + vertical(1) * 2.0 + vertical(2)) * 0.25;
    }
    // The columns at the edges have a neighbor on one side only, which the vertical slopes weigh by 2 and 1.
    if w == 1 {
        slope_y[0] = column_difference(0);
    } else {
        slope_y[0] = (2.0 * column_difference(0) + column_difference(1)) / 3.0;
        slope_y[w - 1] = (2.0 * column_difference(w - 1) + column_difference(w - 2)) / 3.0;
    }
    (slope_x, slope_y)
}

/// A value held to 0 to 1, where nothing (the light on top of the surface point, say) is 0.
fn unit(v: f32) -> f32 {
    if v.is_nan() { 0.0 } else { v.clamp(0.0, 1.0) }
}

fn pow(base: f32, exponent: f32) -> f32 {
    if exponent == 0.0 { 1.0 } else { base.powf(exponent) }
}

fn quantize(v: f32) -> f32 {
    ((v * 255.0 + 0.5).floor() / 255.0).clamp(0.0, 1.0)
}

/// The vector from `point` to `position` and the inverse of its length.
fn towards(position: [f32; 3], point: [f32; 3]) -> ([f32; 3], f32) {
    let d = [position[0] - point[0], position[1] - point[1], position[2] - point[2]];
    let inverse = 1.0 / (d[0] * d[0] + d[1] * d[1] + d[2] * d[2]).sqrt();
    ([d[0] * inverse, d[1] * inverse, d[2] * inverse], inverse)
}

/// The light on the pixels of `rect = (x0, y0, x1, y1)`: four premultiplied
/// `f32` per pixel in 0 to 1, row by row. `data` is the premultiplied RGBA of
/// the whole buffer, of which only the alpha is read.
pub(crate) fn lighting_cells(data: &[f32], width: usize, rect: (usize, usize, usize, usize), lit: &Lit) -> Vec<f32> {
    let (x0, y0, x1, y1) = rect;
    let (w, h) = (x1 - x0, y1 - y0);
    let mut out = vec![0.0f32; w * h * 4];
    if w == 0 || h == 0 {
        return out;
    }
    let [scale_x, scale_y] = lit.scale;
    let normal_x = -lit.surface_scale * scale_x;
    let normal_y = -lit.surface_scale * scale_y;
    // Each pixel is lit at its corner with the smallest coordinates in the layer, the right or bottom one where the scale is negative.
    let origin_x = lit.origin[0] - if scale_x < 0.0 { 1.0 } else { 0.0 };
    let origin_y = lit.origin[1] - if scale_y < 0.0 { 1.0 } else { 0.0 };
    let [red, green, blue] = lit.color;

    out.par_chunks_mut(w * 4).enumerate().for_each(|(y, line)| {
        let center = alpha_row(data, width, rect, y);
        let above = (y > 0).then(|| alpha_row(data, width, rect, y - 1));
        let below = (y + 1 < h).then(|| alpha_row(data, width, rect, y + 1));
        let (slope_x, slope_y) = slopes(above.as_deref(), &center, below.as_deref(), w);
        let user_y = ((y0 + y) as f32 - origin_y) / scale_y;
        for (x, px) in line.chunks_exact_mut(4).enumerate() {
            let nx = slope_x[x] * normal_x;
            let ny = slope_y[x] * normal_y;
            let length = 1.0 / (nx * nx + ny * ny + 1.0).sqrt();
            let normal = [nx * length, ny * length, length];
            let user_x = ((x0 + x) as f32 - origin_x) / scale_x;
            let point = [user_x, user_y, center[x + 1] * lit.surface_scale];
            let (to_light, intensity) = match lit.beam {
                Beam::Distant { direction } => (direction, 1.0),
                Beam::Point { position } => (towards(position, point).0, 1.0),
                Beam::Spot { position, direction, focus, cone } => {
                    let (l, inverse_distance) = towards(position, point);
                    let [sx, sy, sz] = direction;
                    // The cosine of the angle between the axis of the light and the surface point.
                    let cosine = -(l[0] * sx + l[1] * sy + l[2] * sz);
                    let lit_part = if cosine > 0.0 { pow(cosine, focus) } else { 0.0 };
                    let intensity = match cone {
                        // The edge of the cone is anti-aliased over one pixel, from the change of the cosine across it.
                        Some(limit) => {
                            let dx = (cosine * l[0] + sx) * inverse_distance * (1.0 / scale_x);
                            let dy = (cosine * l[1] + sy) * inverse_distance * (1.0 / scale_y);
                            let change = (dx * dx + dy * dy).sqrt();
                            let coverage = unit((cosine - limit) / change + 0.5);
                            lit_part * coverage
                        }
                        None => lit_part,
                    };
                    (l, intensity)
                }
            };
            let [lx, ly, lz] = to_light;
            let [nx, ny, nz] = normal;
            let rgba = match lit.model {
                Model::Diffuse { constant } => {
                    let factor = (nx * lx + ny * ly + nz * lz) * intensity * constant;
                    let channel = |color: f32| unit(factor * color);
                    [channel(red), channel(green), channel(blue), 1.0]
                }
                Model::Specular { constant, exponent } => {
                    // The halfway vector between the light and the eye, which is at (0, 0, 1).
                    let hz = lz + 1.0;
                    let length = 1.0 / (lx * lx + ly * ly + hz * hz).sqrt();
                    let cosine = (nx * lx + ny * ly + nz * hz) * length;
                    let factor = pow(cosine.max(0.0), exponent) * intensity * constant;
                    let channel = |color: f32| unit(factor * color);
                    let (r, g, b) = (channel(red), channel(green), channel(blue));
                    [r, g, b, r.max(g).max(b)]
                }
            };
            for (cell, v) in px.iter_mut().zip(rgba) {
                *cell = quantize(v);
            }
        }
    });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn flat(w: usize, h: usize) -> Vec<f32> {
        vec![1.0; w * h * 4]
    }

    /// Alpha rises by 0.1 each pixel to the right.
    fn ramp(w: usize, h: usize) -> Vec<f32> {
        let mut d = vec![0.0; w * h * 4];
        for y in 0..h {
            for x in 0..w {
                d[(y * w + x) * 4 + 3] = x as f32 * 0.1;
            }
        }
        d
    }

    fn lit(model: Model, beam: Beam) -> Lit {
        Lit { model, beam, surface_scale: 1.0, color: [1.0, 1.0, 1.0], scale: [1.0, 1.0], origin: [0.0, 0.0] }
    }

    fn overhead() -> Beam {
        Beam::Distant { direction: [0.0, 0.0, 1.0] }
    }

    fn at(cells: &[f32], w: usize, x: usize, y: usize) -> [f32; 4] {
        let i = (y * w + x) * 4;
        [cells[i], cells[i + 1], cells[i + 2], cells[i + 3]]
    }

    fn byte(v: f32) -> u32 {
        (v * 255.0).round() as u32
    }

    #[test]
    fn a_flat_surface_under_a_light_straight_above_shows_the_color_at_full_strength() {
        let cells = lighting_cells(&flat(6, 5), 6, (0, 0, 6, 5), &lit(Model::Diffuse { constant: 1.0 }, overhead()));
        assert!(cells.chunks_exact(4).all(|p| p == [1.0, 1.0, 1.0, 1.0]));
        // The constant scales it, and the color tints it.
        let mut tinted = lit(Model::Diffuse { constant: 0.5 }, overhead());
        tinted.color = [1.0, 0.5, 0.0];
        let cells = lighting_cells(&flat(6, 5), 6, (0, 0, 6, 5), &tinted);
        assert_eq!(at(&cells, 6, 2, 2).map(byte), [128, 64, 0, 255]);
        // A light along the surface gives none.
        let low = Beam::Distant { direction: [1.0, 0.0, 0.0] };
        let cells = lighting_cells(&flat(6, 5), 6, (0, 0, 6, 5), &lit(Model::Diffuse { constant: 1.0 }, low));
        assert!(cells.chunks_exact(4).all(|p| p == [0.0, 0.0, 0.0, 1.0]), "diffuse light is opaque even when dark");
    }

    #[test]
    fn specular_light_is_as_opaque_as_its_largest_color() {
        let model = Model::Specular { constant: 0.5, exponent: 4.0 };
        let mut l = lit(model, overhead());
        l.color = [1.0, 0.5, 0.25];
        let cells = lighting_cells(&flat(4, 4), 4, (0, 0, 4, 4), &l);
        // The halfway vector of an overhead light and the eye is straight up: the cosine is 1 and the factor the constant.
        assert_eq!(at(&cells, 4, 1, 1).map(byte), [128, 64, 32, 128]);
        // A light along the surface is 45 degrees off the eye, and a sharp highlight leaves nothing there, not even black.
        let low = lit(Model::Specular { constant: 0.5, exponent: 40.0 }, Beam::Distant { direction: [0.0, 1.0, 0.0] });
        let cells = lighting_cells(&flat(4, 4), 4, (0, 0, 4, 4), &low);
        assert!(cells.chunks_exact(4).all(|p| p[3] < 0.01), "{:?}", &cells[..4]);
    }

    #[test]
    fn a_slope_tilts_the_normal_by_twice_the_alpha_step_and_the_edges_agree() {
        // The Sobel kernel of the specification gives 2 * 0.1 for this ramp, so the normal is (-0.2, 0, 1) / 1.0198.
        let from_the_left = Beam::Distant { direction: [-1.0, 0.0, 0.0] };
        let cells = lighting_cells(&ramp(10, 6), 10, (0, 0, 10, 6), &lit(Model::Diffuse { constant: 1.0 }, from_the_left));
        let want = (255.0f32 * 0.2 / (1.04f32).sqrt()).round() as u32;
        for y in 0..6 {
            for x in 0..10 {
                assert_eq!(byte(at(&cells, 10, x, y)[0]), want, "({x}, {y}) the same everywhere on a straight ramp, edges included");
            }
        }
        // From the other side the surface faces away.
        let from_the_right = Beam::Distant { direction: [1.0, 0.0, 0.0] };
        let cells = lighting_cells(&ramp(10, 6), 10, (0, 0, 10, 6), &lit(Model::Diffuse { constant: 1.0 }, from_the_right));
        assert_eq!(at(&cells, 10, 5, 3)[0], 0.0);
        // The surface scale makes the slope steeper.
        let mut steep = lit(Model::Diffuse { constant: 1.0 }, from_the_left);
        steep.surface_scale = 5.0;
        let cells = lighting_cells(&ramp(10, 6), 10, (0, 0, 10, 6), &steep);
        let want = (255.0f32 * 1.0 / (2.0f32).sqrt()).round() as u32;
        assert_eq!(byte(at(&cells, 10, 4, 3)[0]), want);
    }

    #[test]
    fn a_point_light_is_brightest_under_itself_and_the_origin_moves_it() {
        let beam = Beam::Point { position: [5.0, 5.0, 10.0] };
        let cells = lighting_cells(&flat(20, 11), 20, (0, 0, 20, 11), &lit(Model::Diffuse { constant: 1.0 }, beam));
        assert_eq!(at(&cells, 20, 5, 5), [1.0, 1.0, 1.0, 1.0]);
        assert!(at(&cells, 20, 0, 0)[0] < at(&cells, 20, 4, 5)[0] && at(&cells, 20, 4, 5)[0] < 1.0);
        // The layer starts 3 pixels to the right, so the same point is under pixel 8.
        let mut moved = lit(Model::Diffuse { constant: 1.0 }, beam);
        moved.origin = [3.0, 0.0];
        let cells = lighting_cells(&flat(20, 11), 20, (0, 0, 20, 11), &moved);
        assert_eq!(at(&cells, 20, 8, 5), [1.0, 1.0, 1.0, 1.0]);
        // At twice the scale the light is 10 pixels in and 10 down.
        let mut big = lit(Model::Diffuse { constant: 1.0 }, beam);
        big.scale = [2.0, 2.0];
        let cells = lighting_cells(&flat(24, 24), 24, (0, 0, 24, 24), &big);
        assert_eq!(at(&cells, 24, 10, 10), [1.0, 1.0, 1.0, 1.0]);
    }

    #[test]
    fn a_spot_light_lights_its_cone_only() {
        let spot = |cone| Beam::Spot { position: [10.0, 10.0, 10.0], direction: [0.0, 0.0, -1.0], focus: 1.0, cone };
        let open = lighting_cells(&flat(21, 21), 21, (0, 0, 21, 21), &lit(Model::Diffuse { constant: 1.0 }, spot(None)));
        assert_eq!(at(&open, 21, 10, 10)[0], 1.0, "straight under the light");
        assert!(at(&open, 21, 0, 0)[0] > 0.0, "without a cone the light reaches the corner");
        // A cone of 20 degrees from 10 units up reaches 3.6 units around.
        let cone = (20.0f32).to_radians().cos();
        let narrow = lighting_cells(&flat(21, 21), 21, (0, 0, 21, 21), &lit(Model::Diffuse { constant: 1.0 }, spot(Some(cone))));
        assert!(at(&narrow, 21, 10, 10)[0] > 0.9);
        assert_eq!(at(&narrow, 21, 0, 0)[0], 0.0, "outside the cone");
        assert_eq!(at(&narrow, 21, 10, 15)[0], 0.0, "5 units from the axis is outside it");
        assert!(at(&narrow, 21, 10, 12)[0] > 0.0, "2 units from the axis is inside it");
        // A light that points at itself lights nothing.
        let nowhere = Beam::Spot { position: [10.0, 10.0, 10.0], direction: [0.0; 3], focus: 1.0, cone: None };
        let none = lighting_cells(&flat(21, 21), 21, (0, 0, 21, 21), &lit(Model::Diffuse { constant: 1.0 }, nowhere));
        assert!(none.chunks_exact(4).all(|p| p[0] == 0.0));
    }

    #[test]
    fn only_the_rectangle_is_lit_and_its_edge_is_the_edge_of_the_surface() {
        let beam = Beam::Distant { direction: [-1.0, 0.0, 0.0] };
        let part = lighting_cells(&ramp(10, 6), 10, (2, 1, 8, 5), &lit(Model::Diffuse { constant: 1.0 }, beam));
        assert_eq!(part.len(), 6 * 4 * 4);
        let all = lighting_cells(&ramp(10, 6), 10, (0, 0, 10, 6), &lit(Model::Diffuse { constant: 1.0 }, beam));
        // On a straight ramp the edges agree with the middle, so the pieces match.
        assert_eq!(at(&part, 6, 0, 0), at(&all, 10, 2, 1));
        // A rectangle without area gives nothing.
        assert!(lighting_cells(&flat(4, 4), 4, (2, 2, 2, 4), &lit(Model::Diffuse { constant: 1.0 }, overhead())).is_empty());
    }

    #[test]
    fn a_one_pixel_wide_rectangle_does_not_read_outside_itself() {
        let cells = lighting_cells(&flat(3, 5), 3, (1, 0, 2, 5), &lit(Model::Diffuse { constant: 1.0 }, overhead()));
        assert!(cells.chunks_exact(4).all(|p| p == [1.0, 1.0, 1.0, 1.0]));
        let row = lighting_cells(&flat(5, 3), 5, (0, 1, 5, 2), &lit(Model::Diffuse { constant: 1.0 }, overhead()));
        assert!(row.chunks_exact(4).all(|p| p == [1.0, 1.0, 1.0, 1.0]));
    }

    #[test]
    fn a_value_that_is_not_a_number_is_dark() {
        assert_eq!((unit(f32::NAN), unit(-1.0), unit(0.25), unit(7.0)), (0.0, 0.0, 0.25, 1.0));
    }

    #[test]
    fn a_zero_exponent_is_one_and_zero_to_a_power_is_zero() {
        assert_eq!(pow(0.0, 0.0), 1.0);
        assert_eq!(pow(0.0, 2.0), 0.0);
        assert!((pow(0.5, 2.0) - 0.25).abs() < 1e-6);
    }
}

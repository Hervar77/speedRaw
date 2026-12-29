//! Measures lateral color errors directly in the photo. At edges in many tiles it determines how
//! far red and blue are displaced outward or inward relative to green.

use lrc_core::{FringeShift, Pixels, SourceImage};
use rayon::prelude::*;

/// Edge length of a tile in samples.
const TILE: usize = 48;
/// Closer to the center the error is too small to measure.
const MIN_RADIUS: f32 = 0.25;
/// More displacement in pixels at the picture edge is implausible.
const MAX_SHIFT: f32 = 8.0;
const MIN_TILES: usize = 24;

struct Plane {
    width: usize,
    height: usize,
    data: Vec<f32>,
}

/// Samples for red, green and blue over the visible area.
struct Planes {
    /// Distance of the samples in pixels.
    step: f32,
    channels: [Plane; 3],
    /// Position of the red and blue samples relative to the green ones, in samples.
    offsets: [[f32; 2]; 2],
}

pub fn measure(image: &SourceImage) -> Option<FringeShift> {
    let planes = planes(image)?;
    let red = fit(&planes, 0)?;
    let blue = fit(&planes, 2)?;
    Some(FringeShift { red, blue })
}

fn planes(image: &SourceImage) -> Option<Planes> {
    let area = image.crop;
    let collect = |width: usize, height: usize, value: &(dyn Fn(usize, usize) -> f32 + Sync)| {
        let mut data = vec![0.0; width * height];
        data.par_chunks_mut(width).enumerate().for_each(|(y, row)| {
            for (x, v) in row.iter_mut().enumerate() {
                *v = value(x, y);
            }
        });
        Plane { width, height, data }
    };
    match &image.pixels {
        Pixels::Mosaic { cfa, data } if cfa.is_bayer() => {
            // One sample per 2x2 cell, green is the mean of both green pixels.
            let (width, height) = (area.width / 2, area.height / 2);
            let at = |x: usize, y: usize| data[(area.y + y) * image.width + area.x + x];
            let place = |color: usize| {
                (0..4)
                    .map(|i| (i % 2, i / 2))
                    .find(|(x, y)| cfa.color(area.x + x, area.y + y) == color)
                    .expect("every cell contains red and blue")
            };
            let single = |color: usize| {
                let (dx, dy) = place(color);
                collect(width, height, &move |x, y| at(2 * x + dx, 2 * y + dy))
            };
            let (rx, ry) = place(0);
            let green = collect(width, height, &|x, y| {
                (at(2 * x + 1 - rx, 2 * y + ry) + at(2 * x + rx, 2 * y + 1 - ry)) / 2.0
            });
            let offset = |(x, y): (usize, usize)| [x as f32 / 2.0 - 0.25, y as f32 / 2.0 - 0.25];
            Some(Planes {
                step: 2.0,
                channels: [single(0), green, single(2)],
                offsets: [offset(place(0)), offset(place(2))],
            })
        }
        Pixels::Rgb(data) if data.len() == image.width * image.height => {
            let single = |c: usize| {
                collect(area.width, area.height, &move |x, y| {
                    data[(area.y + y) * image.width + area.x + x][c]
                })
            };
            Some(Planes { step: 1.0, channels: [single(0), single(1), single(2)], offsets: [[0.0; 2]; 2] })
        }
        _ => None,
    }
}

/// One measurement: radius, outward displacement in pixels, weight.
type Sample = (f32, f32, f32);

/// Coefficients as in [`FringeShift`].
fn fit(planes: &Planes, channel: usize) -> Option<[f32; 2]> {
    let mut shift = [0.0; 2];
    // The measurement is only exact for small displacements, hence twice.
    for _ in 0..2 {
        let samples = samples(planes, channel, shift);
        if samples.len() < MIN_TILES {
            return None;
        }
        shift = regression(&samples)?;
    }
    let edge = shift[0] + shift[1];
    (edge.is_finite() && edge.abs() < MAX_SHIFT && shift[0].abs() < 2.0 * MAX_SHIFT).then_some(shift)
}

fn samples(planes: &Planes, channel: usize, start: [f32; 2]) -> Vec<Sample> {
    let green = &planes.channels[1];
    let color = &planes.channels[channel];
    let offset = planes.offsets[channel / 2];
    let center = [green.width as f32 / 2.0, green.height as f32 / 2.0];
    let half = center[0].hypot(center[1]);
    // Margin for interpolation and displacement.
    let margin = 8;
    let tiles = |size: usize| (size.saturating_sub(2 * margin)) / TILE;
    (0..tiles(green.height) * tiles(green.width))
        .into_par_iter()
        .filter_map(|i| {
            let columns = tiles(green.width);
            let (x0, y0) = (margin + i % columns * TILE, margin + i / columns * TILE);
            let middle = TILE as f32 / 2.0;
            let d = [x0 as f32 + middle - center[0], y0 as f32 + middle - center[1]];
            let radius = d[0].hypot(d[1]) / half;
            if radius < MIN_RADIUS {
                return None;
            }
            let outward = [d[0] / (radius * half), d[1] / (radius * half)];
            let expected = radius * (start[0] + start[1] * radius * radius) / planes.step;
            let (shift, weight) = tile(green, color, [x0, y0], offset, outward, expected)?;
            Some((radius, (expected + shift) * planes.step, weight))
        })
        .collect()
}

/// Remaining outward displacement of the color (in samples) and weight of the measurement.
fn tile(
    green: &Plane,
    color: &Plane,
    [x0, y0]: [usize; 2],
    offset: [f32; 2],
    outward: [f32; 2],
    expected: f32,
) -> Option<(f32, f32)> {
    let average = |p: &Plane| {
        let rows = (y0..y0 + TILE).map(|y| &p.data[y * p.width + x0..][..TILE]);
        rows.flatten().sum::<f32>() / (TILE * TILE) as f32
    };
    let (mg, mc) = (average(green), average(color));
    // Noise and clipped areas have no usable edges.
    if !(0.004..0.8).contains(&mg) || !(0.002..0.8).contains(&mc) {
        return None;
    }

    // Read green where the same content is expected in the other color.
    let at = [offset[0] - outward[0] * expected, offset[1] - outward[1] * expected];
    const SIDE: usize = TILE + 2;
    let mut patch = [0.0f32; SIDE * SIDE];
    shifted(green, [x0 - 1, y0 - 1], at, &mut patch);

    // Least squares: color = a * green + b * outward derivative + c
    let mut sums = [0.0f64; 9];
    for y in 0..TILE {
        for x in 0..TILE {
            let i = (y + 1) * SIDE + x + 1;
            let slope = ((patch[i + 1] - patch[i - 1]) * outward[0]
                + (patch[i + SIDE] - patch[i - SIDE]) * outward[1])
                / 2.0;
            let (g, s) = (f64::from(patch[i]), f64::from(slope));
            let c = f64::from(color.data[(y0 + y) * color.width + x0 + x]);
            for (sum, v) in sums.iter_mut().zip([g, s, c, g * g, g * s, s * s, g * c, s * c, c * c]) {
                *sum += v;
            }
        }
    }
    let n = (TILE * TILE) as f64;
    let [g, s, c, gg, gs, ss, gc, sc, cc] = sums;
    let (gg, gs, ss) = (gg - g * g / n, gs - g * s / n, ss - s * s / n);
    let (gc, sc, cc) = (gc - g * c / n, sc - s * c / n, cc - c * c / n);
    let det = gg * ss - gs * gs;
    if det <= 1e-12 * gg * ss.max(1e-12) || cc <= 0.0 {
        return None;
    }
    let a = (gc * ss - sc * gs) / det;
    let b = (sc * gg - gc * gs) / det;
    let rest = (cc - a * gc - b * sc).max(1e-12);
    // Only tiles in which both colors show the same thing.
    if rest / cc > 0.1 || a <= 0.0 {
        return None;
    }
    // color(x) = green(x + d) means: the color lies further inside by d.
    let shift = -(b / a) as f32;
    let variance = rest / n / (ss - gs * gs / gg).max(1e-12) / (a * a);
    let weight = (1.0 / (variance + 1e-3)) as f32;
    (shift.abs() < 1.5 && weight > 20.0).then_some((shift, weight))
}

/// Read a tile displaced by `by` with Catmull-Rom.
fn shifted<const N: usize>(p: &Plane, start: [usize; 2], by: [f32; 2], out: &mut [f32; N]) {
    let side = N.isqrt();
    let base = by.map(f32::floor);
    let weights = |t: f32| {
        let (t2, t3) = (t * t, t * t * t);
        [
            0.5 * (-t3 + 2.0 * t2 - t),
            0.5 * (3.0 * t3 - 5.0 * t2 + 2.0),
            0.5 * (-3.0 * t3 + 4.0 * t2 + t),
            0.5 * (t3 - t2),
        ]
    };
    let (wx, wy) = (weights(by[0] - base[0]), weights(by[1] - base[1]));
    let clamp = |v: isize, max: usize| v.clamp(0, max as isize - 1) as usize;
    for (i, out) in out.iter_mut().enumerate() {
        let x = (start[0] + i % side) as isize + base[0] as isize - 1;
        let y = (start[1] + i / side) as isize + base[1] as isize - 1;
        let mut sum = 0.0;
        for (j, wy) in wy.iter().enumerate() {
            let row = clamp(y + j as isize, p.height) * p.width;
            for (k, wx) in wx.iter().enumerate() {
                sum += p.data[row + clamp(x + k as isize, p.width)] * wx * wy;
            }
        }
        *out = sum;
    }
}

/// Fit of `r * (a + b * r²)` that sorts out individual wrong measurements.
fn regression(samples: &[Sample]) -> Option<[f32; 2]> {
    let mut result = [0.0f64; 2];
    let mut limit = f64::INFINITY;
    for _ in 0..12 {
        // A little caution: rather no curvature without a clear measurement.
        let (mut aa, mut ab, mut bb, mut ya, mut yb) = (1e-3, 0.0, 1.0, 0.0, 0.0);
        let mut errors = Vec::with_capacity(samples.len());
        for (radius, shift, weight) in samples {
            let (r, y) = (f64::from(*radius), f64::from(*shift));
            let (u, v) = (r, r * r * r);
            let error = (y - result[0] * u - result[1] * v).abs();
            errors.push(error);
            let w = f64::from(*weight) * if error > limit { limit / error } else { 1.0 };
            aa += w * u * u;
            ab += w * u * v;
            bb += w * v * v;
            ya += w * u * y;
            yb += w * v * y;
        }
        let det = aa * bb - ab * ab;
        if det <= 0.0 {
            return None;
        }
        result = [(ya * bb - yb * ab) / det, (yb * aa - ya * ab) / det];
        errors.sort_by(f64::total_cmp);
        limit = (errors[errors.len() / 2] * 1.5).max(0.02);
    }
    Some(result.map(|v| v as f32))
}

#[cfg(test)]
mod tests {
    use lrc_core::{Cfa, Orientation, PhotoInfo, Rect, SRGB_TO_REC2020, XYZ_TO_SRGB};

    use super::*;

    /// Irregular pattern with many edges, soft enough for half pixels.
    fn scene(x: f32, y: f32) -> f32 {
        let wave = (x * 0.11 + (y * 0.05).sin() * 3.0).sin() + (y * 0.13 + (x * 0.04).cos() * 2.0).sin();
        0.25 + 0.15 * (wave * 1.5).tanh()
    }

    fn photo(red: [f32; 2], blue: [f32; 2], noise: f32) -> SourceImage {
        let (width, height) = (1616, 1080);
        let cfa = Cfa::rggb();
        let center = [width as f32 / 2.0, height as f32 / 2.0];
        let half = center[0].hypot(center[1]);
        let mut random = 1u32;
        let data = (0..width * height)
            .map(|i| {
                let (x, y) = (i % width, i / width);
                let (dx, dy) = ((x as f32 + 0.5 - center[0]) / half, (y as f32 + 0.5 - center[1]) / half);
                let shift = |[a, b]: [f32; 2]| a + b * (dx * dx + dy * dy);
                let color = cfa.color(x, y);
                let s = [shift(red), 0.0, shift(blue)][color];
                random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                let grain = (random >> 16) as f32 / 65536.0 - 0.5;
                let gain = [0.5, 1.0, 0.7][color];
                scene(x as f32 - dx * s, y as f32 - dy * s) * gain + grain * noise
            })
            .collect();
        SourceImage {
            width,
            height,
            pixels: Pixels::Mosaic { cfa, data },
            white_balance: [2.0, 1.0, 1.4],
            to_working: SRGB_TO_REC2020,
            xyz_to_camera: XYZ_TO_SRGB,
            crop: Rect { x: 0, y: 0, width, height },
            orientation: Orientation::default(),
            needs_base_curve: true,
            info: PhotoInfo::default(),
            fringes: Default::default(),
            noise: Default::default(),
        }
    }

    #[test]
    fn finds_known_shifts() {
        for (red, blue) in [([1.2, 0.6], [-0.9, 0.3]), ([0.0, 0.0], [0.0, 0.0]), ([-2.5, -0.5], [3.0, 0.0])] {
            for noise in [0.0, 0.01] {
                let found = measure(&photo(red, blue, noise)).unwrap();
                for (found, wanted) in [(found.red, red), (found.blue, blue)] {
                    for r in [0.4f32, 0.7, 1.0] {
                        let at = |[a, b]: [f32; 2]| r * (a + b * r * r);
                        let error = (at(found) - at(wanted)).abs();
                        assert!(error < 0.12, "r {r}: {} instead of {}", at(found), at(wanted));
                    }
                }
            }
        }
    }

    #[test]
    fn plain_areas_give_no_answer() {
        let mut image = photo([1.0, 0.0], [1.0, 0.0], 0.0);
        image.pixels = Pixels::Mosaic { cfa: Cfa::rggb(), data: vec![0.2; image.width * image.height] };
        assert_eq!(measure(&image), None);
    }
}

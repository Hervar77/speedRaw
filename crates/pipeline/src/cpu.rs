//! CPU backend. Computes the same as the shaders in `shaders/`, on all cores.

use rayon::prelude::*;
use rd_core::{Cfa, Geometry, Pixels, SourceImage, WarpGrid, oklab};

use crate::local::{DARKEST, LocalMap};
use crate::mask::{Adjust, Weights};
use crate::params::{CURVE_STEPS, DevelopParams, GeometryParams, mark_clipping};
use crate::tone::filmic;

type Rgb = [f32; 3];

/// Color in which the selected mask is shown.
const OVERLAY: Rgb = [0.95, 0.1, 0.15];

/// Aligned picture before development (camera RGB with the white balance of the shot).
pub struct CpuImage {
    pub size: [u32; 2],
    pub pixels: Vec<Rgb>,
}

impl CpuImage {
    /// Aligns a picture from [`full_color`].
    pub fn align(image: &SourceImage, full: &[Rgb], geometry: &Geometry, output: [u32; 2]) -> Self {
        let params = geometry_params(image, geometry, output);
        Self { size: output, pixels: resample(full, &params, geometry.warp.as_deref()) }
    }

    pub fn shrink(&self, output: [u32; 2]) -> Self {
        let params = GeometryParams::shrink(self.size, output);
        Self { size: output, pixels: resample(&self.pixels, &params, None) }
    }
}

/// Develops a region to sRGB, 0 to 1. `pixels` has `width` columns, `params.offset` is the position
/// of the region in it. `write` stores each pixel. `WIDE` keeps colors outside of sRGB, as values below
/// 0 and above 1.
pub fn develop_region<T: Send, const WIDE: bool>(
    (pixels, width): (&[Rgb], usize),
    params: &DevelopParams,
    map: &LocalMap,
    weights: Option<&Weights>,
    columns: usize,
    out: &mut [T],
    write: impl Fn(Rgb) -> T + Sync,
) {
    let [x0, y0] = params.offset.map(|v| v as usize);
    let rows = pixels.par_chunks(width).skip(y0).enumerate();
    out.par_chunks_mut(columns).zip(rows).for_each(|(out, (y, row))| {
        for (x, (out, p)) in out.iter_mut().zip(&row[x0..]).enumerate() {
            let (mut local, mut shown) = ([[0.0; 4]; 5], 0.0);
            if let Some(w) = weights {
                let (mx, my) = (x + params.mask_offset[0] as usize, y + params.mask_offset[1] as usize);
                let pixel = my * params.masks[1] as usize + mx;
                local = w.adjust_at(pixel);
                if params.masks[3] > 0 {
                    let mask = params.masks[3] as usize - 1;
                    shown = f32::from(w.values[pixel * w.stride + mask]) / 65535.0;
                }
            }
            let color = develop::<WIDE>(params, map, *p, [x, y], &local);
            let color = mark_clipping(params.mask_offset[3], color);
            *out = write(std::array::from_fn(|c| color[c] + (OVERLAY[c] - color[c]) * shown * 0.6));
        }
    });
}

/// All three colors per pixel, with the white balance of the shot.
pub fn full_color(image: &SourceImage) -> Vec<Rgb> {
    match &image.pixels {
        Pixels::Mosaic { cfa, data } => demosaic(cfa, data, image.width, image.height, image.white_balance),
        Pixels::Rgb(data) => balance(data, image.white_balance),
    }
}

pub fn geometry_params(image: &SourceImage, geometry: &Geometry, output: [u32; 2]) -> GeometryParams {
    GeometryParams::new(
        geometry.matrix(output),
        geometry.region,
        [image.width as u32, image.height as u32],
        output,
        geometry.is_resampled(),
        geometry.warp.as_ref().map(|w| (w.columns, w.rows, w.step)),
    )
}

/// White balance limited to 1, so that clipped highlights turn neutral white.
pub fn balance(data: &[Rgb], wb: Rgb) -> Vec<Rgb> {
    data.par_iter().map(|p| std::array::from_fn(|c| (p[c] * wb[c]).min(1.0))).collect()
}

pub fn demosaic(cfa: &Cfa, data: &[f32], width: usize, height: usize, wb: Rgb) -> Vec<Rgb> {
    let balanced: Vec<f32> = data
        .par_chunks(width)
        .enumerate()
        .flat_map_iter(|(y, row)| {
            row.iter().enumerate().map(move |(x, v)| (v * wb[cfa.color(x, y)]).min(1.0))
        })
        .collect();
    let mut out = vec![[0.0; 3]; width * height];
    out.par_chunks_mut(width).enumerate().for_each(|(y, row)| {
        for (x, p) in row.iter_mut().enumerate() {
            *p = if cfa.is_bayer() {
                bayer(cfa, &balanced, width, height, x, y)
            } else {
                xtrans(cfa, &balanced, width, height, x, y)
            };
        }
    });
    out
}

/// Mirrors at the edge. Preserves even/odd and with it the Bayer pattern.
fn mirror(v: isize, len: usize) -> usize {
    let last = len as isize - 1;
    (if v < 0 {
        -v
    } else if v > last {
        2 * last - v
    } else {
        v
    }) as usize
}

/// Malvar, He, Cutler: linear interpolation with a correction from the own channel.
fn bayer(cfa: &Cfa, data: &[f32], width: usize, height: usize, x: usize, y: usize) -> Rgb {
    let at =
        |dx: isize, dy: isize| data[mirror(y as isize + dy, height) * width + mirror(x as isize + dx, width)];
    let center = at(0, 0);
    let far_h = at(-2, 0) + at(2, 0);
    let far_v = at(0, -2) + at(0, 2);
    let near_h = at(-1, 0) + at(1, 0);
    let near_v = at(0, -1) + at(0, 1);
    let diagonal = at(-1, -1) + at(1, -1) + at(-1, 1) + at(1, 1);

    let own = cfa.color(x, y);
    let mut rgb = [0.0; 3];
    rgb[own] = center;
    if own == 1 {
        let horizontal = (5.0 * center + 4.0 * near_h - far_h - diagonal + 0.5 * far_v) / 8.0;
        let vertical = (5.0 * center + 4.0 * near_v - far_v - diagonal + 0.5 * far_h) / 8.0;
        let side = cfa.color(x + 1, y);
        rgb[side] = horizontal;
        rgb[2 - side] = vertical;
    } else {
        rgb[1] = (4.0 * center + 2.0 * (near_h + near_v) - far_h - far_v) / 8.0;
        rgb[2 - own] = (6.0 * center + 2.0 * diagonal - 1.5 * (far_h + far_v)) / 8.0;
    }
    rgb
}

/// Distance-weighted mean per color in 5x5. Each such window contains all three colors.
fn xtrans(cfa: &Cfa, data: &[f32], width: usize, height: usize, x: usize, y: usize) -> Rgb {
    let x0 = x.saturating_sub(2).min(width - 5);
    let y0 = y.saturating_sub(2).min(height - 5);
    let mut sum = [0.0; 3];
    let mut weights = [0.0; 3];
    for sy in y0..y0 + 5 {
        for sx in x0..x0 + 5 {
            let (dx, dy) = (sx as f32 - x as f32, sy as f32 - y as f32);
            let weight = 1.0 / (dx * dx + dy * dy).max(0.25);
            let c = cfa.color(sx, sy);
            sum[c] += data[sy * width + sx] * weight;
            weights[c] += weight;
        }
    }
    let mut rgb: Rgb = std::array::from_fn(|c| sum[c] / weights[c]);
    rgb[cfa.color(x, y)] = data[y * width + x];
    rgb
}

fn resample(src: &[Rgb], g: &GeometryParams, warp: Option<&WarpGrid>) -> Vec<Rgb> {
    let [out_w, out_h] = g.output.map(|v| v as usize);
    let mut out = vec![[0.0; 3]; out_w * out_h];
    out.par_chunks_mut(out_w).enumerate().for_each(|(oy, row)| {
        for (ox, p) in row.iter_mut().enumerate() {
            let (pos, size) = g.locate([ox as f32 + 0.5, oy as f32 + 0.5]);
            // Next to the photo it stays black. One pixel of slack for rounding at the edge.
            if (0..2).any(|i| pos[i] < -1.0 || pos[i] > g.region[i] as f32 + 1.0) {
                continue;
            }
            *p = match warp {
                None => sample(src, g, pos, size),
                Some(grid) => {
                    let n = grid.at(pos);
                    // Color errors displace each channel a little differently.
                    let channel = |c: usize| sample(src, g, [n[2 * c], n[2 * c + 1]], size)[c] * n[6];
                    [channel(0), channel(1), channel(2)]
                }
            };
        }
    });
    out
}

fn sample(src: &[Rgb], g: &GeometryParams, pos: [f32; 2], size: [f32; 2]) -> Rgb {
    let region = g.region.map(|v| v as f32);
    let pos = [0, 1].map(|i| pos[i].clamp(0.5, region[i] - 0.5));
    if g.cubic != 0 { cubic(src, g, pos) } else { area(src, g, pos, size) }
}

/// Area mean over the source area of an output pixel.
fn area(src: &[Rgb], g: &GeometryParams, pos: [f32; 2], size: [f32; 2]) -> Rgb {
    let lo = [0, 1].map(|i| (pos[i] - size[i] * 0.5).max(0.0));
    let hi = [0, 1].map(|i| (pos[i] + size[i] * 0.5).min(g.region[i] as f32));
    let first = lo.map(|v| v as u32);
    let end = [0, 1].map(|i| (hi[i].ceil() as u32).clamp(first[i] + 1, g.region[i]));
    let mut sum = [0.0; 3];
    let mut total = 0.0;
    for sy in first[1]..end[1] {
        let wy = (hi[1].min(sy as f32 + 1.0) - lo[1].max(sy as f32)).max(1e-6);
        let row = (g.origin[1] + sy) as usize * g.source[0] as usize;
        for sx in first[0]..end[0] {
            let w = wy * (hi[0].min(sx as f32 + 1.0) - lo[0].max(sx as f32)).max(1e-6);
            let s = src[row + (g.origin[0] + sx) as usize];
            (0..3).for_each(|c| sum[c] += s[c] * w);
            total += w;
        }
    }
    sum.map(|v| v / total)
}

/// Catmull-Rom over 4x4 pixels, stays sharp under rotation and lens correction.
fn cubic(src: &[Rgb], g: &GeometryParams, pos: [f32; 2]) -> Rgb {
    let p = [0, 1].map(|i| pos[i] - 0.5 + g.origin[i] as f32);
    let base = p.map(f32::floor);
    let (wx, wy) = (catmull_rom(p[0] - base[0]), catmull_rom(p[1] - base[1]));
    let at = |v: f32, d: usize, max: u32| (v as i32 + d as i32 - 1).clamp(0, max as i32 - 1) as usize;
    let mut sum = [0.0; 3];
    for (j, wy) in wy.iter().enumerate() {
        let row = at(base[1], j, g.source[1]) * g.source[0] as usize;
        for (i, wx) in wx.iter().enumerate() {
            let s = src[row + at(base[0], i, g.source[0])];
            (0..3).for_each(|c| sum[c] += s[c] * wx * wy);
        }
    }
    sum
}

fn catmull_rom(t: f32) -> [f32; 4] {
    let (t2, t3) = (t * t, t * t * t);
    [
        0.5 * (-t3 + 2.0 * t2 - t),
        0.5 * (3.0 * t3 - 5.0 * t2 + 2.0),
        0.5 * (-3.0 * t3 + 4.0 * t2 + t),
        0.5 * (t3 - t2),
    ]
}

fn smoothstep(low: f32, high: f32, x: f32) -> f32 {
    let t = ((x - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mul(m: &[[f32; 4]; 3], v: Rgb) -> Rgb {
    std::array::from_fn(|r| m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2])
}

fn develop<const WIDE: bool>(
    p: &DevelopParams,
    map: &LocalMap,
    source: Rgb,
    pixel: [usize; 2],
    local: &Adjust,
) -> Rgb {
    let [exposure, contrast, highlights, shadows] = local[0];
    let (highlights, shadows) = (p.highlights + highlights, p.shadows + shadows);
    let (clarity, dehaze) = (p.clarity + local[1][2], (p.dehaze + local[1][3]).clamp(-1.0, 1.0));
    let position: [f32; 2] = std::array::from_fn(|i| (pixel[i] as u32 + p.origin[i]) as f32 + 0.5);
    let mut camera = source;
    let mut light = exposure;
    if highlights != 0.0 || shadows != 0.0 || clarity != 0.0 || dehaze != 0.0 {
        let l = p.luma_camera;
        let log = (source[0] * l[0] + source[1] * l[1] + source[2] * l[2]).max(DARKEST).log2();
        let m = coefficients(p, map, position);
        if dehaze > 0.0 {
            // Haze is light that was added: subtract it and brighten the rest again.
            let clear = (1.0 - dehaze * 0.85 * (m[2] * log + m[3]).clamp(0.0, 1.0)).max(0.15);
            camera = std::array::from_fn(|c| (camera[c] - p.haze[c]) / clear + p.haze[c]);
        } else if dehaze < 0.0 {
            camera = std::array::from_fn(|c| camera[c] + (p.haze[c] - camera[c]) * dehaze * -0.18);
        }
        let around = m[0] * log + m[1];
        let base = around + p.exposure + exposure;
        light += highlights * smoothstep(-2.5, 0.0, base);
        light += shadows * (1.0 - smoothstep(-5.0, -1.8, base));
        // Clarity emphasizes differences to the surroundings, mostly in the midtones.
        let detail = log - around;
        let middle = (-((base + 2.5) / 3.0) * ((base + 2.5) / 3.0)).exp();
        light += clarity * detail / (1.0 + detail.abs()) * middle;
    }
    if p.vignette[0] != 0.0 {
        let x = position[0] / p.full[0] as f32 * 2.0 - 1.0;
        let y = position[1] / p.full[1] as f32 * 2.0 - 1.0;
        light += p.vignette[0] * smoothstep(p.vignette[1], p.vignette[2], ((x * x + y * y) / 2.0).sqrt());
    }

    // Clipped areas stay white, whatever the white balance.
    let white = smoothstep(0.85, 1.0, camera[0].min(camera[1]).min(camera[2]));
    let strongest = p.gains[0].max(p.gains[1]).max(p.gains[2]);
    let balanced = std::array::from_fn(|c| camera[c] * (p.gains[c] + (strongest - p.gains[c]) * white));
    let gain = light.exp2();
    let mut working = mul(&p.to_working, balanced);
    let [warm, magenta, colorful, _] = local[2];
    if warm != 0.0 || magenta != 0.0 {
        // Color cast in stops without changing the brightness.
        let shift = [0.45 * warm + 0.2 * magenta, -0.35 * magenta, -0.6 * warm + 0.2 * magenta];
        let gains = shift.map(|v| (v * (1.0 - white)).exp2());
        let keep = gains[0] * p.luma[0] + gains[1] * p.luma[1] + gains[2] * p.luma[2];
        working = std::array::from_fn(|c| working[c] * gains[c] / keep);
    }
    let contrast = p.contrast * contrast.exp2();
    let mut light = working.map(|v| v * gain);
    if p.tone_map[0] != 0.0 {
        light = filmic(p.tone_map, light, |v| mul(&p.to_display, v), |v| mul(&p.from_display, v));
    }
    let mut toned = light.map(|v| tone(p, v, contrast));
    let [whites, blacks, ..] = local[1];
    if whites != 0.0 || blacks != 0.0 {
        let (low, high) = (blacks * -0.12, 1.0 - whites * 0.2);
        toned = toned.map(|v| srgb_decode(((srgb_encode(v) - low) / (high - low)).clamp(0.0, 1.0)));
    }
    if p.use_curve != 0.0 {
        toned = std::array::from_fn(|c| srgb_decode(curve(p, srgb_encode(toned[c]), c)));
    }
    if p.use_mixer != 0.0 {
        toned = mul(&p.from_display, mix_colors(p, mul(&p.to_display, toned)));
    }
    let luma = toned[0] * p.luma[0] + toned[1] * p.luma[1] + toned[2] * p.luma[2];
    let (max, min) = (toned[0].max(toned[1]).max(toned[2]), toned[0].min(toned[1]).min(toned[2]));
    // Vibrance has the strongest effect on pale colors.
    let paleness = 1.0 - (max - min) / max.max(1e-4);
    let saturation = (p.saturation * (1.0 + p.vibrance * 0.8 * paleness) + colorful).max(0.0);
    let mut color = mul(&p.to_display, toned.map(|v| luma + (v - luma) * saturation));
    if p.use_grading != 0.0 {
        color = grade::<WIDE>(p, color);
    }
    if local[3] != [0.0; 4] {
        let lab = oklab::from_linear(if WIDE { color } else { color.map(|v| v.max(0.0)) });
        let room = (lab[0] * 4.0).min(1.0) * ((1.0 - lab[0]) * 8.0).clamp(0.0, 1.0);
        color = oklab::to_linear([lab[0], lab[1] + room * local[3][0], lab[2] + room * local[3][1]]);
    }
    let mut encoded = color.map(|v| if WIDE { srgb_encode_wide(v) } else { srgb_encode(v.clamp(0.0, 1.0)) });
    if p.grain[0] != 0.0 {
        let [r, g, b] = encoded.map(|v| v.clamp(0.0, 1.0));
        let bright = 0.3 * r + 0.6 * g + 0.1 * b;
        let speck = grain([position[0] * p.grain[1], position[1] * p.grain[2]]);
        // There is no grain in pure black and white.
        let change = speck * p.grain[0] * (4.0 * bright * (1.0 - bright)).max(0.0).sqrt();
        encoded = encoded.map(|v| if WIDE { v + change } else { (v + change).clamp(0.0, 1.0) });
    }
    encoded
}

fn mix_colors(p: &DevelopParams, color: Rgb) -> Rgb {
    let [l, a, b] = oklab::from_linear(color);
    let chroma = a.hypot(b);
    let position = b.atan2(a) / std::f32::consts::TAU * CURVE_STEPS as f32 + CURVE_STEPS as f32;
    let i = position as usize;
    let (from, to) = (p.mixer[i % CURVE_STEPS], p.mixer[(i + 1) % CURVE_STEPS]);
    let t = position - i as f32;
    let at = |k: usize| from[k] + (to[k] - from[k]) * t;
    // Almost gray areas have no reliable hue.
    let sure = smoothstep(0.01, 0.06, chroma);
    let (sin, cos) = (at(0) * sure).sin_cos();
    let scale = (1.0 + at(1) * sure).max(0.0);
    let light = l * (1.0 + at(2) * sure);
    oklab::to_linear([light, (a * cos - b * sin) * scale, (a * sin + b * cos) * scale])
}

fn grade<const WIDE: bool>(p: &DevelopParams, color: Rgb) -> Rgb {
    let lab = oklab::from_linear(if WIDE { color } else { color.map(|v| v.max(0.0)) });
    let dark = 1.0 - smoothstep(p.ranges[0], p.ranges[1], lab[0]);
    let bright = smoothstep(p.ranges[1], p.ranges[2], lab[0]);
    let weights = [dark, (1.0 - dark - bright).max(0.0), bright, 1.0];
    // Black stays black, white stays white.
    let room = (lab[0] * 4.0).min(1.0) * ((1.0 - lab[0]) * 8.0).clamp(0.0, 1.0);
    let shifted =
        std::array::from_fn(|c| lab[c] + room * (0..4).map(|i| p.grading[i][c] * weights[i]).sum::<f32>());
    oklab::to_linear(shifted)
}

fn hash(x: i32, y: i32) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x9E37_79B1) ^ (y as u32).wrapping_mul(0x85EB_CA77);
    h = (h ^ (h >> 15)).wrapping_mul(0xC2B2_AE3D);
    h = (h ^ (h >> 13)).wrapping_mul(0x27D4_EB2F);
    h ^= h >> 16;
    // Sum of two random numbers: medium values are more frequent than extreme ones.
    ((h & 0xFFFF) as f32 + (h >> 16) as f32) / 65535.0 - 1.0
}

/// Soft random pattern with one cell per unit.
fn grain(at: [f32; 2]) -> f32 {
    let base = at.map(f32::floor);
    let t: [f32; 2] = std::array::from_fn(|i| {
        let t = at[i] - base[i];
        t * t * (3.0 - 2.0 * t)
    });
    let (x, y) = (base[0] as i32, base[1] as i32);
    let top = hash(x, y) + (hash(x + 1, y) - hash(x, y)) * t[0];
    let bottom = hash(x, y + 1) + (hash(x + 1, y + 1) - hash(x, y + 1)) * t[0];
    top + (bottom - top) * t[1]
}

/// Lines of the brightness map at a position.
fn coefficients(p: &DevelopParams, map: &LocalMap, position: [f32; 2]) -> [f32; 4] {
    let coordinate =
        |i: usize| (position[i] / p.full[i] as f32 * p.map[i] as f32 - 0.5).clamp(0.0, (p.map[i] - 1) as f32);
    let (mx, my) = (coordinate(0), coordinate(1));
    let (x0, y0) = (mx as usize, my as usize);
    let (x1, y1) = ((x0 + 1).min(p.map[0] as usize - 1), (y0 + 1).min(p.map[1] as usize - 1));
    let (fx, fy) = (mx - x0 as f32, my - y0 as f32);
    let at = |x: usize, y: usize| map.coefficients[y * p.map[0] as usize + x];
    std::array::from_fn(|i| {
        let top = at(x0, y0)[i] + (at(x1, y0)[i] - at(x0, y0)[i]) * fx;
        let bottom = at(x0, y1)[i] + (at(x1, y1)[i] - at(x0, y1)[i]) * fx;
        top + (bottom - top) * fy
    })
}

fn curve(p: &DevelopParams, x: f32, channel: usize) -> f32 {
    let position = x.clamp(0.0, 1.0) * (CURVE_STEPS - 1) as f32;
    let i = (position as usize).min(CURVE_STEPS - 2);
    let (a, b) = (p.curve[i][channel], p.curve[i + 1][channel]);
    a + (b - a) * (position - i as f32)
}

fn tone(p: &DevelopParams, v: f32, contrast: f32) -> f32 {
    let mut x = v.max(0.0);
    let gain = p.base_gain;
    if gain > 0.0 {
        // Lifts midtones and maps sensor saturation (1) to 1 again.
        x = gain * x * (1.0 + x / gain) / (1.0 + gain * x);
    }
    x = x.min(1.0);
    if contrast != 1.0 {
        // S-curve through 0, middle gray and 1.
        const MID: f32 = 0.18;
        let a = x.powf(contrast);
        let b = ((1.0 - x) * MID / (1.0 - MID)).powf(contrast) * ((1.0 - MID) / MID);
        x = a / (a + b);
    }
    x
}

pub fn srgb_encode(v: f32) -> f32 {
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

fn srgb_encode_wide(v: f32) -> f32 {
    srgb_encode(v.abs()).copysign(v)
}

/// The other way round from values that may lie outside of sRGB.
pub fn srgb_decode_wide(v: f32) -> f32 {
    srgb_decode(v.abs()).copysign(v)
}

fn srgb_decode(v: f32) -> f32 {
    if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

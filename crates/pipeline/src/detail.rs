//! Detail stage: reduce noise, sharpen, emphasize texture, weaken purple fringes.
//!
//! The picture is split into scales (details of 1, 2, 4, 8 and 16 pixels). In each scale the
//! strength of the surroundings decides whether something is noise or content. Beforehand a curve
//! adapts the brightness so that noise is equally strong everywhere.
//!
//! Corresponds to `shaders/detail.wgsl`.

use lrc_core::{DETAIL_LEVELS, EditState, NoiseProfile, Rect};
use rayon::prelude::*;

use crate::mask::{Masks, Weights};

type Rgb = [f32; 3];

/// How far neighboring pixels have an influence.
pub const MARGIN: usize = 64;
/// Share of white noise per scale in this decomposition.
const WHITE: [f32; DETAIL_LEVELS] = [0.89, 0.2, 0.086, 0.041, 0.0205];

#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct Level {
    /// Deviation of the luminance noise, above which a detail counts as real.
    pub luma_sigma: f32,
    /// Threshold for color, squared. 0 lets everything through.
    pub chroma_limit: f32,
    /// How strongly sharpening and texture act on this scale.
    pub sharpen: f32,
    pub texture: f32,
    /// From this strength (squared) a detail counts as an edge that gets sharpened.
    pub mask: f32,
    pub step: u32,
    pub _pad: [u32; 2],
}

/// Layout as `Params` in `detail.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct DetailParams {
    pub levels: [Level; DETAIL_LEVELS],
    pub slope: f32,
    pub floor: f32,
    pub defringe: f32,
    /// Sliders of the whole picture, those of the masks are added.
    pub sharpen: f32,
    pub texture: f32,
    pub luminance: f32,
    pub masks: u32,
    pub mask_stride: u32,
    /// Position of the working area in the picture and its size.
    pub origin: [u32; 2],
    pub size: [u32; 2],
}

impl DetailParams {
    /// `None` if there is nothing to do. `scale` is how many pixels of the full picture correspond
    /// to one pixel here.
    pub fn new(
        noise: &NoiseProfile,
        edit: &EditState,
        raw: bool,
        scale: f32,
        area: Rect,
        masks: Option<&Masks>,
    ) -> Option<Self> {
        let limited = |v: f32, high: f32| if v.is_finite() { v.clamp(0.0, high) } else { 0.0 };
        let (auto_sharpen, auto_color) = edit.automatic(raw);
        let sharpen = limited(edit.sharpening.amount.unwrap_or(auto_sharpen), 150.0) / 100.0;
        let color = limited(edit.noise.color.unwrap_or(auto_color), 100.0) / 100.0;
        let luminance = limited(edit.noise.luminance, 100.0) / 100.0;
        let texture = if edit.texture.is_finite() { edit.texture.clamp(-100.0, 100.0) / 100.0 } else { 0.0 };
        let defringe = limited(edit.lens.defringe, 100.0) / 100.0;
        let local = masks.is_some_and(|m| m.needs_detail);
        if !local && sharpen == 0.0 && color == 0.0 && luminance == 0.0 && texture == 0.0 && defringe == 0.0 {
            return None;
        }

        let detail = limited(edit.noise.detail, 100.0) / 100.0;
        let masking = limited(edit.sharpening.masking, 100.0) / 100.0;
        let radius = edit.sharpening.radius.clamp(0.5, 3.0).log2();
        // Shrinking shifts all details by this many scales and averages noise away.
        let offset = scale.max(1.0).log2();
        let bell = |x: f32, center: f32, width: f32| (-((x - center) / width).powi(2)).exp();
        let levels = std::array::from_fn(|i| {
            let source = i as f32 + offset;
            let sigma = |table: &[f32; DETAIL_LEVELS]| {
                let at = source.min((DETAIL_LEVELS - 1) as f32);
                let (low, t) = (at as usize, at.fract());
                let white = |i: usize| table[i.min(DETAIL_LEVELS - 1)] / WHITE[i.min(DETAIL_LEVELS - 1)];
                (white(low) + (white(low + 1) - white(low)) * t) * WHITE[i] / scale.max(1.0)
            };
            let (luma, chroma) = (sigma(&noise.luma), sigma(&noise.chroma));
            // Intervening less in fine scales preserves details.
            let fine = if i < 2 { 1.5 - detail } else { 1.0 };
            Level {
                luma_sigma: luma * fine,
                chroma_limit: (chroma * color * 9.0).powi(2),
                sharpen: 2.2 * bell(source, radius, 0.85),
                texture: bell(source, 2.2, 1.1),
                mask: (luma * luma) * (5.0 + 400.0 * masking * masking),
                step: 1 << i,
                _pad: [0; 2],
            }
        });
        Some(Self {
            levels,
            slope: noise.slope,
            floor: noise.floor,
            defringe,
            sharpen,
            texture,
            luminance,
            masks: if local { masks.map_or(0, |m| m.places.len() as u32) } else { 0 },
            mask_stride: masks.map_or(0, |m| m.stride() as u32),
            origin: [area.x as u32, area.y as u32],
            size: [area.width as u32, area.height as u32],
        })
    }
}

/// `region` with a margin for the neighborhood, limited to the picture.
pub fn padded(region: Rect, size: [u32; 2]) -> Rect {
    let (x, y) = (region.x.saturating_sub(MARGIN), region.y.saturating_sub(MARGIN));
    let right = (region.x + region.width + MARGIN).min(size[0] as usize);
    let bottom = (region.y + region.height + MARGIN).min(size[1] as usize);
    Rect { x, y, width: right - x, height: bottom - y }
}

/// Stabilizes the deviation: afterwards noise is about 1 at every brightness.
pub fn stabilize(y: f32, slope: f32, floor: f32) -> f32 {
    let start = floor.sqrt();
    if y > 0.0 { 2.0 / slope * ((slope * y + floor).sqrt() - start) } else { y / start }
}

fn unstabilize(t: f32, slope: f32, floor: f32) -> f32 {
    let start = floor.sqrt();
    if t > 0.0 {
        let root = t * slope / 2.0 + start;
        (root * root - floor) / slope
    } else {
        t * start
    }
}

/// Brightness and two color differences.
pub fn opponent([r, g, b]: Rgb) -> Rgb {
    [(r + 2.0 * g + b) / 4.0, (r - b) / 2.0, (2.0 * g - r - b) / 4.0]
}

fn from_opponent([y, u, v]: Rgb) -> Rgb {
    [y - v + u, y + v, y - v - u]
}

const KERNEL: [f32; 5] = [1.0 / 16.0, 4.0 / 16.0, 6.0 / 16.0, 4.0 / 16.0, 1.0 / 16.0];

/// Blur with holes: same cost for every scale.
pub fn blur(src: &[Rgb], width: usize, height: usize, step: usize) -> Vec<Rgb> {
    let mut rows = vec![[0.0; 3]; src.len()];
    rows.par_chunks_mut(width).zip(src.par_chunks(width)).for_each(|(out, row)| {
        for (x, out) in out.iter_mut().enumerate() {
            for (k, weight) in KERNEL.iter().enumerate() {
                let at = (x + k * step).saturating_sub(2 * step).min(width - 1);
                (0..3).for_each(|c| out[c] += row[at][c] * weight);
            }
        }
    });
    let mut out = vec![[0.0; 3]; src.len()];
    out.par_chunks_mut(width).enumerate().for_each(|(y, line)| {
        for (k, weight) in KERNEL.iter().enumerate() {
            let at = (y + k * step).saturating_sub(2 * step).min(height - 1);
            for (out, p) in line.iter_mut().zip(&rows[at * width..][..width]) {
                (0..3).for_each(|c| out[c] += p[c] * weight);
            }
        }
    });
    out
}

/// Computes the working area from `params`. `width` is the width of the whole picture.
pub fn run(pixels: &[Rgb], width: usize, params: &DetailParams, weights: Option<&Weights>) -> Vec<Rgb> {
    let [x0, y0] = params.origin.map(|v| v as usize);
    let [w, h] = params.size.map(|v| v as usize);
    let height = pixels.len() / width;
    let (slope, floor) = (params.slope, params.floor);
    let mut current = vec![[0.0; 3]; w * h];
    current.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, out) in row.iter_mut().enumerate() {
            let (px, py) = (x0 + x, y0 + y);
            let mut p = pixels[py * width + px];
            if params.defringe > 0.0 {
                p = defringe(pixels, [width, height], [px, py], p, params.defringe);
            }
            *out = opponent(p.map(|v| stabilize(v, slope, floor)));
        }
    });
    let mut sum = vec![[0.0; 3]; w * h];
    for level in &params.levels {
        let next = blur(&current, w, h, level.step as usize);
        accumulate(&current, &next, &mut sum, [w, h], params, level, weights);
        current = next;
    }
    sum.par_iter_mut().zip(&current).for_each(|(sum, rest)| {
        let t = std::array::from_fn(|c| sum[c] + rest[c]);
        *sum = from_opponent(t).map(|v| unstabilize(v, slope, floor));
    });
    sum
}

fn accumulate(
    current: &[Rgb],
    next: &[Rgb],
    sum: &mut [Rgb],
    [w, h]: [usize; 2],
    params: &DetailParams,
    level: &Level,
    weights: Option<&Weights>,
) {
    let weights = weights.filter(|_| params.masks > 0);
    let step = level.step as usize;
    sum.par_chunks_mut(w).enumerate().for_each(|(y, row)| {
        for (x, sum) in row.iter_mut().enumerate() {
            // Mean strength of the details in the surroundings.
            let (mut luma, mut chroma) = (0.0, 0.0);
            for j in 0..3 {
                let py = (y + j * step).saturating_sub(step).min(h - 1);
                for i in 0..3 {
                    let at = py * w + (x + i * step).saturating_sub(step).min(w - 1);
                    let d: Rgb = std::array::from_fn(|c| current[at][c] - next[at][c]);
                    luma += d[0] * d[0];
                    chroma += (d[1] * d[1] + d[2] * d[2]) / 2.0;
                }
            }
            (luma, chroma) = (luma / 9.0, chroma / 9.0);
            let i = y * w + x;
            let d: Rgb = std::array::from_fn(|c| current[i][c] - next[i][c]);
            let keep = |strength: f32, limit: f32| (1.0 - limit / strength.max(1e-12)).max(0.0);
            let local = weights.map_or([0.0; 4], |w| w.adjust_at(i)[4]);
            let luminance = (params.luminance + local[2]).clamp(0.0, 1.0);
            // A rest of the noise remains evenly, which looks more natural than a few leftover
            // dots.
            let limit = level.luma_sigma * (1.3 + 1.3 * luminance);
            let gone = 1.0 - (1.0 - luminance) * (1.0 - luminance);
            let keep_luma = 1.0 - gone * (1.0 - keep(luma, limit * limit));
            let keep_chroma = keep(chroma, level.chroma_limit);
            // Noise is not sharpened, very hard edges only a little, otherwise there would be
            // halos.
            let edge = luma / (luma + level.mask);
            let relative = d[0].abs() / next[i][0].abs().max(1.0) / 0.1;
            let texture = params.texture + local[0];
            let texture = texture * if texture < 0.0 { 0.85 } else { 1.3 };
            let gain = (params.sharpen + local[1]) * level.sharpen + texture * level.texture;
            let boost = 1.0 + gain * edge / (1.0 + relative * relative);
            sum[0] += d[0] * keep_luma * boost.max(0.0);
            sum[1] += d[1] * keep_chroma;
            sum[2] += d[2] * keep_chroma;
        }
    });
}

/// Purple next to a hard edge between bright and dark is usually an error of the lens.
fn defringe(pixels: &[Rgb], size: [usize; 2], at: [usize; 2], p: Rgb, amount: f32) -> Rgb {
    let excess = p[0].min(p[2]) - p[1];
    if excess <= 0.0 {
        return p;
    }
    let (mut low, mut high) = (f32::INFINITY, 0.0f32);
    for j in 0..5 {
        for i in 0..5 {
            let x = (at[0] + 2 * i).saturating_sub(4).min(size[0] - 1);
            let y = (at[1] + 2 * j).saturating_sub(4).min(size[1] - 1);
            let g = pixels[y * size[0] + x][1];
            (low, high) = (low.min(g), high.max(g));
        }
    }
    let contrast = (high - low) / (high + low.max(0.0) + 0.02);
    let t = ((contrast - 0.35) / 0.4).clamp(0.0, 1.0);
    let remove = excess * amount * t * t * (3.0 - 2.0 * t);
    [p[0] - remove, p[1], p[2] - remove]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn variance_curve_is_invertible() {
        for (slope, floor) in [(1e-5, 1e-7), (3e-3, 2e-5)] {
            for y in [-0.01, 0.0, 1e-4, 0.02, 0.5, 1.0, 1.4] {
                let back = unstabilize(stabilize(y, slope, floor), slope, floor);
                assert!((back - y).abs() < 1e-3, "{y} -> {back}");
            }
        }
        let p = [0.3, 0.5, 0.1];
        let back = from_opponent(opponent(p));
        assert!(p.iter().zip(back).all(|(a, b)| (a - b).abs() < 1e-6));
    }
}

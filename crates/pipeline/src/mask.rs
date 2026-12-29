//! Masks: computes for each pixel how strongly every mask acts there.
//!
//! Brush strokes are painted once as a small picture, on the CPU for both backends. Gradients and
//! ranges are computed exactly for every pixel by `shaders/mask.wgsl` or [`evaluate`]. The result
//! is used by the detail stage and by development.

use std::sync::{Arc, Mutex};

use base64::Engine;
use rayon::prelude::*;
use rd_core::{
    ColorInfo, Combine, EditState, Geometry, LocalAdjust, MAX_MASKS, Mask, MaskPicture, REC2020_TO_SRGB,
    Rect, Shape, Stroke, mat_mul, oklab,
};

use crate::params::{self, BASE_CURVE_GAIN};
use crate::stroke;

/// Long edge of the painted strokes. Values in between are interpolated.
const RASTER_EDGE: f32 = 2048.0;
const REMEMBERED: usize = 12;

#[repr(C)]
#[derive(Clone, Copy, Default, bytemuck::Pod, bytemuck::Zeroable)]
pub struct ShapeParams {
    kind: u32,
    combine: u32,
    inverted: u32,
    /// Start of the painted strokes in `raster`.
    raster: u32,
    a: [f32; 4],
    b: [f32; 4],
}

/// Layout as `Params` in `mask.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct MaskParams {
    /// Pixels of the aligned picture to position in the photo.
    matrix: [[f32; 4]; 3],
    /// Camera RGB to linear sRGB.
    to_display: [[f32; 4]; 3],
    luma_camera: [f32; 4],
    pub origin: [u32; 2],
    pub size: [u32; 2],
    raster: [u32; 2],
    base_gain: f32,
    /// Brightness and color ranges average over this many pixels, against noise.
    window: i32,
    count: u32,
    /// Values per pixel, always even.
    stride: u32,
    _pad: [u32; 2],
}

/// Sliders of a mask, in the order of `adjust` in `develop.wgsl` and `detail.wgsl`.
pub type Adjust = [[f32; 4]; 5];

/// Everything about the masks of an edit that does not depend on the region.
pub struct Masks {
    pub shapes: Vec<ShapeParams>,
    /// Per mask: first part, end, inverted, unused.
    pub ranges: Vec<[u32; 4]>,
    pub adjust: Vec<Adjust>,
    pub raster: Vec<u16>,
    /// Position of each computed mask in the edit.
    pub places: Vec<usize>,
    /// At least one mask changes texture, sharpness or noise.
    pub needs_detail: bool,
    raster_size: [u32; 2],
}

impl Masks {
    /// `shown`: compute this mask even if it changes nothing, for the overlay.
    pub fn new(edit: &EditState, geometry: &Geometry, shown: Option<usize>) -> Option<Self> {
        let region = geometry.region;
        let scale = RASTER_EDGE / geometry.unit();
        let raster_size = [region.width, region.height].map(|v| ((v as f32 * scale).ceil() as u32).max(2));
        let mut masks = Self {
            shapes: Vec::new(),
            ranges: Vec::new(),
            adjust: Vec::new(),
            raster: Vec::new(),
            places: Vec::new(),
            needs_detail: false,
            raster_size,
        };
        for (place, mask) in edit.masks.iter().enumerate() {
            let acts = mask.enabled && mask.adjust != LocalAdjust::default() && mask.amount != 0.0;
            if mask.parts.is_empty() || !(acts || shown == Some(place)) || masks.places.len() == MAX_MASKS {
                continue;
            }
            let first = masks.shapes.len() as u32;
            for part in &mask.parts {
                let shape = masks.shape(&part.shape);
                masks.shapes.push(ShapeParams {
                    combine: match part.combine {
                        Combine::Add => 0,
                        Combine::Subtract => 1,
                        Combine::Intersect => 2,
                    },
                    inverted: part.inverted.into(),
                    ..shape
                });
            }
            // The first part has nothing to subtract from.
            masks.shapes[first as usize].combine = 0;
            masks.ranges.push([first, masks.shapes.len() as u32, mask.inverted.into(), 0]);
            let adjust = if acts { adjust(mask) } else { [[0.0; 4]; 5] };
            masks.needs_detail |= adjust[4] != [0.0; 4];
            masks.adjust.push(adjust);
            masks.places.push(place);
        }
        (!masks.places.is_empty()).then_some(masks)
    }

    fn shape(&mut self, shape: &Shape) -> ShapeParams {
        let soft = |v: f32| (v / 100.0).clamp(0.001, 1.0);
        let mut out = ShapeParams::default();
        match shape {
            Shape::Brush { strokes } => {
                out.raster = self.raster.len() as u32;
                self.raster.extend(painted(strokes, self.raster_size).iter());
                // Two values always share a word.
                self.raster.resize(self.raster.len().next_multiple_of(2), 0);
            }
            Shape::Picture { mask, .. } => match stored(mask, self.raster_size) {
                // Works like painted strokes from here on.
                Some(values) => {
                    out.raster = self.raster.len() as u32;
                    self.raster.extend(values.iter());
                    self.raster.resize(self.raster.len().next_multiple_of(2), 0);
                }
                None => out.kind = 9,
            },
            Shape::Linear { from, to } => {
                let d = [to[0] - from[0], to[1] - from[1]];
                let length = (d[0] * d[0] + d[1] * d[1]).max(1e-10);
                (out.kind, out.a) = (1, [from[0], from[1], d[0] / length, d[1] / length]);
            }
            Shape::Radial { center, radius, angle, feather } => {
                let (sin, cos) = angle.to_radians().sin_cos();
                let r = radius.map(|v| 1.0 / v.max(1e-5));
                (out.kind, out.a) = (2, [center[0], center[1], r[0], r[1]]);
                out.b = [cos, sin, 1.0 - soft(*feather), 0.0];
            }
            Shape::Luminance { low, high, feather } => {
                (out.kind, out.a) = (3, [low / 100.0, high / 100.0, soft(*feather), 0.0]);
            }
            Shape::Color { sample, range } => {
                let reach = 0.03 + 0.35 * (range / 100.0).clamp(0.0, 1.0);
                (out.kind, out.a) = (4, [sample[0], sample[1], reach, 0.0]);
            }
        }
        if out.a.iter().chain(&out.b).any(|v| !v.is_finite()) {
            // Broken numbers from a file: the shape has no effect anywhere.
            out = ShapeParams { kind: 9, ..ShapeParams::default() };
        }
        out
    }

    /// Values per pixel, even, so that whole 32-bit words result.
    pub fn stride(&self) -> usize {
        self.places.len().next_multiple_of(2)
    }

    pub fn params(&self, color: &ColorInfo, geometry: &Geometry, output: [u32; 2], area: Rect) -> MaskParams {
        let pad = |r: [f32; 3]| [r[0], r[1], r[2], 0.0];
        let unit = geometry.unit();
        let mut matrix = geometry.matrix(output);
        (0..2).for_each(|r| matrix[r] = matrix[r].map(|v| v / unit));
        let long = |size: [u32; 2]| size[0].max(size[1]) as f32;
        let scale = long(geometry.full_size()) / long(output);
        MaskParams {
            matrix: matrix.map(pad),
            to_display: mat_mul(&REC2020_TO_SRGB, &color.to_working).map(pad),
            luma_camera: pad(params::luma_camera(color)),
            origin: [area.x as u32, area.y as u32],
            size: [area.width as u32, area.height as u32],
            raster: self.raster_size,
            base_gain: if color.needs_base_curve { BASE_CURVE_GAIN } else { 0.0 },
            window: if scale < 1.5 {
                2
            } else if scale < 3.0 {
                1
            } else {
                0
            },
            count: self.places.len() as u32,
            stride: self.stride() as u32,
            _pad: [0; 2],
        }
    }
}

fn adjust(mask: &Mask) -> Adjust {
    let a = &mask.adjust;
    let amount = if mask.amount.is_finite() { mask.amount.clamp(0.0, 200.0) / 100.0 } else { 0.0 };
    let p = |v: f32| if v.is_finite() { v.clamp(-100.0, 100.0) / 100.0 * amount } else { 0.0 };
    let exposure = if a.exposure.is_finite() { a.exposure.clamp(-4.0, 4.0) * amount } else { 0.0 };
    let hue = if a.color_hue.is_finite() { a.color_hue.to_radians() } else { 0.0 };
    let strength = p(a.color_strength).max(0.0) * 0.15;
    [
        [exposure, p(a.contrast), p(a.highlights) * 1.2, p(a.shadows) * 1.6],
        [p(a.whites), p(a.blacks), p(a.clarity) * 1.7, p(a.dehaze)],
        [p(a.temperature), p(a.tint), p(a.saturation), 0.0],
        [strength * hue.cos(), strength * hue.sin(), 0.0, 0.0],
        [p(a.texture), p(a.sharpness), p(a.noise), 0.0],
    ]
}

/// Chroma independent of lightness, see [`Shape::Color`].
pub fn chroma(display: [f32; 3]) -> [f32; 2] {
    let [l, a, b] = oklab::from_linear(display);
    [a / l.max(0.2), b / l.max(0.2)]
}

struct Stored {
    size: [u32; 2],
    mask: MaskPicture,
    values: Arc<Vec<u16>>,
}

/// Recently unpacked masks.
static STORED: Mutex<Vec<Stored>> = Mutex::new(Vec::new());

/// Mask from a file in the size of the painted strokes. `None` if it is damaged.
fn stored(mask: &MaskPicture, size: [u32; 2]) -> Option<Arc<Vec<u16>>> {
    let mut cache = STORED.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(i) = cache.iter().position(|s| s.size == size && s.mask == *mask) {
        // Used entries move to the end and are forgotten last.
        let entry = cache.remove(i);
        let values = entry.values.clone();
        cache.push(entry);
        return Some(values);
    }
    let file = base64::engine::general_purpose::STANDARD.decode(mask.0.as_bytes()).ok()?;
    let mut reader = image::ImageReader::with_format(std::io::Cursor::new(file), image::ImageFormat::Png);
    // A file from elsewhere must not use up all memory.
    let mut limits = image::Limits::default();
    (limits.max_image_width, limits.max_image_height) = (Some(8192), Some(8192));
    reader.limits(limits);
    let picture = reader.decode().ok()?.into_luma8();
    let resized = image::imageops::resize(&picture, size[0], size[1], image::imageops::FilterType::Triangle);
    let values = Arc::new(resized.pixels().map(|p| u16::from(p[0]) * 257).collect::<Vec<u16>>());
    if cache.len() >= REMEMBERED {
        cache.remove(0);
    }
    cache.push(Stored { size, mask: mask.clone(), values: values.clone() });
    Some(values)
}

struct Painted {
    size: [u32; 2],
    strokes: Vec<Stroke>,
    values: Arc<Vec<u16>>,
}

/// Recently painted strokes. While painting only the last stroke has to be added.
static PAINTED: Mutex<Vec<Painted>> = Mutex::new(Vec::new());

fn painted(strokes: &[Stroke], size: [u32; 2]) -> Arc<Vec<u16>> {
    let [w, h] = size.map(|v| v as usize);
    let known = {
        let mut cache = PAINTED.lock().unwrap_or_else(|e| e.into_inner());
        let longest = (0..cache.len())
            .filter(|i| cache[*i].size == size && strokes.starts_with(&cache[*i].strokes))
            .max_by_key(|i| cache[*i].strokes.len());
        longest.map(|i| {
            // Used entries move to the end and are forgotten last.
            let entry = cache.remove(i);
            let found = (entry.strokes.len(), entry.values.clone());
            cache.push(entry);
            found
        })
    };
    let (done, values) = known.unwrap_or_else(|| (0, Arc::new(vec![0; w * h])));
    if done == strokes.len() {
        return values;
    }
    let mut values = (*values).clone();
    for stroke in &strokes[done..] {
        paint(&mut values, [w, h], stroke);
    }
    let values = Arc::new(values);
    let mut cache = PAINTED.lock().unwrap_or_else(|e| e.into_inner());
    if cache.len() >= REMEMBERED {
        cache.remove(0);
    }
    cache.push(Painted { size, strokes: strokes.to_vec(), values: values.clone() });
    values
}

fn paint(values: &mut [u16], size: [usize; 2], stroke: &Stroke) {
    let points: Vec<_> = stroke.points.iter().map(|p| p.map(|v| v * RASTER_EDGE)).collect();
    let radius = (stroke.radius * RASTER_EDGE).max(0.5);
    let valid = radius.is_finite() && points.iter().flatten().all(|v| v.is_finite());
    let Some(area) = stroke::bounds(&points, radius, size).filter(|_| valid) else { return };
    let field = stroke::field(&points, radius, area);
    let flow = (stroke.flow / 100.0).clamp(0.0, 1.0);
    let rows = values.par_chunks_mut(size[0]).skip(area.y).zip(field.par_chunks(area.width));
    rows.for_each(|(row, field)| {
        for (value, distance) in row[area.x..].iter_mut().zip(field) {
            let s = flow * stroke::falloff(*distance, stroke.feather);
            let v = f32::from(*value) / 65535.0;
            let v = if stroke.erase { v * (1.0 - s) } else { v + (1.0 - v) * s };
            *value = (v * 65535.0 + 0.5) as u16;
        }
    });
}

fn smoothstep(low: f32, high: f32, x: f32) -> f32 {
    let t = ((x - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn mul(m: &[[f32; 4]; 3], v: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|r| m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2])
}

/// Opacity per pixel and mask, `stride` values per pixel. `width` is the width of `pixels`.
pub fn evaluate(masks: &Masks, p: &MaskParams, pixels: &[[f32; 3]], width: usize) -> Vec<u16> {
    let [w, h] = p.size.map(|v| v as usize);
    let height = pixels.len() / width;
    let stride = p.stride as usize;
    let looks = masks.shapes.iter().any(|s| matches!(s.kind, 3 | 4));
    let mut out = vec![0u16; w * h * stride];
    out.par_chunks_mut(w * stride).enumerate().for_each(|(y, row)| {
        for (x, out) in row.chunks_exact_mut(stride).enumerate() {
            let at = [p.origin[0] as usize + x, p.origin[1] as usize + y];
            let position = mul(&p.matrix, [at[0] as f32 + 0.5, at[1] as f32 + 0.5, 1.0]);
            let place = [0, 1].map(|i| position[i] / position[2].max(1e-3));
            let (mut light, mut tint) = (0.0, [0.0; 2]);
            if looks {
                let mut sum = [0.0; 3];
                let n = (2 * p.window + 1).pow(2) as f32;
                for dy in -p.window..=p.window {
                    for dx in -p.window..=p.window {
                        let sx = (at[0] as i32 + dx).clamp(0, width as i32 - 1) as usize;
                        let sy = (at[1] as i32 + dy).clamp(0, height as i32 - 1) as usize;
                        (0..3).for_each(|c| sum[c] += pixels[sy * width + sx][c] / n);
                    }
                }
                let l = p.luma_camera;
                light = brightness(sum[0] * l[0] + sum[1] * l[1] + sum[2] * l[2], p.base_gain);
                tint = chroma(mul(&p.to_display, sum));
            }
            for (range, out) in masks.ranges.iter().zip(out) {
                let mut value = 0.0;
                for shape in &masks.shapes[range[0] as usize..range[1] as usize] {
                    let mut s = strength(shape, &masks.raster, p.raster, place, light, tint);
                    if shape.inverted != 0 {
                        s = 1.0 - s;
                    }
                    value = match shape.combine {
                        0 => value + s - value * s,
                        1 => value * (1.0 - s),
                        _ => value * s,
                    };
                }
                if range[2] != 0 {
                    value = 1.0 - value;
                }
                *out = (value.clamp(0.0, 1.0) * 65535.0 + 0.5) as u16;
            }
        }
    });
    out
}

/// Perceived brightness of the unedited photo, 0 to 1.
fn brightness(luma: f32, gain: f32) -> f32 {
    let mut x = luma.max(0.0);
    if gain > 0.0 {
        x = gain * x * (1.0 + x / gain) / (1.0 + gain * x);
    }
    let x = x.min(1.0);
    if x <= 0.003_130_8 { x * 12.92 } else { 1.055 * x.powf(1.0 / 2.4) - 0.055 }
}

fn strength(
    shape: &ShapeParams,
    raster: &[u16],
    size: [u32; 2],
    p: [f32; 2],
    light: f32,
    tint: [f32; 2],
) -> f32 {
    let (a, b) = (shape.a, shape.b);
    match shape.kind {
        0 => {
            let at = |i: usize| (p[i] * RASTER_EDGE - 0.5).clamp(0.0, size[i] as f32 - 1.0);
            let (x, y) = (at(0), at(1));
            let (x0, y0) = (x as usize, y as usize);
            let (x1, y1) = ((x0 + 1).min(size[0] as usize - 1), (y0 + 1).min(size[1] as usize - 1));
            let (fx, fy) = (x - x0 as f32, y - y0 as f32);
            let value = |x: usize, y: usize| {
                f32::from(raster[shape.raster as usize + y * size[0] as usize + x]) / 65535.0
            };
            let top = value(x0, y0) + (value(x1, y0) - value(x0, y0)) * fx;
            let bottom = value(x0, y1) + (value(x1, y1) - value(x0, y1)) * fx;
            top + (bottom - top) * fy
        }
        1 => 1.0 - smoothstep(0.0, 1.0, (p[0] - a[0]) * a[2] + (p[1] - a[1]) * a[3]),
        2 => {
            let d = [p[0] - a[0], p[1] - a[1]];
            let q = [(d[0] * b[0] + d[1] * b[1]) * a[2], (d[1] * b[0] - d[0] * b[1]) * a[3]];
            1.0 - smoothstep(b[2], 1.0, (q[0] * q[0] + q[1] * q[1]).sqrt())
        }
        3 => smoothstep(a[0] - a[2], a[0], light) * (1.0 - smoothstep(a[1], a[1] + a[2], light)),
        4 => {
            let d = [tint[0] - a[0], tint[1] - a[1]];
            1.0 - smoothstep(a[2] * 0.5, a[2], (d[0] * d[0] + d[1] * d[1]).sqrt())
        }
        _ => 0.0,
    }
}

/// Result for a region on the CPU.
pub struct Weights<'a> {
    pub adjust: &'a [Adjust],
    pub values: Vec<u16>,
    pub stride: usize,
}

impl Weights<'_> {
    /// Sum of all mask sliders at a pixel.
    pub fn adjust_at(&self, pixel: usize) -> Adjust {
        let mut sum = [[0.0; 4]; 5];
        for (adjust, value) in self.adjust.iter().zip(&self.values[pixel * self.stride..]) {
            if *value > 0 {
                let w = f32::from(*value) / 65535.0;
                (0..5).for_each(|i| (0..4).for_each(|j| sum[i][j] += adjust[i][j] * w));
            }
        }
        sum
    }
}

use rd_core::{
    ColorInfo, EditState, Grading, Grain, Mat3, Mixer, REC2020_TO_SRGB, Rect, SRGB_TO_REC2020, ToneMap,
    Vignette, curve,
};

use crate::local::LocalMap;
use crate::tone;

/// Color for what cannot be printed.
pub const UNPRINTABLE: [f32; 3] = [1.0, 0.0, 0.85];
/// Share of the channels in the brightness in Rec.2020.
pub const LUMA: [f32; 3] = [0.2627, 0.678, 0.0593];
/// Base curve for raw pictures: lifted midtones and base contrast. Both values were fitted to the
/// camera's JPEGs with shots from four cameras (Sony and Canon).
pub const BASE_CURVE_GAIN: f32 = 1.6;
const BASE_CURVE_CONTRAST: f32 = 1.5;
pub const CURVE_STEPS: usize = 256;

/// Numbers for the development step. Both backends compute with exactly these values, the memory
/// layout corresponds to `Params` in `develop.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct DevelopParams {
    /// Camera RGB to Rec.2020 including exposure.
    pub to_working: [[f32; 4]; 3],
    pub to_display: [[f32; 4]; 3],
    pub from_display: [[f32; 4]; 3],
    /// White balance in addition to that of the shot.
    pub gains: [f32; 4],
    pub luma: [f32; 4],
    /// Brightness directly from camera RGB, without edits.
    pub luma_camera: [f32; 4],
    /// 0 turns the base curve off.
    pub base_gain: f32,
    pub contrast: f32,
    pub saturation: f32,
    pub vibrance: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub exposure: f32,
    /// 1 if `curve` is needed.
    pub use_curve: f32,
    /// Top left corner of the computed region.
    pub origin: [u32; 2],
    /// Size of the whole picture.
    pub full: [u32; 2],
    /// Size of the brightness map.
    pub map: [u32; 2],
    /// Top left corner in the source picture if that is already a region.
    pub offset: [u32; 2],
    pub haze: [f32; 4],
    pub clarity: f32,
    pub dehaze: f32,
    pub use_mixer: f32,
    pub use_grading: f32,
    /// Strength in stops, start and end of the transition, unused.
    pub vignette: [f32; 4],
    /// Strength, grain cells per pixel in x and y, unused.
    pub grain: [f32; 4],
    /// Displacement in Oklab (L, a, b) for shadows, midtones, highlights and everything.
    pub grading: [[f32; 4]; 4],
    /// Lower limit, middle and upper limit of the ranges, unused.
    pub ranges: [f32; 4],
    /// Number of masks, width of their region, values per pixel, colored mask + 1.
    pub masks: [u32; 4],
    /// Position of the picture region in that of the masks, size of the monitor table (0 without),
    /// marks: 1 for clipped shadows, 2 for highlights. 4: the table is a proof, 8: mark what it cannot
    /// show.
    pub mask_offset: [u32; 4],
    /// 2 for ACES, 3 for AgX, otherwise 0. Then factors for the light before and the result after.
    pub tone_map: [f32; 4],
    pub curve: [[f32; 4]; CURVE_STEPS],
    /// Per hue: rotation in radians, change of saturation and lightness.
    pub mixer: [[f32; 4]; CURVE_STEPS],
}

impl DevelopParams {
    pub fn new(
        color: &ColorInfo,
        edit: &EditState,
        region: Rect,
        full: [u32; 2],
        map: &LocalMap,
        scale: f32,
    ) -> Self {
        let percent = |v: f32| if v.is_finite() { v.clamp(-100.0, 100.0) / 100.0 } else { 0.0 };
        let exposure = if edit.exposure.is_finite() { edit.exposure.clamp(-5.0, 5.0) } else { 0.0 };
        let pad = |r: [f32; 3]| [r[0], r[1], r[2], 0.0];
        let m = &color.to_working;
        let base = color.needs_base_curve && edit.tone_map == ToneMap::Standard;
        // Some cameras are brightened by the profile.
        let neutral: f32 = (0..3).map(|r| LUMA[r] * m[r].iter().sum::<f32>()).sum();
        let curve = combined_curve(edit, percent(edit.whites), percent(edit.blacks));
        Self {
            to_working: m.map(|row| pad(row.map(|v| v * exposure.exp2()))),
            to_display: REC2020_TO_SRGB.map(pad),
            from_display: SRGB_TO_REC2020.map(pad),
            gains: pad(color.gains(edit.white_balance)),
            luma: pad(LUMA),
            luma_camera: pad(luma_camera(color)),
            base_gain: if base { BASE_CURVE_GAIN } else { 0.0 },
            contrast: if base { BASE_CURVE_CONTRAST } else { 1.0 } * percent(edit.contrast).exp2(),
            saturation: 1.0 + percent(edit.saturation),
            vibrance: percent(edit.vibrance),
            highlights: percent(edit.highlights) * 1.2,
            shadows: percent(edit.shadows) * 1.6,
            exposure,
            use_curve: if curve.is_some() { 1.0 } else { 0.0 },
            origin: [region.x as u32, region.y as u32],
            full,
            map: map.size,
            offset: [region.x as u32, region.y as u32],
            haze: pad(map.haze),
            clarity: percent(edit.clarity) * 1.7,
            dehaze: percent(edit.dehaze),
            use_mixer: if edit.mixer == Mixer::default() { 0.0 } else { 1.0 },
            use_grading: if is_graded(&edit.grading) { 1.0 } else { 0.0 },
            vignette: vignette(&edit.vignette),
            grain: grain(&edit.grain, full, scale),
            grading: grading(&edit.grading),
            ranges: ranges(&edit.grading),
            masks: [0; 4],
            mask_offset: [0; 4],
            tone_map: tone::factors(
                edit.tone_map,
                color.needs_base_curve,
                exposure.exp2() * neutral.max(1.0),
            ),
            curve: curve.unwrap_or([[0.0; 4]; CURVE_STEPS]),
            mixer: mixer(&edit.mixer),
        }
    }
}

/// Weights of the camera channels for brightness.
pub fn luma_camera(color: &ColorInfo) -> [f32; 3] {
    std::array::from_fn(|c| (0..3).map(|r| LUMA[r] * color.to_working[r][c]).sum())
}

/// Marks areas without detail, see [`crate::Clipping`].
pub fn mark_clipping(bits: u32, color: [f32; 3]) -> [f32; 3] {
    const LEVEL: f32 = 0.5 / 255.0;
    if bits & 2 != 0 && color.iter().any(|v| *v >= 1.0 - LEVEL) {
        [1.0, 0.1, 0.1]
    } else if bits & 1 != 0 && color.iter().all(|v| *v <= LEVEL) {
        [0.15, 0.3, 1.0]
    } else {
        color
    }
}

fn part(v: f32) -> f32 {
    if v.is_finite() { v.clamp(-100.0, 100.0) / 100.0 } else { 0.0 }
}

/// Centers of the eight color ranges in Oklab, in degrees.
pub const HUES: [f32; 8] = [29.0, 58.0, 105.0, 145.0, 195.0, 260.0, 303.0, 345.0];

fn mixer(mixer: &Mixer) -> [[f32; 4]; CURVE_STEPS] {
    std::array::from_fn(|i| {
        let hue = i as f32 * 360.0 / CURVE_STEPS as f32;
        // Blend softly between two ranges.
        let next = HUES.iter().position(|h| *h > hue).unwrap_or(0);
        let before = (next + 7) % 8;
        let span = (HUES[next] - HUES[before]).rem_euclid(360.0);
        let t = (hue - HUES[before]).rem_euclid(360.0) / span;
        let t = t * t * (3.0 - 2.0 * t);
        let mix = |values: &[f32; 8]| part(values[before]) * (1.0 - t) + part(values[next]) * t;
        [mix(&mixer.hue) * 0.5, mix(&mixer.saturation), mix(&mixer.luminance) * 0.4, 0.0]
    })
}

fn is_graded(g: &Grading) -> bool {
    [g.shadows, g.midtones, g.highlights, g.global].iter().any(|t| t.saturation != 0.0 || t.luminance != 0.0)
}

fn grading(g: &Grading) -> [[f32; 4]; 4] {
    [g.shadows, g.midtones, g.highlights, g.global].map(|tint| {
        let strength = part(tint.saturation).max(0.0) * 0.1;
        let hue = if tint.hue.is_finite() { tint.hue.to_radians() } else { 0.0 };
        [part(tint.luminance) * 0.12, strength * hue.cos(), strength * hue.sin(), 0.0]
    })
}

fn ranges(g: &Grading) -> [f32; 4] {
    let pivot = 0.55 - part(g.balance) * 0.25;
    let width = 0.08 + 0.42 * part(g.blending).max(0.0);
    [pivot - width, pivot, pivot + width, 0.0]
}

fn vignette(v: &Vignette) -> [f32; 4] {
    let middle = 0.25 + 0.65 * part(v.midpoint).max(0.0);
    let width = 0.04 + 0.5 * part(v.feather).max(0.0);
    [part(v.amount) * 2.2, middle - width, middle + width, 0.0]
}

/// Grain depends on the full resolution, so that view and export look the same.
fn grain(g: &Grain, full: [u32; 2], scale: f32) -> [f32; 4] {
    let size = full.map(|v| v as f32 * scale);
    // With a long edge of 6000 pixels a grain is 1.2 to 6 pixels large.
    let cell = (1.2 + 4.8 * part(g.size).max(0.0)) * size[0].max(size[1]) / 6000.0;
    let cell = cell.max(1.0);
    let step = scale / cell;
    // Grain averages out when shrunk.
    [part(g.amount).max(0.0) * 0.16 * (1.0 / step).min(1.0), step, step, 0.0]
}

/// Whites, blacks and tone curves as one table, `None` if everything is neutral.
fn combined_curve(edit: &EditState, whites: f32, blacks: f32) -> Option<[[f32; 4]; CURVE_STEPS]> {
    let c = &edit.curves;
    let used = [&c.master, &c.red, &c.green, &c.blue].iter().any(|p| !p.is_empty());
    if !used && whites == 0.0 && blacks == 0.0 {
        return None;
    }
    let master: [f32; CURVE_STEPS] = curve::sample(&c.master);
    let channels = [&c.red, &c.green, &c.blue].map(|p| curve::sample::<CURVE_STEPS>(p));
    let (low, high) = (-blacks * 0.12, 1.0 - whites * 0.2);
    Some(std::array::from_fn(|i| {
        let x = i as f32 / (CURVE_STEPS - 1) as f32;
        let y = lookup(&master, ((x - low) / (high - low)).clamp(0.0, 1.0));
        [lookup(&channels[0], y), lookup(&channels[1], y), lookup(&channels[2], y), 0.0]
    }))
}

fn lookup(table: &[f32; CURVE_STEPS], x: f32) -> f32 {
    let position = x * (CURVE_STEPS - 1) as f32;
    let i = (position as usize).min(CURVE_STEPS - 2);
    table[i] + (table[i + 1] - table[i]) * (position - i as f32)
}

/// Crop, rotation, perspective, lens correction and shrinking. Layout as in `geometry.wgsl`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GeometryParams {
    /// Output pixel to region, row by row, the third row is the denominator.
    pub matrix: [[f32; 4]; 3],
    pub origin: [u32; 2],
    pub region: [u32; 2],
    pub source: [u32; 2],
    pub output: [u32; 2],
    /// Nodes of the lens grid, 0 without correction.
    pub grid: [u32; 2],
    pub step: f32,
    /// 1: sharp interpolation instead of area mean.
    pub cubic: u32,
}

impl GeometryParams {
    pub fn new(
        m: Mat3,
        region: Rect,
        source: [u32; 2],
        output: [u32; 2],
        resampled: bool,
        grid: Option<(usize, usize, f32)>,
    ) -> Self {
        let (columns, rows, step) = grid.unwrap_or((0, 0, 1.0));
        let mut params = Self {
            matrix: m.map(|r| [r[0], r[1], r[2], 0.0]),
            origin: [region.x as u32, region.y as u32],
            region: [region.width as u32, region.height as u32],
            source,
            output,
            grid: [columns as u32, rows as u32],
            step,
            cubic: 0,
        };
        let [w, h] = output.map(|v| v as f32);
        let largest = [[0.0, 0.0], [w, 0.0], [0.0, h], [w, h]]
            .map(|p| params.locate(p).1.into_iter().fold(0.0, f32::max))
            .into_iter()
            .fold(0.0, f32::max);
        params.cubic = u32::from(resampled && largest < 1.5);
        params
    }

    /// Only shrinks a picture that is already aligned.
    pub fn shrink(from: [u32; 2], to: [u32; 2]) -> Self {
        let scale = [0, 1].map(|i| from[i] as f32 / to[i] as f32);
        let matrix = [[scale[0], 0.0, 0.0], [0.0, scale[1], 0.0], [0.0, 0.0, 1.0]];
        let region = Rect { x: 0, y: 0, width: from[0] as usize, height: from[1] as usize };
        Self::new(matrix, region, from, to, false, None)
    }

    /// Position in the region and size of an output pixel there, at least 1.
    pub fn locate(&self, p: [f32; 2]) -> ([f32; 2], [f32; 2]) {
        let m = &self.matrix;
        let row = |r: usize| m[r][0] * p[0] + m[r][1] * p[1] + m[r][2];
        let w = row(2).max(1e-3);
        let pos = [row(0) / w, row(1) / w];
        let size = [0, 1].map(|i| {
            let dx = (m[i][0] - pos[i] * m[2][0]) / w;
            let dy = (m[i][1] - pos[i] * m[2][1]) / w;
            (dx * dx + dy * dy).sqrt().max(1.0)
        });
        (pos, size)
    }
}

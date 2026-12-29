//! Brightness of the surroundings for highlights and shadows. An edge-preserving filter (guided
//! filter) on a small picture delivers a line per point; applied to full resolution it follows
//! edges without halos. Runs on the CPU for both backends, the picture is small.

use rayon::prelude::*;

/// Long edge of the small picture.
pub const EDGE: u32 = 512;
const RADIUS: usize = 14;
/// Brightness differences (in stops, squared) that still count as a flat area.
const EPSILON: f32 = 0.25;
pub const DARKEST: f32 = 1.0 / 4096.0;

/// Haze is searched within this many points around.
const HAZE_RADIUS: usize = 4;

pub struct LocalMap {
    pub size: [u32; 2],
    /// Two lines per point over logarithmic brightness, slope and intercept each: brightness of the
    /// surroundings and density of the haze.
    pub coefficients: Vec<[f32; 4]>,
    /// Color of the haze in camera RGB.
    pub haze: [f32; 3],
}

impl LocalMap {
    /// `pixels` is camera RGB, `luma` the weights of the channels.
    pub fn new(size: [u32; 2], pixels: &[[f32; 3]], luma: [f32; 3]) -> Self {
        // Fog brightens even the darkest channel. Clear areas always have a dark one.
        let dark = darkest(pixels, size);
        let mut order: Vec<usize> = (0..pixels.len()).collect();
        let count = (pixels.len() / 500).max(1);
        order.select_nth_unstable_by(count - 1, |a, b| dark[*b].total_cmp(&dark[*a]));
        let mut haze = [0.0f32; 3];
        for i in &order[..count] {
            (0..3).for_each(|c| haze[c] += pixels[*i][c].max(0.0) / count as f32);
        }
        let haze = haze.map(|v| v.clamp(0.1, 1.0));
        let brightest = haze.iter().copied().fold(0.0, f32::max);

        let log: Vec<[f32; 4]> = pixels
            .iter()
            .zip(&dark)
            .map(|(p, dark)| {
                let y = p[0] * luma[0] + p[1] * luma[1] + p[2] * luma[2];
                let l = y.max(DARKEST).log2();
                let d = (dark / brightest).clamp(0.0, 1.0);
                [l, l * l, d, l * d]
            })
            .collect();
        let line: Vec<[f32; 4]> = mean(&log, size)
            .into_iter()
            .map(|[m, square, d, product]| {
                let variance = (square - m * m).max(0.0);
                let a = variance / (variance + EPSILON);
                let h = (product - m * d) / (variance + EPSILON);
                [a, m * (1.0 - a), h, d - h * m]
            })
            .collect();
        Self { size, coefficients: mean(&line, size), haze }
    }
}

/// Darkest channel around each point.
fn darkest(pixels: &[[f32; 3]], size: [u32; 2]) -> Vec<f32> {
    let [w, h] = size.map(|v| v as usize);
    let single: Vec<f32> = pixels.iter().map(|p| p[0].min(p[1]).min(p[2]).max(0.0)).collect();
    let pass = |src: &[f32], w: usize, h: usize| {
        let mut out = vec![0.0; w * h];
        out.par_chunks_mut(h).enumerate().for_each(|(x, column)| {
            let (from, to) = (x.saturating_sub(HAZE_RADIUS), (x + HAZE_RADIUS + 1).min(w));
            for (y, target) in column.iter_mut().enumerate() {
                *target = src[y * w + from..y * w + to].iter().copied().fold(f32::INFINITY, f32::min);
            }
        });
        out
    };
    pass(&pass(&single, w, h), h, w)
}

/// Mean over a square, smaller at the edge.
fn mean(data: &[[f32; 4]], size: [u32; 2]) -> Vec<[f32; 4]> {
    let [w, h] = size.map(|v| v as usize);
    // Filter row by row while transposing, doing it twice restores the orientation.
    let pass = |src: &[[f32; 4]], w: usize, h: usize| {
        let mut out = vec![[0.0; 4]; w * h];
        out.par_chunks_mut(h).enumerate().for_each(|(x, column)| {
            let (from, to) = (x.saturating_sub(RADIUS), (x + RADIUS + 1).min(w));
            let n = (to - from) as f32;
            for (y, target) in column.iter_mut().enumerate() {
                let row = &src[y * w + from..y * w + to];
                let mut sum = [0.0; 4];
                row.iter().for_each(|v| (0..4).for_each(|i| sum[i] += v[i]));
                *target = sum.map(|v| v / n);
            }
        });
        out
    };
    pass(&pass(data, w, h), h, w)
}

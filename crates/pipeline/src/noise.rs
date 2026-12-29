//! Measures noise directly in the photo. This makes the sliders fit every camera and ISO without
//! measured values per model.

use lrc_core::{Cfa, DETAIL_LEVELS, NoiseProfile, Pixels, SourceImage};
use rayon::prelude::*;

use crate::cpu;
use crate::detail::{blur, opponent, stabilize};

/// Edge length of a sample in pixels, a multiple of both color filter patterns.
const TILE: usize = 192;
/// Margin distorted by the decomposition into scales.
const MARGIN: usize = 32;

pub fn measure(image: &SourceImage) -> NoiseProfile {
    let tiles = tiles(image);
    let (slope, floor) = variance(&tiles);

    // Deviation per scale. Structures in the picture increase it, so the calmest samples count.
    let measured: Vec<[[f32; 2]; DETAIL_LEVELS]> = tiles
        .par_iter()
        .map(|tile| {
            let mut current: Vec<[f32; 3]> =
                tile.color.iter().map(|p| opponent(p.map(|v| stabilize(v, slope, floor)))).collect();
            std::array::from_fn(|level| {
                let next = blur(&current, TILE, TILE, 1 << level);
                let inner =
                    (MARGIN..TILE - MARGIN).flat_map(|y| (MARGIN..TILE - MARGIN).map(move |x| y * TILE + x));
                let (mut luma, mut chroma) = (Vec::new(), Vec::new());
                for i in inner {
                    luma.push((current[i][0] - next[i][0]).abs());
                    chroma.push((current[i][1] - next[i][1]).abs());
                    chroma.push((current[i][2] - next[i][2]).abs());
                }
                current = next;
                // Median of the magnitudes, converted to the deviation of a normal distribution.
                [quantile(&mut luma, 0.5) / 0.6745, quantile(&mut chroma, 0.5) / 0.6745]
            })
        })
        .collect();
    let calm = |level: usize, part: usize| {
        let mut values: Vec<f32> = measured.iter().map(|m| m[level][part]).collect();
        quantile(&mut values, 0.25).max(0.05)
    };
    let mut luma = std::array::from_fn(|level| calm(level, 0));
    let mut chroma = std::array::from_fn(|level| calm(level, 1));
    // Real noise decreases with scale, measured in photos with high ISO. Whatever decreases more
    // slowly is content.
    for (i, (most_luma, most_chroma)) in
        [(0.4, 0.9), (0.5, 0.72), (0.6, 0.6), (0.75, 0.8)].into_iter().enumerate()
    {
        luma[i + 1] = f32::min(luma[i + 1], luma[i] * most_luma);
        chroma[i + 1] = f32::min(chroma[i + 1], chroma[i] * most_chroma);
    }
    NoiseProfile { slope, floor, luma, chroma }
}

struct Tile {
    /// Full color after white balance.
    color: Vec<[f32; 3]>,
    /// Green values without interpolation, row by row, and their row length.
    green: Vec<f32>,
    row: usize,
}

fn tiles(image: &SourceImage) -> Vec<Tile> {
    let (columns, rows) = (image.width / TILE, image.height / TILE);
    // Small pictures: a single repeated sample.
    let places: Vec<(usize, usize)> = if columns == 0 || rows == 0 {
        vec![(0, 0)]
    } else {
        let step = ((columns * rows) as f32 / 48.0).sqrt().max(1.0);
        let pick = |n: usize| {
            (0..).map(move |i| (i as f32 * step + step / 2.0) as usize).take_while(move |i| *i < n)
        };
        pick(rows).flat_map(|y| pick(columns).map(move |x| (x * TILE, y * TILE))).collect()
    };
    let wrap = |v: usize, n: usize| if n >= TILE { v } else { v % n.max(1) };
    places
        .into_par_iter()
        .map(|(x0, y0)| {
            let index = |i: usize| {
                let (x, y) = (wrap(x0 + i % TILE, image.width), wrap(y0 + i / TILE, image.height));
                y * image.width + x
            };
            match &image.pixels {
                Pixels::Mosaic { cfa, data } => {
                    let values: Vec<f32> = (0..TILE * TILE).map(|i| data[index(i)]).collect();
                    let (green, row) = green(cfa, &values, image.white_balance[1]);
                    let color = cpu::demosaic(cfa, &values, TILE, TILE, image.white_balance);
                    Tile { color, green, row }
                }
                Pixels::Rgb(data) => {
                    let values: Vec<[f32; 3]> = (0..TILE * TILE).map(|i| data[index(i)]).collect();
                    let color = cpu::balance(&values, image.white_balance);
                    Tile { green: color.iter().map(|p| p[1]).collect(), color, row: TILE }
                }
            }
        })
        .collect()
}

/// For Bayer the green pixels of each row, for other patterns neighboring ones in pairs.
fn green(cfa: &Cfa, values: &[f32], gain: f32) -> (Vec<f32>, usize) {
    let mut out = Vec::new();
    let mut row = usize::MAX;
    for y in 0..TILE {
        let line: Vec<f32> =
            (0..TILE).filter(|x| cfa.color(*x, y) == 1).map(|x| values[y * TILE + x] * gain).collect();
        row = row.min(line.len());
        if row == 0 {
            continue;
        }
        out.push(line);
    }
    (out.into_iter().flat_map(|l| l.into_iter().take(row).collect::<Vec<_>>()).collect(), row)
}

/// Relation between brightness and variance: a line through the calmest areas.
fn variance(tiles: &[Tile]) -> (f32, f32) {
    const BLOCK: usize = 8;
    let mut points: Vec<(f32, f32)> = tiles
        .par_iter()
        .flat_map_iter(|tile| {
            let row = tile.row.max(1);
            let rows = tile.green.len() / row;
            (0..rows / BLOCK).flat_map(move |by| {
                (0..row.saturating_sub(1) / BLOCK).map(move |bx| {
                    let (mut sum, mut square) = (0.0, 0.0);
                    for y in by * BLOCK..(by + 1) * BLOCK {
                        for x in bx * BLOCK..(bx + 1) * BLOCK {
                            let (a, b) = (tile.green[y * row + x], tile.green[y * row + x + 1]);
                            sum += a;
                            square += (a - b) * (a - b) / 2.0;
                        }
                    }
                    let n = (BLOCK * BLOCK) as f32;
                    (sum / n, square / n)
                })
            })
        })
        .filter(|(mean, variance)| *mean < 0.8 && variance.is_finite())
        .collect();
    points.sort_by(|a, b| a.0.total_cmp(&b.0));

    // The lower bound per brightness group, then a weighted regression line.
    let group = (points.len() / 16).max(24);
    let (mut w, mut x, mut y, mut xx, mut xy) = (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
    for group in points.chunks(group) {
        let mean = group.iter().map(|p| p.0).sum::<f32>() / group.len() as f32;
        let mut variances: Vec<f32> = group.iter().map(|p| p.1).collect();
        // With 64 values the lowest fifth lies about 15 % below the true variance.
        let v = f64::from(quantile(&mut variances, 0.2) / 0.85);
        let m = f64::from(mean.max(0.0));
        let weight = 1.0 / (v + 1e-9).powi(2);
        w += weight;
        x += weight * m;
        y += weight * v;
        xx += weight * m * m;
        xy += weight * m * v;
    }
    let det = w * xx - x * x;
    let slope = if det > 1e-12 * w * w { (w * xy - x * y) / det } else { 0.0 };
    // Less noise than the rounding of the GPU's intermediate pictures cannot be evaluated.
    let slope = slope.clamp(2e-6, 0.05);
    let floor = ((y - slope * x) / w.max(1e-30)).clamp(1e-8, 0.01);
    (slope as f32, floor as f32)
}

fn quantile(values: &mut [f32], q: f32) -> f32 {
    if values.is_empty() {
        return 0.0;
    }
    let i = ((values.len() - 1) as f32 * q) as usize;
    *values.select_nth_unstable_by(i, f32::total_cmp).1
}

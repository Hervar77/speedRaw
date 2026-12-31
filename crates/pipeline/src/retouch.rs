//! Healing and cloning, directly in the photo before lens correction and all sliders.
//!
//! Only small areas are affected. They are always computed by the CPU, for the GPU they are read
//! and uploaded again. This makes the result the same everywhere.

use rayon::prelude::*;
use rd_core::{Point, Rect, Spot, SpotMode, distance_to_path};

use crate::PipelineError;
use crate::fill;
use crate::stroke;

type Rgb = [f32; 3];

/// Added before the logarithm, so that black stays finite.
const OFFSET: f32 = 0.004;

/// Picture whose areas can be read and replaced.
pub trait Canvas {
    fn size(&self) -> [usize; 2];
    fn read(&self, area: Rect) -> Result<Vec<Rgb>, PipelineError>;
    fn write(&mut self, area: Rect, pixels: &[Rgb]) -> Result<(), PipelineError>;
}

/// Which repairs are contained in the picture and what was there before.
#[derive(Default)]
pub struct Applied(Vec<(Spot, Option<Before>)>);

/// An area as it was before the repair.
type Before = (Rect, Vec<Rgb>);

impl Applied {
    /// Brings the picture to the state `wanted`. Whatever is already right stays. `region` is the
    /// visible sensor area the values refer to.
    pub fn update(
        &mut self,
        canvas: &mut impl Canvas,
        region: Rect,
        wanted: &[Spot],
    ) -> Result<(), PipelineError> {
        let same = self.0.iter().zip(wanted).take_while(|((old, _), new)| old == *new).count();
        while self.0.len() > same {
            if let Some((_, Some((area, pixels)))) = self.0.last() {
                canvas.write(*area, pixels)?;
            }
            self.0.pop();
        }
        for spot in &wanted[same..] {
            let undo = apply(canvas, region, spot)?;
            self.0.push((spot.clone(), undo));
        }
        Ok(())
    }
}

/// Points and radius in pixels of the whole sensor image.
pub fn to_pixels(region: Rect, points: &[Point], radius: f32) -> Option<(Vec<Point>, f32)> {
    let unit = region.width.max(region.height) as f32;
    let points: Vec<Point> =
        points.iter().map(|p| [p[0] * unit + region.x as f32, p[1] * unit + region.y as f32]).collect();
    let radius = (radius * unit).max(1.0);
    let valid = radius < unit && points.iter().flatten().all(|v| v.is_finite());
    (valid && !points.is_empty()).then_some((points, radius))
}

/// Width of the border around the spot that provides brightness and color.
fn ring(radius: f32) -> f32 {
    (radius * 0.12).clamp(4.0, 24.0)
}

fn apply(canvas: &mut impl Canvas, region: Rect, spot: &Spot) -> Result<Option<Before>, PipelineError> {
    let Some((points, radius)) = to_pixels(region, &spot.points, spot.radius) else { return Ok(None) };
    if spot.mode == SpotMode::Remove {
        return remove(canvas, region, spot);
    }
    let size = canvas.size();
    let Some(area) = stroke::bounds(&points, radius + ring(radius), size) else { return Ok(None) };
    let unit = region.width.max(region.height) as f32;
    // The source must lie completely in the picture.
    let shifted = |start: usize, length: usize, limit: usize, offset: f32| {
        let offset = if offset.is_finite() { offset * unit } else { 0.0 };
        (start as f32 + offset).round().clamp(0.0, (limit - length) as f32) as usize
    };
    let from = Rect {
        x: shifted(area.x, area.width, size[0], spot.offset[0]),
        y: shifted(area.y, area.height, size[1], spot.offset[1]),
        ..area
    };
    let old = canvas.read(area)?;
    let source = canvas.read(from)?;
    let field = stroke::field(&points, radius, area);
    let new = match spot.mode {
        SpotMode::Clone | SpotMode::Remove => source,
        SpotMode::Heal => heal(&old, &source, &field, [area.width, area.height]),
    };
    let opacity = (spot.opacity / 100.0).clamp(0.0, 1.0);
    let mixed: Vec<Rgb> = old
        .par_iter()
        .zip(&new)
        .zip(&field)
        .map(|((old, new), distance)| {
            let a = if *distance < 1.0 { opacity * stroke::falloff(*distance, spot.feather) } else { 0.0 };
            if a > 0.0 { std::array::from_fn(|c| old[c] + (new[c] - old[c]) * a) } else { *old }
        })
        .collect();
    canvas.write(area, &mixed)?;
    Ok(Some((area, old)))
}

/// Without an answer of the model the photo stays as it is.
fn remove(canvas: &mut impl Canvas, region: Rect, spot: &Spot) -> Result<Option<Before>, PipelineError> {
    let Some((area, new, weights)) = fill::fill(canvas, region, spot)? else { return Ok(None) };
    let old = canvas.read(area)?;
    let opacity = (spot.opacity / 100.0).clamp(0.0, 1.0);
    let mixed: Vec<Rgb> = old
        .par_iter()
        .zip(&new)
        .zip(&weights)
        .map(|((old, new), weight)| std::array::from_fn(|c| old[c] + (new[c] - old[c]) * weight * opacity))
        .collect();
    canvas.write(area, &mixed)?;
    Ok(Some((area, old)))
}

fn log(p: Rgb) -> Rgb {
    p.map(|v| (v.max(0.0) + OFFSET).ln())
}

/// Structure of the source, adapted to the border of the spot. The difference at the border is
/// continued inward as smoothly as possible (Laplace's equation).
fn heal(old: &[Rgb], source: &[Rgb], field: &[f32], size: [usize; 2]) -> Vec<Rgb> {
    let source: Vec<Rgb> = source.par_iter().map(|p| log(*p)).collect();
    let known: Vec<f32> = field.iter().map(|d| if *d >= 1.0 { 1.0 } else { 0.0 }).collect();
    let difference: Vec<Rgb> = old
        .par_iter()
        .zip(&source)
        .map(|(old, source)| {
            let old = log(*old);
            std::array::from_fn(|c| old[c] - source[c])
        })
        .collect();
    // Single grains at the border must not cause streaks.
    let difference = calm(&difference, &known, size);
    let smooth = continue_inside(difference, known, size);
    source
        .par_iter()
        .zip(&smooth)
        .map(|(s, d)| std::array::from_fn(|c| ((s[c] + d[c]).exp() - OFFSET).max(0.0)))
        .collect()
}

/// Mean of the known neighbors.
fn calm(values: &[Rgb], known: &[f32], [w, h]: [usize; 2]) -> Vec<Rgb> {
    const REACH: usize = 3;
    (0..values.len())
        .into_par_iter()
        .map(|i| {
            let (x, y) = (i % w, i / w);
            if known[i] == 0.0 {
                return [0.0; 3];
            }
            let (mut sum, mut n) = ([0.0; 3], 0.0);
            for sy in y.saturating_sub(REACH)..(y + REACH + 1).min(h) {
                for sx in x.saturating_sub(REACH)..(x + REACH + 1).min(w) {
                    let k = known[sy * w + sx];
                    (0..3).for_each(|c| sum[c] += values[sy * w + sx][c] * k);
                    n += k;
                }
            }
            sum.map(|v| v / n)
        })
        .collect()
}

/// Fills unknown areas. First coarsely in a smaller picture, then finer and finer.
fn continue_inside(mut values: Vec<Rgb>, known: Vec<f32>, [w, h]: [usize; 2]) -> Vec<Rgb> {
    if known.iter().all(|k| *k > 0.0) {
        return values;
    }
    if w <= 2 || h <= 2 {
        let n: f32 = known.iter().sum();
        let mut mean = [0.0; 3];
        values.iter().zip(&known).for_each(|(v, k)| (0..3).for_each(|c| mean[c] += v[c] * k / n.max(1.0)));
        values.iter_mut().zip(&known).filter(|(_, k)| **k == 0.0).for_each(|(v, _)| *v = mean);
        return values;
    }
    let (cw, ch) = (w.div_ceil(2), h.div_ceil(2));
    let mut coarse = vec![[0.0; 3]; cw * ch];
    let mut weight = vec![0.0; cw * ch];
    for i in 0..values.len() {
        let j = (i / w / 2) * cw + i % w / 2;
        (0..3).for_each(|c| coarse[j][c] += values[i][c] * known[i]);
        weight[j] += known[i];
    }
    for (v, k) in coarse.iter_mut().zip(&mut weight) {
        if *k > 0.0 {
            *v = v.map(|x| x / *k);
            *k = 1.0;
        }
    }
    let coarse = continue_inside(coarse, weight, [cw, ch]);
    let unknown: Vec<usize> = (0..values.len()).filter(|i| known[*i] == 0.0).collect();
    for &i in &unknown {
        values[i] = coarse[(i / w / 2) * cw + i % w / 2];
    }
    // Alternating between the white and black fields of a chessboard converges faster.
    for round in 0..24 {
        for &i in unknown.iter().filter(|i| (**i % w + **i / w) % 2 == round % 2) {
            let (x, y) = (i % w, i / w);
            let near = [
                values[y * w + x.saturating_sub(1)],
                values[y * w + (x + 1).min(w - 1)],
                values[y.saturating_sub(1) * w + x],
                values[(y + 1).min(h - 1) * w + x],
            ];
            values[i] = std::array::from_fn(|c| (near[0][c] + near[1][c] + near[2][c] + near[3][c]) / 4.0);
        }
    }
    values
}

/// Searches the surroundings for a position that fits the border and is calm itself.
pub fn find_source(canvas: &impl Canvas, region: Rect, spot: &Spot) -> Result<Point, PipelineError> {
    let unit = region.width.max(region.height) as f32;
    let Some((path, r)) = to_pixels(region, &spot.points, spot.radius) else { return Ok([0.0; 2]) };
    let reach = (r * 5.0).max(r + 40.0);
    let Some(area) = stroke::bounds(&path, reach + r * 1.5, canvas.size()) else { return Ok([0.0; 2]) };
    let pixels = canvas.read(area)?;
    // Average an area around a point, so that noise does not decide.
    let look = |p: Point| -> Option<Rgb> {
        let (x, y) = (p[0] - area.x as f32, p[1] - area.y as f32);
        let step = (r / 12.0).max(1.0);
        let mut sum = [0.0; 3];
        for dy in -1..=1 {
            for dx in -1..=1 {
                let (sx, sy) = (x + dx as f32 * step, y + dy as f32 * step);
                if sx < 0.0 || sy < 0.0 || sx >= area.width as f32 || sy >= area.height as f32 {
                    return None;
                }
                let v = log(pixels[sy as usize * area.width + sx as usize]);
                (0..3).for_each(|c| sum[c] += v[c] / 9.0);
            }
        }
        Some(sum)
    };
    let every = path.len().div_ceil(12);
    let sparse: Vec<Point> = path.iter().copied().step_by(every).collect();
    let around = |distance: f32, count: usize| -> Vec<Point> {
        sparse
            .iter()
            .flat_map(|p| {
                (0..count).map(move |i| {
                    let (sin, cos) = (i as f32 / count as f32 * std::f32::consts::TAU).sin_cos();
                    [p[0] + cos * r * distance, p[1] + sin * r * distance]
                })
            })
            .collect()
    };
    let mut edge = around(1.2, 16);
    edge.retain(|p| distance_to_path(&path, *p) > r * 1.1);
    let edge: Vec<(Point, Rgb)> = edge.into_iter().filter_map(|p| Some((p, look(p)?))).collect();
    let mut inside: Vec<Point> =
        [(0.3, 6), (0.6, 12), (0.9, 16)].iter().flat_map(|(d, n)| around(*d, *n)).collect();
    inside.extend(&sparse);

    let goal: Rgb =
        std::array::from_fn(|c| edge.iter().map(|e| e.1[c]).sum::<f32>() / edge.len().max(1) as f32);
    let difference = |a: Rgb, b: Rgb| (0..3).map(|c| (a[c] - b[c]).powi(2)).sum::<f32>();
    let cost = |offset: Point| -> Option<f32> {
        let moved = |p: &Point| [p[0] + offset[0], p[1] + offset[1]];
        // A source reaching into the spot itself would bring the flaw back.
        if sparse.iter().any(|p| distance_to_path(&path, moved(p)) < r * 2.1) {
            return None;
        }
        let ring: Vec<Rgb> = edge.iter().map(|(p, _)| look(moved(p))).collect::<Option<_>>()?;
        let n = ring.len().max(1) as f32;
        let average = |points: &[Rgb]| -> Rgb {
            std::array::from_fn(|c| points.iter().map(|p| p[c]).sum::<f32>() / points.len().max(1) as f32)
        };
        let mean = average(&ring);
        let step: Rgb = std::array::from_fn(|c| mean[c] - goal[c]);
        // Healing evens out a uniformly brighter source, cloning does not.
        let allowed = if spot.mode == SpotMode::Heal { 0.9 } else { 0.0 };
        let fit = ring
            .iter()
            .zip(&edge)
            .map(|(a, (_, b))| difference(std::array::from_fn(|c| a[c] - step[c] * allowed), *b));
        let fit = fit.sum::<f32>() / n;
        // A single object in the source is already disturbing.
        let inner: Vec<Rgb> = inside.iter().map(|p| look(moved(p))).collect::<Option<_>>()?;
        let distances = inner.iter().map(|p| difference(*p, mean));
        let most = distances.clone().fold(0.0, f32::max);
        let restless = distances.sum::<f32>() / inner.len().max(1) as f32 + 0.5 * most;
        let far = offset[0].hypot(offset[1]) / reach;
        Some(fit + 2.0 * restless + 0.002 * far)
    };
    let best = (0..6 * 32)
        .into_par_iter()
        .filter_map(|i| {
            let distance = r * 2.2 + (reach - r * 2.2) * ((i / 32) as f32 / 5.0);
            let (sin, cos) = ((i % 32) as f32 / 32.0 * std::f32::consts::TAU).sin_cos();
            let offset = [cos * distance, sin * distance];
            Some((cost(offset)?, offset))
        })
        .min_by(|a, b| a.0.total_cmp(&b.0));
    let offset = best.map_or([r * 2.5, 0.0], |b| b.1);
    Ok(offset.map(|v| v / unit))
}

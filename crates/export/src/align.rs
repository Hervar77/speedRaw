//! Finds out how a photo has to be moved to lie exactly on another one with a different exposure.
//!
//! Compares brightness in stops from coarse to fine (Lucas and Kanade). A difference in exposure is
//! only an offset there, it is found together with the position.

use rayon::prelude::*;
use rd_core::Rect;

use crate::hdr::light;

type Rgb = [f32; 3];

/// Long edge of the finest level. More does not make it more precise, only slower.
const FINEST: usize = 2400;
const COARSEST: usize = 64;
/// So many points per level are enough.
const POINTS: usize = 60_000;
/// Smaller shifts on the finest level are left alone, moving a photo costs a little sharpness.
const STILL: f32 = 0.06;
/// Unknowns: eight for the position and one for the exposure.
const N: usize = 9;

struct Level {
    width: usize,
    height: usize,
    light: Vec<f32>,
    /// Brightest channel, to recognize saturated areas.
    high: Vec<f32>,
}

/// A photo in several sizes, the smallest first.
pub struct Guide(Vec<Level>);

impl Guide {
    pub fn new(pixels: &[Rgb], width: usize, height: usize) -> Self {
        let step = width.max(height).div_ceil(FINEST).max(1);
        let (w, h) = (width / step, height / step);
        let cells: Vec<(f32, f32)> = (0..w * h)
            .into_par_iter()
            .map(|i| {
                let (x, y) = (i % w * step, i / w * step);
                let (mut sum, mut high) = (0.0, 0.0f32);
                for row in y..y + step {
                    for p in &pixels[row * width + x..][..step] {
                        let (light, brightest) = light(p);
                        sum += light;
                        high = high.max(brightest);
                    }
                }
                (sum / (step * step) as f32, high)
            })
            .collect();
        let (light, high) = cells.into_iter().unzip();
        let mut levels = vec![Level { width: w, height: h, light, high }];
        while let Some(last) = levels.last().filter(|l| l.width.max(l.height) > COARSEST * 2) {
            let half = last.half();
            levels.push(half);
        }
        levels.reverse();
        Self(levels)
    }
}

impl Level {
    fn half(&self) -> Self {
        let (width, height) = (self.width / 2, self.height / 2);
        let four = |i: usize| {
            let first = i / width * 2 * self.width + i % width * 2;
            [first, first + 1, first + self.width, first + self.width + 1]
        };
        Self {
            width,
            height,
            light: (0..width * height)
                .map(|i| four(i).map(|j| self.light[j]).iter().sum::<f32>() / 4.0)
                .collect(),
            // The highest of all would leave nothing to compare in the small levels.
            high: (0..width * height)
                .map(|i| four(i).map(|j| self.high[j]).iter().sum::<f32>() / 4.0)
                .collect(),
        }
    }

    /// Brightness in stops, `None` where it says nothing.
    fn stops(&self, i: usize) -> Option<f32> {
        (self.high[i] < 0.9 && self.light[i] > 0.0015).then(|| self.light[i].log2())
    }

    /// Brightness and its change to the right and downwards between the pixels.
    fn sample(&self, x: f32, y: f32) -> Option<[f32; 3]> {
        if x < 0.0 || y < 0.0 || x >= (self.width - 1) as f32 || y >= (self.height - 1) as f32 {
            return None;
        }
        let (fx, fy) = (x.fract(), y.fract());
        let i = y as usize * self.width + x as usize;
        let (a, b) = (self.stops(i)?, self.stops(i + 1)?);
        let (c, d) = (self.stops(i + self.width)?, self.stops(i + self.width + 1)?);
        let value = (a * (1.0 - fx) + b * fx) * (1.0 - fy) + (c * (1.0 - fx) + d * fx) * fy;
        Some([value, (b - a) * (1.0 - fy) + (d - c) * fy, (c - a) * (1.0 - fx) + (d - b) * fx])
    }
}

/// Projective map from the photo that stays to the one that is moved, in coordinates from the middle
/// that reach 1 at the end of the long edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Move([f32; 8]);

impl Move {
    pub const NONE: Self = Self([0.0; 8]);

    fn map(&self, x: f32, y: f32) -> [f32; 2] {
        let p = &self.0;
        let w = 1.0 + p[6] * x + p[7] * y;
        [(x + p[0] + p[2] * x + p[3] * y) / w, (y + p[1] + p[4] * x + p[5] * y) / w]
    }

    /// The same between pixels of a picture of this size.
    fn pixel(&self, x: f32, y: f32, width: usize, height: usize) -> [f32; 2] {
        let half = width.max(height) as f32 / 2.0;
        let middle = [width as f32 / 2.0, height as f32 / 2.0];
        let [u, v] = self.map((x + 0.5 - middle[0]) / half, (y + 0.5 - middle[1]) / half);
        [u * half + middle[0] - 0.5, v * half + middle[1] - 0.5]
    }

    /// Largest shift in pixels.
    fn distance(&self, width: usize, height: usize) -> f32 {
        let (w, h) = (width as f32 - 1.0, height as f32 - 1.0);
        [[0.0, 0.0], [w, 0.0], [0.0, h], [w, h], [w / 2.0, h / 2.0]]
            .map(|[x, y]| {
                let [u, v] = self.pixel(x, y, width, height);
                (u - x).hypot(v - y)
            })
            .into_iter()
            .fold(0.0, f32::max)
    }

    /// The part of `area` for which there are pixels in the moved photo.
    pub fn inside(&self, area: Rect, width: usize, height: usize) -> Rect {
        let there = |x: usize, y: usize| {
            let [u, v] = self.pixel(x as f32, y as f32, width, height);
            u >= 1.0 && v >= 1.0 && u < width as f32 - 2.0 && v < height as f32 - 2.0
        };
        let (mut left, mut top) = (area.x, area.y);
        let (mut right, mut bottom) = (area.x + area.width, area.y + area.height);
        while right - left > 8 && bottom - top > 8 {
            // The edges are almost straight, so that corners and middle are enough.
            let (x, y) = ([left, (left + right) / 2, right - 1], [top, (top + bottom) / 2, bottom - 1]);
            let gone = |column: usize, row: usize| usize::from(!there(x[column], y[row]));
            let sides: [usize; 4] = [
                (0..3).map(|i| gone(0, i)).sum(),
                (0..3).map(|i| gone(2, i)).sum(),
                (0..3).map(|i| gone(i, 0)).sum(),
                (0..3).map(|i| gone(i, 2)).sum(),
            ];
            // The side where most is missing gives way.
            let most = sides.into_iter().max().unwrap_or(0);
            if most == 0 {
                break;
            }
            left += usize::from(sides[0] == most);
            right -= usize::from(sides[1] == most);
            top += usize::from(sides[2] == most);
            bottom -= usize::from(sides[3] == most);
        }
        Rect { x: left, y: top, width: right - left, height: bottom - top }
    }

    fn matrix(&self) -> [[f32; 3]; 3] {
        let p = &self.0;
        [[1.0 + p[2], p[3], p[0]], [p[4], 1.0 + p[5], p[1]], [p[6], p[7], 1.0]]
    }

    fn from_matrix(m: [[f32; 3]; 3]) -> Self {
        let m = m.map(|row| row.map(|v| v / m[2][2]));
        Self([m[0][2], m[1][2], m[0][0] - 1.0, m[0][1], m[1][0], m[1][1] - 1.0, m[2][0], m[2][1]])
    }

    /// First this move, then `next`, which starts at the photo this one leads to.
    pub fn then(&self, next: &Self) -> Self {
        let (a, b) = (next.matrix(), self.matrix());
        let cell = |r: usize, c: usize| (0..3).map(|k| a[r][k] * b[k][c]).sum();
        Self::from_matrix(std::array::from_fn(|r| std::array::from_fn(|c| cell(r, c))))
    }

    /// The way back.
    pub fn back(&self) -> Self {
        let m = self.matrix();
        // Adjugate, the scale does not matter.
        Self::from_matrix(std::array::from_fn(|r| {
            std::array::from_fn(|c| {
                let (a, b) = ((c + 1) % 3, (c + 2) % 3);
                let (x, y) = ((r + 1) % 3, (r + 2) % 3);
                m[a][x] * m[b][y] - m[a][y] * m[b][x]
            })
        }))
    }

    /// How much larger things are in the photo it leads to, as a share.
    pub fn growth(&self) -> f32 {
        (self.0[2] + self.0[5]) / 2.0
    }

    /// The moved photo, NaN where it has no pixels.
    pub fn apply(&self, pixels: &[Rgb], width: usize, height: usize) -> Vec<Rgb> {
        self.resample(pixels, width, height, false)
    }

    /// The moved photo, continued with the pixels at its edge where it ends.
    pub fn apply_filled(&self, pixels: &[Rgb], width: usize, height: usize) -> Vec<Rgb> {
        self.resample(pixels, width, height, true)
    }

    fn resample(&self, pixels: &[Rgb], width: usize, height: usize, fill: bool) -> Vec<Rgb> {
        let mut out = vec![[f32::NAN; 3]; pixels.len()];
        out.par_chunks_mut(width).enumerate().for_each(|(y, line)| {
            for (x, target) in line.iter_mut().enumerate() {
                let [mut u, mut v] = self.pixel(x as f32, y as f32, width, height);
                if fill {
                    u = u.clamp(1.0, width as f32 - 2.01);
                    v = v.clamp(1.0, height as f32 - 2.01);
                }
                if u < 1.0 || v < 1.0 || u >= width as f32 - 2.0 || v >= height as f32 - 2.0 {
                    continue;
                }
                let (column, row) = (u as usize, v as usize);
                let (wx, wy) = (weights(u.fract()), weights(v.fract()));
                let mut sum = [0.0f32; 3];
                let (mut low, mut high) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
                for (j, wy) in wy.iter().enumerate() {
                    let near = &pixels[(row + j - 1) * width + column - 1..][..4];
                    for (p, wx) in near.iter().zip(&wx) {
                        for c in 0..3 {
                            sum[c] += p[c] * wx * wy;
                            low[c] = low[c].min(p[c]);
                            high[c] = high[c].max(p[c]);
                        }
                    }
                }
                // Sharp interpolation must not invent light next to bright edges.
                *target = std::array::from_fn(|c| sum[c].clamp(low[c], high[c]));
            }
        });
        out
    }
}

fn weights(t: f32) -> [f32; 4] {
    let (t2, t3) = (t * t, t * t * t);
    [
        0.5 * (-t3 + 2.0 * t2 - t),
        0.5 * (3.0 * t3 - 5.0 * t2 + 2.0),
        0.5 * (-3.0 * t3 + 4.0 * t2 + t),
        0.5 * (t3 - t2),
    ]
}

pub struct Found {
    /// `None` if the photo already lies on the other one.
    pub moved: Option<Move>,
    /// Correction of the exposure from the capture data.
    pub gain: f32,
}

/// One comparison of both photos.
struct Fit {
    normal: [[f64; N + 1]; N],
    /// Sum of the limited differences and number of points.
    error: f64,
    count: usize,
}

/// `offset` is the difference in stops that is expected.
fn compare(base: &Level, other: &Level, moved: &Move, offset: f32, limit: f32) -> Fit {
    let (width, height) = (base.width, base.height);
    let step = ((width * height) as f32 / POINTS as f32).sqrt().ceil().max(1.0) as usize;
    let half = width.max(height) as f32 / 2.0;
    let empty = || Fit { normal: [[0.0; N + 1]; N], error: 0.0, count: 0 };
    let line = |y: usize| {
        let mut fit = empty();
        for x in (step / 2..width).step_by(step) {
            let Some(want) = base.stops(y * width + x) else { continue };
            let [u, v] = moved.pixel(x as f32, y as f32, width, height);
            let Some([value, dx, dy]) = other.sample(u, v) else { continue };
            let r = value - want - offset;
            fit.error += f64::from(r.abs().min(limit));
            fit.count += 1;
            // Whatever is much too different has moved by itself.
            let t = r / limit;
            if t.abs() >= 1.0 {
                continue;
            }
            let weight = (1.0 - t * t) * (1.0 - t * t);
            let (px, py) =
                ((x as f32 + 0.5 - width as f32 / 2.0) / half, (y as f32 + 0.5 - height as f32 / 2.0) / half);
            let (gx, gy) = (dx * half, dy * half);
            let along = -(gx * px + gy * py);
            let slope = [gx, gy, gx * px, gx * py, gy * px, gy * py, along * px, along * py, -1.0];
            for i in 0..N {
                for j in i..N {
                    fit.normal[i][j] += f64::from(weight * slope[i] * slope[j]);
                }
                fit.normal[i][N] -= f64::from(weight * slope[i] * r);
            }
        }
        fit
    };
    (0..height).skip(step / 2).step_by(step).par_bridge().map(line).reduce(empty, |mut a, b| {
        for i in 0..N {
            for j in 0..=N {
                a.normal[i][j] += b.normal[i][j];
            }
        }
        a.error += b.error;
        a.count += b.count;
        a
    })
}

/// Solves for the unknowns in `free`, the others stay 0.
fn solve(normal: &[[f64; N + 1]; N], free: &[usize]) -> Option<[f64; N]> {
    let n = free.len();
    let at = |i: usize, j: usize| {
        let (i, j) = (free[i], free[j]);
        if i <= j { normal[i][j] } else { normal[j][i] }
    };
    let mut m: Vec<Vec<f64>> = (0..n)
        .map(|i| {
            let mut row: Vec<f64> = (0..n).map(|j| at(i, j)).collect();
            // Areas without any detail must not lead to wild jumps.
            row[i] = row[i] * 1.0001 + 1e-9;
            row.push(normal[free[i]][N]);
            row
        })
        .collect();
    for i in 0..n {
        let pivot = (i..n).max_by(|a, b| m[*a][i].abs().total_cmp(&m[*b][i].abs()))?;
        m.swap(i, pivot);
        if m[i][i].abs() < 1e-12 {
            return None;
        }
        for k in 0..n {
            if k != i {
                let f = m[k][i] / m[i][i];
                for j in i..=n {
                    m[k][j] -= f * m[i][j];
                }
            }
        }
    }
    let mut out = [0.0; N];
    free.iter().enumerate().for_each(|(i, place)| out[*place] = m[i][n] / m[i][i]);
    Some(out)
}

/// `ratio` is how much more light the photo that stays got, according to the capture data.
pub fn find(base: &Guide, other: &Guide, ratio: f32) -> Found {
    let expected = -ratio.log2();
    let (mut moved, mut offset) = (Move::NONE, expected);
    let score = |fit: &Fit| if fit.count < 200 { f64::INFINITY } else { fit.error / fit.count as f64 };

    // Shaking hands can move the picture further than the first level can feel its way.
    let (first, second) = (&base.0[0], &other.0[0]);
    let half = first.width.max(first.height) as f32 / 2.0;
    let mut best = f64::INFINITY;
    for y in -4i32..=4 {
        for x in -4i32..=4 {
            let mut try_it = Move::NONE;
            (try_it.0[0], try_it.0[1]) = (x as f32 / half, y as f32 / half);
            // Doing nothing wins if there is no difference.
            let error =
                score(&compare(first, second, &try_it, offset, 1.0)) + 1e-6 * f64::from(x * x + y * y);
            if error < best {
                (best, moved) = (error, try_it);
            }
        }
    }

    for (i, (a, b)) in base.0.iter().zip(&other.0).enumerate() {
        // Small levels can tell a rotation from a shift, but not yet the perspective.
        let free: &[usize] = match (i, a.width.max(a.height)) {
            (0, _) => &[0, 1, 8],
            (_, ..700) => &[0, 1, 2, 3, 4, 5, 8],
            _ => &[0, 1, 2, 3, 4, 5, 6, 7, 8],
        };
        let mut limit = if i == 0 { 1.0 } else { 0.5 };
        let mut fit = compare(a, b, &moved, offset, limit);
        for _ in 0..10 {
            let Some(change) = solve(&fit.normal, free).filter(|_| fit.count >= 200) else { break };
            let (before, was) = ((moved, offset), score(&fit));
            (0..8).for_each(|k| moved.0[k] += change[k] as f32);
            offset = (offset + change[8] as f32).clamp(expected - 0.5, expected + 0.5);
            fit = compare(a, b, &moved, offset, limit);
            if score(&fit) > was {
                (moved, offset) = before;
                break;
            }
            limit = (limit * 0.8).max(0.25);
            fit = compare(a, b, &moved, offset, limit);
        }
    }

    let (Some(a), Some(b)) = (base.0.last(), other.0.last()) else {
        return Found { moved: None, gain: 1.0 };
    };
    let fine = |moved: &Move| score(&compare(a, b, moved, offset, 0.5));
    let plausible = moved.0.iter().all(|v| v.is_finite() && v.abs() < 0.35);
    let better = plausible && fine(&moved) < fine(&Move::NONE);
    let far = moved.distance(a.width, a.height) > STILL;
    let moved = (better && far).then_some(moved);
    if moved.is_none() {
        // Only the exposure is left to find.
        offset = expected;
        for _ in 0..8 {
            let fit = compare(a, b, &Move::NONE, offset, 0.5);
            let Some(change) = solve(&fit.normal, &[8]).filter(|_| fit.count >= 200) else { break };
            offset = (offset + change[8] as f32).clamp(expected - 0.5, expected + 0.5);
        }
    }
    // Brighter than expected means that the light is worth less.
    Found { moved, gain: (expected - offset).exp2() }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Many soft structures of different size.
    fn scene(x: f32, y: f32) -> f32 {
        let wave = |a: f32, b: f32, c: f32| (x * a + y * b + c).sin();
        let detail = wave(0.05, 0.02, 0.0)
            + wave(-0.013, 0.031, 1.0)
            + wave(0.11, -0.09, 2.0) * wave(0.007, 0.004, 0.3);
        0.12 * (0.8 * detail).exp2()
    }

    #[test]
    fn shifted_and_turned_photos_are_found() {
        let (w, h) = (900usize, 600usize);
        let picture = |gain: f32, place: &dyn Fn(f32, f32) -> [f32; 2]| -> Vec<Rgb> {
            (0..w * h)
                .map(|i| {
                    let [x, y] = place((i % w) as f32, (i / w) as f32);
                    [(scene(x, y) * gain).min(1.0); 3]
                })
                .collect()
        };
        let base = picture(1.0, &|x, y| [x, y]);
        let guide = Guide::new(&base, w, h);
        for (degrees, dx, dy, gain) in
            [(0.0f32, 0.0, 0.0, 3.8f32), (0.0, 21.0, -14.5, 0.26), (0.8, -30.0, 9.0, 4.2)]
        {
            let (sin, cos) = degrees.to_radians().sin_cos();
            // Where in the scene a pixel of the second photo comes from.
            let back = |x: f32, y: f32| {
                let (x, y) = (x - 450.0 - dx, y - 300.0 - dy);
                [cos * x + sin * y + 450.0, cos * y - sin * x + 300.0]
            };
            let other = picture(gain, &back);
            // The camera says 4 or 1/4.
            let said = if gain > 1.0 { 4.0 } else { 0.25 };
            let found = find(&guide, &Guide::new(&other, w, h), 1.0 / said);
            assert!((found.gain * gain / said - 1.0).abs() < 0.01, "{} for {gain}", found.gain);
            let Some(moved) = found.moved else {
                assert_eq!((degrees, dx), (0.0, 0.0));
                continue;
            };
            // Nothing of the edges is missing, and not more than necessary is cut off.
            let inside = moved.inside(Rect { x: 0, y: 0, width: w, height: h }, w, h);
            assert!(inside.width > w - 60 && inside.height > h - 60, "{inside:?}");
            let flat = moved.apply(&other, w, h);
            let row = |y: usize| &flat[y * w + inside.x..][..inside.width];
            assert!((inside.y..inside.y + inside.height).all(|y| row(y).iter().all(|p| !p[0].is_nan())));
            for (x, y) in [(100.0, 100.0), (800.0, 90.0), (450.0, 300.0), (120.0, 520.0), (790.0, 510.0)] {
                let [u, v] = moved.pixel(x, y, w, h);
                let [p, q] = back(u, v);
                assert!((p - x).hypot(q - y) < 0.1, "{x} {y}: {p} {q}");
            }
        }
    }
}

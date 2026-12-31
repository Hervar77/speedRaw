//! Finds points that show the same thing in two photos.
//!
//! Corners are found on a small gray picture and described by comparing pairs of points around them
//! (BRIEF). That does not depend on brightness. Afterwards each pair is moved to where it fits best
//! on a larger picture.

use rayon::prelude::*;

/// Long edge of the picture corners are searched in, and how much larger the exact one is.
pub const SMALL: usize = 1600;
pub const FINE: usize = 2;
/// Cells the corners are spread over, and corners per cell.
const CELL: usize = 48;
const PER_CELL: usize = 4;
/// Half the edge of the area a corner is described by.
const REACH: isize = 18;
/// Half the edge of the area for the exact position.
const WINDOW: isize = 8;
/// So many of the 256 comparisons may be different.
const MOST_DIFFERENT: u32 = 64;

pub struct Gray {
    pub width: usize,
    pub height: usize,
    pub data: Vec<f32>,
}

impl Gray {
    pub fn blurred(&self, passes: usize) -> Self {
        let (w, h) = (self.width, self.height);
        let mut data = self.data.clone();
        for _ in 0..passes {
            let rows: Vec<f32> = (0..w * h)
                .into_par_iter()
                .map(|i| {
                    let (x, y) = (i % w, i / w);
                    let at = |x: usize| data[y * w + x];
                    0.25 * at(x.saturating_sub(1)) + 0.5 * at(x) + 0.25 * at((x + 1).min(w - 1))
                })
                .collect();
            data = (0..w * h)
                .into_par_iter()
                .map(|i| {
                    let (x, y) = (i % w, i / w);
                    let at = |y: usize| rows[y * w + x];
                    0.25 * at(y.saturating_sub(1)) + 0.5 * at(y) + 0.25 * at((y + 1).min(h - 1))
                })
                .collect();
        }
        Self { width: w, height: h, data }
    }

    fn sample(&self, x: f32, y: f32) -> Option<f32> {
        if x < 0.0 || y < 0.0 || x >= (self.width - 1) as f32 || y >= (self.height - 1) as f32 {
            return None;
        }
        let (fx, fy) = (x.fract(), y.fract());
        let i = y as usize * self.width + x as usize;
        let d = &self.data;
        let top = d[i] + (d[i + 1] - d[i]) * fx;
        let bottom = d[i + self.width] + (d[i + self.width + 1] - d[i + self.width]) * fx;
        Some(top + (bottom - top) * fy)
    }
}

pub struct Photo {
    /// Corner and its description.
    pub corners: Vec<([f32; 2], [u64; 4])>,
    fine: Gray,
}

/// Pairs of points around a corner, always the same ones.
fn pattern() -> Vec<[isize; 4]> {
    let mut seed = 0x2545_F491u32;
    let mut next = || {
        // Closer to the middle there is more to compare.
        let mut sum = 0.0;
        for _ in 0..4 {
            seed ^= seed << 13;
            seed ^= seed >> 17;
            seed ^= seed << 5;
            sum += seed as f32 / u32::MAX as f32 - 0.5;
        }
        (sum * 0.55 * REACH as f32).clamp(-REACH as f32 + 2.0, REACH as f32 - 2.0) as isize
    };
    (0..256).map(|_| [next(), next(), next(), next()]).collect()
}

/// `fine` is the photo with a long edge of [`SMALL`] times [`FINE`], brightness in stops.
pub fn find(fine: Gray) -> Photo {
    let (w, h) = (fine.width / FINE, fine.height / FINE);
    let small = Gray {
        width: w,
        height: h,
        data: (0..w * h)
            .into_par_iter()
            .map(|i| {
                let first = i / w * FINE * fine.width + i % w * FINE;
                let sum: f32 = (0..FINE)
                    .flat_map(|y| (0..FINE).map(move |x| (x, y)))
                    .map(|(x, y)| fine.data[first + y * fine.width + x])
                    .sum();
                sum / (FINE * FINE) as f32
            })
            .collect(),
    };
    let smooth = small.blurred(2);
    let edge = REACH as usize + 2;
    if w <= edge * 2 + 2 || h <= edge * 2 + 2 {
        return Photo { corners: Vec::new(), fine };
    }

    // The smaller eigenvalue says how clearly a point can be found again in every direction.
    let at = |x: usize, y: usize| smooth.data[y * w + x];
    let products: Vec<[f32; 3]> = (0..w * h)
        .into_par_iter()
        .map(|i| {
            let (x, y) = (i % w, i / w);
            if x == 0 || y == 0 || x == w - 1 || y == h - 1 {
                return [0.0; 3];
            }
            let (dx, dy) = (at(x + 1, y) - at(x - 1, y), at(x, y + 1) - at(x, y - 1));
            [dx * dx, dx * dy, dy * dy]
        })
        .collect();
    let strength: Vec<f32> = (0..w * h)
        .into_par_iter()
        .map(|i| {
            let (x, y) = (i % w, i / w);
            if x < edge || y < edge || x >= w - edge || y >= h - edge {
                return 0.0;
            }
            let mut sum = [0.0f32; 3];
            for row in y - 2..=y + 2 {
                for p in &products[row * w + x - 2..=row * w + x + 2] {
                    (0..3).for_each(|k| sum[k] += p[k]);
                }
            }
            let [a, b, c] = sum;
            (a + c) / 2.0 - (((a - c) / 2.0).powi(2) + b * b).sqrt()
        })
        .collect();
    let least = {
        let mut all: Vec<f32> = strength.iter().step_by(37).copied().filter(|s| *s > 0.0).collect();
        all.sort_by(f32::total_cmp);
        all.get(all.len() / 2).copied().unwrap_or(0.0).max(1e-5)
    };

    let pattern = pattern();
    let deep = small.blurred(4);
    let (columns, rows) = (w.div_ceil(CELL), h.div_ceil(CELL));
    let corners = (0..columns * rows)
        .into_par_iter()
        .flat_map_iter(|i| {
            let (left, top) = (i % columns * CELL, i / columns * CELL);
            let mut found: Vec<(f32, usize, usize)> = Vec::new();
            for y in top.max(edge)..(top + CELL).min(h - edge) {
                for x in left.max(edge)..(left + CELL).min(w - edge) {
                    let s = strength[y * w + x];
                    let highest = || {
                        (y - 3..=y + 3)
                            .all(|v| strength[v * w + x - 3..=v * w + x + 3].iter().all(|n| *n <= s))
                    };
                    if s > least && highest() {
                        found.push((s, x, y));
                    }
                }
            }
            found.sort_by(|a, b| b.0.total_cmp(&a.0));
            found.truncate(PER_CELL);
            let describe = |x: usize, y: usize| {
                let value = |dx: isize, dy: isize| {
                    deep.data[(y as isize + dy) as usize * w + (x as isize + dx) as usize]
                };
                let mut bits = [0u64; 4];
                for (k, [ax, ay, bx, by]) in pattern.iter().enumerate() {
                    bits[k / 64] |= u64::from(value(*ax, *ay) < value(*bx, *by)) << (k % 64);
                }
                bits
            };
            found.into_iter().map(|(_, x, y)| ([x as f32, y as f32], describe(x, y))).collect::<Vec<_>>()
        })
        .collect();
    Photo { corners, fine }
}

fn different(a: &[u64; 4], b: &[u64; 4]) -> u32 {
    a.iter().zip(b).map(|(a, b)| (a ^ b).count_ones()).sum()
}

/// Pairs of points that look the same, in pixels of the small picture.
pub fn matches(a: &Photo, b: &Photo) -> Vec<[[f32; 2]; 2]> {
    let nearest = |from: &Photo, to: &Photo| -> Vec<Option<usize>> {
        from.corners
            .par_iter()
            .map(|(_, bits)| {
                let (mut best, mut second, mut place) = (u32::MAX, u32::MAX, 0);
                for (i, (_, other)) in to.corners.iter().enumerate() {
                    let d = different(bits, other);
                    if d < best {
                        (second, best, place) = (best, d, i);
                    } else {
                        second = second.min(d);
                    }
                }
                // If two are almost equally good, neither of them can be trusted.
                (best <= MOST_DIFFERENT && best * 10 < second.saturating_mul(8)).then_some(place)
            })
            .collect()
    };
    let (there, back) = (nearest(a, b), nearest(b, a));
    there
        .iter()
        .enumerate()
        .filter_map(|(i, j)| {
            let j = (*j)?;
            (back[j] == Some(i)).then_some([a.corners[i].0, b.corners[j].0])
        })
        .collect()
}

/// The exact position in `b` of what is at `p` in `a`, starting from `q`. Pixels of the small picture.
pub fn refine(a: &Photo, b: &Photo, p: [f32; 2], q: [f32; 2]) -> Option<[f32; 2]> {
    // The middle of a pixel of the small picture lies between those of the fine one.
    let scale = FINE as f32;
    let up = |v: f32| (v + 0.5) * scale - 0.5;
    let p = p.map(up);
    let start = q.map(up);
    let mut q = start;
    let mut patch = Vec::with_capacity(((2 * WINDOW + 1) * (2 * WINDOW + 1)) as usize);
    for y in -WINDOW..=WINDOW {
        for x in -WINDOW..=WINDOW {
            let (x, y) = (x as f32, y as f32);
            let at = |dx: f32, dy: f32| a.fine.sample(p[0] + x + dx, p[1] + y + dy);
            let (dx, dy) = ((at(1.0, 0.0)? - at(-1.0, 0.0)?) / 2.0, (at(0.0, 1.0)? - at(0.0, -1.0)?) / 2.0);
            patch.push((x, y, at(0.0, 0.0)?, dx, dy));
        }
    }
    let n = patch.len() as f32;
    let mean = patch.iter().map(|v| v.2).sum::<f32>() / n;
    for _ in 0..12 {
        let mut values = Vec::with_capacity(patch.len());
        for (x, y, ..) in &patch {
            values.push(b.fine.sample(q[0] + x, q[1] + y)?);
        }
        let other = values.iter().sum::<f32>() / n;
        let (mut xx, mut xy, mut yy, mut ex, mut ey) = (0.0f32, 0.0f32, 0.0f32, 0.0f32, 0.0f32);
        for ((_, _, v, dx, dy), w) in patch.iter().zip(&values) {
            let error = (v - mean) - (w - other);
            xx += dx * dx;
            xy += dx * dy;
            yy += dy * dy;
            ex += dx * error;
            ey += dy * error;
        }
        let det = xx * yy - xy * xy;
        if det < 1e-9 {
            return None;
        }
        let step = [(yy * ex - xy * ey) / det, (xx * ey - xy * ex) / det];
        q = [q[0] + step[0], q[1] + step[1]];
        if (q[0] - start[0]).hypot(q[1] - start[1]) > WINDOW as f32 {
            return None;
        }
        if step[0].hypot(step[1]) < 0.01 {
            return Some(q.map(|v| (v + 0.5) / scale - 0.5));
        }
    }
    None
}

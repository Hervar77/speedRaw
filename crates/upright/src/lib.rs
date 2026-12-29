//! Aligns photos automatically: finds lines that are vertical or horizontal in reality, and the
//! rotation and perspective that make them so in the picture.

mod lines;

use lrc_core::{CropEdit, Mat3, Plane, mat_inverse, project};

pub use lines::{Line, find};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Only rotate.
    Level,
    /// Rotate and make vertical lines parallel.
    Vertical,
    /// Horizontal lines as well.
    Full,
}

/// The setting found, in the units of [`CropEdit`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Alignment {
    pub angle: f32,
    pub vertical: f32,
    pub horizontal: f32,
}

/// Largest automatic rotation in degrees. Anything more slanted is usually intentional.
const MAX_ANGLE: f32 = 12.0;
const MAX_TILT: f32 = 75.0;

struct Candidate {
    line: Line,
    upright: bool,
    weight: f32,
}

/// `gray` (0 to 1) shows the whole photo after lens correction and quarter turns, still without
/// rotation and perspective. `None` if there are no clear lines.
pub fn align(gray: &[f32], width: usize, height: usize, mode: Mode) -> Option<Alignment> {
    let long = width.max(height) as f32;
    let limit = if mode == Mode::Level { MAX_ANGLE } else { 25.0 };
    let candidates = find(gray, width, height, long * 0.03)
        .into_iter()
        .filter_map(|line| {
            let degrees = (line.to[1] - line.from[1]).atan2(line.to[0] - line.from[0]).to_degrees();
            let (to_horizontal, to_vertical) = (off_axis(degrees).abs(), off_axis(degrees - 90.0).abs());
            let upright = to_vertical < to_horizontal;
            // Long lines are more reliable than many short ones.
            let weight = (line.length() / long).powf(1.5);
            (to_horizontal.min(to_vertical) <= limit).then_some(Candidate { line, upright, weight })
        })
        .collect();
    let problem = Problem { candidates, size: [width as f32, height as f32] };

    // From the small to the large intervention. A larger one has to be clearly worth it.
    let mut best = problem.solve(Mode::Level);
    let mut support = problem.support(best, None);
    if mode != Mode::Level {
        let found = problem.solve(Mode::Vertical);
        let (new, old) = (problem.support(found, Some(true)), problem.support(best, Some(true)));
        if new > 0.12 && new > 1.25 * old {
            best = found;
            support = problem.support(best, None).max(new);
        }
    }
    if mode == Mode::Full {
        let found = problem.solve(Mode::Full);
        let gains = |upright: bool| {
            let count = |p| problem.support(p, Some(upright));
            (count(found), count(best))
        };
        // Horizontal lines win without tilting vertical ones again.
        let ((flat, flat_before), (upright, upright_before)) = (gains(false), gains(true));
        if flat > 0.05 && flat > 1.25 * flat_before && upright >= 0.85 * upright_before {
            best = found;
            support = flat + upright;
        }
    }
    if support < 0.035 {
        return None;
    }
    let [angle, vertical, horizontal] = best;
    // "+ 0" turns -0 into 0.
    Some(Alignment {
        angle: (angle * 20.0).round() / 20.0 + 0.0,
        vertical: vertical.round() + 0.0,
        horizontal: horizontal.round() + 0.0,
    })
}

/// Deviation from horizontal in degrees, -90 to 90.
fn off_axis(degrees: f32) -> f32 {
    (degrees + 90.0).rem_euclid(180.0) - 90.0
}

struct Problem {
    candidates: Vec<Candidate>,
    size: [f32; 2],
}

impl Problem {
    /// Best rotation and tilt as far as `mode` allows them.
    fn solve(&self, mode: Mode) -> [f32; 3] {
        // Only vertical lines count for converging verticals.
        let only = (mode == Mode::Vertical).then_some(true);
        let tilts: &[f32] = &[-60.0, -40.0, -20.0, 0.0, 20.0, 40.0, 60.0];
        let vertical = if mode == Mode::Level { &[0.0][..] } else { tilts };
        let horizontal = if mode == Mode::Full { tilts } else { &[0.0][..] };
        let mut best = ([0.0; 3], f32::NEG_INFINITY);
        for v in vertical {
            for h in horizontal {
                let steps = (MAX_ANGLE * 2.0) as i32;
                for a in -steps..=steps {
                    let p = [a as f32 / 2.0, *v, *h];
                    let score = self.score(p, 1.5, only);
                    if score > best.1 {
                        best = (p, score);
                    }
                }
            }
        }
        // Refine: move in every allowed direction as long as it gets better.
        let free = [true, mode != Mode::Level, mode == Mode::Full];
        let sharp = 0.5;
        best.1 = self.score(best.0, sharp, only);
        let mut step = [0.4, 10.0, 10.0];
        while step[0] > 0.005 {
            let mut improved = false;
            for i in (0..3).filter(|i| free[*i]) {
                for sign in [-1.0, 1.0] {
                    let mut p = best.0;
                    p[i] += sign * step[i];
                    let score = self.score(p, sharp, only);
                    if score > best.1 {
                        best = (p, score);
                        improved = true;
                    }
                }
            }
            if !improved {
                step = step.map(|s| s / 2.0);
            }
        }
        best.0
    }

    /// Deviation of every line from its axis after the photo has been aligned, and its weight.
    /// `only` limits this to vertical (`true`) or horizontal lines.
    fn errors(
        &self,
        [angle, vertical, horizontal]: [f32; 3],
        only: Option<bool>,
    ) -> impl Iterator<Item = (f32, f32)> {
        let plane = Plane::new(self.size, &CropEdit { vertical, horizontal, ..Default::default() });
        let from_photo: Option<Mat3> = mat_inverse(&plane.to_photo);
        self.candidates.iter().filter(move |c| only.is_none_or(|o| o == c.upright)).filter_map(move |c| {
            let m = from_photo.as_ref()?;
            let (a, b) = (project(m, c.line.from)?, project(m, c.line.to)?);
            let degrees = (b[1] - a[1]).atan2(b[0] - a[0]).to_degrees() + angle;
            Some((off_axis(if c.upright { degrees - 90.0 } else { degrees }), c.weight))
        })
    }

    fn score(&self, p: [f32; 3], sigma: f32, only: Option<bool>) -> f32 {
        if p[0].abs() > MAX_ANGLE || p[1].abs() > MAX_TILT || p[2].abs() > MAX_TILT {
            return f32::NEG_INFINITY;
        }
        let gain: f32 = self.errors(p, only).map(|(e, w)| w * (-(e / sigma).powi(2)).exp()).sum();
        // If the results are equally good, the smaller intervention wins.
        let effort = (p[0] / 45.0).powi(2) + (p[1] / 100.0).powi(2) + (p[2] / 100.0).powi(2);
        gain * (1.0 - 0.3 * effort) - 1e-4 * effort
    }

    fn support(&self, p: [f32; 3], only: Option<bool>) -> f32 {
        self.errors(p, only).filter(|(e, _)| e.abs() < 0.5).map(|(_, w)| w).sum()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: (usize, usize) = (900, 600);

    /// Facade with windows, seen through a slanted camera.
    fn facade(crop: CropEdit) -> Vec<f32> {
        let (width, height) = SIZE;
        let plane = Plane::new([width as f32, height as f32], &crop);
        let from_photo = mat_inverse(&plane.to_photo).unwrap();
        let (sin, cos) = crop.angle.to_radians().sin_cos();
        (0..width * height)
            .map(|i| {
                // A little supersampling, otherwise the edges are jagged.
                let mut sum = 0.0;
                for (sx, sy) in [(0.25, 0.25), (0.75, 0.25), (0.25, 0.75), (0.75, 0.75)] {
                    let p = [(i % width) as f32 + sx, (i / width) as f32 + sy];
                    let q = project(&from_photo, p).unwrap();
                    let (x, y) = (q[0] - 450.0, q[1] - 300.0);
                    let (x, y) = (x * cos - y * sin, x * sin + y * cos);
                    let window =
                        (x + 1000.0).rem_euclid(110.0) < 60.0 && (y + 1000.0).rem_euclid(130.0) < 80.0;
                    sum += if window { 0.2 } else { 0.7 };
                }
                sum / 4.0
            })
            .collect()
    }

    fn check(crop: CropEdit, mode: Mode) {
        let gray = facade(crop);
        let found = align(&gray, SIZE.0, SIZE.1, mode).unwrap();
        assert!((found.angle - crop.angle).abs() < 0.3, "{found:?} instead of {crop:?}");
        assert!((found.vertical - crop.vertical).abs() < 4.0, "{found:?} instead of {crop:?}");
        assert!((found.horizontal - crop.horizontal).abs() < 4.0, "{found:?} instead of {crop:?}");
    }

    #[test]
    fn level_finds_the_angle() {
        for angle in [-7.3, -0.8, 0.0, 3.5] {
            check(CropEdit { angle, ..Default::default() }, Mode::Level);
        }
    }

    #[test]
    fn vertical_finds_converging_lines() {
        for (angle, vertical) in [(0.0, -45.0), (2.0, -30.0), (-3.0, 25.0), (0.0, 0.0)] {
            check(CropEdit { angle, vertical, ..Default::default() }, Mode::Vertical);
        }
    }

    #[test]
    fn full_finds_both_directions() {
        for (angle, vertical, horizontal) in [(1.5, -35.0, 20.0), (0.0, 0.0, -30.0)] {
            check(CropEdit { angle, vertical, horizontal, ..Default::default() }, Mode::Full);
        }
    }

    #[test]
    fn photos_without_lines_are_left_alone() {
        let (width, height) = SIZE;
        let mut random = 7u32;
        let noise: Vec<f32> = (0..width * height)
            .map(|_| {
                random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
                (random >> 16) as f32 / 65536.0
            })
            .collect();
        let circles: Vec<f32> = (0..width * height)
            .map(|i| {
                let (x, y) = ((i % width) as f32 - 450.0, (i / width) as f32 - 300.0);
                0.5 + 0.4 * (x.hypot(y) * 0.15).sin()
            })
            .collect();
        for image in [vec![0.5; width * height], noise, circles] {
            for mode in [Mode::Level, Mode::Vertical, Mode::Full] {
                assert_eq!(align(&image, width, height, mode), None);
            }
        }
    }
}

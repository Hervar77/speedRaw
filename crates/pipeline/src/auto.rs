//! Finds slider values by trying them on the small version of the photo. That way every value means
//! the same as in the finished picture, including base curve and local tones.

use lrc_core::{EditState, WhiteBalance, mat_vec};

use crate::Prepared;

/// Sliders of the light section.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Light {
    pub exposure: f32,
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub whites: f32,
    pub blacks: f32,
}

impl Light {
    pub fn apply(&self, edit: &mut EditState) {
        edit.exposure = self.exposure;
        edit.contrast = self.contrast;
        edit.highlights = self.highlights;
        edit.shadows = self.shadows;
        edit.whites = self.whites;
        edit.blacks = self.blacks;
    }
}

/// Mean brightness of a normally exposed photo on the screen, 0 to 1.
const MIDDLE: f32 = 0.46;
/// Dark and bright scenes are supposed to stay recognizable, so only a part is corrected. A bright
/// sky or snow is no reason to darken everything else.
const BRIGHTEN: f32 = 0.75;
const DARKEN: f32 = 0.45;

/// Brightness distribution of a picture on the screen, the middle counts more.
struct Tones {
    /// Sum of the weights up to each level, the last one is 1.
    sums: [f32; 256],
    mean: f32,
}

impl Tones {
    /// Level below which this share of the picture lies, 0 to 1.
    fn at(&self, share: f32) -> f32 {
        self.sums.iter().position(|s| *s >= share).unwrap_or(255) as f32 / 255.0
    }
}

impl Prepared {
    fn tones(&self, edit: &EditState) -> Tones {
        let image = self.thumbnail(edit);
        let (w, h) = (image.width as f32, image.height as f32);
        let mut levels = [0.0f64; 256];
        for (i, p) in image.data.as_chunks::<4>().0.iter().enumerate() {
            let x = (i as u32 % image.width) as f32 / w - 0.5;
            let y = (i as u32 / image.width) as f32 / h - 0.5;
            let weight = 1.0 + 1.5 * (-(x * x + y * y) / 0.08).exp();
            let luma = 0.2126 * f32::from(p[0]) + 0.7152 * f32::from(p[1]) + 0.0722 * f32::from(p[2]);
            levels[(luma + 0.5) as usize & 255] += f64::from(weight);
        }
        let total = levels.iter().sum::<f64>().max(1e-9);
        let mean = levels.iter().enumerate().map(|(i, v)| i as f64 * v).sum::<f64>() / total / 255.0;
        let mut sum = 0.0;
        let sums = levels.map(|v| {
            sum += v;
            (sum / total) as f32
        });
        Tones { sums, mean: mean as f32 }
    }

    /// Only what concerns the whole picture. Masks and effects are a matter of taste.
    fn plain(edit: &EditState) -> EditState {
        let mut plain = EditState {
            masks: Vec::new(),
            vignette: Default::default(),
            grain: Default::default(),
            ..edit.clone()
        };
        let none =
            Light { exposure: 0.0, contrast: 0.0, highlights: 0.0, shadows: 0.0, whites: 0.0, blacks: 0.0 };
        none.apply(&mut plain);
        plain
    }

    /// Exposure for a balanced brightness. The other sliders of `edit` stay as they are.
    pub fn auto_exposure(&self, edit: &EditState) -> f32 {
        let base = EditState { exposure: 0.0, masks: Vec::new(), ..edit.clone() };
        let tones = |exposure: f32| self.tones(&EditState { exposure, ..base.clone() });
        let mut exposure = solve([-3.0, 4.0], 9, MIDDLE, |v| tones(v).mean);
        exposure *= if exposure > 0.0 { BRIGHTEN } else { DARKEN };
        // Brightening must not destroy more than a few highlights.
        let blown = |t: &Tones| 1.0 - t.sums[252];
        let limit = blown(&tones(0.0)) + 0.01;
        for _ in 0..12 {
            if exposure <= 0.05 || blown(&tones(exposure)) <= limit {
                break;
            }
            exposure *= 0.8;
        }
        round(exposure, 0.05)
    }

    /// All sliders of the light section. Their current values do not matter.
    pub fn auto_light(&self, edit: &EditState) -> Light {
        let mut e = Self::plain(edit);
        // With recovered highlights there is more room for brightening.
        e.highlights = -40.0;
        e.exposure = self.auto_exposure(&e);
        let level = |e: &EditState, share: f32| self.tones(e).at(share);

        e.highlights = 0.0;
        if level(&e, 0.98) > 0.92 {
            let try_it = |v| level(&EditState { highlights: v, ..e.clone() }, 0.98);
            e.highlights = round(solve([-80.0, 0.0], 6, 0.92, try_it), 1.0);
        }
        if level(&e, 0.1) < 0.1 {
            let try_it = |v| level(&EditState { shadows: v, ..e.clone() }, 0.1);
            e.shadows = round(solve([0.0, 45.0], 6, 0.1, try_it), 1.0);
        }
        // Flat pictures get more contrast.
        let tones = self.tones(&e);
        e.contrast = round(((0.5 - (tones.at(0.9) - tones.at(0.1))) * 70.0).clamp(0.0, 25.0), 1.0);
        // The brightest and darkest spots almost reach white and black.
        let try_it = |v| level(&EditState { whites: v, ..e.clone() }, 0.997);
        e.whites = round(solve([-30.0, 35.0], 6, 0.97, try_it), 1.0);
        let try_it = |v| level(&EditState { blacks: v, ..e.clone() }, 0.005);
        e.blacks = round(solve([-35.0, 20.0], 6, 0.02, try_it), 1.0);
        Light {
            exposure: e.exposure,
            contrast: e.contrast,
            highlights: e.highlights,
            shadows: e.shadows,
            whites: e.whites,
            blacks: e.blacks,
        }
    }

    /// White balance that makes the gray parts of the photo gray. `None` if there are too few, for
    /// example in a close-up of a flower.
    ///
    /// Every spot is asked: in which light would it be gray? For most colored surfaces the answer is
    /// a light that does not exist. The others pile up around the actual light.
    pub fn auto_white_balance(&self) -> Option<WhiteBalance> {
        /// Reciprocal megakelvin, equal distances look equally large.
        fn mired(kelvin: f32) -> f32 {
            1e6 / kelvin
        }
        let color = self.color();
        let shot = color.as_shot();
        let [width, _] = self.small.size.map(|v| v as usize);
        let mut usable = 0;
        let mut lights = Vec::new();
        for row in self.small.pixels.chunks_exact(width).step_by(3) {
            for p in row.iter().step_by(3) {
                let rgb = mat_vec(&color.to_working, *p);
                let high = rgb.into_iter().fold(0.0, f32::max);
                // Too dark is noise, too bright has lost its color.
                if !(0.01..0.8).contains(&high) || p.iter().any(|v| *v > 0.9) {
                    continue;
                }
                usable += 1;
                let light = color.from_neutral(p.map(|v| v.max(0.0) / high));
                if (2300.0..11000.0).contains(&light.kelvin) && (light.tint - shot.tint).abs() < 28.0 {
                    lights.push([mired(light.kelvin), light.tint]);
                }
            }
        }
        if usable == 0 || lights.len() * 20 < usable {
            return None;
        }
        // Starting with the light the camera assumed, move to where most of the answers are.
        let start = [mired(shot.kelvin), shot.tint];
        let mut light = start;
        for reach in [2.0, 1.5, 1.0, 1.0, 1.0, 1.0] {
            let (mut sum, mut weights) = ([0.0; 2], 0.0);
            for l in &lights {
                let (a, b) = ((l[0] - light[0]) / (45.0 * reach), (l[1] - light[1]) / (9.0 * reach));
                let weight = (-(a * a + b * b)).exp();
                (0..2).for_each(|i| sum[i] += weight * l[i]);
                weights += weight;
            }
            if weights < 1.0 {
                return None;
            }
            light = sum.map(|v| v / weights);
        }
        // The camera is usually not far off, and a little of the mood remains.
        let [m, tint] = std::array::from_fn(|i| start[i] + (light[i] - start[i]) * 0.75);
        Some(WhiteBalance { kelvin: round(1e6 / m, 10.0), tint: round(tint, 1.0) })
    }
}

/// Position in the range at which the growing function `f` reaches the target, or the closest end.
fn solve([mut low, mut high]: [f32; 2], steps: usize, target: f32, f: impl Fn(f32) -> f32) -> f32 {
    for _ in 0..steps {
        let middle = (low + high) / 2.0;
        if f(middle) < target { low = middle } else { high = middle }
    }
    (low + high) / 2.0
}

fn round(value: f32, step: f32) -> f32 {
    // Adding zero turns -0 into 0.
    (value / step).round() * step + 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn solving_finds_the_target_or_the_end() {
        assert!((solve([0.0, 10.0], 20, 9.0, |v| v * v) - 3.0).abs() < 1e-3);
        assert!(solve([0.0, 10.0], 20, 500.0, |v| v * v) > 9.99);
        assert!(solve([1.0, 10.0], 20, 0.0, |v| v * v) < 1.01);
    }
}

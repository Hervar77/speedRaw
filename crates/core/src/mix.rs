//! States between two edits, for the strength of presets.

use crate::curve::sample;
use crate::{
    CurvePoints, Curves, EditState, Grading, Grain, LensEdit, Mixer, NoiseEdit, Sharpening, Tint, Vignette,
    WhiteBalance,
};

/// More would hardly be useful.
pub const MAX_STRENGTH: f32 = 2.0;

struct Mix(f32);

impl Mix {
    fn value(&self, from: f32, to: f32, [low, high]: [f32; 2], step: f32) -> f32 {
        if from == to {
            return to;
        }
        let value = from + (to - from) * self.0;
        // Adding zero turns -0 into 0.
        ((value / step).round() * step).clamp(low, high) + 0.0
    }

    /// From -100 to +100.
    fn slider(&self, from: f32, to: f32) -> f32 {
        self.value(from, to, [-100.0, 100.0], 1.0)
    }

    /// From 0 to 100.
    fn amount(&self, from: f32, to: f32) -> f32 {
        self.value(from, to, [0.0, 100.0], 1.0)
    }

    /// How something looks that is only there on one side: always as on that side.
    fn shape(&self, there: [bool; 2], from: f32, to: f32, limits: [f32; 2], step: f32) -> f32 {
        match there {
            [false, _] => to,
            [_, false] => from,
            _ => self.value(from, to, limits, step),
        }
    }

    /// Nothing lies between a number and "automatic".
    fn optional(&self, from: Option<f32>, to: Option<f32>, high: f32) -> Option<f32> {
        match (from, to) {
            (Some(a), Some(b)) => Some(self.value(a, b, [0.0, high], 1.0)),
            _ => to,
        }
    }

    fn white_balance(&self, from: Option<WhiteBalance>, to: Option<WhiteBalance>) -> Option<WhiteBalance> {
        let (Some(a), Some(b)) = (from, to) else { return to };
        // Equal steps look equal in reciprocal degrees.
        let mired = (1e6 / a.kelvin + (1e6 / b.kelvin - 1e6 / a.kelvin) * self.0).max(1.0);
        let kelvin = if a.kelvin == b.kelvin { b.kelvin } else { (1e6 / mired / 10.0).round() * 10.0 };
        let kelvin = kelvin.clamp(2000.0f32.min(b.kelvin), 50000.0f32.max(b.kelvin));
        Some(WhiteBalance { kelvin, tint: self.value(a.tint, b.tint, [-150.0, 150.0], 1.0) })
    }

    fn curve(&self, from: &CurvePoints, to: &CurvePoints) -> CurvePoints {
        if from == to {
            return to.clone();
        }
        const STEPS: usize = 1025;
        let (a, b): ([f32; STEPS], [f32; STEPS]) = (sample(from), sample(to));
        let mut at: Vec<f32> =
            from.iter().chain(to).map(|p| p[0].clamp(0.0, 1.0)).chain([0.0, 1.0]).collect();
        at.sort_by(f32::total_cmp);
        at.dedup_by(|a, b| *a - *b < 0.01);
        let value = |x: f32| {
            let i = (x * (STEPS - 1) as f32).round() as usize;
            ((a[i] + (b[i] - a[i]) * self.0) * 1000.0).round() / 1000.0
        };
        at.into_iter().map(|x| [x, value(x).clamp(0.0, 1.0)]).collect()
    }

    /// Hue and saturation are a direction and a distance on the color wheel.
    fn tint(&self, from: Tint, to: Tint) -> Tint {
        let luminance = self.slider(from.luminance, to.luminance);
        if (from.hue, from.saturation) == (to.hue, to.saturation) {
            return Tint { luminance, ..to };
        }
        let place = |t: Tint| {
            let (sin, cos) = t.hue.to_radians().sin_cos();
            [t.saturation * cos, t.saturation * sin]
        };
        let (a, b) = (place(from), place(to));
        let [x, y] = [0, 1].map(|i| a[i] + (b[i] - a[i]) * self.0);
        let saturation = x.hypot(y).round().min(100.0);
        let hue = if saturation == 0.0 { to.hue } else { y.atan2(x).to_degrees().round().rem_euclid(360.0) };
        Tint { hue, saturation, luminance }
    }
}

impl EditState {
    /// State on the way from this edit to `to`: 0 is this one, 1 the other one, and up to
    /// [`MAX_STRENGTH`] goes beyond it. What cannot be divided, such as the crop, is taken over whole.
    pub fn toward(&self, to: &Self, strength: f32) -> Self {
        let strength = if strength.is_finite() { strength.clamp(0.0, MAX_STRENGTH) } else { 1.0 };
        if strength == 0.0 || self == to {
            return self.clone();
        }
        if strength == 1.0 {
            return to.clone();
        }
        let m = Mix(strength);
        let each = |a: &[f32; 8], b: &[f32; 8]| std::array::from_fn(|i| m.slider(a[i], b[i]));
        let grain = [self.grain.amount != 0.0, to.grain.amount != 0.0];
        let corners = [self.vignette.amount != 0.0, to.vignette.amount != 0.0];
        let smooth = [self.noise.luminance != 0.0, to.noise.luminance != 0.0];
        let percent = [0.0, 100.0];
        Self {
            process_version: to.process_version,
            white_balance: m.white_balance(self.white_balance, to.white_balance),
            tone_map: to.tone_map,
            exposure: m.value(self.exposure, to.exposure, [-5.0, 5.0], 0.01),
            contrast: m.slider(self.contrast, to.contrast),
            highlights: m.slider(self.highlights, to.highlights),
            shadows: m.slider(self.shadows, to.shadows),
            whites: m.slider(self.whites, to.whites),
            blacks: m.slider(self.blacks, to.blacks),
            curves: Curves {
                master: m.curve(&self.curves.master, &to.curves.master),
                red: m.curve(&self.curves.red, &to.curves.red),
                green: m.curve(&self.curves.green, &to.curves.green),
                blue: m.curve(&self.curves.blue, &to.curves.blue),
            },
            vibrance: m.slider(self.vibrance, to.vibrance),
            saturation: m.slider(self.saturation, to.saturation),
            mixer: Mixer {
                hue: each(&self.mixer.hue, &to.mixer.hue),
                saturation: each(&self.mixer.saturation, &to.mixer.saturation),
                luminance: each(&self.mixer.luminance, &to.mixer.luminance),
            },
            grading: Grading {
                shadows: m.tint(self.grading.shadows, to.grading.shadows),
                midtones: m.tint(self.grading.midtones, to.grading.midtones),
                highlights: m.tint(self.grading.highlights, to.grading.highlights),
                global: m.tint(self.grading.global, to.grading.global),
                blending: m.amount(self.grading.blending, to.grading.blending),
                balance: m.slider(self.grading.balance, to.grading.balance),
            },
            texture: m.slider(self.texture, to.texture),
            clarity: m.slider(self.clarity, to.clarity),
            dehaze: m.slider(self.dehaze, to.dehaze),
            sharpening: Sharpening {
                amount: m.optional(self.sharpening.amount, to.sharpening.amount, 150.0),
                radius: m.value(self.sharpening.radius, to.sharpening.radius, [0.5, 3.0], 0.1),
                masking: m.amount(self.sharpening.masking, to.sharpening.masking),
            },
            noise: NoiseEdit {
                luminance: m.amount(self.noise.luminance, to.noise.luminance),
                detail: m.shape(smooth, self.noise.detail, to.noise.detail, percent, 1.0),
                color: m.optional(self.noise.color, to.noise.color, 100.0),
                ai: to.noise.ai,
            },
            vignette: Vignette {
                amount: m.slider(self.vignette.amount, to.vignette.amount),
                midpoint: m.shape(corners, self.vignette.midpoint, to.vignette.midpoint, percent, 1.0),
                feather: m.shape(corners, self.vignette.feather, to.vignette.feather, percent, 1.0),
            },
            grain: Grain {
                amount: m.amount(self.grain.amount, to.grain.amount),
                size: m.shape(grain, self.grain.size, to.grain.size, percent, 1.0),
            },
            lens: LensEdit {
                defringe: m.amount(self.lens.defringe, to.lens.defringe),
                distortion: m.value(self.lens.distortion, to.lens.distortion, [0.0, 200.0], 1.0),
                vignetting: m.value(self.lens.vignetting, to.lens.vignetting, [0.0, 200.0], 1.0),
                ..to.lens.clone()
            },
            crop: to.crop,
            masks: to.masks.clone(),
            spots: to.spots.clone(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strength_lies_between_and_beyond() {
        let from = EditState { exposure: 1.0, contrast: 10.0, ..Default::default() };
        let mut to = EditState { exposure: 2.0, contrast: 70.0, saturation: -100.0, ..from.clone() };
        to.curves.master = vec![[0.0, 0.2], [1.0, 1.0]];
        to.grading.shadows = Tint { hue: 200.0, saturation: 40.0, luminance: 0.0 };
        to.vignette = Vignette { amount: -30.0, midpoint: 20.0, feather: 80.0 };
        to.crop.angle = 2.0;
        assert_eq!(from.toward(&to, 0.0), from);
        assert_eq!(from.toward(&to, 1.0), to);
        assert_eq!(from.toward(&to, f32::NAN), to);
        let half = from.toward(&to, 0.5);
        assert_eq!((half.exposure, half.contrast, half.saturation), (1.5, 40.0, -50.0));
        assert_eq!(half.grading.shadows, Tint { hue: 200.0, saturation: 20.0, luminance: 0.0 });
        assert_eq!(half.vignette, Vignette { amount: -15.0, midpoint: 20.0, feather: 80.0 });
        assert_eq!(half.curves.master, vec![[0.0, 0.1], [1.0, 1.0]]);
        assert_eq!((half.crop, half.curves.red.len()), (to.crop, 0));
        // Never beyond what the sliders allow.
        let double = from.toward(&to, 9.0);
        assert_eq!((double.exposure, double.contrast, double.saturation), (3.0, 100.0, -100.0));
        assert_eq!(double.curves.master[0], [0.0, 0.4]);
    }

    #[test]
    fn colors_take_the_short_way() {
        let tint = |hue, saturation| Tint { hue, saturation, luminance: 0.0 };
        let between = Mix(0.5).tint(tint(350.0, 50.0), tint(10.0, 50.0));
        assert!(between.hue == 0.0 && (between.saturation - 49.0).abs() < 1.1, "{between:?}");
        let light = |kelvin| Some(WhiteBalance { kelvin, tint: 0.0 });
        let kelvin = Mix(0.5).white_balance(light(4000.0), light(8000.0)).unwrap().kelvin;
        assert_eq!(kelvin, 5330.0);
        assert_eq!(Mix(0.5).white_balance(None, light(8000.0)), light(8000.0));
    }
}

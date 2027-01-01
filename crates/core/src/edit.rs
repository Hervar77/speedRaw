use serde::{Deserialize, Serialize};

use crate::{Mask, Spot, SpotMode};

/// Version of the image math. Raise it as soon as the same sliders produce a different picture.
/// Files with a higher version are never touched.
pub const PROCESS_VERSION: u32 = 8;

/// All slider values of a photo. Never contains pixels. Sliders without a note run from -100 to
/// +100.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct EditState {
    pub process_version: u32,
    /// `None`: as recorded by the camera.
    pub white_balance: Option<WhiteBalance>,
    pub tone_map: ToneMap,
    /// Exposure in stops, -5 to +5.
    pub exposure: f32,
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub whites: f32,
    pub blacks: f32,
    pub curves: Curves,
    pub vibrance: f32,
    /// -100 results in black and white.
    pub saturation: f32,
    pub mixer: Mixer,
    pub grading: Grading,
    /// Texture, clarity and haze, -100 to +100 each.
    pub texture: f32,
    pub clarity: f32,
    /// Positive removes haze.
    pub dehaze: f32,
    pub sharpening: Sharpening,
    pub noise: NoiseEdit,
    pub vignette: Vignette,
    pub grain: Grain,
    pub lens: LensEdit,
    pub crop: CropEdit,
    pub masks: Vec<Mask>,
    /// Repairs in the order in which they were made.
    pub spots: Vec<Spot>,
}

impl Default for EditState {
    fn default() -> Self {
        Self {
            process_version: PROCESS_VERSION,
            white_balance: None,
            tone_map: ToneMap::default(),
            exposure: 0.0,
            contrast: 0.0,
            highlights: 0.0,
            shadows: 0.0,
            whites: 0.0,
            blacks: 0.0,
            curves: Curves::default(),
            vibrance: 0.0,
            saturation: 0.0,
            mixer: Mixer::default(),
            grading: Grading::default(),
            texture: 0.0,
            clarity: 0.0,
            dehaze: 0.0,
            sharpening: Sharpening::default(),
            noise: NoiseEdit::default(),
            vignette: Vignette::default(),
            grain: Grain::default(),
            lens: LensEdit::default(),
            crop: CropEdit::default(),
            masks: Vec::new(),
            spots: Vec::new(),
        }
    }
}

impl EditState {
    /// Same crop and lens correction, otherwise unedited (for "before").
    pub fn before(&self) -> Self {
        Self { lens: self.lens.clone(), crop: self.crop, ..Self::default() }
    }

    /// Sharpening and color noise if the user has not set anything.
    pub fn automatic(&self, raw: bool) -> (f32, f32) {
        match (raw, self.noise.ai) {
            // The model has already removed it.
            (true, Some(ai)) if ai.strength >= 100.0 => (40.0, 0.0),
            (true, _) => (40.0, 25.0),
            _ => (0.0, 0.0),
        }
    }

    /// Whether only sliders differ that leave the aligned picture unchanged.
    pub fn same_geometry(&self, other: &Self) -> bool {
        // Purple fringes are handled by the detail stage.
        let lens = |e: &Self| LensEdit { defringe: 0.0, ..e.lens.clone() };
        lens(self) == lens(other) && self.crop == other.crop && self.spots == other.spots
    }
}

/// How the light of the scene becomes brightness on the screen.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ToneMap {
    /// Fitted to the pictures of cameras. Finished pictures stay as they are.
    #[default]
    Standard,
    /// As the sensor has recorded it.
    Linear,
    /// Like film: firm contrast, soft bright areas.
    Aces,
    /// Bright colors fade softly to white.
    Agx,
}

impl ToneMap {
    pub const ALL: [Self; 4] = [Self::Standard, Self::Linear, Self::Aces, Self::Agx];
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct WhiteBalance {
    /// Color temperature in Kelvin.
    pub kelvin: f32,
    /// Negative is greener, positive more magenta, -150 to +150.
    pub tint: f32,
}

/// Points `[x, y]` from 0 to 1, sorted by x. Empty means unchanged.
pub type CurvePoints = Vec<[f32; 2]>;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Curves {
    pub master: CurvePoints,
    pub red: CurvePoints,
    pub green: CurvePoints,
    pub blue: CurvePoints,
}

/// Eight color ranges: red, orange, yellow, green, aqua, blue, purple, magenta.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mixer {
    pub hue: [f32; 8],
    pub saturation: [f32; 8],
    pub luminance: [f32; 8],
}

/// Tint of a brightness range.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tint {
    /// Hue in degrees, 0 to 360.
    pub hue: f32,
    /// 0 to 100.
    pub saturation: f32,
    pub luminance: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Grading {
    pub shadows: Tint,
    pub midtones: Tint,
    pub highlights: Tint,
    pub global: Tint,
    /// How far the ranges blend into each other, 0 to 100.
    pub blending: f32,
    /// Positive counts more as highlights, negative more as shadows.
    pub balance: f32,
}

impl Default for Grading {
    fn default() -> Self {
        let none = Tint::default();
        Self { shadows: none, midtones: none, highlights: none, global: none, blending: 50.0, balance: 0.0 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Sharpening {
    /// 0 to 150. `None`: automatic, see [`EditState::automatic`].
    pub amount: Option<f32>,
    /// Size of the emphasized details in pixels, 0.5 to 3.
    pub radius: f32,
    /// Limits sharpening to distinct edges, 0 to 100.
    pub masking: f32,
}

impl Default for Sharpening {
    fn default() -> Self {
        Self { amount: None, radius: 1.0, masking: 0.0 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NoiseEdit {
    /// Luminance noise, 0 to 100.
    pub luminance: f32,
    /// How much fine detail is preserved, 0 to 100.
    pub detail: f32,
    /// Color noise, 0 to 100. `None`: automatic, see [`EditState::automatic`].
    pub color: Option<f32>,
    /// Only for raw photos. Happens before everything else.
    pub ai: Option<AiNoise>,
}

/// Models that remove noise, see the crate `rd-ai`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum DenoiseModel {
    Rawnind,
    /// Only for sensors with the usual color pattern (Bayer).
    Okeinla,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct AiNoise {
    pub model: DenoiseModel,
    /// 0 to 100, less leaves some of the noise.
    pub strength: f32,
}

impl Default for NoiseEdit {
    fn default() -> Self {
        Self { luminance: 0.0, detail: 50.0, color: None, ai: None }
    }
}

/// Light falloff towards the edge of the cropped picture.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Vignette {
    /// Negative darkens the corners.
    pub amount: f32,
    /// Size of the unchanged center, 0 to 100.
    pub midpoint: f32,
    /// Softness of the transition, 0 to 100.
    pub feather: f32,
}

impl Default for Vignette {
    fn default() -> Self {
        Self { amount: 0.0, midpoint: 50.0, feather: 50.0 }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Grain {
    /// 0 to 100.
    pub amount: f32,
    /// Grain size, 0 to 100.
    pub size: f32,
}

impl Default for Grain {
    fn default() -> Self {
        Self { amount: 0.0, size: 25.0 }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LensEdit {
    /// `None`: on for raw, off for finished pictures, because cameras often correct those already.
    pub enabled: Option<bool>,
    /// Profile chosen by hand. `None`: detect automatically.
    pub profile: Option<String>,
    /// Remove color fringes caused by chromatic aberration. `None` as for `enabled`.
    pub fringes: Option<bool>,
    /// Reduce purple fringes at hard edges, 0 to 100.
    pub defringe: f32,
    /// Strength in percent, 0 to 200.
    pub distortion: f32,
    /// Strength in percent, 0 to 200.
    pub vignetting: f32,
}

impl Default for LensEdit {
    fn default() -> Self {
        Self {
            enabled: None,
            profile: None,
            fringes: None,
            defringe: 0.0,
            distortion: 100.0,
            vignetting: 100.0,
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct CropEdit {
    /// Clockwise quarter turns, 0 to 3.
    pub turns: u8,
    /// Mirrored horizontally, after the turns.
    pub flip: bool,
    /// Fine rotation in degrees, positive turns the picture clockwise.
    pub angle: f32,
    /// `None`: as large as possible.
    pub rect: Option<CropRect>,
    /// Perspective, -100 to +100: negative stretches the top, positive the bottom.
    pub vertical: f32,
    /// Negative stretches the left, positive the right.
    pub horizontal: f32,
}

/// Crop as fractions of the rotated picture. The center is fixed, the fine rotation turns the
/// rectangle around it.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct CropRect {
    pub cx: f32,
    pub cy: f32,
    pub width: f32,
    pub height: f32,
}

impl CropRect {
    pub const FULL: Self = Self { cx: 0.5, cy: 0.5, width: 1.0, height: 1.0 };
}

impl CropEdit {
    pub fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// One more quarter turn of the shown picture. The crop turns with it.
    pub fn rotate(&mut self, clockwise: bool) {
        // After mirroring, the inner rotation runs the other way round.
        let step = if clockwise != self.flip { 1 } else { 3 };
        self.turns = (self.turns + step) % 4;
        (self.vertical, self.horizontal) = if clockwise {
            (self.horizontal, 0.0 - self.vertical)
        } else {
            (0.0 - self.horizontal, self.vertical)
        };
        if let Some(r) = &mut self.rect {
            let (cx, cy) = if clockwise { (1.0 - r.cy, r.cx) } else { (r.cy, 1.0 - r.cx) };
            *r = CropRect { cx, cy, width: r.height, height: r.width };
        }
    }

    pub fn mirror(&mut self) {
        self.flip = !self.flip;
        self.angle = 0.0 - self.angle;
        self.horizontal = 0.0 - self.horizontal;
        if let Some(r) = &mut self.rect {
            r.cx = 1.0 - r.cx;
        }
    }
}

/// Groups of sliders for copying and presets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Parts {
    pub white_balance: bool,
    pub light: bool,
    pub curve: bool,
    pub color: bool,
    pub effects: bool,
    pub detail: bool,
    pub lens: bool,
    pub crop: bool,
    pub masks: bool,
    pub spots: bool,
}

impl Default for Parts {
    /// Everything that makes sense on other photos, so no crop, masks or repairs.
    fn default() -> Self {
        Self {
            white_balance: true,
            light: true,
            curve: true,
            color: true,
            effects: true,
            detail: true,
            lens: true,
            crop: false,
            masks: false,
            spots: false,
        }
    }
}

impl Parts {
    pub const NONE: Self = Self {
        white_balance: false,
        light: false,
        curve: false,
        color: false,
        effects: false,
        detail: false,
        lens: false,
        crop: false,
        masks: false,
        spots: false,
    };
}

impl EditState {
    /// Takes over the chosen groups from `from`, the rest stays.
    pub fn with(&self, from: &Self, parts: Parts) -> Self {
        let mut new = self.clone();
        if parts.white_balance {
            new.white_balance = from.white_balance;
        }
        if parts.light {
            new.tone_map = from.tone_map;
            (new.exposure, new.contrast) = (from.exposure, from.contrast);
            (new.highlights, new.shadows) = (from.highlights, from.shadows);
            (new.whites, new.blacks) = (from.whites, from.blacks);
        }
        if parts.curve {
            new.curves = from.curves.clone();
        }
        if parts.color {
            (new.vibrance, new.saturation) = (from.vibrance, from.saturation);
            (new.mixer, new.grading) = (from.mixer, from.grading);
        }
        if parts.effects {
            (new.texture, new.clarity, new.dehaze) = (from.texture, from.clarity, from.dehaze);
            (new.vignette, new.grain) = (from.vignette, from.grain);
        }
        if parts.detail {
            (new.sharpening, new.noise) = (from.sharpening, from.noise);
        }
        if parts.lens {
            // The profile belongs to the lens of the individual photo.
            new.lens = LensEdit { profile: new.lens.profile.take(), ..from.lens.clone() };
        }
        if parts.crop {
            new.crop = from.crop;
        }
        if parts.masks {
            new.masks = from.masks.clone();
        }
        if parts.spots {
            // What was imagined for one photo does not fit another one.
            new.spots = from.spots.iter().filter(|s| s.mode != SpotMode::Remove).cloned().collect();
        }
        new
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copying_takes_only_the_chosen_parts() {
        let mut from = EditState { exposure: 1.0, clarity: 30.0, saturation: 20.0, ..Default::default() };
        from.crop.angle = 3.0;
        from.lens.profile = Some("foreign".into());
        let mut to = EditState { exposure: -1.0, contrast: 5.0, ..Default::default() };
        to.lens.profile = Some("own".into());
        let new = to.with(&from, Parts::default());
        assert_eq!((new.exposure, new.contrast, new.clarity), (1.0, 0.0, 30.0));
        assert_eq!((new.crop.angle, new.lens.profile.as_deref()), (0.0, Some("own")));
        let light = to.with(&from, Parts { light: true, ..Parts::NONE });
        assert_eq!((light.exposure, light.clarity, light.saturation), (1.0, 0.0, 0.0));
        assert_eq!(to.with(&from, Parts::NONE), to);
    }
}

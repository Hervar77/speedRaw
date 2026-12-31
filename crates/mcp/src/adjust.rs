//! The sliders as an assistant sees them, and everything that depends on positions in the photo.
//!
//! Positions are fractions of the picture as it is shown at the moment, from [0, 0] at the top left
//! to [1, 1] at the bottom right. That way an assistant can use what it sees.

use rd_core::{
    AiNoise, Combine, CropEdit, CropRect, CurvePoints, DenoiseModel, EditState, Geometry, KELVIN_RANGE,
    LocalAdjust, Mask, MaskPart, Motif, Plane, Point, Shape, SourceImage, Spot, SpotMode, Stroke, TINT_RANGE,
    Tint, ToneMap, WhiteBalance, best_crop, crop_corners, fit_crop, oriented_size,
};
use rmcp::schemars;
use serde::Deserialize;

use crate::photos::Result;

const HUNDRED: [f32; 2] = [-100.0, 100.0];
const PERCENT: [f32; 2] = [0.0, 100.0];

fn set(name: &str, value: Option<f32>, [low, high]: [f32; 2], target: &mut f32) -> Result<()> {
    let Some(value) = value else { return Ok(()) };
    // Also refuses what is not a number.
    if !(low..=high).contains(&value) {
        return Err(format!("{name} has to be between {low} and {high}, not {value}."));
    }
    *target = value;
    Ok(())
}

/// Values of one color range, -100 to 100 each.
#[derive(Debug, Clone, Default, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Range {
    pub hue: Option<f32>,
    pub saturation: Option<f32>,
    pub luminance: Option<f32>,
}

/// Tint of a brightness range.
#[derive(Debug, Clone, Default, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Tone {
    /// Hue in degrees, 0 to 360.
    pub hue: Option<f32>,
    /// Strength of the tint, 0 to 100.
    pub saturation: Option<f32>,
    /// -100 to 100.
    pub luminance: Option<f32>,
}

/// Color mixer: changes only the given colors.
#[derive(Debug, Clone, Default, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ColorMixer {
    pub red: Option<Range>,
    pub orange: Option<Range>,
    pub yellow: Option<Range>,
    pub green: Option<Range>,
    pub aqua: Option<Range>,
    pub blue: Option<Range>,
    pub purple: Option<Range>,
    pub magenta: Option<Range>,
}

/// Color grading: tints by brightness.
#[derive(Debug, Clone, Default, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ColorGrading {
    pub shadows: Option<Tone>,
    pub midtones: Option<Tone>,
    pub highlights: Option<Tone>,
    pub global: Option<Tone>,
    /// How far the ranges overlap, 0 to 100. Normally 50.
    pub blending: Option<f32>,
    /// Which of shadows (-100) and highlights (100) gets more room.
    pub balance: Option<f32>,
}

#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AiNoiseReduction {
    Off,
    Rawnind,
    Okeinla,
}

/// How the light of the scene becomes brightness on the screen.
#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ToneMapping {
    /// Similar to the picture of the camera, normal for all photos.
    Standard,
    /// Flat and dark, as the sensor saw it.
    Linear,
    /// Film look with firm contrast, bright areas are softer than normal.
    Aces,
    /// Soft, bright colors fade gently to white. Good for sunsets, stage light and clipped colors.
    Agx,
}

/// Sliders for the whole photo. All values are absolute, not relative to the current ones. Whatever
/// is left out stays as it is. Without a note the range is -100 to 100 and 0 means unchanged.
#[derive(Debug, Clone, Default, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Sliders {
    pub tone_mapping: Option<ToneMapping>,
    /// In stops, -5 to 5.
    pub exposure: Option<f32>,
    pub contrast: Option<f32>,
    /// Negative recovers bright areas.
    pub highlights: Option<f32>,
    /// Positive brightens dark areas.
    pub shadows: Option<f32>,
    pub whites: Option<f32>,
    pub blacks: Option<f32>,
    /// Color temperature in Kelvin, 2000 to 15000. Higher makes the photo warmer.
    pub temperature: Option<f32>,
    /// Negative is greener, positive more magenta, -150 to 150.
    pub tint: Option<f32>,
    /// true: back to the white balance of the camera.
    pub white_balance_as_shot: Option<bool>,
    /// Saturates pale colors more than strong ones.
    pub vibrance: Option<f32>,
    /// -100 is black and white.
    pub saturation: Option<f32>,
    /// Points [x, y] from 0 to 1, sorted by x, at least two. An empty list removes the curve.
    pub tone_curve: Option<Vec<[f32; 2]>>,
    pub curve_red: Option<Vec<[f32; 2]>>,
    pub curve_green: Option<Vec<[f32; 2]>>,
    pub curve_blue: Option<Vec<[f32; 2]>>,
    pub color_mixer: Option<ColorMixer>,
    pub color_grading: Option<ColorGrading>,
    pub texture: Option<f32>,
    pub clarity: Option<f32>,
    /// Positive removes haze.
    pub dehaze: Option<f32>,
    /// Negative darkens the corners.
    pub vignette: Option<f32>,
    /// 0 to 100.
    pub grain: Option<f32>,
    /// 0 to 150. Raw photos start with 40.
    pub sharpening: Option<f32>,
    /// Size of the sharpened details in pixels, 0.5 to 3.
    pub sharpening_radius: Option<f32>,
    /// Limits sharpening to distinct edges, 0 to 100.
    pub sharpening_masking: Option<f32>,
    /// Luminance noise, 0 to 100.
    pub noise_reduction: Option<f32>,
    /// Removes noise with a model, much better than noise_reduction. Only for raw photos, takes seconds.
    /// Fails if the user has not downloaded the model. Okeinla only supports sensors with the usual
    /// color pattern (Bayer).
    pub ai_noise_reduction: Option<AiNoiseReduction>,
    /// 0 to 100, how much of the noise the model removes.
    pub ai_noise_strength: Option<f32>,
    /// 0 to 100. Raw photos start with 25.
    pub color_noise_reduction: Option<f32>,
    /// Corrects distortion and dark corners of the lens.
    pub lens_correction: Option<bool>,
    pub remove_chromatic_aberration: Option<bool>,
    /// Reduces purple fringes at hard edges, 0 to 100.
    pub purple_fringes: Option<f32>,
}

fn curve(name: &str, points: Option<&Vec<[f32; 2]>>, target: &mut CurvePoints) -> Result<()> {
    let Some(points) = points else { return Ok(()) };
    let inside = points.iter().flatten().all(|v| (0.0..=1.0).contains(v));
    let sorted = points.windows(2).all(|p| p[0][0] < p[1][0]);
    if !inside || !sorted || points.len() == 1 || points.len() > 32 {
        return Err(format!("{name} needs 2 to 32 points from 0 to 1 with growing x, or none."));
    }
    target.clone_from(points);
    Ok(())
}

fn tone(name: &str, tone: Option<&Tone>, target: &mut Tint) -> Result<()> {
    let Some(tone) = tone else { return Ok(()) };
    set(&format!("{name}.hue"), tone.hue, [0.0, 360.0], &mut target.hue)?;
    set(&format!("{name}.saturation"), tone.saturation, PERCENT, &mut target.saturation)?;
    set(&format!("{name}.luminance"), tone.luminance, HUNDRED, &mut target.luminance)
}

impl Sliders {
    /// `as_shot` is only asked if the white balance of the camera is needed.
    pub fn apply(&self, edit: &mut EditState, as_shot: impl FnOnce() -> Result<WhiteBalance>) -> Result<()> {
        let e = edit;
        match self.tone_mapping {
            Some(ToneMapping::Standard) => e.tone_map = ToneMap::Standard,
            Some(ToneMapping::Linear) => e.tone_map = ToneMap::Linear,
            Some(ToneMapping::Aces) => e.tone_map = ToneMap::Aces,
            Some(ToneMapping::Agx) => e.tone_map = ToneMap::Agx,
            None => {}
        }
        set("exposure", self.exposure, [-5.0, 5.0], &mut e.exposure)?;
        let ai = |model| Some(AiNoise { model, strength: e.noise.ai.map_or(100.0, |a| a.strength) });
        e.noise.ai = match self.ai_noise_reduction {
            None => e.noise.ai,
            Some(AiNoiseReduction::Off) => None,
            Some(AiNoiseReduction::Rawnind) => ai(DenoiseModel::Rawnind),
            Some(AiNoiseReduction::Okeinla) => ai(DenoiseModel::Okeinla),
        };
        if let Some(ai) = &mut e.noise.ai {
            set("ai_noise_strength", self.ai_noise_strength, PERCENT, &mut ai.strength)?;
        }
        for (name, value, target) in [
            ("contrast", self.contrast, &mut e.contrast),
            ("highlights", self.highlights, &mut e.highlights),
            ("shadows", self.shadows, &mut e.shadows),
            ("whites", self.whites, &mut e.whites),
            ("blacks", self.blacks, &mut e.blacks),
            ("vibrance", self.vibrance, &mut e.vibrance),
            ("saturation", self.saturation, &mut e.saturation),
            ("texture", self.texture, &mut e.texture),
            ("clarity", self.clarity, &mut e.clarity),
            ("dehaze", self.dehaze, &mut e.dehaze),
            ("vignette", self.vignette, &mut e.vignette.amount),
        ] {
            set(name, value, HUNDRED, target)?;
        }
        for (name, value, target) in [
            ("grain", self.grain, &mut e.grain.amount),
            ("noise_reduction", self.noise_reduction, &mut e.noise.luminance),
            ("sharpening_masking", self.sharpening_masking, &mut e.sharpening.masking),
            ("purple_fringes", self.purple_fringes, &mut e.lens.defringe),
        ] {
            set(name, value, PERCENT, target)?;
        }
        set("sharpening_radius", self.sharpening_radius, [0.5, 3.0], &mut e.sharpening.radius)?;
        for (name, value, high, target) in [
            ("sharpening", self.sharpening, 150.0, &mut e.sharpening.amount),
            ("color_noise_reduction", self.color_noise_reduction, 100.0, &mut e.noise.color),
        ] {
            if value.is_some() {
                set(name, value, [0.0, high], target.insert(0.0))?;
            }
        }
        e.lens.enabled = self.lens_correction.or(e.lens.enabled);
        e.lens.fringes = self.remove_chromatic_aberration.or(e.lens.fringes);

        if self.white_balance_as_shot == Some(true) {
            e.white_balance = None;
        }
        if self.temperature.is_some() || self.tint.is_some() {
            let mut wb = match e.white_balance {
                Some(wb) => wb,
                None => as_shot()?,
            };
            set(
                "temperature",
                self.temperature,
                [*KELVIN_RANGE.start(), *KELVIN_RANGE.end()],
                &mut wb.kelvin,
            )?;
            set("tint", self.tint, [*TINT_RANGE.start(), *TINT_RANGE.end()], &mut wb.tint)?;
            e.white_balance = Some(wb);
        }

        curve("tone_curve", self.tone_curve.as_ref(), &mut e.curves.master)?;
        curve("curve_red", self.curve_red.as_ref(), &mut e.curves.red)?;
        curve("curve_green", self.curve_green.as_ref(), &mut e.curves.green)?;
        curve("curve_blue", self.curve_blue.as_ref(), &mut e.curves.blue)?;
        if let Some(m) = &self.color_mixer {
            let ranges = [&m.red, &m.orange, &m.yellow, &m.green, &m.aqua, &m.blue, &m.purple, &m.magenta];
            for (i, range) in ranges.into_iter().enumerate() {
                let Some(range) = range else { continue };
                set("color_mixer hue", range.hue, HUNDRED, &mut e.mixer.hue[i])?;
                set("color_mixer saturation", range.saturation, HUNDRED, &mut e.mixer.saturation[i])?;
                set("color_mixer luminance", range.luminance, HUNDRED, &mut e.mixer.luminance[i])?;
            }
        }
        if let Some(g) = &self.color_grading {
            tone("shadows", g.shadows.as_ref(), &mut e.grading.shadows)?;
            tone("midtones", g.midtones.as_ref(), &mut e.grading.midtones)?;
            tone("highlights", g.highlights.as_ref(), &mut e.grading.highlights)?;
            tone("global", g.global.as_ref(), &mut e.grading.global)?;
            set("blending", g.blending, PERCENT, &mut e.grading.blending)?;
            set("balance", g.balance, HUNDRED, &mut e.grading.balance)?;
        }
        Ok(())
    }
}

/// Sliders of a mask. They add to the sliders of the whole photo. Without a note the range is -100
/// to 100. Whatever is left out stays as it is.
#[derive(Debug, Clone, Default, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MaskSliders {
    /// In stops, -4 to 4.
    pub exposure: Option<f32>,
    pub contrast: Option<f32>,
    pub highlights: Option<f32>,
    pub shadows: Option<f32>,
    pub whites: Option<f32>,
    pub blacks: Option<f32>,
    /// Positive is warmer.
    pub temperature: Option<f32>,
    pub tint: Option<f32>,
    pub saturation: Option<f32>,
    /// Hue of a color laid over the area, in degrees, 0 to 360.
    pub color_hue: Option<f32>,
    /// Strength of that color, 0 to 100.
    pub color_strength: Option<f32>,
    pub texture: Option<f32>,
    pub clarity: Option<f32>,
    pub dehaze: Option<f32>,
    pub sharpness: Option<f32>,
    /// Positive reduces noise.
    pub noise_reduction: Option<f32>,
}

impl MaskSliders {
    pub fn apply(&self, a: &mut LocalAdjust) -> Result<()> {
        set("exposure", self.exposure, [-4.0, 4.0], &mut a.exposure)?;
        set("color_hue", self.color_hue, [0.0, 360.0], &mut a.color_hue)?;
        set("color_strength", self.color_strength, PERCENT, &mut a.color_strength)?;
        for (name, value, target) in [
            ("contrast", self.contrast, &mut a.contrast),
            ("highlights", self.highlights, &mut a.highlights),
            ("shadows", self.shadows, &mut a.shadows),
            ("whites", self.whites, &mut a.whites),
            ("blacks", self.blacks, &mut a.blacks),
            ("temperature", self.temperature, &mut a.temperature),
            ("tint", self.tint, &mut a.tint),
            ("saturation", self.saturation, &mut a.saturation),
            ("texture", self.texture, &mut a.texture),
            ("clarity", self.clarity, &mut a.clarity),
            ("dehaze", self.dehaze, &mut a.dehaze),
            ("sharpness", self.sharpness, &mut a.sharpness),
            ("noise_reduction", self.noise_reduction, &mut a.noise),
        ] {
            set(name, value, HUNDRED, target)?;
        }
        Ok(())
    }
}

/// How a part of a mask acts on the parts before it.
#[derive(Debug, Clone, Copy, Default, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Joined {
    #[default]
    Add,
    Subtract,
    Intersect,
}

/// Area of a mask. Positions are fractions [x, y] of the picture as currently shown, from [0, 0] at
/// the top left to [1, 1] at the bottom right.
#[derive(Debug, Clone, Deserialize, schemars::JsonSchema)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum Area {
    /// Full effect at `from`, fading out until `to`. For skies and foregrounds.
    Linear { from: [f32; 2], to: [f32; 2] },
    /// Ellipse, for faces and subjects.
    Radial {
        center: [f32; 2],
        /// Half of the width, as a fraction of the width of the picture.
        radius_x: f32,
        /// Half of the height, as a fraction of the height of the picture.
        radius_y: f32,
        /// Soft edge, 0 to 100. Normally 50.
        feather: Option<f32>,
    },
    /// Painted along a line. One point makes a dot.
    Brush {
        points: Vec<[f32; 2]>,
        /// As a fraction of the width of the picture.
        radius: f32,
        /// Soft edge, 0 to 100. Normally 50.
        feather: Option<f32>,
        /// 0 to 100. Normally 100.
        opacity: Option<f32>,
    },
    /// Everything of a certain brightness in the unedited photo, 0 to 100.
    Luminance {
        low: f32,
        high: f32,
        /// Soft transition, 0 to 100. Normally 20.
        feather: Option<f32>,
    },
    /// Everything with the color found at a position.
    Color {
        at: [f32; 2],
        /// How far colors may deviate, 0 to 100. Normally 35.
        tolerance: Option<f32>,
    },
}

/// Area together with how it joins the areas before it.
#[derive(Debug, Clone, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Part {
    pub area: Area,
    /// Effect on the areas before. The first one is always added.
    #[serde(default)]
    pub join: Joined,
    /// Everything except this area.
    #[serde(default)]
    pub invert: bool,
}

fn checked(name: &str, value: f32, range: [f32; 2]) -> Result<f32> {
    let mut found = 0.0;
    set(name, Some(value), range, &mut found)?;
    Ok(found)
}

/// Positions may lie a little outside, gradients often begin there.
fn position(at: [f32; 2]) -> Result<[f32; 2]> {
    if at.iter().all(|v| (-1.0..=2.0).contains(v)) {
        Ok(at)
    } else {
        Err(format!("{at:?} is no position. Use fractions of the picture from 0 to 1."))
    }
}

fn inside(at: [f32; 2]) -> Result<[f32; 2]> {
    if at.iter().all(|v| (0.0..=1.0).contains(v)) {
        Ok(at)
    } else {
        Err(format!("{at:?} lies outside of the picture. Use fractions from 0 to 1."))
    }
}

fn length(a: Point, b: Point) -> f32 {
    (b[0] - a[0]).hypot(b[1] - a[1])
}

impl Part {
    /// `color` tells the color at a position.
    pub fn build(
        &self,
        geometry: &Geometry,
        color: impl Fn([f32; 2]) -> Result<[f32; 2]>,
    ) -> Result<MaskPart> {
        let at = |p: [f32; 2]| position(p).map(|p| geometry.to_photo(p));
        let shape = match &self.area {
            Area::Linear { from, to } => {
                let (from, to) = (at(*from)?, at(*to)?);
                if length(from, to) < 1e-3 {
                    return Err("The gradient needs two different positions.".into());
                }
                Shape::Linear { from, to }
            }
            Area::Radial { center, radius_x, radius_y, feather } => {
                let range = [0.002, 2.0];
                let (rx, ry) =
                    (checked("radius_x", *radius_x, range)?, checked("radius_y", *radius_y, range)?);
                let middle = at(*center)?;
                // The photo may be rotated, so the axes are carried over as well.
                let side = geometry.to_photo([center[0] + rx, center[1]]);
                let top = geometry.to_photo([center[0], center[1] + ry]);
                let angle = (side[1] - middle[1]).atan2(side[0] - middle[0]).to_degrees();
                Shape::Radial {
                    center: middle,
                    radius: [length(middle, side), length(middle, top)],
                    angle,
                    feather: checked("feather", feather.unwrap_or(50.0), PERCENT)?,
                }
            }
            Area::Brush { points, radius, feather, opacity } => {
                if points.is_empty() || points.len() > 2000 {
                    return Err("The brush needs 1 to 2000 points.".into());
                }
                let radius = checked("radius", *radius, [0.001, 0.5])?;
                let stroke = Stroke {
                    erase: false,
                    radius: length(geometry.to_photo([0.5, 0.5]), geometry.to_photo([0.5 + radius, 0.5])),
                    feather: checked("feather", feather.unwrap_or(50.0), PERCENT)?,
                    flow: checked("opacity", opacity.unwrap_or(100.0), PERCENT)?,
                    points: points.iter().map(|p| at(*p)).collect::<Result<_>>()?,
                };
                Shape::Brush { strokes: vec![stroke] }
            }
            Area::Luminance { low, high, feather } => {
                let (low, high) = (checked("low", *low, PERCENT)?, checked("high", *high, PERCENT)?);
                if low > high {
                    return Err("low must not be above high.".into());
                }
                Shape::Luminance { low, high, feather: checked("feather", feather.unwrap_or(20.0), PERCENT)? }
            }
            Area::Color { at, tolerance } => Shape::Color {
                sample: color(inside(*at)?)?,
                range: checked("tolerance", tolerance.unwrap_or(35.0), PERCENT)?,
            },
        };
        let combine = match self.join {
            Joined::Add => Combine::Add,
            Joined::Subtract => Combine::Subtract,
            Joined::Intersect => Combine::Intersect,
        };
        Ok(MaskPart { combine, inverted: self.invert, shape })
    }
}

/// Number 1 is the first one, as in the list an assistant gets.
pub fn numbered<T>(list: &mut [T], number: usize, what: &str) -> Result<usize> {
    if (1..=list.len()).contains(&number) {
        Ok(number - 1)
    } else {
        Err(format!("There is no {what} {number}, the photo has {}.", list.len()))
    }
}

pub fn mask_kinds(mask: &Mask) -> Vec<&'static str> {
    mask.parts
        .iter()
        .map(|p| match p.shape {
            Shape::Brush { .. } => "brush",
            Shape::Linear { .. } => "linear",
            Shape::Radial { .. } => "radial",
            Shape::Luminance { .. } => "luminance",
            Shape::Color { .. } => "color",
            Shape::Picture { of: Motif::Subject, .. } => "subject",
            Shape::Picture { of: Motif::Sky, .. } => "sky",
            Shape::Picture { of: Motif::Object, .. } => "object",
        })
        .collect()
}

/// Spot to repair, positions as for masks.
#[derive(Debug, Clone, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Repair {
    /// One position for a spot, several for a line such as a wire.
    pub points: Vec<[f32; 2]>,
    /// As a fraction of the width of the picture. A bit larger than the flaw.
    pub radius: f32,
    /// Where to take the replacement from, for the first point. Found automatically if left out.
    pub source: Option<[f32; 2]>,
    /// true copies the source unchanged. Otherwise brightness and color are matched.
    #[serde(default)]
    pub clone: bool,
    /// Soft edge, 0 to 100. Normally 40.
    pub feather: Option<f32>,
}

impl Repair {
    /// The displacement stays zero if the source has to be searched.
    pub fn build(&self, geometry: &Geometry) -> Result<Spot> {
        if self.points.is_empty() || self.points.len() > 500 {
            return Err("A repair needs 1 to 500 points.".into());
        }
        let radius = checked("radius", self.radius, [0.0005, 0.2])?;
        let points: Vec<Point> =
            self.points.iter().map(|p| Ok(geometry.to_sensor(inside(*p)?))).collect::<Result<_>>()?;
        let first = self.points[0];
        let edge = geometry.to_sensor([first[0] + radius, first[1]]);
        let offset = match self.source {
            Some(source) => {
                let source = geometry.to_sensor(inside(source)?);
                [source[0] - points[0][0], source[1] - points[0][1]]
            }
            None => [0.0; 2],
        };
        Ok(Spot {
            mode: if self.clone { SpotMode::Clone } else { SpotMode::Heal },
            radius: length(points[0], edge),
            points,
            feather: checked("feather", self.feather.unwrap_or(40.0), PERCENT)?,
            opacity: 100.0,
            offset,
            fill: None,
        })
    }
}

/// Part of the picture as currently shown, in fractions from 0 to 1.
#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}

impl Frame {
    pub fn check(&self) -> Result<()> {
        inside([self.left, self.top])?;
        inside([self.right, self.bottom])?;
        if self.right - self.left < 0.01 || self.bottom - self.top < 0.01 {
            return Err("The area is too small, right and bottom have to be larger than left and top.".into());
        }
        Ok(())
    }
}

/// Crop, rotation and perspective. Whatever is left out stays as it is.
#[derive(Debug, Clone, Default, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Cropping {
    /// Start again with the whole photo, without rotation, mirroring and perspective.
    #[serde(default)]
    pub reset: bool,
    /// Quarter turns clockwise, -3 to 3, in addition to the current ones.
    pub quarter_turns: Option<i8>,
    /// Mirrored horizontally or not.
    pub mirrored: Option<bool>,
    /// Fine rotation in degrees, -45 to 45. Positive turns the picture clockwise.
    pub angle: Option<f32>,
    /// Vertical perspective, -100 to 100. Negative stretches the top.
    pub vertical: Option<f32>,
    /// Horizontal perspective, -100 to 100. Negative stretches the left.
    pub horizontal: Option<f32>,
    /// Keep only this part of the picture as currently shown. Applied after everything else.
    pub area: Option<Frame>,
    /// Width divided by height, for example 1.5 or 0.8. Shrinks the frame around its center.
    pub aspect_ratio: Option<f32>,
}

impl Cropping {
    pub fn apply(&self, image: &SourceImage, crop: &mut CropEdit) -> Result<()> {
        if self.reset {
            *crop = CropEdit::default();
        }
        if let Some(turns) = self.quarter_turns {
            if !(-3..=3).contains(&turns) {
                return Err("quarter_turns has to be between -3 and 3.".into());
            }
            (0..turns.rem_euclid(4)).for_each(|_| crop.rotate(true));
        }
        crop.flip = self.mirrored.unwrap_or(crop.flip);
        set("angle", self.angle, [-45.0, 45.0], &mut crop.angle)?;
        set("vertical", self.vertical, HUNDRED, &mut crop.vertical)?;
        set("horizontal", self.horizontal, HUNDRED, &mut crop.horizontal)?;

        let size = oriented_size(image, crop);
        let plane = Plane::new(size, crop);
        let mut rect = match crop.rect {
            Some(rect) => fit_crop(rect, crop.angle, &plane),
            None => best_crop(crop.angle, &plane),
        };
        if let Some(area) = self.area {
            area.check()?;
            // The frame may be rotated, so walk along its edges.
            let [a, b, _, d] = crop_corners(rect, crop.angle, size);
            let (u, v) = ((area.left + area.right) / 2.0, (area.top + area.bottom) / 2.0);
            let middle = [0, 1].map(|i| (a[i] + u * (b[i] - a[i]) + v * (d[i] - a[i])) / size[i]);
            rect = CropRect {
                cx: middle[0],
                cy: middle[1],
                width: rect.width * (area.right - area.left),
                height: rect.height * (area.bottom - area.top),
            };
        }
        if let Some(ratio) = self.aspect_ratio {
            let ratio = checked("aspect_ratio", ratio, [0.1, 10.0])?;
            let now = rect.width * size[0] / (rect.height * size[1]);
            if now > ratio { rect.width *= ratio / now } else { rect.height *= now / ratio }
        }
        // An untouched full frame keeps following the rotation.
        if self.area.is_some() || self.aspect_ratio.is_some() || crop.rect.is_some() {
            crop.rect = Some(fit_crop(rect, crop.angle, &plane)).filter(|r| *r != CropRect::FULL);
        }
        Ok(())
    }
}

//! Local adjustments: masks with their own sliders, and repairs.
//!
//! All lengths are fractions of the long edge of the uncropped photo, points count from its top
//! left corner in sensor orientation. This keeps everything in place when the photo is cropped,
//! rotated or mirrored later.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

pub type Point = [f32; 2];

/// The pipeline does not compute more masks per photo.
pub const MAX_MASKS: usize = 16;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mask {
    pub name: String,
    pub enabled: bool,
    pub inverted: bool,
    /// Strength of all sliders of this mask in percent, 0 to 200.
    pub amount: f32,
    /// Combined one after another.
    pub parts: Vec<MaskPart>,
    pub adjust: LocalAdjust,
}

impl Default for Mask {
    fn default() -> Self {
        Self {
            name: String::new(),
            enabled: true,
            inverted: false,
            amount: 100.0,
            parts: Vec::new(),
            adjust: LocalAdjust::default(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MaskPart {
    /// Effect on the parts before. The first part is always added.
    #[serde(default)]
    pub combine: Combine,
    #[serde(default)]
    pub inverted: bool,
    pub shape: Shape,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Combine {
    #[default]
    Add,
    Subtract,
    Intersect,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Shape {
    Brush {
        strokes: Vec<Stroke>,
    },
    /// Full effect at `from`, none from `to` onwards.
    Linear {
        from: Point,
        to: Point,
    },
    Radial {
        center: Point,
        radius: [f32; 2],
        /// Rotation of the ellipse in degrees.
        angle: f32,
        /// Soft edge, 0 to 100.
        feather: f32,
    },
    /// Brightness of the unedited photo, 0 to 100.
    Luminance {
        low: f32,
        high: f32,
        feather: f32,
    },
    Color {
        /// Chroma independent of lightness: a and b in Oklab, divided by L.
        sample: [f32; 2],
        /// How far colors may deviate, 0 to 100.
        range: f32,
    },
    /// Found by a model and stored, so that a newer model does not change old edits.
    Picture {
        of: Motif,
        /// Covers the uncropped photo in sensor orientation, any size.
        mask: MaskPicture,
    },
}

/// What a stored mask shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Motif {
    Subject,
    Sky,
    Object,
}

/// Small picture in Base64, for masks a gray PNG. Shared, because an edit is copied for every step of the history.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub struct MaskPicture(pub Arc<str>);

impl From<String> for MaskPicture {
    fn from(text: String) -> Self {
        Self(text.into())
    }
}

impl From<MaskPicture> for String {
    fn from(picture: MaskPicture) -> Self {
        picture.0.as_ref().to_owned()
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Stroke {
    #[serde(default)]
    pub erase: bool,
    pub radius: f32,
    /// 0 to 100.
    pub feather: f32,
    /// Opacity of a stroke, 0 to 100. Further strokes build up.
    pub flow: f32,
    pub points: Vec<Point>,
}

/// Sliders of a mask. They add to the sliders of the whole photo.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct LocalAdjust {
    /// In stops, -4 to +4. All others -100 to +100.
    pub exposure: f32,
    pub contrast: f32,
    pub highlights: f32,
    pub shadows: f32,
    pub whites: f32,
    pub blacks: f32,
    pub temperature: f32,
    pub tint: f32,
    pub saturation: f32,
    /// Tint: hue in degrees and strength 0 to 100.
    pub color_hue: f32,
    pub color_strength: f32,
    pub texture: f32,
    pub clarity: f32,
    pub dehaze: f32,
    pub sharpness: f32,
    /// Reduce noise, negative weakens the slider of the whole photo.
    pub noise: f32,
}

/// A repaired spot. Points work as for the brush, but in the photo before lens correction, so that
/// a repair fits exactly with another profile too.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Spot {
    #[serde(default)]
    pub mode: SpotMode,
    /// One point makes a circle, several a stroke.
    pub points: Vec<Point>,
    pub radius: f32,
    /// 0 to 100.
    pub feather: f32,
    /// 0 to 100.
    pub opacity: f32,
    /// Displacement from the spot to its source.
    pub offset: Point,
    /// For [`SpotMode::Remove`], as soon as the model has answered.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fill: Option<Fill>,
}

/// What a model imagines behind something that is to disappear. Stored with the photo, so that it
/// always looks the same and the model is not needed any more.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Fill {
    /// Left, top, width and height of the surroundings, in the same units as the points.
    pub area: [f32; 4],
    /// Which part of these surroundings, 512 x 512 pixels large, the picture shows.
    pub part: [u16; 4],
    /// Brightness was multiplied by this.
    pub gain: f32,
    /// JPEG in Base64.
    pub picture: MaskPicture,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum SpotMode {
    /// Structure from the source, brightness and color from the surroundings.
    #[default]
    Heal,
    Clone,
    /// Filled by a model with what might be behind it.
    Remove,
}

/// Distance of a point from a polyline.
pub fn distance_to_path(points: &[Point], p: Point) -> f32 {
    let single = |a: &Point| (p[0] - a[0]).hypot(p[1] - a[1]);
    match points {
        [] => f32::INFINITY,
        [a] => single(a),
        _ => points.windows(2).map(|s| distance_to_segment(s[0], s[1], p)).fold(f32::INFINITY, f32::min),
    }
}

pub fn distance_to_segment(a: Point, b: Point, p: Point) -> f32 {
    let (d, v) = ([b[0] - a[0], b[1] - a[1]], [p[0] - a[0], p[1] - a[1]]);
    let length = d[0] * d[0] + d[1] * d[1];
    let t = if length > 0.0 { ((v[0] * d[0] + v[1] * d[1]) / length).clamp(0.0, 1.0) } else { 0.0 };
    (v[0] - d[0] * t).hypot(v[1] - d[1] * t)
}

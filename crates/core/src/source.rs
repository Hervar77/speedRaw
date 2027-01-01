use std::sync::OnceLock;

use crate::Mat3;

/// Color filter pattern of the sensor: 2x2 (Bayer) or 6x6 (X-Trans). 0 = red, 1 = green, 2 = blue.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Cfa {
    size: usize,
    colors: [u8; 36],
}

impl Cfa {
    /// `colors` row by row, 4 or 36 values.
    pub fn new(colors: &[u8]) -> Result<Self, SourceError> {
        let size = match colors.len() {
            4 => 2,
            36 => 6,
            _ => return Err(SourceError("Color filter pattern is neither 2x2 nor 6x6")),
        };
        if colors.iter().any(|&c| c > 2) || (0..3).any(|c| !colors.contains(&c)) {
            return Err(SourceError("Color filter pattern does not contain exactly red, green and blue"));
        }
        // The Bayer algorithm relies on green in one diagonal.
        if size == 2
            && !matches!(
                (colors[0] == 1, colors[1] == 1, colors[2] == 1, colors[3] == 1),
                (true, false, false, true) | (false, true, true, false)
            )
        {
            return Err(SourceError("Unknown arrangement of the color filters"));
        }
        let mut c = [0; 36];
        c[..colors.len()].copy_from_slice(colors);
        Ok(Self { size, colors: c })
    }

    pub fn rggb() -> Self {
        Self::new(&[0, 1, 1, 2]).expect("valid pattern")
    }

    pub fn size(&self) -> usize {
        self.size
    }

    pub fn is_bayer(&self) -> bool {
        self.size == 2
    }

    pub fn color(&self, x: usize, y: usize) -> usize {
        self.colors[(y % self.size) * self.size + x % self.size] as usize
    }
}

/// Black level 0, saturation 1, still without white balance.
#[derive(Debug, Clone)]
pub enum Pixels {
    /// One value per pixel, behind a color filter.
    Mosaic { cfa: Cfa, data: Vec<f32> },
    /// Three linear values per pixel.
    Rgb(Vec<[f32; 3]>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rect {
    pub x: usize,
    pub y: usize,
    pub width: usize,
    pub height: usize,
}

/// How the stored picture is turned for display (EXIF values 1 to 8).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Orientation {
    pub transpose: bool,
    pub flip_x: bool,
    pub flip_y: bool,
}

impl Orientation {
    pub fn to_exif(self) -> u16 {
        (1..=8).find(|v| Self::from_exif(*v) == self).unwrap_or(1)
    }

    /// Unknown values count as "not rotated".
    pub fn from_exif(value: u16) -> Self {
        let (transpose, flip_x, flip_y) = match value {
            2 => (false, true, false),
            3 => (false, true, true),
            4 => (false, false, true),
            5 => (true, false, false),
            6 => (true, false, true),
            7 => (true, true, true),
            8 => (true, true, false),
            _ => (false, false, false),
        };
        Self { transpose, flip_x, flip_y }
    }
}

/// Capture data for display.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PhotoInfo {
    pub make: String,
    pub model: String,
    /// Model name as written in the file, for example "Canon EOS R6m2".
    pub exif_model: String,
    /// Capture time in EXIF format "YYYY:MM:DD hh:mm:ss".
    pub taken: Option<String>,
    pub lens: Option<String>,
    pub iso: Option<u32>,
    pub shutter_seconds: Option<f32>,
    pub aperture: Option<f32>,
    pub focal_length: Option<f32>,
}

/// Everything else the information panel shows. Read on demand, because the catalog does not store
/// it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ShotDetails {
    /// Width and height as displayed.
    pub size: Option<[u32; 2]>,
    /// How the picture is turned for that, EXIF value 1 to 8.
    pub orientation: Option<u16>,
    /// Focal length in mm with the same angle of view on a full-frame camera.
    pub full_frame_focal_length: Option<f32>,
    /// Exposure compensation in stops.
    pub bias: Option<f32>,
    // Numbers from the EXIF standard.
    pub program: Option<u16>,
    pub metering: Option<u16>,
    pub flash: Option<u16>,
    pub exposure_mode: Option<u16>,
    pub white_balance: Option<u16>,
    pub light_source: Option<u16>,
    pub scene: Option<u16>,
    pub color_space: Option<u16>,
    /// In meters.
    pub subject_distance: Option<f32>,
    pub digital_zoom: Option<f32>,
    /// Time zone such as "+01:00".
    pub utc_offset: Option<String>,

    /// Firmware for photos straight from the camera, otherwise the last program.
    pub software: Option<String>,
    pub serial: Option<String>,
    /// Shortest and longest focal length and the largest aperture at each, 0 if unknown.
    pub lens_range: Option<[f32; 4]>,
    pub lens_serial: Option<String>,
    /// Largest aperture at this focal length.
    pub max_aperture: Option<f32>,

    pub artist: Option<String>,
    pub owner: Option<String>,
    pub copyright: Option<String>,
    pub title: Option<String>,
    pub headline: Option<String>,
    pub description: Option<String>,
    /// Keywords inside the file, independent of the ones in this program.
    pub keywords: Vec<String>,

    /// From the smallest to the largest, such as city and country.
    pub place: Vec<String>,
    /// Latitude and longitude in degrees, positive to the north and east.
    pub position: Option<[f64; 2]>,
    /// Meters above sea level.
    pub altitude: Option<f64>,
    /// Direction of view in degrees, clockwise from north.
    pub direction: Option<f64>,
}

/// Decoded picture, input of the pipeline.
#[derive(Debug, Clone)]
pub struct SourceImage {
    pub width: usize,
    pub height: usize,
    pub pixels: Pixels,
    /// Gain per color channel according to the camera, smallest value 1.
    pub white_balance: [f32; 3],
    /// White-balanced camera RGB to linear Rec.2020, including the baseline exposure of the camera.
    pub to_working: Mat3,
    /// XYZ to camera RGB without white balance, for color temperature and tint.
    pub xyz_to_camera: Mat3,
    /// Visible area within `width` x `height`.
    pub crop: Rect,
    pub orientation: Orientation,
    /// Raw needs a base curve, finished pictures (JPEG and so on) do not.
    pub needs_base_curve: bool,
    pub info: PhotoInfo,
    /// Measured color fringes, computed on demand. `None` inside: not measurable.
    pub fringes: OnceLock<Option<FringeShift>>,
    /// Measured noise, computed on demand.
    pub noise: OnceLock<NoiseProfile>,
}

/// Number of scales details are split into (1, 2, 4, 8, 16 pixels).
pub const DETAIL_LEVELS: usize = 5;

/// Noise of a shot after white balance.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct NoiseProfile {
    /// Variance at brightness `y`: `slope * y + floor`.
    pub slope: f32,
    pub floor: f32,
    /// Deviation per scale after stabilizing the variance.
    pub luma: [f32; DETAIL_LEVELS],
    pub chroma: [f32; DETAIL_LEVELS],
}

/// Lateral color error: red and blue are magnified slightly differently from green. Outward
/// displacement in pixels at radius `r` (1 = half the diagonal): `r * (a + b * r²)`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FringeShift {
    pub red: [f32; 2],
    pub blue: [f32; 2],
}

impl SourceImage {
    /// The same photo with other values for its pixels.
    pub fn with_pixels(&self, pixels: Pixels) -> Self {
        Self {
            width: self.width,
            height: self.height,
            pixels,
            white_balance: self.white_balance,
            to_working: self.to_working,
            xyz_to_camera: self.xyz_to_camera,
            crop: self.crop,
            orientation: self.orientation,
            needs_base_curve: self.needs_base_curve,
            info: self.info.clone(),
            fringes: OnceLock::new(),
            noise: OnceLock::new(),
        }
    }

    /// Whether the sensor has the usual color pattern.
    pub fn is_bayer(&self) -> bool {
        matches!(&self.pixels, Pixels::Mosaic { cfa, .. } if cfa.is_bayer())
    }

    pub fn validate(&self) -> Result<(), SourceError> {
        let len = match &self.pixels {
            Pixels::Mosaic { data, .. } => data.len(),
            Pixels::Rgb(data) => data.len(),
        };
        if self.width < 8 || self.height < 8 {
            return Err(SourceError("Picture is too small"));
        }
        if Some(len) != self.width.checked_mul(self.height) {
            return Err(SourceError("Number of pixels does not match the picture size"));
        }
        let c = self.crop;
        if c.width == 0
            || c.height == 0
            || c.x.checked_add(c.width).is_none_or(|r| r > self.width)
            || c.y.checked_add(c.height).is_none_or(|b| b > self.height)
        {
            return Err(SourceError("Crop lies outside the picture"));
        }
        Ok(())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SourceError(pub &'static str);

impl std::fmt::Display for SourceError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(rd_i18n::tr(self.0))
    }
}

impl std::error::Error for SourceError {}

//! Color spaces a picture can be written in, and the profiles that describe them.

use std::path::Path;
use std::sync::Arc;

use moxcms::{
    ColorProfile, DataColorSpace, Layout, LocalizableString, ProfileText, RenderingIntent, TransformExecutor,
    TransformOptions,
};
use rayon::prelude::*;
use rd_core::{EditState, Mat3, mat_inverse, mat_mul, mat_vec};
use rd_i18n::tr;
use rd_pipeline::Prepared;

use crate::ExportError;

type Transform = Arc<dyn TransformExecutor<u16> + Send + Sync>;

/// Rounding of Adobe RGB (1998) as it is written in its specification.
const ADOBE_GAMMA: f32 = 563.0 / 256.0;
const PROPHOTO_GAMMA: f32 = 1.8;

#[derive(Debug, Clone, Default, PartialEq)]
pub enum Color {
    /// The only one that looks right everywhere.
    #[default]
    Srgb,
    DisplayP3,
    AdobeRgb,
    /// Needs 16 bits, otherwise soft gradients get steps.
    ProPhoto,
    Own(Arc<OwnProfile>),
}

/// An ICC profile from a file.
#[derive(Debug, PartialEq)]
pub struct OwnProfile {
    pub name: String,
    data: Vec<u8>,
}

impl OwnProfile {
    /// Only profiles that photos can be converted to.
    pub fn load(path: &Path) -> Result<Self, String> {
        let data = std::fs::read(path).map_err(|e| e.to_string())?;
        let unusable = || tr("This is not a usable color profile").to_owned();
        let profile = ColorProfile::new_from_slice(&data).map_err(|_| unusable())?;
        if profile.color_space != DataColorSpace::Rgb {
            return Err(tr("Only color profiles for RGB are possible, not for CMYK or gray").into());
        }
        transform(&profile).ok_or_else(unusable)?;
        let name = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
        Ok(Self { name, data })
    }
}

/// From ProPhoto RGB, which has room for everything the program computes.
fn transform(to: &ColorProfile) -> Option<Transform> {
    let options = TransformOptions {
        rendering_intent: RenderingIntent::RelativeColorimetric,
        prefer_fixed_point: false,
        ..Default::default()
    };
    let from = ColorProfile::new_pro_photo_rgb();
    from.create_transform_16bit(Layout::Rgb, to, Layout::Rgb, options).ok()
}

/// From linear sRGB to the linear values of another color space. Both are seen under the same white.
fn matrix(to: &ColorProfile) -> Option<Mat3> {
    let columns = |p: &ColorProfile| -> Mat3 {
        let [r, g, b] = [p.red_colorant, p.green_colorant, p.blue_colorant];
        [[r.x, g.x, b.x], [r.y, g.y, b.y], [r.z, g.z, b.z]].map(|row| row.map(|v| v as f32))
    };
    let m = mat_mul(&mat_inverse(&columns(to))?, &columns(&ColorProfile::new_srgb()));
    // The profiles are rounded, but white has to stay white.
    Some(m.map(|row| row.map(|v| v / row.iter().sum::<f32>())))
}

fn srgb_curve(v: f32) -> f32 {
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

fn stored(v: f32) -> u16 {
    (v * 65535.0 + 0.5) as u16
}

impl Color {
    pub fn needs_16_bits(&self) -> bool {
        *self == Self::ProPhoto
    }

    fn profile(&self) -> Result<ColorProfile, ExportError> {
        let mut profile = match self {
            Self::Srgb => ColorProfile::new_srgb(),
            Self::DisplayP3 => ColorProfile::new_display_p3(),
            Self::AdobeRgb => ColorProfile::new_adobe_rgb(),
            Self::ProPhoto => ColorProfile::new_pro_photo_rgb(),
            Self::Own(own) => {
                let broken = |_| ExportError::Color(tr("This is not a usable color profile").into());
                return ColorProfile::new_from_slice(&own.data).map_err(broken);
            }
        };
        if *self == Self::DisplayP3 {
            // The library notes the primaries of digital cinema there, which have another white.
            profile.cicp = None;
        }
        if *self == Self::AdobeRgb {
            // The name of the original profile is protected.
            let text =
                LocalizableString::new("en".into(), "US".into(), "Compatible with Adobe RGB (1998)".into());
            profile.description = Some(ProfileText::Localizable(vec![text]));
        }
        Ok(profile)
    }

    /// What is embedded into the file.
    pub(crate) fn icc(&self) -> Option<Vec<u8>> {
        match self {
            Self::Own(own) => Some(own.data.clone()),
            _ => self.profile().ok()?.encode().ok(),
        }
    }

    /// The developed picture in this color space. `None` for sRGB, which the pipeline writes itself.
    pub(crate) fn render(
        &self,
        prepared: &Prepared,
        edit: &EditState,
    ) -> Result<Option<Vec<[u16; 3]>>, ExportError> {
        if *self == Self::Srgb {
            return Ok(None);
        }
        let failed = || ExportError::Color(tr("This is not a usable color profile").into());
        let wide = match self {
            Self::Own(_) => &Self::ProPhoto,
            other => other,
        };
        let matrix = matrix(&wide.profile()?).ok_or_else(failed)?;
        let curve = |v: f32| match wide {
            Self::AdobeRgb => v.powf(1.0 / ADOBE_GAMMA),
            Self::ProPhoto => v.powf(1.0 / PROPHOTO_GAMMA),
            _ => srgb_curve(v),
        };
        let write = |p| mat_vec(&matrix, p).map(|v| stored(curve(v.clamp(0.0, 1.0))));
        let mut pixels = prepared.render_wide(edit, write).ok_or_else(failed)?;
        if let Self::Own(_) = self {
            let transform = transform(&self.profile()?).ok_or_else(failed)?;
            pixels.par_chunks_mut(1 << 14).try_for_each(|part| {
                let from = part.as_flattened().to_vec();
                transform.transform(&from, part.as_flattened_mut()).map_err(|_| failed())
            })?;
        }
        Ok(Some(pixels))
    }
}

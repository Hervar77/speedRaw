//! Finished pictures: converts every color space to the one of the pipeline.

use rd_i18n::tr;
use std::path::Path;

use image::DynamicImage;
use moxcms::{ColorProfile, DataColorSpace, Layout, RenderingIntent, TransformOptions};
use rayon::prelude::*;
use rd_core::{
    Mat3, Orientation, PhotoInfo, Pixels, REC2020_TO_XYZ, Rect, SRGB_TO_REC2020, ShotDetails, SourceImage,
    XYZ_TO_REC2020, XYZ_TO_SRGB, mat_inverse, mat_mul, mat_vec,
};

use crate::decode::{self, Color, Decoded};
use crate::{LoadError, metadata};

/// Linear Display P3 to XYZ (D65).
const P3_TO_XYZ: Mat3 = [
    [0.486_570_95, 0.265_667_7, 0.198_217_29],
    [0.228_974_56, 0.691_738_5, 0.079_286_91],
    [0.0, 0.045_113_38, 1.043_944_4],
];

/// White of a photo in an HDR picture, in cd/m².
const PAPER_WHITE: f32 = 203.0;

pub fn load(path: &Path) -> Result<SourceImage, LoadError> {
    let Decoded { width, height, pixels, color, orientation, exif } = decode::decode(path)?;
    let (pixels, space) = linear(pixels, &color);
    let (to_working, xyz_to_camera) = space.matrices();
    Ok(SourceImage {
        width,
        height,
        pixels: Pixels::Rgb(pixels),
        white_balance: [1.0; 3],
        to_working,
        xyz_to_camera,
        crop: Rect { x: 0, y: 0, width, height },
        orientation,
        needs_base_curve: false,
        info: exif.map(read_exif).unwrap_or_default(),
        fringes: Default::default(),
        noise: Default::default(),
    })
}

/// Picture for the preview in sRGB, correctly rotated.
pub fn preview(path: &Path) -> Result<DynamicImage, LoadError> {
    let Decoded { width, height, pixels, color, orientation, .. } = decode::decode(path)?;
    let data: Vec<u8> = if is_srgb(&color) {
        pixels.iter().flatten().map(|v| ((u32::from(*v) * 255 + 32767) / 65535) as u8).collect()
    } else {
        let (pixels, space) = linear(pixels, &color);
        let to_srgb = mat_mul(&rd_core::REC2020_TO_SRGB, &space.matrices().0);
        let encode = |p: &[f32; 3]| {
            mat_vec(&to_srgb, *p).map(|v| (srgb_encode(v.clamp(0.0, 1.0)) * 255.0 + 0.5) as u8)
        };
        pixels.par_iter().flat_map_iter(encode).collect()
    };
    let image = image::RgbImage::from_raw(width as u32, height as u32, data)
        .ok_or_else(|| LoadError::Format(tr("unexpected picture size").into()))?;
    let mut image = DynamicImage::ImageRgb8(image);
    // Mirroring refers to the source, so it comes before transposing.
    if orientation.flip_x {
        image = image.fliph();
    }
    if orientation.flip_y {
        image = image.flipv();
    }
    if orientation.transpose {
        image = image.rotate90().fliph();
    }
    Ok(image)
}

pub fn info(path: &Path) -> Result<PhotoInfo, LoadError> {
    Ok(decode::exif(path)?.map(read_exif).unwrap_or_default())
}

pub fn details(path: &Path) -> Result<ShotDetails, LoadError> {
    let (exif, xmp) = decode::metadata(path)?;
    let exif = metadata::Blocks::new(exif);
    // HEIC, AVIF and JPEG XL are already turned, for the others the orientation counts.
    let in_exif = matches!(crate::extension(path).as_str(), "jpg" | "jpeg" | "png" | "tif" | "tiff");
    let turned = in_exif && exif.orientation().is_some_and(|o| Orientation::from_exif(o).transpose);
    let size = decode::size(path).ok().map(|[w, h]| if turned { [h, w] } else { [w, h] });
    let orientation = exif.orientation().filter(|_| in_exif);
    Ok(ShotDetails { size, orientation, ..metadata::details(&exif, xmp) })
}

/// Color space of the linear values.
#[derive(Clone, Copy)]
enum Space {
    Srgb,
    P3,
    Rec2020,
}

impl Space {
    /// To Rec.2020, and from XYZ to this color space.
    fn matrices(self) -> (Mat3, Mat3) {
        match self {
            Self::Srgb => (SRGB_TO_REC2020, XYZ_TO_SRGB),
            Self::P3 => (
                mat_mul(&XYZ_TO_REC2020, &P3_TO_XYZ),
                mat_inverse(&P3_TO_XYZ).expect("constant matrix is invertible"),
            ),
            Self::Rec2020 => (mat_mul(&XYZ_TO_REC2020, &REC2020_TO_XYZ), XYZ_TO_REC2020),
        }
    }
}

/// Whether the values can count as sRGB without conversion.
fn is_srgb(color: &Color) -> bool {
    match color {
        Color::Cicp(primaries, transfer) => {
            !matches!(primaries, 9 | 11 | 12) && !matches!(transfer, 4 | 5 | 8 | 16 | 18)
        }
        Color::Icc(icc) => {
            let Some(profile) = rgb_profile(icc) else { return true };
            // There are countless versions of the sRGB profile. What matters is what it does.
            let mut from = Vec::new();
            for r in 0..4u16 {
                for g in 0..4u16 {
                    (0..4u16).for_each(|b| from.extend([r, g, b].map(|v| v * 21845)));
                }
            }
            let mut to = vec![0u16; from.len()];
            let done = profile
                .create_transform_16bit(Layout::Rgb, &ColorProfile::new_srgb(), Layout::Rgb, options())
                .and_then(|t| t.transform(&from, &mut to));
            done.is_err() || from.iter().zip(&to).all(|(a, b)| a.abs_diff(*b) < 500)
        }
    }
}

fn options() -> TransformOptions {
    TransformOptions {
        rendering_intent: RenderingIntent::RelativeColorimetric,
        // On Apple chips, integers cut off factors above 2, which large color spaces need.
        prefer_fixed_point: false,
        ..Default::default()
    }
}

fn rgb_profile(icc: &[u8]) -> Option<ColorProfile> {
    ColorProfile::new_from_slice(icc).ok().filter(|p| p.color_space == DataColorSpace::Rgb)
}

fn linear(pixels: Vec<[u16; 3]>, color: &Color) -> (Vec<[f32; 3]>, Space) {
    let apply = |pixels: &[[u16; 3]], curve: &dyn Fn(f32) -> f32| {
        let table: Vec<f32> = (0..=u16::MAX).map(|v| curve(f32::from(v) / 65535.0)).collect();
        pixels.par_iter().map(|p| p.map(|v| table[v as usize])).collect()
    };
    if is_srgb(color) {
        return (apply(&pixels, &srgb_decode), Space::Srgb);
    }
    match color {
        Color::Icc(icc) => {
            // Rec.2020 contains all common color spaces, with the sRGB curve 16 bits are
            // sufficient.
            let wide = rgb_profile(icc).and_then(|profile| {
                let srgb = ColorProfile::new_srgb();
                let mut target = ColorProfile::new_bt2020();
                (target.red_trc, target.green_trc) = (srgb.red_trc.clone(), srgb.green_trc.clone());
                (target.blue_trc, target.cicp) = (srgb.blue_trc.clone(), None);
                let transform =
                    profile.create_transform_16bit(Layout::Rgb, &target, Layout::Rgb, options()).ok()?;
                let mut out = vec![[0u16; 3]; pixels.len()];
                const ROWS: usize = 1 << 14;
                out.par_chunks_mut(ROWS)
                    .zip(pixels.par_chunks(ROWS))
                    .try_for_each(|(to, from)| {
                        transform.transform(from.as_flattened(), to.as_flattened_mut())
                    })
                    .ok()?;
                Some(out)
            });
            match wide {
                Some(wide) => (apply(&wide, &srgb_decode), Space::Rec2020),
                None => (apply(&pixels, &srgb_decode), Space::Srgb),
            }
        }
        Color::Cicp(primaries, transfer) => {
            let space = match primaries {
                9 => Space::Rec2020,
                11 | 12 => Space::P3,
                _ => Space::Srgb,
            };
            let curve: &dyn Fn(f32) -> f32 = match transfer {
                4 => &|v| v.powf(2.2),
                5 => &|v| v.powf(2.8),
                8 => &|v| v,
                16 => &|v| compress(pq_decode(v) / PAPER_WHITE),
                // Paper white is at 75 % of the signal for HLG.
                18 => &|v| compress(hlg_decode(v) / hlg_decode(0.75)),
                _ => &srgb_decode,
            };
            (apply(&pixels, curve), space)
        }
    }
}

fn srgb_decode(v: f32) -> f32 {
    if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
}

fn srgb_encode(v: f32) -> f32 {
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

/// Luminance in cd/m².
fn pq_decode(v: f32) -> f32 {
    let p = v.max(0.0).powf(1.0 / 78.843_75);
    10_000.0 * ((p - 0.835_937_5).max(0.0) / (18.851_562 - 18.687_5 * p)).powf(1.0 / 0.159_301_76)
}

fn hlg_decode(v: f32) -> f32 {
    if v <= 0.5 { v * v / 3.0 } else { (((v - 0.559_910_7) / 0.178_832_77).exp() + 0.284_668_92) / 12.0 }
}

/// Gently brings light above paper white into the range up to 1, below it stays almost the same.
fn compress(v: f32) -> f32 {
    const KNEE: f32 = 0.6;
    if v <= KNEE {
        return v;
    }
    let room = 1.0 - KNEE;
    KNEE + room * (1.0 - (-(v - KNEE) / room).exp())
}

/// Unreadable EXIF is not an error, the picture itself is still usable.
fn read_exif(data: Vec<u8>) -> PhotoInfo {
    let Ok(exif) = exif::Reader::new().read_raw(data) else { return PhotoInfo::default() };
    let field = |tag| exif.get_field(tag, exif::In::PRIMARY).map(|f| &f.value);
    let text = |tag| match field(tag)? {
        exif::Value::Ascii(parts) => {
            let text = String::from_utf8_lossy(parts.first()?);
            let text = text.trim_matches([' ', '\0']);
            (!text.is_empty()).then(|| text.to_owned())
        }
        _ => None,
    };
    let number = |tag| match field(tag)? {
        exif::Value::Rational(v) => Some(v.first()?.to_f64() as f32).filter(|v| v.is_finite() && *v > 0.0),
        _ => None,
    };
    let model = text(exif::Tag::Model).unwrap_or_default();
    PhotoInfo {
        make: text(exif::Tag::Make).unwrap_or_default(),
        exif_model: model.clone(),
        model,
        taken: text(exif::Tag::DateTimeOriginal),
        lens: text(exif::Tag::LensModel),
        iso: field(exif::Tag::PhotographicSensitivity).and_then(|v| v.get_uint(0)),
        shutter_seconds: number(exif::Tag::ExposureTime),
        aperture: number(exif::Tag::FNumber),
        focal_length: number(exif::Tag::FocalLength),
    }
}

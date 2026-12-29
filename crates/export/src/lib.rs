//! Writes developed pictures as JPEG or TIFF, always in sRGB with a color profile.

mod exif;

use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use image::codecs::{jpeg::JpegEncoder, tiff::TiffEncoder};
use image::{ExtendedColorType, ImageEncoder};
use lrc_core::{EditState, SourceImage};
use lrc_pipeline::{Engine, PipelineError};

const SOFTWARE: &str = lrc_core::APP_NAME;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Quality 1 to 100.
    Jpeg { quality: u8 },
    /// 16 bits per channel, uncompressed.
    Tiff,
    /// The original sensor data in another container. Sliders have no effect on it.
    Dng,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Jpeg { .. } => "jpg",
            Self::Tiff => "tif",
            Self::Dng => "dng",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Options {
    pub format: Format,
    /// Longest edge in pixels, `None` for full size.
    pub max_edge: Option<u32>,
}

#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    #[error("{}", lrc_i18n::tr!("{0} already exists", .0.display()))]
    Exists(PathBuf),
    #[error("{}", lrc_i18n::tr!("Target cannot be written: {0}", .0))]
    Io(#[from] io::Error),
    #[error(transparent)]
    Load(#[from] lrc_raw::LoadError),
    #[error(transparent)]
    Pipeline(#[from] PipelineError),
    #[error("{}", lrc_i18n::tr!("Picture cannot be encoded: {0}", .0))]
    Encode(#[from] image::ImageError),
}

/// Size of the written picture and whether the GPU computed it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Written {
    pub size: [u32; 2],
    pub on_gpu: bool,
}

/// Free file name in the target folder: `name.jpg`, otherwise `name-2.jpg` and so on.
pub fn free_path(folder: &Path, photo: &Path, format: Format) -> PathBuf {
    let stem = photo.file_stem().unwrap_or_default().to_string_lossy();
    let extension = format.extension();
    (1..)
        .map(|i| match i {
            1 => folder.join(format!("{stem}.{extension}")),
            i => folder.join(format!("{stem}-{i}.{extension}")),
        })
        .find(|p| !p.exists())
        .expect("there is always a free name")
}

/// Converts a raw photo to DNG and verifies the result. Existing files are kept.
pub fn export_dng(photo: &Path, target: &Path) -> Result<(), ExportError> {
    if target.exists() {
        return Err(ExportError::Exists(target.to_owned()));
    }
    let folder = target.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let file = temporary(folder)?;
    lrc_raw::convert_to_dng(photo, file.path())?;
    persist(file, target, false)
}

/// Appears under its real name only once it is complete.
fn temporary(folder: &Path) -> io::Result<tempfile::NamedTempFile> {
    let mut builder = tempfile::Builder::new();
    builder.prefix(".export-").suffix(".tmp");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o666));
    }
    builder.tempfile_in(folder)
}

fn persist(file: tempfile::NamedTempFile, target: &Path, overwrite: bool) -> Result<(), ExportError> {
    if overwrite {
        file.persist(target).map_err(|e| e.error)?;
        return Ok(());
    }
    file.persist_noclobber(target).map_err(|e| match e.error.kind() {
        io::ErrorKind::AlreadyExists => ExportError::Exists(target.to_owned()),
        _ => e.error.into(),
    })?;
    Ok(())
}

/// Develops at full quality. The target file only appears once it is complete.
pub fn export(
    engine: &Engine,
    image: &SourceImage,
    edit: &EditState,
    options: &Options,
    target: &Path,
    overwrite: bool,
) -> Result<Written, ExportError> {
    if target.exists() && !overwrite {
        return Err(ExportError::Exists(target.to_owned()));
    }
    let geometry = lrc_lens::geometry(image, edit);
    // The CPU computes 16 bits, the GPU only delivers 8.
    let cpu = Engine::cpu();
    let engine = if options.format == Format::Tiff { &cpu } else { engine };
    let prepared = engine.prepare(image, &geometry, &edit.spots, options.max_edge)?;
    let size @ [width, height] = prepared.size();
    let profile = moxcms::ColorProfile::new_srgb().encode().ok();

    let folder = target.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut file = temporary(folder)?;
    {
        let mut writer = BufWriter::new(file.as_file_mut());
        match (options.format, prepared.render_rgb16(edit)) {
            (Format::Tiff, Some(pixels)) => {
                let mut encoder = TiffEncoder::new(&mut writer);
                if let Some(profile) = profile {
                    let _ = encoder.set_icc_profile(profile);
                }
                let bytes: Vec<u8> = pixels.as_flattened().iter().flat_map(|v| v.to_ne_bytes()).collect();
                encoder.write_image(&bytes, width, height, ExtendedColorType::Rgb16)?;
            }
            (format, _) => {
                let quality = if let Format::Jpeg { quality } = format { quality } else { 100 };
                let pixels = prepared.render(edit)?;
                // JPEG has no transparency.
                let rgb: Vec<u8> =
                    pixels.data.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
                let mut encoder = JpegEncoder::new_with_quality(&mut writer, quality.clamp(1, 100));
                if let Some(profile) = profile {
                    let _ = encoder.set_icc_profile(profile);
                }
                let _ = encoder.set_exif_metadata(exif::build(&image.info, SOFTWARE));
                encoder.write_image(&rgb, width, height, ExtendedColorType::Rgb8)?;
            }
        }
        writer.flush()?;
    }
    persist(file, target, overwrite)?;
    Ok(Written { size, on_gpu: prepared.is_gpu() })
}

#[cfg(test)]
#[path = "../../raw/tests/support/mod.rs"]
mod support;

#[cfg(test)]
mod tests {
    use image::{ImageDecoder, ImageReader};
    use lrc_core::{CropEdit, CropRect};

    use super::*;

    #[test]
    fn writes_jpeg_and_tiff_with_profile() {
        let dir = tempfile::tempdir().unwrap();
        let raw = dir.path().join("a.dng");
        std::fs::write(&raw, support::dng(600, 400, 6, |x, _| [x as f32 / 600.0 * 0.5; 3])).unwrap();
        let mut image = lrc_raw::load(&raw).unwrap();
        image.info.iso = Some(800);
        image.info.taken = Some("2026:12:28 20:15:00".into());
        let edit = EditState {
            crop: CropEdit {
                rect: Some(CropRect { cx: 0.5, cy: 0.5, width: 0.5, height: 0.5 }),
                ..Default::default()
            },
            ..Default::default()
        };
        let engine = Engine::cpu();
        for (format, max_edge, size) in
            [(Format::Jpeg { quality: 90 }, Some(150), [100, 150]), (Format::Tiff, None, [200, 300])]
        {
            let target = free_path(dir.path(), &raw, format);
            let options = Options { format, max_edge };
            let written = export(&engine, &image, &edit, &options, &target, false).unwrap();
            assert_eq!(written.size, size);
            assert!(matches!(
                export(&engine, &image, &edit, &options, &target, false),
                Err(ExportError::Exists(_))
            ));
            export(&engine, &image, &edit, &options, &target, true).unwrap();

            let mut decoder = ImageReader::open(&target).unwrap().into_decoder().unwrap();
            assert_eq!(decoder.dimensions(), (size[0], size[1]));
            assert!(decoder.icc_profile().unwrap().is_some_and(|p| p.len() > 100));
            if format == Format::Tiff {
                assert_eq!(decoder.color_type(), image::ColorType::Rgb16);
            } else {
                let exif = decoder.exif_metadata().unwrap().unwrap();
                assert!(exif.starts_with(b"II*\0"));
                for text in ["Synthetic 1", "2026:12:28 20:15:00"] {
                    assert!(exif.windows(text.len()).any(|w| w == text.as_bytes()), "{text}");
                }
                assert_eq!(decoder.orientation().unwrap(), image::metadata::Orientation::NoTransforms);
            }
        }
        assert_eq!(free_path(dir.path(), &raw, Format::Tiff), dir.path().join("a-2.tif"));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 3, "no leftovers");
    }
}

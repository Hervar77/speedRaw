//! Writes developed pictures as JPEG, PNG or TIFF, always in sRGB with a color profile.

mod align;
mod exif;
pub mod focus;
pub mod hdr;
pub mod panorama;

use std::io::{self, BufWriter, Write};
use std::path::{Path, PathBuf};

use image::codecs::{jpeg::JpegEncoder, png::PngEncoder, tiff::TiffEncoder};
use image::{ExtendedColorType, ImageEncoder};
use rd_core::{EditState, Mask, Motif, Shape, SourceImage};
use rd_pipeline::{Engine, PipelineError};

const SOFTWARE: &str = rd_core::APP_NAME;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Quality 1 to 100.
    Jpeg { quality: u8 },
    /// 8 bits per channel without loss. `cut_out` leaves only what the mask of the subject shows, the
    /// rest is transparent.
    Png { cut_out: bool },
    /// 16 bits per channel, uncompressed.
    Tiff,
    /// The original sensor data in another container. Sliders have no effect on it.
    Dng,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Jpeg { .. } => "jpg",
            Self::Png { .. } => "png",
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
    #[error("{}", rd_i18n::tr!("{0} already exists", .0.display()))]
    Exists(PathBuf),
    #[error("{}", rd_i18n::tr!("Target cannot be written: {0}", .0))]
    Io(#[from] io::Error),
    #[error("{}", rd_i18n::tr("The photo has no mask for the subject. Create one under “Masks” first."))]
    NoSubject,
    #[error("{0}")]
    Merge(String),
    #[error(transparent)]
    Load(#[from] rd_raw::LoadError),
    #[error(transparent)]
    Pipeline(#[from] PipelineError),
    #[error("{}", rd_i18n::tr!("Picture cannot be encoded: {0}", .0))]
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
    rd_raw::convert_to_dng(photo, file.path())?;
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

fn rgb(rgba: &[u8]) -> Vec<u8> {
    rgba.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect()
}

/// Soft edges still contain the color of the old background and would shine on a new one. They get
/// the color of the subject next to them, the more transparent, the more.
fn clean_edges(rgba: &mut [u8], width: usize) {
    let pixels = rgba.as_chunks_mut::<4>().0;
    let height = pixels.len() / width.max(1);
    let cell = (width.max(height) / 350).max(2);
    let (columns, rows) = (width.div_ceil(cell), height.div_ceil(cell));
    // Sum of the colors that certainly belong to the subject, and how many there are.
    let mut cells = vec![[0.0f32; 4]; columns * rows];
    for (i, p) in pixels.iter().enumerate().filter(|(_, p)| p[3] >= 250) {
        let sum = &mut cells[i / width / cell * columns + i % width / cell];
        for c in 0..3 {
            sum[c] += f32::from(p[c]);
        }
        sum[3] += 1.0;
    }
    for (i, p) in pixels.iter_mut().enumerate().filter(|(_, p)| (1..250).contains(&p[3])) {
        // Neighboring cells by distance, so that no steps appear.
        let at = [i % width, i / width].map(|v| (v as f32 + 0.5) / cell as f32 - 0.5);
        let mut sum = [0.0f32; 4];
        for y in (at[1].floor() as i32 - 1).max(0)..=(at[1].floor() as i32 + 2).min(rows as i32 - 1) {
            for x in (at[0].floor() as i32 - 1).max(0)..=(at[0].floor() as i32 + 2).min(columns as i32 - 1) {
                let near = |a: f32, b: i32| (1.0 - (a - b as f32).abs() / 2.0).max(0.0);
                let weight = near(at[0], x) * near(at[1], y);
                let from = cells[y as usize * columns + x as usize];
                (0..4).for_each(|c| sum[c] += from[c] * weight);
            }
        }
        if sum[3] > 0.0 {
            // Fades out where the subject is almost out of reach.
            let reach = (sum[3] / (cell * cell) as f32 * 4.0).min(1.0);
            let own = 1.0 - (1.0 - f32::from(p[3]) / 255.0) * reach;
            for c in 0..3 {
                p[c] = (f32::from(p[c]) * own + sum[c] / sum[3] * (1.0 - own) + 0.5) as u8;
            }
        }
    }
}

/// Mask that shows what should remain when a photo is cut out: the first one with a subject or an
/// object that was found automatically. A mask for the background is the same the other way round.
pub fn subject(edit: &EditState) -> Option<Mask> {
    let found = |shape: &Shape| matches!(shape, Shape::Picture { of: Motif::Subject | Motif::Object, .. });
    let mut mask = edit.masks.iter().find(|m| m.parts.iter().any(|p| found(&p.shape)))?.clone();
    if mask.parts[0].inverted && found(&mask.parts[0].shape) {
        mask.inverted = !mask.inverted;
    }
    Some(mask)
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
    let subject = match options.format {
        Format::Png { cut_out: true } => Some(subject(edit).ok_or(ExportError::NoSubject)?),
        _ => None,
    };
    let geometry = rd_lens::geometry(image, edit);
    // The CPU computes 16 bits, the GPU only delivers 8. Transparency is only available there too.
    let cpu = Engine::cpu();
    let engine = if options.format == Format::Tiff || subject.is_some() { &cpu } else { engine };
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
            (Format::Png { .. }, _) => {
                let mut pixels = prepared.render(edit)?;
                let mut encoder = PngEncoder::new(&mut writer);
                if let Some(profile) = profile {
                    let _ = encoder.set_icc_profile(profile);
                }
                let _ = encoder.set_exif_metadata(exif::build(&image.info, SOFTWARE));
                if let Some(opacity) = subject.and_then(|mask| prepared.opacity(&mask)) {
                    let alphas = pixels.data.as_chunks_mut::<4>().0.iter_mut().zip(opacity);
                    alphas.for_each(|(p, alpha)| p[3] = alpha);
                    clean_edges(&mut pixels.data, width as usize);
                    encoder.write_image(&pixels.data, width, height, ExtendedColorType::Rgba8)?;
                } else {
                    let rgb = rgb(&pixels.data);
                    encoder.write_image(&rgb, width, height, ExtendedColorType::Rgb8)?;
                }
            }
            (format, _) => {
                let quality = if let Format::Jpeg { quality } = format { quality } else { 100 };
                let pixels = prepared.render(edit)?;
                let rgb = rgb(&pixels.data);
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
    use rd_core::{CropEdit, CropRect};

    use super::*;

    #[test]
    fn writes_jpeg_and_tiff_with_profile() {
        let dir = tempfile::tempdir().unwrap();
        let raw = dir.path().join("a.dng");
        std::fs::write(&raw, support::dng(600, 400, 6, |x, _| [x as f32 / 600.0 * 0.5; 3])).unwrap();
        let mut image = rd_raw::load(&raw).unwrap();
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

    #[test]
    fn subjects_are_cut_out() {
        use base64::Engine as _;
        use rd_core::{MaskPart, MaskPicture};
        let dir = tempfile::tempdir().unwrap();
        let photo = dir.path().join("a.png");
        image::RgbImage::from_pixel(80, 60, image::Rgb([200, 40, 40])).save(&photo).unwrap();
        let source = rd_raw::load(&photo).unwrap();
        // The left half.
        let mut file = std::io::Cursor::new(Vec::new());
        let half = image::GrayImage::from_fn(80, 60, |x, _| image::Luma([if x < 40 { 255 } else { 0 }]));
        half.write_to(&mut file, image::ImageFormat::Png).unwrap();
        let text = base64::engine::general_purpose::STANDARD.encode(file.into_inner());
        let shape = Shape::Picture { of: Motif::Subject, mask: MaskPicture(text.into()) };
        let options = Options { format: Format::Png { cut_out: true }, max_edge: None };
        let write = |edit: &EditState, name: &str| {
            export(&Engine::cpu(), &source, edit, &options, &dir.path().join(name), false)
        };
        assert!(matches!(write(&EditState::default(), "x.png"), Err(ExportError::NoSubject)));
        // Neither turning it off nor a mask for the background changes what the subject is.
        for (name, background) in [("b.png", false), ("c.png", true)] {
            let part = MaskPart { combine: Default::default(), inverted: background, shape: shape.clone() };
            let mask = Mask { parts: vec![part], enabled: false, ..Default::default() };
            write(&EditState { masks: vec![mask], ..Default::default() }, name).unwrap();
            let found = image::open(dir.path().join(name)).unwrap().into_rgba8();
            assert_eq!((found.get_pixel(10, 30)[3], found.get_pixel(70, 30)[3]), (255, 0), "{name}");
            assert!(found.get_pixel(10, 30)[0] > 180);
        }
        let plain = Options { format: Format::Png { cut_out: false }, max_edge: Some(40) };
        export(&Engine::cpu(), &source, &EditState::default(), &plain, &dir.path().join("d.png"), false)
            .unwrap();
        assert_eq!(image::open(dir.path().join("d.png")).unwrap().color(), image::ColorType::Rgb8);
    }

    #[test]
    fn edges_lose_the_old_background() {
        // Red subject, blue background, a half transparent column in between.
        let mut data = Vec::new();
        for _ in 0..20 {
            for x in 0..30 {
                data.extend(match x {
                    0..15 => [200, 0, 0, 255],
                    15 => [100, 0, 100, 128],
                    _ => [0, 0, 200, 0],
                });
            }
        }
        clean_edges(&mut data, 30);
        let pixel = |x: usize| <[u8; 4]>::try_from(&data[(10 * 30 + x) * 4..][..4]).unwrap();
        assert_eq!(pixel(5), [200, 0, 0, 255]);
        assert!(pixel(15)[0] > 140 && pixel(15)[2] < 60 && pixel(15)[3] == 128, "{:?}", pixel(15));
        assert_eq!(pixel(25), [0, 0, 200, 0]);
    }
}

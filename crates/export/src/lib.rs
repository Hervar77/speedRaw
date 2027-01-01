//! Writes developed pictures as JPEG, PNG or TIFF, with a color profile.

mod align;
mod color;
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

pub use color::{Color, Intent, OwnProfile, installed_print_profiles};

const SOFTWARE: &str = rd_core::APP_NAME;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Format {
    /// Quality 1 to 100.
    Jpeg { quality: u8 },
    /// 8 bits per channel without loss, 16 for ProPhoto RGB. `cut_out` leaves only what the mask of the subject shows, the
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

#[derive(Debug, Clone, PartialEq)]
pub struct Options {
    pub format: Format,
    /// Has no effect on DNG.
    pub color: Color,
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
    #[error("{0}")]
    Color(String),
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
/// Values go from 0 to 255.
fn clean_edges(pixels: &mut [[f32; 4]], width: usize) {
    let height = pixels.len() / width.max(1);
    let cell = (width.max(height) / 350).max(2);
    let (columns, rows) = (width.div_ceil(cell), height.div_ceil(cell));
    // Sum of the colors that certainly belong to the subject, and how many there are.
    let mut cells = vec![[0.0f32; 4]; columns * rows];
    for (i, p) in pixels.iter().enumerate().filter(|(_, p)| p[3] >= 250.0) {
        let sum = &mut cells[i / width / cell * columns + i % width / cell];
        for c in 0..3 {
            sum[c] += p[c];
        }
        sum[3] += 1.0;
    }
    for (i, p) in pixels.iter_mut().enumerate().filter(|(_, p)| (1.0..250.0).contains(&p[3])) {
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
            let own = 1.0 - (1.0 - p[3] / 255.0) * reach;
            for c in 0..3 {
                p[c] = p[c] * own + sum[c] / sum[3] * (1.0 - own);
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
    // The CPU computes 16 bits and colors outside of sRGB, the GPU only delivers 8 bits. Transparency
    // is only available there too.
    let cpu = Engine::cpu();
    let wide = options.color != Color::Srgb;
    let engine = if options.format == Format::Tiff || subject.is_some() || wide { &cpu } else { engine };
    let prepared = engine.prepare(image, &geometry, &edit.spots, options.max_edge)?;
    let size @ [width, height] = prepared.size();
    let profile = options.color.icc();
    let exif = exif::build(&image.info, SOFTWARE, !wide);
    let wide = options.color.render(&prepared, edit)?;
    // Three channels with 8 bits.
    let small = |wide: Option<Vec<[u16; 3]>>| -> Result<Vec<u8>, ExportError> {
        Ok(match wide {
            Some(pixels) => {
                pixels.as_flattened().iter().map(|v| ((u32::from(*v) + 128) / 257) as u8).collect()
            }
            None => rgb(&prepared.render(edit)?.data),
        })
    };
    let bytes = |pixels: &[u16]| pixels.iter().flat_map(|v| v.to_ne_bytes()).collect::<Vec<u8>>();

    let folder = target.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let mut file = temporary(folder)?;
    {
        let mut writer = BufWriter::new(file.as_file_mut());
        match options.format {
            Format::Tiff => {
                let mut encoder = TiffEncoder::new(&mut writer);
                if let Some(profile) = profile {
                    let _ = encoder.set_icc_profile(profile);
                }
                let pixels = wide.or_else(|| prepared.render_rgb16(edit)).unwrap_or_default();
                encoder.write_image(
                    &bytes(pixels.as_flattened()),
                    width,
                    height,
                    ExtendedColorType::Rgb16,
                )?;
            }
            Format::Png { .. } => {
                let mut encoder = PngEncoder::new(&mut writer);
                if let Some(profile) = profile {
                    let _ = encoder.set_icc_profile(profile);
                }
                let _ = encoder.set_exif_metadata(exif);
                let deep = options.color.needs_16_bits();
                if let Some(opacity) = subject.and_then(|mask| prepared.opacity(&mask)) {
                    let pixels = match wide {
                        Some(pixels) => pixels,
                        None => prepared.render_rgb16(edit).unwrap_or_default(),
                    };
                    let all = pixels.iter().zip(opacity);
                    let mut pixels: Vec<[f32; 4]> = all
                        .map(|(p, a)| {
                            let [r, g, b] = p.map(|v| f32::from(v) / 257.0);
                            [r, g, b, f32::from(a)]
                        })
                        .collect();
                    clean_edges(&mut pixels, width as usize);
                    let values = pixels.as_flattened().iter();
                    if deep {
                        let values: Vec<u16> = values.map(|v| (v * 257.0 + 0.5) as u16).collect();
                        encoder.write_image(&bytes(&values), width, height, ExtendedColorType::Rgba16)?;
                    } else {
                        let values: Vec<u8> = values.map(|v| (v + 0.5) as u8).collect();
                        encoder.write_image(&values, width, height, ExtendedColorType::Rgba8)?;
                    }
                } else if let Some(pixels) = wide.as_ref().filter(|_| deep) {
                    encoder.write_image(
                        &bytes(pixels.as_flattened()),
                        width,
                        height,
                        ExtendedColorType::Rgb16,
                    )?;
                } else {
                    encoder.write_image(&small(wide)?, width, height, ExtendedColorType::Rgb8)?;
                }
            }
            format => {
                let quality = if let Format::Jpeg { quality } = format { quality } else { 100 };
                let mut encoder = JpegEncoder::new_with_quality(&mut writer, quality.clamp(1, 100));
                if let Some(profile) = profile {
                    let _ = encoder.set_icc_profile(profile);
                }
                let _ = encoder.set_exif_metadata(exif);
                encoder.write_image(&small(wide)?, width, height, ExtendedColorType::Rgb8)?;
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
    use moxcms::{ColorProfile, Layout};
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
            let options = Options { format, color: Color::Srgb, max_edge };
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
        let options = Options { format: Format::Png { cut_out: true }, color: Color::Srgb, max_edge: None };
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
        let plain =
            Options { format: Format::Png { cut_out: false }, color: Color::Srgb, max_edge: Some(40) };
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
                data.push(match x {
                    0..15 => [200.0, 0.0, 0.0, 255.0],
                    15 => [100.0, 0.0, 100.0, 128.0],
                    _ => [0.0, 0.0, 200.0, 0.0],
                });
            }
        }
        clean_edges(&mut data, 30);
        let pixel = |x: usize| data[10 * 30 + x].map(|v: f32| (v + 0.5) as u8);
        assert_eq!(pixel(5), [200, 0, 0, 255]);
        assert!(pixel(15)[0] > 140 && pixel(15)[2] < 60 && pixel(15)[3] == 128, "{:?}", pixel(15));
        assert_eq!(pixel(25), [0, 0, 200, 0]);
    }

    fn pixels(path: &Path) -> (ColorProfile, Vec<[u16; 3]>) {
        let mut decoder = ImageReader::open(path).unwrap().into_decoder().unwrap();
        let profile = ColorProfile::new_from_slice(&decoder.icc_profile().unwrap().unwrap()).unwrap();
        let image = image::DynamicImage::from_decoder(decoder).unwrap().into_rgb16();
        (profile, image.pixels().map(|p| p.0).collect())
    }

    /// The same colors in every color space, except for those sRGB does not have.
    #[test]
    fn color_spaces_keep_the_colors() {
        let dir = tempfile::tempdir().unwrap();
        let raw = dir.path().join("a.dng");
        // Pale on the left, strong on the right.
        let scene = |x: u32, y: u32| {
            let hue = y as f32 / 120.0 * std::f32::consts::TAU;
            let strength = x as f32 / 160.0 * 0.28;
            [0.0, 2.1, 4.2].map(|shift| 0.3 + strength * (hue + shift).cos())
        };
        std::fs::write(&raw, support::dng(160, 120, 1, scene)).unwrap();
        let image = rd_raw::load(&raw).unwrap();
        let own = dir.path().join("Own paper.icc");
        std::fs::write(&own, ColorProfile::new_bt2020().encode().unwrap()).unwrap();
        let own = OwnProfile::for_export(&own).unwrap();
        assert_eq!(own.name, "Rec.2020");
        let edit = EditState { saturation: 60.0, ..Default::default() };
        let write = |color: Color, format: Format, name: &str| {
            let target = dir.path().join(name);
            let options = Options { format, color, max_edge: None };
            export(&Engine::cpu(), &image, &edit, &options, &target, true).unwrap();
            target
        };
        let (_, srgb) = pixels(&write(Color::Srgb, Format::Tiff, "srgb.tif"));
        for (i, color) in
            [Color::DisplayP3, Color::AdobeRgb, Color::ProPhoto, Color::Own(own.into(), Intent::Relative)]
                .into_iter()
                .enumerate()
        {
            let (profile, wide) = pixels(&write(color.clone(), Format::Tiff, &format!("{i}.tif")));
            // Back to sRGB with the library, which knows nothing of the computation here.
            let back = profile
                .create_transform_16bit(
                    Layout::Rgb,
                    &ColorProfile::new_srgb(),
                    Layout::Rgb,
                    Default::default(),
                )
                .unwrap();
            let mut seen = vec![0u16; wide.len() * 3];
            back.transform(wide.as_flattened(), &mut seen).unwrap();
            let (mut inside, mut outside) = (0, 0);
            for (want, seen) in srgb.iter().zip(seen.as_chunks::<3>().0) {
                if want.iter().all(|v| (2000..63000).contains(v)) {
                    inside += 1;
                    let worst = (0..3).map(|c| want[c].abs_diff(seen[c])).max().unwrap();
                    assert!(worst < 300, "{color:?}: {seen:?} instead of {want:?}");
                } else {
                    outside += 1;
                }
            }
            assert!(inside > 4000 && outside > 1000, "{inside} {outside}");
            // What sRGB cuts off is still different here.
            let cut = |p: &&([u16; 3], [u16; 3])| p.0.contains(&0);
            let pairs: Vec<([u16; 3], [u16; 3])> = srgb.iter().copied().zip(wide.iter().copied()).collect();
            let left = pairs.iter().filter(cut).filter(|p| !p.1.contains(&0)).count();
            let all = pairs.iter().filter(cut).count();
            assert!(left > 1000, "{color:?}: {left} of {all}");
        }

        // White and gray stay neutral, and the file says that it is not sRGB.
        let jpeg = write(Color::AdobeRgb, Format::Jpeg { quality: 95 }, "a.jpg");
        let bytes = std::fs::read(&jpeg).unwrap();
        let has = |text: &[u8]| bytes.windows(text.len()).any(|w| w == text);
        assert!(has(&[0x01, 0xA0, 3, 0, 1, 0, 0, 0, 0xFF, 0xFF]));
        let (profile, _) = pixels(&jpeg);
        assert!(format!("{:?}", profile.description).contains("Compatible with Adobe RGB (1998)"));
        let png = write(Color::ProPhoto, Format::Png { cut_out: false }, "a.png");
        assert_eq!(image::open(&png).unwrap().color(), image::ColorType::Rgb16);
        let png = write(Color::DisplayP3, Format::Png { cut_out: false }, "a.png");
        assert_eq!(image::open(&png).unwrap().color(), image::ColorType::Rgb8);
    }

    #[test]
    fn unsuitable_profiles_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("a.icc");
        std::fs::write(&file, ColorProfile::new_gray_with_gamma(2.2).encode().unwrap()).unwrap();
        assert!(OwnProfile::load(&file).is_err());
        std::fs::write(&file, b"not a profile").unwrap();
        assert!(OwnProfile::load(&file).is_err());
        assert!(OwnProfile::load(&dir.path().join("missing.icc")).is_err());
    }
}

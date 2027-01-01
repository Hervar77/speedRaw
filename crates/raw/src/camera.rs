use rd_i18n::tr;
use std::io::Read;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::Path;

use image::DynamicImage;
use rawler::RawImage;
use rawler::decoders::{Decoder, Orientation as RawOrientation, RawDecodeParams, RawMetadata, WellKnownIFD};
use rawler::formats::tiff::Value;
use rawler::imgop::xyz::Illuminant;
use rawler::rawimage::RawPhotometricInterpretation;
use rawler::rawsource::RawSource;
use rawler::tags::{DngTag, TiffCommonTag};
use rayon::prelude::*;
use rd_core::{
    Cfa, Mat3, Orientation, PhotoInfo, Pixels, REC2020_TO_XYZ, Rect, ShotDetails, SourceImage, XYZ_TO_SRGB,
    mat_inverse, mat_mul,
};

use crate::{LoadError, metadata, opcodes};

/// Baseline exposure in stops for cameras whose raw files are darker than their JPEGs. Determined
/// by comparison with the embedded JPEGs, relative to our base curve.
const BASELINE_EXPOSURE: &[(&str, &str, f32)] = &[
    ("Canon", "EOS 70D", 0.45),
    ("Canon", "EOS R6 Mark II", 0.3),
    ("Panasonic", "DC-GH5", 0.8),
    ("Sony", "DSC-RX100M7A", 0.0),
    ("Sony", "ILCE-6300", 0.6),
    ("Sony", "ILCE-6500", 0.5),
    ("Sony", "ILCE-7M4", 0.6),
];
/// For cameras without their own entry: the middle of the values measured so far.
const DEFAULT_BASELINE_EXPOSURE: f32 = 0.45;

struct Decoded {
    raw: RawImage,
    metadata: Option<RawMetadata>,
    /// Value from DNG files.
    baseline_exposure: Option<f32>,
    /// See [`opcodes`], only in DNG files.
    opcodes: Option<Vec<u8>>,
}

/// More than any camera delivers, medium format in linear RGB included.
const MAX_SAMPLES: usize = 1_000_000_000;

pub fn load(path: &Path) -> Result<SourceImage, LoadError> {
    // rawler panics for some unknown formats instead of returning an error.
    let decoded = catch_quietly(|| decode(path))
        .map_err(|_| LoadError::Raw(tr("Decoder crashed").into()))?
        .map_err(|e| LoadError::Raw(e.to_string()))?;
    convert(decoded)
}

fn check_size(decoder: &dyn Decoder) -> rawler::Result<()> {
    // rawler believes any size a damaged file claims, and failing to allocate ends the process.
    if let Some(ifd) = decoder.ifd(WellKnownIFD::Raw)? {
        let value = |tag| ifd.get_entry(tag).map_or(1, |e| e.force_usize(0).max(1));
        let area = |tags: [TiffCommonTag; 2]| value(tags[0]).saturating_mul(value(tags[1]));
        let samples = value(TiffCommonTag::SamplesPerPixel);
        let image = area([TiffCommonTag::ImageWidth, TiffCommonTag::ImageLength]).saturating_mul(samples);
        let tile = area([TiffCommonTag::TileWidth, TiffCommonTag::TileLength]).saturating_mul(samples);
        if image.max(tile) > MAX_SAMPLES {
            return Err(rawler::RawlerError::DecoderFailed(tr("implausible image size").into()));
        }
    }
    Ok(())
}

fn decode(path: &Path) -> rawler::Result<Decoded> {
    let source = RawSource::new(path)?;
    let decoder = rawler::get_decoder(&source)?;
    let params = RawDecodeParams::default();
    check_size(&*decoder)?;
    let raw = decoder.raw_image(&source, &params, false)?;
    let baseline_exposure = decoder
        .ifd(WellKnownIFD::VirtualDngRootTags)?
        .and_then(|ifd| ifd.get_entry(DngTag::BaselineExposure).map(|e| e.force_f32(0)))
        .filter(|ev| ev.is_finite() && ev.abs() <= 5.0);
    let opcodes =
        match decoder.ifd(WellKnownIFD::Raw)?.as_ref().and_then(|i| i.get_entry(DngTag::OpcodeList2)) {
            Some(entry) => match &entry.value {
                Value::Undefined(data) | Value::Byte(data) => Some(data.clone()),
                _ => None,
            },
            None => None,
        };
    // The picture can be developed even without capture data.
    let metadata = decoder.raw_metadata(&source, &params).ok();
    Ok(Decoded { raw, metadata, baseline_exposure, opcodes })
}

fn unsupported<T>(what: &str) -> Result<T, LoadError> {
    Err(LoadError::Raw(what.into()))
}

fn convert(decoded: Decoded) -> Result<SourceImage, LoadError> {
    let Decoded { raw, metadata, baseline_exposure, opcodes } = decoded;
    let metadata = metadata.as_ref();
    if raw.fuji_rotation_width.is_some() {
        return unsupported(tr("rotated Fuji sensors (Super CCD) are not supported yet"));
    }
    let (width, height, cpp) = (raw.width, raw.height, raw.cpp);
    if raw.data.as_f32().len() != width * height * cpp {
        return unsupported(tr("unexpected amount of data"));
    }

    let full = Rect { x: 0, y: 0, width, height };
    let to_rect = |r: rawler::imgop::Rect| Rect { x: r.p.x, y: r.p.y, width: r.d.w, height: r.d.h };
    let active = raw.active_area.map_or(full, to_rect);
    let crop = raw.crop_area.map_or(active, to_rect);
    if active.x + active.width > width || active.y + active.height > height {
        return unsupported(tr("active sensor area lies outside the picture"));
    }

    let mut samples = normalized(&raw, active);
    if let Some(list) = opcodes {
        opcodes::apply(&list, &mut samples, active.width, cpp);
    }
    let mut color = true;
    let pixels = match (&raw.photometric, cpp) {
        (RawPhotometricInterpretation::Cfa(config), 1) => {
            let cfa = &config.cfa;
            if !cfa.is_rgb() || cfa.width != cfa.height {
                return unsupported(tr("sensor with unusual color filters"));
            }
            let colors: Vec<u8> = (0..cfa.height)
                .flat_map(|y| (0..cfa.width).map(move |x| (x, y)))
                .map(|(x, y)| cfa.color_at(y + active.y, x + active.x) as u8)
                .collect();
            Pixels::Mosaic { cfa: Cfa::new(&colors)?, data: samples }
        }
        (_, 1) => {
            color = false;
            Pixels::Rgb(samples.into_iter().map(|v| [v; 3]).collect())
        }
        (_, 3) => Pixels::Rgb(samples.as_chunks::<3>().0.to_vec()),
        _ => return unsupported(tr("unusual number of color channels")),
    };

    let neutral: Mat3 = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];
    let (white_balance, to_working, xyz_to_camera) = if color {
        let Some((to_working, xyz_to_camera)) = color_matrices(&raw) else {
            return unsupported(tr("no color matrix for this camera"));
        };
        (white_balance(raw.wb_coeffs), to_working, xyz_to_camera)
    } else {
        ([1.0; 3], neutral, XYZ_TO_SRGB)
    };

    // Adobe programs also convert finished pictures to DNG. Those already look as they should.
    let finished = cpp == 3 && raw.color_matrix.keys().all(|k| *k == Illuminant::Unknown);
    let baseline = baseline_exposure
        .or_else(|| {
            BASELINE_EXPOSURE
                .iter()
                .find(|(make, model, _)| *make == raw.clean_make && *model == raw.clean_model)
                .map(|entry| entry.2)
        })
        .unwrap_or(if finished { 0.0 } else { DEFAULT_BASELINE_EXPOSURE })
        .exp2();
    let to_working = to_working.map(|row| row.map(|v| v * baseline));

    let orientation =
        metadata.and_then(|m| m.exif.orientation).unwrap_or_else(|| exif_orientation(raw.orientation));

    // `crop` refers to the whole sensor, the data only to the active area.
    let x = crop.x.saturating_sub(active.x).min(active.width - 1);
    let y = crop.y.saturating_sub(active.y).min(active.height - 1);
    let crop =
        Rect { x, y, width: crop.width.min(active.width - x), height: crop.height.min(active.height - y) };

    Ok(SourceImage {
        width: active.width,
        height: active.height,
        pixels,
        white_balance,
        to_working,
        xyz_to_camera,
        crop,
        orientation: Orientation::from_exif(orientation),
        needs_base_curve: !finished,
        info: info(&raw, metadata),
        fringes: Default::default(),
        noise: Default::default(),
    })
}

/// Crops to `area` and maps black level..white level to 0..1. Values below black stay negative,
/// otherwise noise in the shadows would be brightened.
fn normalized(raw: &RawImage, area: Rect) -> Vec<f32> {
    let data = raw.data.as_f32();
    let cpp = raw.cpp;
    let black = raw.blacklevel.as_vec();
    let (bw, bh) = (raw.blacklevel.width, raw.blacklevel.height);
    let white = raw.whitelevel.as_vec();
    let mut out = vec![0.0; area.width * area.height * cpp];
    out.par_chunks_mut(area.width * cpp).enumerate().for_each(|(row, line)| {
        let y = area.y + row;
        for (column, pixel) in line.chunks_exact_mut(cpp).enumerate() {
            let x = area.x + column;
            for (c, value) in pixel.iter_mut().enumerate() {
                let b = black[((y % bh) * bw + x % bw) * cpp + c];
                let w = match white.len() {
                    4 if cpp == 1 => white[(y % 2) * 2 + x % 2],
                    n if n == cpp => white[c],
                    _ => white[0],
                };
                *value = (data[(y * raw.width + x) * cpp + c] - b) / (w - b).max(1e-6);
            }
        }
    });
    out
}

fn white_balance(coeffs: [f32; 4]) -> [f32; 3] {
    let rgb = [coeffs[0], coeffs[1], coeffs[2]];
    if rgb.iter().any(|v| !v.is_finite() || *v <= 0.0) {
        return [1.0; 3];
    }
    let min = rgb.iter().copied().fold(f32::INFINITY, f32::min);
    rgb.map(|v| v / min)
}

/// Camera to working color space and XYZ to camera.
fn color_matrices(raw: &RawImage) -> Option<(Mat3, Mat3)> {
    // D65 matches the working color space. Other illuminants are only an approximation.
    let (_, m) = raw.color_matrix_find_first([
        Illuminant::D65,
        Illuminant::D55,
        Illuminant::D50,
        Illuminant::D75,
        Illuminant::Daylight,
        Illuminant::Flash,
        Illuminant::C,
        Illuminant::B,
        Illuminant::A,
        // Finished pictures that Adobe programs have converted to DNG.
        Illuminant::Unknown,
    ])?;
    if m.len() != 9 {
        return None;
    }
    let xyz_to_cam: Mat3 = std::array::from_fn(|r| std::array::from_fn(|c| m[r * 3 + c]));
    let mut working_to_cam = mat_mul(&xyz_to_cam, &REC2020_TO_XYZ);
    // Row sum 1: neutral camera RGB stays neutral after white balance.
    for row in &mut working_to_cam {
        let sum: f32 = row.iter().sum();
        if sum.abs() < 1e-6 {
            return None;
        }
        row.iter_mut().for_each(|v| *v /= sum);
    }
    Some((mat_inverse(&working_to_cam)?, xyz_to_cam))
}

fn exif_orientation(o: RawOrientation) -> u16 {
    match o {
        RawOrientation::Normal | RawOrientation::Unknown => 1,
        RawOrientation::HorizontalFlip => 2,
        RawOrientation::Rotate180 => 3,
        RawOrientation::VerticalFlip => 4,
        RawOrientation::Transpose => 5,
        RawOrientation::Rotate90 => 6,
        RawOrientation::Transverse => 7,
        RawOrientation::Rotate270 => 8,
    }
}

fn info(raw: &RawImage, metadata: Option<&RawMetadata>) -> PhotoInfo {
    photo_info(&raw.clean_make, &raw.clean_model, &raw.model, metadata)
}

fn photo_info(make: &str, model: &str, exif_model: &str, metadata: Option<&RawMetadata>) -> PhotoInfo {
    let exif = metadata.map(|m| &m.exif);
    let positive = |v: f32| (v.is_finite() && v > 0.0).then_some(v);
    PhotoInfo {
        make: make.to_owned(),
        model: model.to_owned(),
        exif_model: exif_model.to_owned(),
        taken: exif.and_then(|e| e.date_time_original.clone()),
        lens: exif.and_then(|e| e.lens_model.clone()),
        iso: exif.and_then(|e| e.iso_speed_ratings).map(u32::from),
        shutter_seconds: exif.and_then(|e| e.exposure_time).and_then(|v| positive(v.as_f32())),
        aperture: exif.and_then(|e| e.fnumber).and_then(|v| positive(v.as_f32())),
        focal_length: exif.and_then(|e| e.focal_length).and_then(|v| positive(v.as_f32())),
    }
}

/// This much from the beginning of the file is read first for the preview, then the whole file. On
/// network drives this saves most of the transfer.
const PREVIEW_HEADS: [u64; 2] = [2 << 20, 12 << 20];

/// Applies `parse` to larger and larger pieces of the beginning of the file, finally to all of it.
fn from_head<T>(
    path: &Path,
    parse: impl Fn(&[u8]) -> Result<Option<T>, LoadError>,
) -> Result<Option<T>, LoadError> {
    let mut file = std::fs::File::open(path)?;
    let size = file.metadata()?.len();
    let mut data = Vec::new();
    for limit in PREVIEW_HEADS.into_iter().filter(|limit| *limit < size) {
        let missing = limit - data.len() as u64;
        std::io::Read::by_ref(&mut file).take(missing).read_to_end(&mut data)?;
        // An error usually just means: what we are looking for lies further back.
        if let Ok(Some(found)) = parse(&data) {
            return Ok(Some(found));
        }
    }
    file.read_to_end(&mut data)?;
    parse(&data)
}

fn guarded<T>(read: impl FnOnce() -> rawler::Result<T>) -> Result<T, LoadError> {
    catch_quietly(read)
        .map_err(|_| LoadError::Raw(tr("Decoder crashed").into()))?
        .map_err(|e| LoadError::Raw(e.to_string()))
}

/// JPEG embedded by the camera, correctly rotated. `None` if the file contains none.
pub fn embedded_preview(path: &Path) -> Result<Option<DynamicImage>, LoadError> {
    from_head(path, |data| {
        guarded(|| {
            let source = RawSource::new_from_slice(data);
            let decoder = rawler::get_decoder(&source)?;
            let params = RawDecodeParams::default();
            let mut image = decoder.preview_image(&source, &params)?;
            if image.is_none() {
                image = decoder.full_image(&source, &params)?;
            }
            if image.is_none() {
                image = decoder.thumbnail_image(&source, &params)?;
            }
            let Some(mut image) = image else { return Ok(None) };
            let orientation = decoder.raw_metadata(&source, &params)?.exif.orientation;
            if let Some(o) = orientation.and_then(|v| image::metadata::Orientation::from_exif(v as u8)) {
                image.apply_orientation(o);
            }
            Ok(Some(image))
        })
    })
}

pub fn load_details(path: &Path) -> Result<ShotDetails, LoadError> {
    guarded(|| {
        let source = RawSource::new(path)?;
        let decoder = rawler::get_decoder(&source)?;
        let params = RawDecodeParams::default();
        let exif = decoder.raw_metadata(&source, &params)?.exif;
        check_size(&*decoder)?;
        // Only the size, without decoding any pixels where the format allows it.
        let size = decoder.raw_image(&source, &params, true).ok().map(|raw| {
            let (w, h) =
                raw.crop_area.or(raw.active_area).map_or((raw.width, raw.height), |r| (r.d.w, r.d.h));
            let turned = exif.orientation.is_some_and(|o| Orientation::from_exif(o).transpose);
            if turned { [h as u32, w as u32] } else { [w as u32, h as u32] }
        });
        let data = source.buf();
        let blocks =
            if data.get(4..8) == Some(b"ftyp") { metadata::cr3_blocks(data) } else { tiff_head(data) };
        let blocks = metadata::Blocks::new(blocks);
        let xmp = blocks.xmp().or_else(|| decoder.xpacket(&source, &params).ok().flatten());
        let mut details = ShotDetails { size, ..metadata::details(&blocks, xmp) };
        // Formats with a container of their own, there rawler knows at least the most important things.
        let text = |t: &Option<String>| t.as_ref().map(|t| t.trim().to_owned()).filter(|t| !t.is_empty());
        let bias = exif.exposure_bias.map(|v| v.n as f32 / v.d as f32).filter(|v| v.is_finite());
        details.orientation = exif.orientation.or(details.orientation);
        details.bias = details.bias.or(bias);
        details.program = details.program.or(exif.exposure_program);
        details.metering = details.metering.or(exif.metering_mode);
        details.flash = details.flash.or(exif.flash);
        details.exposure_mode = details.exposure_mode.or(exif.exposure_mode);
        details.white_balance = details.white_balance.or(exif.white_balance);
        details.serial = details.serial.or_else(|| text(&exif.serial_number));
        details.lens_serial = details.lens_serial.or_else(|| text(&exif.lens_serial_number));
        details.artist = details.artist.or_else(|| text(&exif.artist));
        details.copyright = details.copyright.or_else(|| text(&exif.copyright));
        Ok(details)
    })
}

/// The entries of most files are in the first part, only then it is not necessary to copy everything.
fn tiff_head(data: &[u8]) -> Vec<Vec<u8>> {
    if !data.starts_with(b"II*\0") && !data.starts_with(b"MM\0*") {
        return Vec::new();
    }
    const EXPOSURE_TIME: u16 = 0x829a;
    let head = data[..data.len().min(PREVIEW_HEADS[0] as usize)].to_vec();
    let complete = metadata::Blocks::new([head.clone()]).has(EXPOSURE_TIME);
    vec![if complete { head } else { data.to_vec() }]
}

pub fn load_info(path: &Path) -> Result<PhotoInfo, LoadError> {
    let info = from_head(path, |data| {
        guarded(|| {
            let source = RawSource::new_from_slice(data);
            let decoder = rawler::get_decoder(&source)?;
            let metadata = decoder.raw_metadata(&source, &RawDecodeParams::default())?;
            Ok(Some(photo_info(&metadata.make, &metadata.model, &metadata.model, Some(&metadata))))
        })
    })?;
    Ok(info.unwrap_or_default())
}

thread_local! {
    static QUIET: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Catches panics without printing them. Other threads and places keep reporting normally.
pub fn catch_quietly<T>(f: impl FnOnce() -> T) -> std::thread::Result<T> {
    static HOOK: std::sync::Once = std::sync::Once::new();
    HOOK.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if !QUIET.get() {
                previous(info);
            }
        }));
    });
    QUIET.set(true);
    let result = catch_unwind(AssertUnwindSafe(f));
    QUIET.set(false);
    result
}

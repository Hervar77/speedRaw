//! Converts raw files to DNG, where the sensor data stays the same and only its container changes.
//! Also writes computed pictures, such as merged exposures, as DNG with linear colors.

use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;

use flate2::{Compression, write::ZlibEncoder};
use half::f16;
use image::DynamicImage;
use rawler::decoders::RawDecodeParams;
use rawler::dng::convert::{ConvertParams, convert_raw_file};
use rawler::dng::{DNG_VERSION_V1_4, writer::DngWriter};
use rawler::formats::tiff::{Rational, SRational};
use rawler::imgop::xyz::Illuminant;
use rawler::rawsource::RawSource;
use rawler::tags::{DngTag, ExifTag, TiffCommonTag};
use rayon::prelude::*;
use rd_core::{Pixels, SourceImage};
use rd_i18n::tr;

use crate::{LoadError, camera, extension, is_rendered};

/// Writes a losslessly compressed DNG with a preview into the empty file at `target`, reads it
/// back and compares it with the original.
pub fn convert_to_dng(source: &Path, target: &Path) -> Result<(), LoadError> {
    if is_rendered(source) {
        return Err(LoadError::Format(tr("Only raw photos can be converted to DNG").into()));
    }
    // Also rejects damaged files before anything is written.
    let original = crate::load(source)?;
    if extension(source) == "dng" {
        std::fs::copy(source, target)?;
        return Ok(());
    }
    let mut file = File::create(target)?;
    let params = ConvertParams {
        // The original is not packed into the DNG, that would double the size.
        embedded: false,
        software: rd_core::APP_NAME.to_owned(),
        ..ConvertParams::default()
    };
    camera::catch_quietly(|| convert_raw_file(source, &mut file, &params))
        .map_err(|_| LoadError::Crashed)?
        .map_err(|e| LoadError::Raw(e.to_string()))?;
    file.sync_all()?;
    drop(file);
    // The temporary name does not say that it is a DNG.
    let written = camera::catch_quietly(|| camera::load(target)).map_err(|_| LoadError::Crashed)??;
    if same_picture(&original, &written) {
        Ok(())
    } else {
        Err(LoadError::Format(tr("The DNG does not match the original").into()))
    }
}

/// Edge of the compressed tiles.
const TILE: usize = 256;

/// Writes a picture that was computed from raw photos into the empty file at `target`. Its values may
/// be far below 1, so they are stored as floating point numbers. Camera and capture data come from the
/// photo `from`. `preview` is turned like the sensor.
pub fn write_linear_dng(
    image: &SourceImage,
    preview: &DynamicImage,
    from: &Path,
    target: &Path,
) -> Result<(), LoadError> {
    let Pixels::Rgb(pixels) = &image.pixels else {
        return Err(LoadError::Raw(tr("linear colors expected").into()));
    };
    let (columns, rows) = (image.width.div_ceil(TILE), image.height.div_ceil(TILE));
    let tiles: Vec<Vec<u8>> = (0..columns * rows)
        .into_par_iter()
        .map(|i| tile(pixels, image.width, image.height, i % columns * TILE, i / columns * TILE))
        .collect::<Result<_, _>>()?;
    let write = || -> Result<(), String> {
        let text = |e: &dyn std::fmt::Display| e.to_string();
        let source = RawSource::new(from).map_err(|e| text(&e))?;
        let decoder = rawler::get_decoder(&source).map_err(|e| text(&e))?;
        let params = RawDecodeParams::default();
        // Without the pixels, only for the names of the camera.
        let raw = decoder.raw_image(&source, &params, true).map_err(|e| text(&e))?;
        let mut metadata = decoder.raw_metadata(&source, &params).map_err(|e| text(&e))?;
        if image.info.focal_length.is_none() {
            // Joined photos have no lens any more, and must not be corrected again.
            let exif = &mut metadata.exif;
            (exif.focal_length, exif.lens_model, exif.lens_make, exif.lens_spec) = (None, None, None, None);
        }
        metadata.exif.orientation = Some(image.orientation.to_exif());

        let file = BufWriter::new(File::create(target).map_err(|e| text(&e))?);
        let mut dng = DngWriter::new(file, DNG_VERSION_V1_4).map_err(|e| text(&e))?;
        dng.load_base_tags(&raw).map_err(|e| text(&e))?;
        dng.load_metadata(&metadata).map_err(|e| text(&e))?;
        dng.root_ifd_mut().add_tag(TiffCommonTag::Software, rd_core::APP_NAME);
        let fraction = |v: f32| SRational::new((v * 10_000.0).round() as i32, 10_000);
        dng.as_shot_neutral(image.white_balance.map(|v| Rational::new((1e6 / v).round() as u32, 1_000_000)));
        let matrix: Vec<SRational> =
            image.xyz_to_camera.as_flattened().iter().map(|v| fraction(*v)).collect();
        dng.color_matrix(1, Illuminant::D65, matrix);
        // Its rows sum up to the brightness that belongs to the picture.
        let brightness: f32 = image.to_working[1].iter().sum();
        dng.root_ifd_mut().add_tag(DngTag::BaselineExposure, [fraction(brightness.log2())]);

        let mut offsets = Vec::new();
        for tile in &tiles {
            offsets.push(dng.dng.write_data(tile).map_err(|e| text(&e))?);
        }
        let sizes: Vec<u32> = tiles.iter().map(|t| t.len() as u32).collect();
        let mut frame = dng.subframe(0);
        let ifd = frame.ifd_mut();
        ifd.add_tag(TiffCommonTag::ImageWidth, image.width as u32);
        ifd.add_tag(TiffCommonTag::ImageLength, image.height as u32);
        ifd.add_tag(TiffCommonTag::BitsPerSample, [16u16; 3]);
        // Deflate, linear raw, floating point.
        ifd.add_tag(TiffCommonTag::Compression, 8u16);
        ifd.add_tag(TiffCommonTag::PhotometricInt, 34_892u16);
        ifd.add_tag(TiffCommonTag::SampleFormat, [3u16; 3]);
        ifd.add_tag(TiffCommonTag::SamplesPerPixel, 3u16);
        ifd.add_tag(ExifTag::PlanarConfiguration, 1u16);
        ifd.add_tag(TiffCommonTag::Predictor, 3u16);
        ifd.add_tag(TiffCommonTag::TileWidth, TILE as u32);
        ifd.add_tag(TiffCommonTag::TileLength, TILE as u32);
        ifd.add_tag(TiffCommonTag::TileOffsets, &offsets);
        ifd.add_tag(TiffCommonTag::TileByteCounts, &sizes);
        ifd.add_tag(DngTag::WhiteLevel, [1u32; 3]);
        frame.finalize().map_err(|e| text(&e))?;
        let mut frame = dng.subframe(1);
        frame.preview(preview, 0.85).map_err(|e| text(&e))?;
        frame.finalize().map_err(|e| text(&e))?;
        dng.close().map_err(|e| text(&e))
    };
    camera::catch_quietly(write).map_err(|_| LoadError::Crashed)?.map_err(LoadError::Raw)?;
    // Windows only does this for files that may be written.
    File::options().write(true).open(target)?.sync_all()?;
    let written = camera::catch_quietly(|| camera::load(target)).map_err(|_| LoadError::Crashed)??;
    if same_picture(image, &written) {
        Ok(())
    } else {
        Err(LoadError::Format(tr("The DNG does not match the original").into()))
    }
}

/// Bytes of the same weight next to each other and as differences compress much better.
fn tile(
    pixels: &[[f32; 3]],
    width: usize,
    height: usize,
    left: usize,
    top: usize,
) -> std::io::Result<Vec<u8>> {
    let mut out = ZlibEncoder::new(Vec::new(), Compression::new(6));
    let mut row = vec![0u8; TILE * 6];
    for y in top..top + TILE {
        for x in 0..TILE {
            // Beyond the picture its edge is repeated.
            let pixel = pixels[y.min(height - 1) * width + (left + x).min(width - 1)];
            for (c, v) in pixel.into_iter().enumerate() {
                let [high, low] = f16::from_f32(v).to_be_bytes();
                row[x * 3 + c] = high;
                row[TILE * 3 + x * 3 + c] = low;
            }
        }
        for i in (3..row.len()).rev() {
            row[i] = row[i].wrapping_sub(row[i - 3]);
        }
        out.write_all(&row)?;
    }
    out.finish()
}

/// Same visible sensor data and nearly the same colors. DNG stores color values as fractions.
fn same_picture(a: &SourceImage, b: &SourceImage) -> bool {
    let close = |a: f32, b: f32, tolerance: f32| (a - b).abs() <= tolerance;
    let visible = |image: &SourceImage| -> Option<Vec<f32>> {
        let Pixels::Mosaic { cfa, data } = &image.pixels else { return None };
        let c = image.crop;
        // The pattern has to start with the same color, too.
        let first = (0..36).map(|i| cfa.color(c.x + i % 6, c.y + i / 6) as f32);
        let rows = (c.y..c.y + c.height).flat_map(|y| &data[y * image.width + c.x..][..c.width]);
        Some(first.chain(rows.copied()).collect())
    };
    let same_pixels = match (&a.pixels, &b.pixels) {
        (Pixels::Rgb(x), Pixels::Rgb(y)) => {
            x.len() == y.len() && x.iter().zip(y).all(|(x, y)| (0..3).all(|c| close(x[c], y[c], 1e-3)))
        }
        _ => match (visible(a), visible(b)) {
            (Some(x), Some(y)) => x.len() == y.len() && x.iter().zip(&y).all(|(x, y)| close(*x, *y, 1e-3)),
            _ => false,
        },
    };
    // Merged photos are brightened a lot, and rounding with them.
    let brightness = a.to_working[1].iter().sum::<f32>().max(1.0);
    let matrices = a.to_working.as_flattened().iter().zip(b.to_working.as_flattened());
    same_pixels
        && (a.crop.width, a.crop.height, a.orientation) == (b.crop.width, b.crop.height, b.orientation)
        && a.white_balance.iter().zip(&b.white_balance).all(|(a, b)| close(*a, *b, 0.01))
        && matrices.into_iter().all(|(a, b)| close(*a, *b, 0.02 * brightness))
}

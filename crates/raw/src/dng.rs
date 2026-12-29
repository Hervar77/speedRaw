//! Converts raw files to DNG. The sensor data stays the same, only its container changes.

use std::fs::File;
use std::path::Path;

use lrc_core::{Pixels, SourceImage};
use lrc_i18n::tr;
use rawler::dng::convert::{ConvertParams, convert_raw_file};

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
        software: lrc_core::APP_NAME.to_owned(),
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
    let matrices = a.to_working.as_flattened().iter().zip(b.to_working.as_flattened());
    same_pixels
        && (a.crop.width, a.crop.height, a.orientation) == (b.crop.width, b.crop.height, b.orientation)
        && a.white_balance.iter().zip(&b.white_balance).all(|(a, b)| close(*a, *b, 0.01))
        && matrices.into_iter().all(|(a, b)| close(*a, *b, 0.02))
}

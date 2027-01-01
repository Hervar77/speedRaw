//! Loads raw files (through `rawler`) and finished pictures as [`SourceImage`].

mod bmff;
mod camera;
mod decode;
mod dng;
mod metadata;
mod opcodes;
mod rendered;
mod tiff_exif;

use std::path::Path;

use rd_core::{PhotoInfo, ShotDetails, SourceError, SourceImage};

/// File extensions read as a finished picture instead of raw.
const RENDERED: &[&str] = &["jpg", "jpeg", "png", "tif", "tiff", "heic", "heif", "hif", "avif", "jxl"];

/// File extensions of raw formats known to `rawler`.
const RAW: &[&str] = &[
    "3fr", "ari", "arw", "cr2", "cr3", "crm", "crw", "dcr", "dcs", "dng", "erf", "fff", "iiq", "kdc", "mef",
    "mos", "mrw", "nef", "nrw", "orf", "ori", "pef", "raf", "raw", "rw2", "rwl", "sr2", "srf", "srw", "x3f",
];

#[derive(Debug, thiserror::Error)]
pub enum LoadError {
    #[error("{}", rd_i18n::tr!("File cannot be read: {0}", .0))]
    Io(#[from] std::io::Error),
    #[error("{}", rd_i18n::tr!("Raw file is not supported or damaged: {0}", .0))]
    Raw(String),
    #[error("{}", rd_i18n::tr!("Picture cannot be read: {0}", .0))]
    Image(#[from] image::ImageError),
    #[error("{}", rd_i18n::tr!("Picture cannot be read: {0}", .0))]
    Format(String),
    #[error("{}", rd_i18n::tr("File is damaged, the decoder failed"))]
    Crashed,
    #[error("{}", rd_i18n::tr!("Picture is invalid: {0}", .0))]
    Invalid(#[from] SourceError),
}

/// Damaged files make some decoders panic. That may only affect this one photo.
fn guarded<T>(f: impl FnOnce() -> Result<T, LoadError>) -> Result<T, LoadError> {
    camera::catch_quietly(f).unwrap_or(Err(LoadError::Crashed))
}

fn extension(path: &Path) -> String {
    path.extension().map(|e| e.to_string_lossy().to_lowercase()).unwrap_or_default()
}

fn is_rendered(path: &Path) -> bool {
    RENDERED.contains(&extension(path).as_str())
}

pub use dng::{convert_to_dng, write_linear_dng};

/// Whether the photo is raw data, by its extension.
pub fn is_raw(path: &Path) -> bool {
    RAW.contains(&extension(path).as_str())
}

/// Decides by extension only, without opening the file.
pub fn is_supported(path: &Path) -> bool {
    is_rendered(path) || RAW.contains(&extension(path).as_str())
}

/// Fast picture for the overview: the camera's embedded JPEG or the picture itself. `None` if a raw
/// file has no preview and has to be developed.
pub fn load_preview(path: &Path) -> Result<Option<image::DynamicImage>, LoadError> {
    guarded(|| {
        if is_rendered(path) { rendered::preview(path).map(Some) } else { camera::embedded_preview(path) }
    })
}

/// Capture data without decoding the picture. Missing entries stay empty.
pub fn load_info(path: &Path) -> Result<PhotoInfo, LoadError> {
    guarded(|| if is_rendered(path) { rendered::info(path) } else { camera::load_info(path) })
}

/// Details that take longer to read than [`load_info`]. Missing entries stay empty.
pub fn load_details(path: &Path) -> Result<ShotDetails, LoadError> {
    guarded(|| if is_rendered(path) { rendered::details(path) } else { camera::load_details(path) })
}

pub fn load(path: &Path) -> Result<SourceImage, LoadError> {
    // Check first, so that missing files do not appear as "not supported".
    std::fs::File::open(path)?;
    let image = guarded(|| if is_rendered(path) { rendered::load(path) } else { camera::load(path) })?;
    image.validate()?;
    Ok(image)
}

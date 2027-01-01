//! Develops sample photos to check formats and looks: `samples <target folder> <photos ...>`. For each
//! photo it writes a picture with what the camera or the last program made of it, our standard, and the
//! Adobe settings in the photo, and prints how far both are from the first one.

use std::path::{Path, PathBuf};

use image::{DynamicImage, RgbImage, imageops};
use rd_core::EditState;
use rd_pipeline::Engine;

const EDGE: u32 = 700;

fn main() {
    let mut args = std::env::args().skip(1).map(PathBuf::from);
    let target = args.next().expect("target folder");
    std::fs::create_dir_all(&target).unwrap();
    for photo in args {
        // `photo=picture` compares with this picture instead of the one in the photo.
        let text = photo.to_string_lossy().into_owned();
        let (photo, wanted) = match text.split_once('=') {
            Some((photo, wanted)) => (PathBuf::from(photo), Some(PathBuf::from(wanted))),
            None => (photo, None),
        };
        let name = photo.file_name().unwrap().to_string_lossy().into_owned();
        match check(&photo, wanted.as_deref(), &target.join(format!("{name}.jpg"))) {
            Ok(text) => println!("{name}: {text}"),
            Err(error) => println!("{name}: FAILED {error}"),
        }
    }
}

fn develop(image: &rd_core::SourceImage, edit: &EditState) -> Result<RgbImage, String> {
    let prepared = Engine::cpu()
        .prepare(image, &rd_lens::geometry(image, edit), &[], Some(EDGE))
        .and_then(|p| p.render(edit))
        .map_err(|e| e.to_string())?;
    let data = prepared.data.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
    RgbImage::from_raw(prepared.width, prepared.height, data).ok_or_else(|| "size".into())
}

/// Brightness and mean difference of the colors, both from 0 to 255.
fn compare(a: &RgbImage, b: &RgbImage) -> (f32, f32) {
    let small = |i: &RgbImage| imageops::resize(i, 48, 48, imageops::FilterType::Triangle);
    let (a, b) = (small(a), small(b));
    let count = a.as_raw().len() as f32;
    let pairs = || a.as_raw().iter().zip(b.as_raw()).map(|(a, b)| f32::from(*b) - f32::from(*a));
    (pairs().sum::<f32>() / count, pairs().map(f32::abs).sum::<f32>() / count)
}

fn check(photo: &Path, wanted: Option<&Path>, target: &Path) -> Result<String, String> {
    let text = |e: rd_raw::LoadError| e.to_string();
    let info = rd_raw::load_info(photo).map_err(text)?;
    let details = rd_raw::load_details(photo).map_err(text)?;
    let image = rd_raw::load(photo).map_err(text)?;
    let shown = match wanted {
        Some(wanted) => Some(develop(&rd_raw::load(wanted).map_err(text)?, &EditState::default())?),
        None => rd_raw::load_preview(photo).ok().flatten().map(DynamicImage::into_rgb8),
    };
    let mut pictures = vec![develop(&image, &EditState::default())?];
    let adobe = rd_sidecar::Store::new(None).foreign_settings(photo);
    let edit = adobe.map(|a| a.edit(details.size, details.orientation));
    let edit = edit.filter(|e| *e != EditState::default());
    if let Some(edit) = &edit {
        pictures.push(develop(&image, edit)?);
    }
    let mut out = format!(
        "{} {} {:?} {:?} ISO {:?}",
        info.make,
        info.model,
        details.size.unwrap_or_default(),
        details.orientation,
        info.iso
    );
    if let Some(shown) = &shown {
        let shown = imageops::thumbnail(
            shown,
            shown.width() * EDGE / shown.width().max(shown.height()),
            shown.height() * EDGE / shown.width().max(shown.height()),
        );
        for (name, picture) in ["standard", "taken over"].iter().zip(&pictures) {
            let (brightness, difference) = compare(&shown, picture);
            out += &format!(" | {name}: {brightness:+.0}, {difference:.0}");
        }
        pictures.insert(0, shown);
    } else {
        out += " | no preview";
    }
    if let Some(edit) = edit {
        let crop = edit.crop.rect.is_some();
        out += &format!(" | exposure {} contrast {} crop {crop}", edit.exposure, edit.contrast);
    }
    let width = pictures.iter().map(|p| p.width() + 8).sum();
    let height = pictures.iter().map(RgbImage::height).max().unwrap_or(1);
    let mut sheet = RgbImage::new(width, height);
    let mut x = 0;
    for picture in &pictures {
        imageops::replace(&mut sheet, picture, x, 0);
        x += i64::from(picture.width()) + 8;
    }
    sheet.save(target).map_err(|e| e.to_string())?;
    Ok(out)
}

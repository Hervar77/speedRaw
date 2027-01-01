//! Merges photos of the same scene with different exposures into one with more range.
//!
//! The darkest photo has the details in the bright areas, the brightest one the least noise in the
//! shadows. The one in the middle decides where everything is: the others are moved onto it, and
//! wherever something has moved in the meantime only it counts.

use std::path::{Path, PathBuf};

use image::{DynamicImage, RgbImage};
use rayon::prelude::*;
use rd_core::{EditState, Orientation, PhotoInfo, Pixels, Rect, SourceImage, ToneMap};
use rd_i18n::tr;
use rd_pipeline::{Engine, full_color};

use crate::align;
use crate::{ExportError, persist, temporary};

pub const MAX_PHOTOS: usize = 9;
/// Photos closer together than this do not add any range, as a factor.
const LEAST_RANGE: f32 = 1.4;
/// Share of the picture that has to be the same.
const LEAST_AGREEMENT: f32 = 0.4;
/// Edge of the cells in which movement is looked for.
const CELL: usize = 8;

type Rgb = [f32; 3];

/// How a merged photo is shown at first. Its bright areas need more than the base curve offers.
pub fn look() -> EditState {
    EditState { tone_map: ToneMap::Agx, ..Default::default() }
}

/// Free name next to the photo: `name-HDR.dng`.
pub fn target(photo: &Path) -> PathBuf {
    let stem = photo.file_stem().unwrap_or_default().to_string_lossy();
    let folder = photo.parent().unwrap_or(Path::new("."));
    crate::free_path(folder, Path::new(&format!("{stem}-HDR.x")), crate::Format::Dng)
}

pub(crate) fn failed<T>(reason: impl Into<String>) -> Result<T, ExportError> {
    Err(ExportError::Merge(reason.into()))
}

/// Light that reached the sensor, multiplied by its sensitivity.
pub(crate) fn exposure(info: &PhotoInfo) -> Option<f32> {
    // Manual lenses do not report their aperture.
    let aperture = info.aperture.filter(|a| *a > 0.0).unwrap_or(1.0);
    let seconds = info.shutter_seconds.filter(|s| *s > 0.0)?;
    Some(seconds * info.iso.unwrap_or(100) as f32 / (aperture * aperture))
}

/// The photos in the order in which they are merged, the one that decides the position first, and
/// their exposures.
pub fn order(infos: &[PhotoInfo]) -> Result<Vec<(usize, f32)>, ExportError> {
    if !(2..=MAX_PHOTOS).contains(&infos.len()) {
        return failed(rd_i18n::tr!("Select 2 to {n} photos of the same scene", MAX_PHOTOS));
    }
    if infos.iter().any(|i| (&i.make, &i.model) != (&infos[0].make, &infos[0].model)) {
        return failed(tr("The photos are from different cameras"));
    }
    let Some(exposures) = infos.iter().map(exposure).collect::<Option<Vec<f32>>>() else {
        return failed(tr("The exposure time is missing in one of the photos"));
    };
    let mut order: Vec<(usize, f32)> = exposures.into_iter().enumerate().collect();
    order.sort_by(|a, b| a.1.total_cmp(&b.1));
    if order[order.len() - 1].1 / order[0].1 < LEAST_RANGE {
        return failed(tr("The photos have the same exposure, there is nothing to gain"));
    }
    let middle = (order.len() - 1) / 2;
    let first = order.remove(middle);
    order.insert(0, first);
    Ok(order)
}

fn smoothstep(low: f32, high: f32, x: f32) -> f32 {
    let t = ((x - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn brightest(p: &Rgb) -> f32 {
    p[0].max(p[1]).max(p[2])
}

fn mean(p: &Rgb) -> f32 {
    0.25 * p[0] + 0.5 * p[1] + 0.25 * p[2]
}

/// Cells of a photo: mean color, and whether nothing in there is saturated.
struct Cells {
    columns: usize,
    rows: usize,
    color: Vec<Rgb>,
    whole: Vec<bool>,
}

impl Cells {
    fn new(pixels: &[Rgb], width: usize, height: usize) -> Self {
        let (columns, rows) = (width.div_ceil(CELL), height.div_ceil(CELL));
        let cells: Vec<(Rgb, bool)> = (0..columns * rows)
            .into_par_iter()
            .map(|i| {
                let (x, y) = (i % columns * CELL, i / columns * CELL);
                let (mut sum, mut count, mut whole) = ([0.0; 3], 0.0, true);
                for row in y..(y + CELL).min(height) {
                    for p in &pixels[row * width + x..row * width + (x + CELL).min(width)] {
                        (0..3).for_each(|c| sum[c] += p[c]);
                        count += 1.0;
                        whole &= brightest(p) < 0.95;
                    }
                }
                (sum.map(|v| v / count), whole)
            })
            .collect();
        let (color, whole) = cells.into_iter().unzip();
        Self { columns, rows, color, whole }
    }

    /// How far each cell can be trusted to show the same as in the photo `base`, 0 to 1. `unit` and
    /// `base_unit` translate the values of both into the same light.
    fn agreement(&self, unit: f32, base: &Self, base_unit: f32) -> Vec<f32> {
        // Noise must not look like movement.
        let noise = 0.004 * unit.max(base_unit);
        // Something may be as bright as what it hides and only have another color.
        let single: Vec<f32> = (0..self.color.len())
            .map(|i| {
                let difference = |c: usize| {
                    let light = |cells: &Self, unit: f32| (cells.color[i][c] * unit).max(0.0) + noise;
                    let difference = (light(self, unit) / light(base, base_unit)).log2();
                    match (self.whole[i], base.whole[i]) {
                        (true, true) => difference.abs(),
                        // Saturated means at least that bright.
                        (true, false) => (-difference).max(0.0),
                        (false, true) => difference.max(0.0),
                        (false, false) => 0.0,
                    }
                };
                let difference = (0..3).map(difference).fold(0.0, f32::max);
                1.0 - smoothstep(0.3, 0.7, difference)
            })
            .collect();
        // Around something that has moved its soft edge has to go as well.
        let around = |values: &[f32], i: usize, join: &dyn Fn(f32, f32) -> f32, start: f32| {
            let (x, y) = (i % self.columns, i / self.columns);
            let mut result = start;
            for row in y.saturating_sub(1)..(y + 2).min(self.rows) {
                for column in x.saturating_sub(1)..(x + 2).min(self.columns) {
                    result = join(result, values[row * self.columns + column]);
                }
            }
            result
        };
        let least: Vec<f32> = (0..single.len()).map(|i| around(&single, i, &f32::min, 1.0)).collect();
        (0..least.len())
            .map(|i| {
                let (x, y) = (i % self.columns, i / self.columns);
                let count = |v: usize, n: usize| (v + 2).min(n) - v.saturating_sub(1);
                let cells = (count(x, self.columns) * count(y, self.rows)) as f32;
                around(&least, i, &|a, b| a + b, 0.0) / cells
            })
            .collect()
    }

    fn at(&self, values: &[f32], x: usize, y: usize) -> f32 {
        let place = |v: usize, n: usize| {
            let p = ((v as f32 + 0.5) / CELL as f32 - 0.5).clamp(0.0, (n - 1) as f32);
            (p as usize, (p as usize + 1).min(n - 1), p.fract())
        };
        let ((x0, x1, fx), (y0, y1, fy)) = (place(x, self.columns), place(y, self.rows));
        let row = |y: usize| {
            let (a, b) = (values[y * self.columns + x0], values[y * self.columns + x1]);
            a + (b - a) * fx
        };
        row(y0) + (row(y1) - row(y0)) * fy
    }
}

/// Sum of all photos so far: light times weight, and weight.
struct Sum {
    width: usize,
    height: usize,
    all: Vec<[f32; 4]>,
}

impl Sum {
    /// `unit` translates the values into those of the darkest photo. `least` is the weight of
    /// saturated pixels, for when no other photo has anything better. `trust` is asked per pixel.
    fn add(&mut self, pixels: &[Rgb], unit: f32, least: f32, trust: &(dyn Fn(usize, usize) -> f32 + Sync)) {
        let (width, height) = (self.width, self.height);
        self.all.par_chunks_mut(width).enumerate().for_each(|(y, line)| {
            for (x, sum) in line.iter_mut().enumerate() {
                let p = pixels[y * width + x];
                if p[0].is_nan() {
                    // Outside of the moved photo.
                    continue;
                }
                // Next to saturated pixels the colors are unreliable, too.
                let mut high = 0.0f32;
                for row in y.saturating_sub(1)..(y + 2).min(height) {
                    for near in &pixels[row * width + x.saturating_sub(1)..row * width + (x + 2).min(width)] {
                        high = high.max(brightest(near));
                    }
                }
                // A longer exposure has collected more light and therefore less noise.
                let weight = ((1.0 - smoothstep(0.8, 0.96, high)) / unit + least) * trust(x, y);
                (0..3).for_each(|c| sum[c] += p[c] * unit * weight);
                sum[3] += weight;
            }
        });
    }
}

/// Merged photo and how the others had to be moved.
pub fn merge_images(
    mut load: impl FnMut(usize) -> Result<SourceImage, ExportError>,
    order: &[(usize, f32)],
) -> Result<SourceImage, ExportError> {
    let darkest = order.iter().map(|o| o.1).fold(f32::INFINITY, f32::min);
    let mut base = load(order[0].0)?;
    let base_unit = darkest / order[0].1;
    let (width, height) = (base.width, base.height);
    let pixels = full_color(&base);
    base.pixels = Pixels::Rgb(Vec::new());
    let cells = Cells::new(&pixels, width, height);
    let guide = align::Guide::new(&pixels, width, height);

    let mut sum = Sum { width, height, all: vec![[0.0; 4]; width * height] };
    let floor = |exposure: f32| if exposure == darkest { 1e-3 } else { 0.0 };
    sum.add(&pixels, base_unit, 1e-5 + floor(order[0].1), &|_, _| 1.0);
    drop(pixels);

    let mut inside = base.crop;
    for &(index, exposure) in &order[1..] {
        let other = load(index)?;
        if (other.width, other.height, other.crop) != (width, height, base.crop) {
            return failed(tr("The photos have different sizes"));
        }
        // All of them get the colors of the first one.
        let other = SourceImage { white_balance: base.white_balance, ..other };
        let pixels = full_color(&other);
        drop(other);
        let found = align::find(&guide, &align::Guide::new(&pixels, width, height), order[0].1 / exposure);
        // Times are rounded: 1/1000 may really be 1/1024.
        let unit = darkest / exposure * found.gain;
        let pixels = match found.moved {
            Some(moved) => {
                inside = moved.inside(inside, width, height);
                moved.apply(&pixels, width, height)
            }
            None => pixels,
        };
        let own = Cells::new(&pixels, width, height);
        let agreement = own.agreement(unit, &cells, base_unit);
        if agreement.iter().sum::<f32>() < LEAST_AGREEMENT * agreement.len() as f32 {
            return failed(tr("The photos do not show the same scene"));
        }
        sum.add(&pixels, unit, floor(exposure), &|x, y| own.at(&agreement, x, y));
    }
    if inside.width < base.crop.width / 2 || inside.height < base.crop.height / 2 {
        return failed(tr("The photos do not show the same scene"));
    }

    let wb = base.white_balance;
    let crop = inside;
    let merged: Vec<Rgb> = (crop.y..crop.y + crop.height)
        .into_par_iter()
        .flat_map_iter(|y| &sum.all[y * width + crop.x..][..crop.width])
        .map(|s| std::array::from_fn(|c| s[c] / s[3].max(1e-9) / wb[c]))
        .collect();
    Ok(SourceImage {
        width: crop.width,
        height: crop.height,
        pixels: Pixels::Rgb(merged),
        // As bright as the photo in the middle.
        to_working: base.to_working.map(|row| row.map(|v| v / base_unit)),
        crop: Rect { x: 0, y: 0, ..crop },
        fringes: Default::default(),
        noise: Default::default(),
        ..base
    })
}

/// Merges raw photos into the new file `target`, a DNG. Existing files are kept.
pub fn merge(photos: &[PathBuf], target: &Path) -> Result<(), ExportError> {
    if target.exists() {
        return Err(ExportError::Exists(target.to_owned()));
    }
    if !photos.iter().all(|p| rd_raw::is_raw(p)) {
        return failed(tr("Only raw photos can be merged"));
    }
    let infos = photos.iter().map(|p| rd_raw::load_info(p)).collect::<Result<Vec<_>, _>>()?;
    let order = order(&infos)?;
    let merged = merge_images(|i| Ok(rd_raw::load(&photos[i])?), &order)?;
    write(merged, &look(), &photos[order[0].0], target)
}

/// Writes a merged photo with a preview and the capture data of `original`.
pub(crate) fn write(
    merged: SourceImage,
    edit: &EditState,
    original: &Path,
    target: &Path,
) -> Result<(), ExportError> {
    // Like the sensor, the orientation is applied later.
    let orientation = merged.orientation;
    let flat = SourceImage { orientation: Orientation::default(), ..merged };
    let small = Engine::cpu()
        .prepare(&flat, &rd_lens::geometry(&flat, edit), &[], Some(1024))
        .and_then(|p| p.render(edit))?;
    let preview = RgbImage::from_raw(small.width, small.height, crate::rgb(&small.data))
        .map(DynamicImage::ImageRgb8)
        .ok_or_else(|| ExportError::Merge(tr("Picture size is wrong").into()))?;
    let merged = SourceImage { orientation, ..flat };

    let folder = target.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let file = temporary(folder)?;
    rd_raw::write_linear_dng(&merged, &preview, original, file.path())?;
    persist(file, target, false)
}

/// Used by [`align`] as well.
pub(crate) fn light(p: &Rgb) -> (f32, f32) {
    (mean(p), brightest(p))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::support;

    const SIZE: [u32; 2] = [480, 320];

    /// Dark on the left, much brighter than one photo can show on the right.
    fn scene(x: f32, y: f32) -> Rgb {
        let detail = 1.0 + 0.4 * (x * 0.21).sin() * (y * 0.17).cos() + 0.2 * (x * 0.05 + y * 0.07).sin();
        let light = 0.008 * (x / SIZE[0] as f32 * 8.0).exp2() * detail;
        [light, light * 0.9, light * 0.8]
    }

    fn write(folder: &Path, name: &str, speed: u32, shift: f32, block: u32) -> PathBuf {
        let path = folder.join(name);
        // At 1/100 nothing is changed.
        let gain = 100.0 / speed as f32;
        let bytes = support::exposed(SIZE[0], SIZE[1], 1, speed, |x, y| {
            // Something dark that is somewhere else in every photo.
            let hit = (block..block + 40).contains(&x) && (200..240).contains(&y);
            let light = if hit { [0.01, 0.02, 0.04] } else { scene(x as f32 + shift, y as f32) };
            light.map(|v| v * gain)
        });
        std::fs::write(&path, bytes).unwrap();
        path
    }

    #[test]
    fn a_series_becomes_one_photo_with_more_range() {
        let dir = tempfile::tempdir().unwrap();
        let photos = [
            write(dir.path(), "bright.dng", 25, 4.0, 340),
            write(dir.path(), "dark.dng", 400, -3.0, 220),
            write(dir.path(), "middle.dng", 100, 0.0, 280),
        ];
        let target = target(&photos[2]);
        assert_eq!(target.file_name().unwrap(), "middle-HDR.dng");
        merge(&photos, &target).unwrap();
        assert!(matches!(merge(&photos, &target), Err(ExportError::Exists(_))));

        let merged = rd_raw::load(&target).unwrap();
        assert!(merged.width < SIZE[0] as usize && merged.width > SIZE[0] as usize - 16);
        assert_eq!(merged.info.shutter_seconds, Some(0.01));
        // As bright as the one in the middle, which is also brightened by its profile.
        let brightness: f32 = merged.to_working[0].iter().sum();
        let pixels = full_color(&merged);
        let left = (SIZE[0] as usize - merged.width) as f32 / 2.0;
        let (mut worst, mut brightest) = (0.0f32, 0.0f32);
        for y in (20..180).step_by(7) {
            for x in (20..merged.width - 20).step_by(7) {
                let found = pixels[y * merged.width + x][1] * brightness / support::BASELINE.exp2();
                // The cut-off edges are not the same on both sides.
                let near = (0..99).map(|i| {
                    let (dx, dy) = ((i % 33) as f32 / 4.0 - 4.0, (i / 33) as f32);
                    scene(x as f32 + left + dx, y as f32 + dy)[1]
                });
                let error = near.map(|v| (found / v - 1.0).abs()).fold(f32::INFINITY, f32::min);
                worst = worst.max(error);
                brightest = brightest.max(found);
            }
        }
        assert!(worst < 0.05, "{worst}");
        assert!(brightest > 1.3, "bright areas are missing: {brightest}");
        // Only the block of the photo in the middle remains.
        let dark = |x: usize| pixels[220 * merged.width + x][1] * brightness < 0.05;
        assert!(dark(300) && !dark(240) && !dark(360));
        // The preview exists and the photo opens like any other.
        assert!(rd_raw::load_preview(&target).unwrap().is_some());
    }

    #[test]
    fn unsuitable_photos_are_refused() {
        let info = |seconds: Option<f32>, model: &str| PhotoInfo {
            model: model.into(),
            shutter_seconds: seconds,
            iso: Some(200),
            aperture: Some(8.0),
            ..Default::default()
        };
        let good =
            [info(Some(0.01), "A"), info(Some(0.04), "A"), info(Some(0.0025), "A"), info(Some(0.16), "A")];
        let places = |infos: &[PhotoInfo]| order(infos).map(|o| o.iter().map(|o| o.0).collect::<Vec<_>>());
        assert_eq!(places(&good).unwrap(), [0, 2, 1, 3]);
        for bad in [
            vec![info(Some(0.01), "A")],
            vec![info(Some(0.01), "A"), info(Some(0.01), "A")],
            vec![info(Some(0.01), "A"), info(Some(0.04), "B")],
            vec![info(Some(0.01), "A"), info(None, "A")],
        ] {
            assert!(matches!(places(&bad), Err(ExportError::Merge(_))));
        }
    }
}

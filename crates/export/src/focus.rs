//! Joins photos with the focus at different distances into one that is sharp all over.
//!
//! Every photo is taken apart into details of different size (Laplacian pyramid). For each size and
//! place the details come from where they are strongest, and where nothing stands out, all photos
//! count the same, which also takes away noise. Only one photo at a time is in memory.

use std::path::{Path, PathBuf};

use rayon::prelude::*;
use rd_core::{Cfa, EditState, PhotoInfo, Pixels, Rect, SourceImage};
use rd_i18n::tr;
use rd_pipeline::full_color;

use crate::ExportError;
use crate::align::{self, Guide, Move};
use crate::hdr::{exposure, failed, write};

pub const MAX_PHOTOS: usize = 100;
/// The smallest level still has this many pixels on its short edge.
const SMALLEST: usize = 24;
/// How clearly the sharpest photo wins. More gives harder transitions.
const CLARITY: i32 = 4;
/// Keeps the root of dark noise around zero harmless.
const DARK: f32 = 0.01;

type Rgb = [f32; 3];

/// Free name next to the photo: `name-Focus.dng`.
pub fn target(photo: &Path) -> PathBuf {
    let stem = photo.file_stem().unwrap_or_default().to_string_lossy();
    let folder = photo.parent().unwrap_or(Path::new("."));
    crate::free_path(folder, Path::new(&format!("{stem}-Focus.x")), crate::Format::Dng)
}

/// Numbers in names count as numbers: 9 comes before 10.
fn natural(name: &str) -> Vec<(u64, String)> {
    let mut parts = vec![(0u64, String::new())];
    let mut digits = false;
    for c in name.chars() {
        let last = parts.len() - 1;
        if let Some(d) = c.to_digit(10) {
            if !digits {
                parts.push((0, String::new()));
            }
            let last = parts.len() - 1;
            parts[last].0 = parts[last].0.saturating_mul(10).saturating_add(d.into());
            digits = true;
        } else {
            parts[last].1.extend(c.to_lowercase());
            digits = false;
        }
    }
    parts
}

/// The photos as they were taken. Neighbors have a similar focus and can be compared best.
pub fn order(photos: &[PathBuf], infos: &[PhotoInfo]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..photos.len()).collect();
    order.sort_by_cached_key(|i| {
        let name = photos[*i].file_name().unwrap_or_default().to_string_lossy();
        (infos[*i].taken.clone(), natural(&name))
    });
    order
}

/// Values in which noise is about the same everywhere.
fn encode(p: &Rgb) -> Rgb {
    p.map(|v| (v + DARK).max(0.0).sqrt())
}

fn decode(v: f32) -> f32 {
    v * v - DARK
}

/// One size of a picture.
struct Plane<T> {
    width: usize,
    height: usize,
    all: Vec<T>,
}

const TAPS: [f32; 5] = [0.0625, 0.25, 0.375, 0.25, 0.0625];

impl Plane<Rgb> {
    /// Half as large, softened first.
    fn half(&self) -> Self {
        let (width, height) = (self.width.div_ceil(2), self.height.div_ceil(2));
        let near = |v: usize, k: usize, n: usize| (v * 2 + k).saturating_sub(2).min(n - 1);
        let mut all = vec![[0.0; 3]; width * height];
        all.par_chunks_mut(width).enumerate().for_each_init(
            || vec![[0.0f32; 3]; self.width],
            |line, (y, out)| {
                line.fill([0.0; 3]);
                for (k, tap) in TAPS.iter().enumerate() {
                    let row = near(y, k, self.height) * self.width;
                    for (sum, p) in line.iter_mut().zip(&self.all[row..row + self.width]) {
                        (0..3).for_each(|c| sum[c] += p[c] * tap);
                    }
                }
                for (x, target) in out.iter_mut().enumerate() {
                    for (k, tap) in TAPS.iter().enumerate() {
                        let p = line[near(x, k, self.width)];
                        (0..3).for_each(|c| target[c] += p[c] * tap);
                    }
                }
            },
        );
        Self { width, height, all }
    }

    /// Calls `work` with every line of a larger picture and the same line of this one, enlarged.
    fn enlarged<T: Send>(
        &self,
        target: &mut [T],
        width: usize,
        work: impl Fn(usize, &mut [T], &[Rgb]) + Sync,
    ) {
        // Between two pixels both count half, on a pixel its neighbors an eighth.
        let parts = |v: usize, n: usize| {
            let i = v / 2;
            let next = (i + 1).min(n - 1);
            match v % 2 {
                0 => [(i.saturating_sub(1), 0.125), (i, 0.75), (next, 0.125)],
                _ => [(i, 0.5), (next, 0.5), (i, 0.0)],
            }
        };
        target.par_chunks_mut(width).enumerate().for_each_init(
            || (vec![[0.0f32; 3]; self.width], vec![[0.0f32; 3]; width]),
            |(small, large), (y, out)| {
                small.fill([0.0; 3]);
                for (row, part) in parts(y, self.height) {
                    let from = &self.all[row * self.width..][..self.width];
                    for (sum, p) in small.iter_mut().zip(from) {
                        (0..3).for_each(|c| sum[c] += p[c] * part);
                    }
                }
                for (x, target) in large.iter_mut().enumerate() {
                    let [a, b, d] = parts(x, self.width).map(|(i, part)| small[i].map(|v| v * part));
                    *target = std::array::from_fn(|c| a[c] + b[c] + d[c]);
                }
                work(y, out, large);
            },
        );
    }
}

/// Mean of the 5 x 5 values around each one.
fn soften(values: &[f32], width: usize, height: usize) -> Vec<f32> {
    let mut lines = vec![0.0f32; values.len()];
    lines.par_chunks_mut(width).zip(values.par_chunks(width)).for_each(|(out, line)| {
        for (x, target) in out.iter_mut().enumerate() {
            *target = (0..5).map(|k| line[(x + k).saturating_sub(2).min(width - 1)] * TAPS[k]).sum();
        }
    });
    let mut out = vec![0.0f32; values.len()];
    out.par_chunks_mut(width).enumerate().for_each(|(y, out)| {
        for (k, tap) in TAPS.iter().enumerate() {
            let row = (y + k).saturating_sub(2).min(height - 1) * width;
            out.iter_mut().zip(&lines[row..row + width]).for_each(|(sum, v)| *sum += v * tap);
        }
    });
    out
}

/// The joined photo so far.
struct Stack {
    /// Details times weight, and weight. The largest size first, last what is left of the picture.
    levels: Vec<Plane<[f32; 4]>>,
    /// Darkest and brightest value at each place.
    range: Vec<[Rgb; 2]>,
    /// Strength of details that may just as well be noise, in the largest size.
    noise: f32,
}

impl Stack {
    fn new(width: usize, height: usize) -> Self {
        let mut levels = Vec::new();
        let (mut w, mut h) = (width, height);
        loop {
            levels.push(Plane { width: w, height: h, all: vec![[0.0; 4]; w * h] });
            if w.min(h) < SMALLEST * 2 {
                break;
            }
            (w, h) = (w.div_ceil(2), h.div_ceil(2));
        }
        let range = vec![[[f32::INFINITY; 3], [f32::NEG_INFINITY; 3]]; width * height];
        Self { levels, range, noise: 0.0 }
    }

    fn add(&mut self, pixels: &[Rgb], gain: f32) {
        let (width, height) = (self.levels[0].width, self.levels[0].height);
        let all = pixels.par_iter().map(|p| encode(&p.map(|v| v * gain))).collect();
        let mut picture = Plane { width, height, all };
        self.range.par_iter_mut().zip(&picture.all).for_each(|(range, p)| {
            for c in 0..3 {
                range[0][c] = range[0][c].min(p[c]);
                range[1][c] = range[1][c].max(p[c]);
            }
        });
        let last = self.levels.len() - 1;
        let (mut strength, mut columns) = (Vec::<f32>::new(), 0);
        for (i, level) in self.levels.iter_mut().enumerate() {
            let (width, height) = (picture.width, picture.height);
            if i == last {
                // Nobody sees sharpness here, the next larger size decides.
                level.all.par_iter_mut().enumerate().for_each(|(i, sum)| {
                    let weight =
                        strength.get(i / width * 2 * columns + i % width * 2).copied().unwrap_or(1.0);
                    (0..3).for_each(|c| sum[c] += picture.all[i][c] * weight);
                    sum[3] += weight;
                });
                break;
            }
            let small = picture.half();
            small.enlarged(&mut picture.all, width, |_, line, soft| {
                line.iter_mut().zip(soft).for_each(|(p, s)| (0..3).for_each(|c| p[c] -= s[c]));
            });
            let energy: Vec<f32> = picture
                .all
                .par_iter()
                .map(|p| {
                    // Single colors have too many stray values to decide on their own.
                    let light = 0.25 * p[0] + 0.65 * p[1] + 0.1 * p[2];
                    light * light + 0.05 * (p[0] * p[0] + p[2] * p[2])
                })
                .collect();
            let energy = soften(&energy, width, height);
            if i == 0 && self.noise == 0.0 {
                // Somewhere there is always an area without details.
                let mut some: Vec<f32> = energy.iter().step_by(97).copied().collect();
                let place = some.len() / 10;
                self.noise = some.select_nth_unstable_by(place, f32::total_cmp).1.max(1e-9) * 1.5;
            }
            // Averaging halves noise with every level, and energy is its square.
            let noise = self.noise / 4f32.powi(i as i32);
            let scale = 1.0 / noise;
            strength = energy.into_par_iter().map(|e| (1.0 + e * scale).powi(CLARITY)).collect();
            level.all.par_iter_mut().zip(&picture.all).zip(&strength).for_each(|((sum, p), weight)| {
                (0..3).for_each(|c| sum[c] += p[c] * weight);
                sum[3] += weight;
            });
            columns = width;
            picture = small;
        }
    }

    fn finish(mut self) -> Vec<Rgb> {
        let mean = |s: &[f32; 4]| -> Rgb { std::array::from_fn(|c| s[c] / s[3].max(1e-20)) };
        let Some(rest) = self.levels.pop() else { return Vec::new() };
        let all = rest.all.par_iter().map(mean).collect();
        let mut picture = Plane { width: rest.width, height: rest.height, all };
        while let Some(level) = self.levels.pop() {
            let mut all: Vec<Rgb> = level.all.par_iter().map(mean).collect();
            picture.enlarged(&mut all, level.width, |_, line, soft| {
                line.iter_mut().zip(soft).for_each(|(p, s)| (0..3).for_each(|c| p[c] += s[c]));
            });
            picture = Plane { width: level.width, height: level.height, all };
        }
        // Nothing may become brighter or darker than in all of the photos.
        let limited = picture.all.par_iter().zip(&self.range);
        limited.map(|(p, r)| std::array::from_fn(|c| decode(p[c].clamp(r[0][c], r[1][c])))).collect()
    }
}

/// Pixels of the sensor that are brighter or darker than all around them in almost every photo. The
/// picture moves from photo to photo, they do not, and would leave a trail of colored dots.
#[derive(Default)]
struct Defects {
    /// How often each pixel was brighter, darker and very different.
    seen: Vec<[u8; 3]>,
    photos: usize,
}

impl Defects {
    /// Pixels of the same color nearby, for every place in the color filter.
    fn neighbors(cfa: &Cfa) -> Vec<Vec<[isize; 2]>> {
        let n = cfa.size();
        let near = |i: usize| {
            let (x, y) = (i % n, i / n);
            let all = (-2isize..=2).flat_map(|dy| (-2isize..=2).map(move |dx| [dx, dy]));
            let same = |d: &[isize; 2]| {
                let at = |v: usize, d: isize| (v as isize + d).rem_euclid(n as isize) as usize;
                *d != [0, 0] && cfa.color(at(x, d[0]), at(y, d[1])) == cfa.color(x, y)
            };
            all.filter(same).collect()
        };
        (0..n * n).map(near).collect()
    }

    fn look(&mut self, image: &SourceImage) {
        let Pixels::Mosaic { cfa, data } = &image.pixels else { return };
        let (width, height, n) = (image.width, image.height, cfa.size());
        let near = Self::neighbors(cfa);
        self.seen.resize(data.len(), [0; 3]);
        self.photos += 1;
        self.seen.par_chunks_mut(width).enumerate().skip(2).take(height.saturating_sub(4)).for_each(
            |(y, line)| {
                for x in 2..width - 2 {
                    let i = y * width + x;
                    let (mut low, mut high) = (f32::INFINITY, f32::NEG_INFINITY);
                    for [dx, dy] in &near[y % n * n + x % n] {
                        let v = data[i.wrapping_add_signed(dy * width as isize + dx)];
                        (low, high) = (low.min(v), high.max(v));
                    }
                    line[x][0] += u8::from(data[i] > high);
                    line[x][1] += u8::from(data[i] < low);
                    let far = 0.004 + 0.1 * high;
                    line[x][2] += u8::from(data[i] > high + far || data[i] < low - far);
                }
            },
        );
    }

    /// Puts the middle of the neighbors in their place.
    fn mend(&self, image: &mut SourceImage) {
        let width = image.width;
        // In a few photos it could be by chance or something in the picture.
        if self.photos < 5 {
            return;
        }
        let most = (self.photos * 4).div_ceil(5) as u8;
        // Some flicker.
        let some = self.photos.div_ceil(5).max(3) as u8;
        let Pixels::Mosaic { cfa, data } = &mut image.pixels else { return };
        let (near, n) = (Self::neighbors(cfa), cfa.size());
        for (i, _) in self.seen.iter().enumerate().filter(|(_, s)| s[0].max(s[1]) >= most || s[2] >= some) {
            let places = &near[i / width % n * n + i % width % n];
            let mut values: Vec<f32> =
                places.iter().map(|[x, y]| data[i.wrapping_add_signed(y * width as isize + x)]).collect();
            values.sort_by(f32::total_cmp);
            data[i] = (values[values.len() / 2] + values[(values.len() - 1) / 2]) / 2.0;
        }
    }
}

/// Only what belongs to the picture.
fn visible(image: &SourceImage) -> Vec<Rgb> {
    let (all, crop) = (full_color(image), image.crop);
    let lines = (crop.y..crop.y + crop.height).into_par_iter();
    lines.flat_map_iter(|y| all[y * image.width + crop.x..][..crop.width].iter().copied()).collect()
}

/// Joins photos that are given in the order in which they were taken. Returns the joined photo and
/// which one it was laid onto.
pub fn stack_images(
    load: impl Fn(usize) -> Result<SourceImage, ExportError> + Sync,
    exposures: &[f32],
    progress: &dyn Fn(usize, usize),
) -> Result<(SourceImage, usize), ExportError> {
    let count = exposures.len();
    let mut size = None;
    let mut before: Option<Guide> = None;
    // From the first photo to each of the others, and brightness in comparison to it.
    let (mut moves, mut gains) = (vec![Move::NONE], vec![1.0f32]);
    let mut balance = [1.0; 3];
    let mut defects = Defects::default();
    for i in 0..count {
        let mut image = load(i)?;
        let dimensions = (image.crop.width, image.crop.height);
        if *size.get_or_insert(dimensions) != dimensions {
            return failed(tr("The photos have different sizes"));
        }
        if i == 0 {
            balance = image.white_balance;
        }
        image.white_balance = balance;
        defects.look(&image);
        let guide = Guide::new(&visible(&image), dimensions.0, dimensions.1);
        if let Some(before) = &before {
            let found = align::find(before, &guide, exposures[i - 1] / exposures[i]);
            let step = found.moved.unwrap_or(Move::NONE);
            moves.push(moves[i - 1].then(&step));
            gains.push(gains[i - 1] * exposures[i - 1] / exposures[i] * found.gain);
        }
        before = Some(guide);
        progress(i + 1, count * 2);
    }

    // The one that shows the least gives the frame, so that no photo is missing at the edges.
    let base = (0..count).max_by(|a, b| moves[*a].growth().total_cmp(&moves[*b].growth())).unwrap_or(0);
    let back = moves[base].back();
    let (width, height) = size.unwrap_or_default();
    let mut inside = Rect { x: 0, y: 0, width, height };
    let mut stack = Stack::new(width, height);
    let mut first = None;
    let prepare = |i: usize| -> Result<(SourceImage, Vec<Rgb>), ExportError> {
        let mut image = load(i)?;
        image.white_balance = balance;
        defects.mend(&mut image);
        let pixels = visible(&image);
        image.pixels = Pixels::Rgb(Vec::new());
        Ok((image, pixels))
    };
    let mut next = Some(prepare(0));
    for i in 0..count {
        let Some(ready) = next.take() else { break };
        let (image, mut pixels) = ready?;
        if i != base {
            let moved = back.then(&moves[i]);
            inside = moved.inside(inside, width, height);
            pixels = moved.apply_filled(&pixels, width, height);
        }
        // The next one is read while this one is added.
        let add = || stack.add(&pixels, gains[i] / gains[base]);
        next = rayon::join(add, || (i + 1 < count).then(|| prepare(i + 1))).1;
        if i == base {
            first = Some(image);
        }
        progress(count + i + 1, count * 2);
    }
    if inside.width < width / 2 || inside.height < height / 2 {
        return failed(tr("The photos do not show the same scene"));
    }
    let Some(image) = first else { return failed(tr("The photos do not show the same scene")) };
    let all = stack.finish();
    let lines = (inside.y..inside.y + inside.height).into_par_iter();
    let joined: Vec<Rgb> = lines
        .flat_map_iter(|y| &all[y * width + inside.x..][..inside.width])
        .map(|p| std::array::from_fn(|c| p[c] / balance[c]))
        .collect();
    let joined = SourceImage {
        width: inside.width,
        height: inside.height,
        pixels: Pixels::Rgb(joined),
        crop: Rect { x: 0, y: 0, ..inside },
        fringes: Default::default(),
        noise: Default::default(),
        ..image
    };
    Ok((joined, base))
}

/// Joins raw photos into the new file `target`, a DNG. Existing files are kept. `progress` gets the
/// steps done and all steps.
pub fn stack(photos: &[PathBuf], target: &Path, progress: &dyn Fn(usize, usize)) -> Result<(), ExportError> {
    if target.exists() {
        return Err(ExportError::Exists(target.to_owned()));
    }
    if !(2..=MAX_PHOTOS).contains(&photos.len()) {
        return failed(rd_i18n::tr!("Select 2 to {n} photos of the same scene", MAX_PHOTOS));
    }
    if !photos.iter().all(|p| rd_raw::is_raw(p)) {
        return failed(tr("Only raw photos can be merged"));
    }
    let infos = photos.iter().map(|p| rd_raw::load_info(p)).collect::<Result<Vec<_>, _>>()?;
    if infos.iter().any(|i| (&i.make, &i.model) != (&infos[0].make, &infos[0].model)) {
        return failed(tr("The photos are from different cameras"));
    }
    let order = order(photos, &infos);
    let exposures: Option<Vec<f32>> = order.iter().map(|i| exposure(&infos[*i])).collect();
    let exposures = exposures.unwrap_or_else(|| vec![1.0; photos.len()]);
    let load = |i: usize| Ok(rd_raw::load(&photos[order[i]])?);
    let (joined, base) = stack_images(load, &exposures, progress)?;
    write(joined, &EditState::default(), &photos[order[base]], target)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::support;

    const SIZE: [u32; 2] = [480, 320];

    fn coarse(x: f32, y: f32) -> f32 {
        0.25 + 0.06 * (x * 0.05 + y * 0.03).sin() + 0.05 * (x * 0.021 - y * 0.06).cos()
    }

    fn fine(x: f32, y: f32) -> f32 {
        0.08 * (x * 0.9).sin() * (y * 0.8).cos()
    }

    /// Photo number `i` is sharp in one of three parts and shows things a little larger each time.
    fn series(folder: &Path) -> Vec<PathBuf> {
        let middle = [SIZE[0] as f32 / 2.0, SIZE[1] as f32 / 2.0];
        (0..6)
            .map(|i| {
                let scale = 1.0 + 0.006 * i as f32;
                let bytes = support::exposed(SIZE[0], SIZE[1], 1, 100, |px, py| {
                    // A broken pixel.
                    if (px, py) == (200, 150) {
                        return [0.9; 3];
                    }
                    let x = (px as f32 - middle[0]) / scale + middle[0];
                    let y = (py as f32 - middle[1]) / scale + middle[1];
                    let away = (x / SIZE[0] as f32 - (i as f32 + 0.5) / 6.0) * 6.0;
                    [coarse(x, y) + fine(x, y) * (-away * away).exp(); 3]
                });
                let path = folder.join(format!("p{}.dng", i + 7));
                std::fs::write(&path, bytes).unwrap();
                path
            })
            .collect()
    }

    #[test]
    fn every_part_is_sharp() {
        let dir = tempfile::tempdir().unwrap();
        let mut photos = series(dir.path());
        // p10 must not come before p7.
        photos.sort();
        let infos: Vec<_> = photos.iter().map(|p| rd_raw::load_info(p).unwrap()).collect();
        let order = order(&photos, &infos);
        assert_eq!(photos[order[0]].file_name().unwrap(), "p7.dng");
        let target = target(&photos[order[0]]);
        assert_eq!(target.file_name().unwrap(), "p7-Focus.dng");
        let steps = std::sync::Mutex::new(Vec::new());
        stack(&photos, &target, &|done, all| steps.lock().unwrap().push((done, all))).unwrap();
        assert_eq!(steps.into_inner().unwrap(), (1..=12).map(|i| (i, 12)).collect::<Vec<_>>());
        assert!(matches!(stack(&photos, &target, &|_, _| ()), Err(ExportError::Exists(_))));

        // How much fine detail there is in each of eight columns.
        let detail = |path: &Path| -> Vec<f32> {
            let image = rd_raw::load(path).unwrap();
            let all = full_color(&image);
            let (w, h) = (image.width, image.height);
            let column = |c: usize| {
                let (mut sum, mut count) = (0.0, 0.0);
                for y in 20..h - 20 {
                    for x in 20 + c * (w - 40) / 8..20 + (c + 1) * (w - 40) / 8 {
                        let at = |x: usize, y: usize| all[y * w + x][1];
                        let around = (at(x - 3, y) + at(x + 3, y) + at(x, y - 3) + at(x, y + 3)) / 4.0;
                        sum += (at(x, y) - around).powi(2);
                        count += 1.0;
                    }
                }
                f32::sqrt(sum / count)
            };
            (0..8).map(column).collect()
        };
        let joined = detail(&target);
        let single: Vec<Vec<f32>> = photos.iter().map(|p| detail(p)).collect();
        for c in 0..8 {
            let best = single.iter().map(|s| s[c]).fold(0.0, f32::max);
            assert!(joined[c] > 0.85 * best, "column {c}: {} of {best}", joined[c]);
        }
        // Nothing is left of the broken pixel, in none of the places it was moved to.
        let image = rd_raw::load(&target).unwrap();
        assert!(full_color(&image).iter().all(|p| p[1] < 0.6));
    }

    #[test]
    fn unsuitable_photos_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let photos = series(dir.path());
        let target = dir.path().join("new.dng");
        assert!(stack(&photos[..1], &target, &|_, _| ()).is_err());
        let picture = dir.path().join("a.jpg");
        image::RgbImage::new(8, 8).save(&picture).unwrap();
        assert!(stack(&[photos[0].clone(), picture], &target, &|_, _| ()).is_err());
        assert!(!target.exists());
    }
}

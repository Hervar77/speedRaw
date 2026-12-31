//! Joins overlapping photos into one wide picture.

mod adjust;
mod blend;
mod features;
mod seam;

use std::path::{Path, PathBuf};

use half::f16;
use image::{DynamicImage, RgbImage};
use rayon::prelude::*;
use rd_core::{CropRect, EditState, LensEdit, Orientation, Pixels, Rect, SourceImage};
use rd_i18n::tr;
use rd_pipeline::Engine;

use crate::{ExportError, persist, temporary};
use adjust::{Camera, Link, Rotation, STRAIGHT, Vec3, apply};
use blend::{GRID, Layer};
use features::{FINE, Gray, SMALL};
use seam::{NOBODY, View};

pub const MAX_PHOTOS: usize = 30;
/// More would hardly fit into the memory of most computers and graphics cards.
const MAX_PIXELS: f64 = 90e6;
const MAX_EDGE: f64 = 16_000.0;
/// Pixels of the small picture for the borders.
const PLAN: f64 = 160_000.0;
/// Edge of the parts that are computed one by one, and what they see of their surroundings.
const PART: usize = GRID * 16;
const MARGIN: usize = GRID * 3;
/// So many points have to fit before two photos count as overlapping.
const LEAST_PAIRS: usize = 18;

type Rgb = [f32; 3];

/// How the round view gets onto the flat picture.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum Projection {
    #[default]
    Automatic,
    /// Straight lines stay straight, only for narrow views.
    Perspective,
    /// Vertical lines stay straight.
    Cylinder,
    /// For views that are wide in both directions.
    Sphere,
}

impl Projection {
    fn ray(self, x: f64, y: f64) -> Vec3 {
        match self {
            Self::Automatic | Self::Perspective => [x, y, 1.0],
            Self::Cylinder => [x.sin(), y, x.cos()],
            Self::Sphere => [x.sin() * y.cos(), y.sin(), x.cos() * y.cos()],
        }
    }

    fn place(self, [x, y, z]: Vec3) -> Option<[f64; 2]> {
        match self {
            Self::Automatic | Self::Perspective => (z > 0.15).then_some([x / z, y / z]),
            Self::Cylinder => {
                let r = x.hypot(z);
                (r > 0.2).then(|| [x.atan2(z), y / r])
            }
            Self::Sphere => Some([x.atan2(z), y.atan2(x.hypot(z))]),
        }
    }
}

/// Free name next to the first photo: `name-Pano.dng`.
pub fn target(photo: &Path) -> PathBuf {
    let stem = photo.file_stem().unwrap_or_default().to_string_lossy();
    let folder = photo.parent().unwrap_or(Path::new("."));
    crate::free_path(folder, Path::new(&format!("{stem}-Pano.x")), crate::Format::Dng)
}

fn failed<T>(reason: impl Into<String>) -> Result<T, ExportError> {
    Err(ExportError::Merge(reason.into()))
}

/// Upright photo without lens errors, white-balanced camera RGB.
struct Photo {
    width: usize,
    height: usize,
    pixels: Vec<[f16; 3]>,
}

impl Photo {
    fn long(&self) -> f64 {
        self.width.max(self.height) as f64
    }

    fn at(&self, x: usize, y: usize) -> Rgb {
        self.pixels[y * self.width + x].map(f16::to_f32)
    }

    /// Pixel for a point that counts from the middle, as a fraction of the long edge.
    fn place(&self, p: [f64; 2]) -> [f64; 2] {
        let long = self.long();
        [p[0] * long + self.width as f64 / 2.0 - 0.5, p[1] * long + self.height as f64 / 2.0 - 0.5]
    }

    fn sample(&self, p: [f64; 2]) -> Option<Rgb> {
        let [x, y] = self.place(p);
        // The outermost pixels are often bad.
        if x < 3.0 || y < 3.0 || x >= self.width as f64 - 4.0 || y >= self.height as f64 - 4.0 {
            return None;
        }
        let (column, row) = (x as usize, y as usize);
        let weights = |t: f32| {
            let (t2, t3) = (t * t, t * t * t);
            [
                0.5 * (-t3 + 2.0 * t2 - t),
                0.5 * (3.0 * t3 - 5.0 * t2 + 2.0),
                0.5 * (-3.0 * t3 + 4.0 * t2 + t),
                0.5 * (t3 - t2),
            ]
        };
        let (wx, wy) = (weights(x.fract() as f32), weights(y.fract() as f32));
        let mut sum = [0.0f32; 3];
        let (mut low, mut high) = ([f32::INFINITY; 3], [f32::NEG_INFINITY; 3]);
        for (j, wy) in wy.iter().enumerate() {
            for (i, wx) in wx.iter().enumerate() {
                let p = self.at(column + i - 1, row + j - 1);
                for c in 0..3 {
                    sum[c] += p[c] * wx * wy;
                    low[c] = low[c].min(p[c]);
                    high[c] = high[c].max(p[c]);
                }
            }
        }
        Some(std::array::from_fn(|c| sum[c].clamp(low[c], high[c])))
    }

    /// Mean of the surroundings, for small versions.
    fn coarse(&self, p: [f64; 2], reach: usize) -> Option<Rgb> {
        let [x, y] = self.place(p);
        if x < 3.0 || y < 3.0 || x >= self.width as f64 - 4.0 || y >= self.height as f64 - 4.0 {
            return None;
        }
        let (column, row) = (x as usize, y as usize);
        let range = |v: usize, n: usize| {
            (v.saturating_sub(reach)..(v + reach + 1).min(n)).step_by((reach / 3).max(1))
        };
        let (mut sum, mut count) = ([0.0f32; 3], 0.0f32);
        for y in range(row, self.height) {
            for x in range(column, self.width) {
                let p = self.at(x, y);
                (0..3).for_each(|c| sum[c] += p[c]);
                count += 1.0;
            }
        }
        Some(sum.map(|v| v / count))
    }

    /// Brightness in stops for finding points.
    fn gray(&self) -> Gray {
        let long = self.width.max(self.height);
        let scale = ((SMALL * FINE) as f64 / long as f64).min(1.0);
        let size = |v: usize| ((v as f64 * scale) as usize / FINE * FINE).max(FINE);
        let (width, height) = (size(self.width), size(self.height));
        let data = (0..width * height)
            .into_par_iter()
            .map(|i| {
                let range = |v: usize, n: usize, full: usize| {
                    (v * full / n)..((v + 1) * full).div_ceil(n).max(v * full / n + 1).min(full)
                };
                let (mut sum, mut count) = (0.0f32, 0.0f32);
                for y in range(i / width, height, self.height) {
                    for x in range(i % width, width, self.width) {
                        let [r, g, b] = self.at(x, y);
                        sum += 0.25 * r + 0.5 * g + 0.25 * b;
                        count += 1.0;
                    }
                }
                (sum / count + 0.004).max(1e-4).log2()
            })
            .collect();
        Gray { width, height, data }
    }
}

/// Focal length as a fraction of the long edge, if the capture data says so.
fn focal(image: &SourceImage) -> Option<f64> {
    let (w, h) = (image.crop.width as f64, image.crop.height as f64);
    let millimeters = f64::from(image.info.focal_length.filter(|f| *f > 1.0)?);
    // The crop factor refers to the diagonal.
    let sensor = 43.27 / f64::from(rd_lens::crop_factor(&image.info)?);
    Some(millimeters / (sensor * w.max(h) / w.hypot(h)))
}

/// Everything that is needed to compute any part of the panorama.
struct Plan {
    photos: Vec<Photo>,
    camera: Camera,
    rotations: Vec<Rotation>,
    gains: Vec<f32>,
    projection: Projection,
    /// Left and top edge, and size of a pixel, in units of the projection.
    origin: [f64; 2],
    step: f64,
    width: usize,
    height: usize,
}

impl Plan {
    fn point(&self, photo: usize, x: f64, y: f64) -> Option<[f64; 2]> {
        let ray = self.projection.ray(self.origin[0] + x * self.step, self.origin[1] + y * self.step);
        self.camera.point(apply(&self.rotations[photo], ray))
    }
}

/// Two photos and points that look the same in both.
type Matches = (usize, usize, Vec<[[f32; 2]; 2]>);

/// Which photos overlap, and how the cameras were turned. Photos without a connection are an error.
fn arrange(photos: &[Photo], known: Option<f64>) -> Result<(Camera, Vec<Rotation>, Vec<usize>), ExportError> {
    let found: Vec<features::Photo> = photos.iter().map(|p| features::find(p.gray())).collect();
    let middle: Vec<[f64; 3]> = photos
        .iter()
        .map(|p| {
            let scale = ((SMALL * FINE) as f64 / p.long()).min(1.0) / FINE as f64;
            let size = |v: usize| ((v as f64 * scale * FINE as f64) as usize / FINE) as f64;
            let (w, h) = (size(p.width), size(p.height));
            [w / 2.0, h / 2.0, w.max(h)]
        })
        .collect();
    let point = |photo: usize, p: [f32; 2]| {
        let [x, y, long] = middle[photo];
        [(f64::from(p[0]) + 0.5 - x) / long, (f64::from(p[1]) + 0.5 - y) / long]
    };
    let candidates: Vec<(usize, usize)> =
        (0..photos.len()).flat_map(|a| (a + 1..photos.len()).map(move |b| (a, b))).collect();
    let matches: Vec<Matches> = candidates
        .into_iter()
        .map(|(a, b)| (a, b, features::matches(&found[a], &found[b])))
        .filter(|m| m.2.len() >= LEAST_PAIRS)
        .collect();
    let points = |(a, b, pairs): &Matches| -> Vec<[[f64; 2]; 2]> {
        pairs.iter().map(|[p, q]| [point(*a, *p), point(*b, *q)]).collect()
    };

    // Without capture data the focal length with the most fitting points is a good start.
    let guesses = known.map_or_else(|| vec![0.6, 0.8, 1.05, 1.4, 1.9, 2.6, 3.6, 5.0], |f| vec![f]);
    let agree = |focal: f64| -> Vec<(Rotation, Vec<usize>)> {
        let camera = Camera { focal, bend: 0.0 };
        matches.iter().map(|m| adjust::compare(&camera, &points(m), 0.012)).collect()
    };
    let (focal, results) = guesses
        .into_iter()
        .map(|f| (f, agree(f)))
        .max_by_key(|(_, r)| r.iter().map(|r| r.1.len()).sum::<usize>())
        .ok_or_else(|| ExportError::Merge(tr("The photos do not overlap").into()))?;
    let mut camera = Camera { focal, bend: 0.0 };

    let mut links = Vec::new();
    let mut turns = Vec::new();
    for (m, (rotation, good)) in matches.iter().zip(&results) {
        if good.len() < LEAST_PAIRS || good.len() * 5 < m.2.len() {
            continue;
        }
        let pairs: Vec<[[f64; 2]; 2]> = good
            .par_iter()
            .filter_map(|i| {
                let [p, q] = m.2[*i];
                let q = features::refine(&found[m.0], &found[m.1], p, q)?;
                Some([point(m.0, p), point(m.1, q)])
            })
            .collect();
        if pairs.len() >= LEAST_PAIRS / 2 {
            links.push(Link { a: m.0, b: m.1, pairs });
            turns.push(*rotation);
        }
    }
    drop(found);

    // From the photo with the most connections to the others, over the best connections.
    let weight =
        |i: usize| links.iter().filter(|l| l.a == i || l.b == i).map(|l| l.pairs.len()).sum::<usize>();
    let start = (0..photos.len()).max_by_key(|i| (weight(*i), std::cmp::Reverse(*i))).unwrap_or(0);
    let mut rotations: Vec<Option<Rotation>> = vec![None; photos.len()];
    rotations[start] = Some(STRAIGHT);
    let mut order = vec![start];
    while order.len() < photos.len() {
        let next = links
            .iter()
            .zip(&turns)
            .filter(|(l, _)| rotations[l.a].is_some() != rotations[l.b].is_some())
            .max_by_key(|(l, _)| l.pairs.len());
        let Some((link, turn)) = next else {
            let missing = (0..photos.len()).filter(|i| rotations[*i].is_none()).count();
            return failed(match missing {
                1 => rd_i18n::tr("One of the photos does not overlap with the others").to_owned(),
                n => rd_i18n::tr!("{n} of the photos do not overlap with the others", n),
            });
        };
        let (from, to, turn) = match rotations[link.a] {
            Some(from) => (from, link.b, *turn),
            None => {
                let back: Rotation = std::array::from_fn(|r| std::array::from_fn(|c| turn[c][r]));
                (rotations[link.b].unwrap_or(STRAIGHT), link.a, back)
            }
        };
        rotations[to] = Some(adjust::product(&turn, &from));
        order.push(to);
    }
    let mut rotations: Vec<Rotation> = rotations.into_iter().flatten().collect();
    let left = adjust::improve(&mut camera, &mut rotations, &links);
    if left > 0.006 {
        return failed(tr("The photos do not fit together. Was the camera moved instead of turned?"));
    }
    adjust::level(&mut rotations);
    Ok((camera, rotations, order))
}

/// Where the photos end in units of the projection. `None` if it cannot show all of them.
fn extent(
    photos: &[Photo],
    camera: &Camera,
    rotations: &[Rotation],
    projection: Projection,
) -> Option<[f64; 4]> {
    let mut area = [f64::INFINITY, f64::INFINITY, f64::NEG_INFINITY, f64::NEG_INFINITY];
    for (photo, rotation) in photos.iter().zip(rotations) {
        let (w, h) = (photo.width as f64 / photo.long() / 2.0, photo.height as f64 / photo.long() / 2.0);
        for i in 0..=40 {
            let t = f64::from(i) / 20.0 - 1.0;
            for p in [[t * w, -h], [t * w, h], [-w, t * h], [w, t * h], [t * w, t * h]] {
                let world = adjust::back(rotation, camera.ray(p));
                let [x, y] = projection.place(world)?;
                area = [area[0].min(x), area[1].min(y), area[2].max(x), area[3].max(y)];
            }
        }
    }
    let largest = match projection {
        Projection::Automatic | Projection::Perspective => 2.6,
        Projection::Cylinder => 1.6,
        Projection::Sphere => 4.0,
    };
    (area[1] > -largest && area[3] < largest && area[0] > -largest.max(3.2) && area[2] < largest.max(3.2))
        .then_some(area)
}

fn plan(
    photos: Vec<Photo>,
    known: Option<f64>,
    wanted: Projection,
) -> Result<(Plan, Vec<usize>), ExportError> {
    let (camera, rotations, order) = arrange(&photos, known)?;
    let try_it = |p: Projection| extent(&photos, &camera, &rotations, p).map(|area| (p, area));
    let found = match wanted {
        Projection::Automatic => {
            let fits = |area: &[f64; 4], x: f64, y: f64| area[2] - area[0] < x && area[3] - area[1] < y;
            try_it(Projection::Perspective)
                .filter(|(_, a)| fits(a, 1.5, 1.2))
                .or_else(|| try_it(Projection::Cylinder).filter(|(_, a)| fits(a, 7.0, 1.7)))
                .or_else(|| try_it(Projection::Sphere))
        }
        p => try_it(p),
    };
    let Some((projection, area)) = found else {
        return failed(tr("The view is too wide for this projection, choose another one"));
    };
    let (w, h) = (area[2] - area[0], area[3] - area[1]);
    // As sharp as the photos are in the middle.
    let mut density = camera.focal * photos[order[0]].long();
    density *= (MAX_PIXELS / (w * h * density * density)).sqrt().min(1.0);
    density *= (MAX_EDGE / (w.max(h) * density)).min(1.0);
    let size = |v: f64| ((v * density) as usize).max(GRID);
    let gains = vec![1.0; photos.len()];
    let plan = Plan {
        camera,
        rotations,
        gains,
        projection,
        origin: [area[0], area[1]],
        step: 1.0 / density,
        width: size(w),
        height: size(h),
        photos,
    };
    Ok((plan, order))
}

/// Differences in exposure, from what overlapping photos show in the same place.
fn balance(views: &[View]) -> Vec<f32> {
    let n = views.len();
    let (mut m, mut v) = (vec![vec![0.0f64; n]; n], vec![0.0f64; n]);
    for (i, row) in m.iter_mut().enumerate() {
        // Without a reason nothing changes.
        row[i] = 1.0;
    }
    for a in 0..n {
        for b in a + 1..n {
            let mut stops: Vec<f64> = views[a]
                .pixels
                .iter()
                .zip(&views[b].pixels)
                .filter_map(|(p, q)| {
                    let (p, q) = ((*p)?, (*q)?);
                    let light = |p: &Rgb| 0.25 * p[0] + 0.5 * p[1] + 0.25 * p[2];
                    let high = |p: &Rgb| p.iter().copied().fold(0.0, f32::max);
                    (high(&p) < 0.85 && high(&q) < 0.85 && light(&p) > 0.004 && light(&q) > 0.004)
                        .then(|| f64::from((light(&p) / light(&q)).log2()))
                })
                .collect();
            if stops.len() < 40 {
                continue;
            }
            stops.sort_by(f64::total_cmp);
            let (median, weight) = (stops[stops.len() / 2], stops.len() as f64);
            // After the correction both have to be equally bright: gain a + median = gain b.
            m[a][a] += weight;
            m[b][b] += weight;
            m[a][b] -= weight;
            m[b][a] -= weight;
            v[a] -= weight * median;
            v[b] += weight * median;
        }
    }
    match adjust::solve(m, v) {
        Some(stops) => stops.into_iter().map(|s| (s as f32).clamp(-5.0, 5.0).exp2()).collect(),
        None => vec![1.0; n],
    }
}

/// Small versions of the panorama and which photo is seen where.
struct Borders {
    width: usize,
    height: usize,
    /// Pixels of the panorama per pixel of the small version.
    scale: f64,
    labels: Vec<u8>,
}

impl Borders {
    fn new(plan: &mut Plan, order: &[usize]) -> Self {
        let scale = ((plan.width * plan.height) as f64 / PLAN).sqrt().max(1.0);
        let (width, height) =
            ((plan.width as f64 / scale).ceil() as usize, (plan.height as f64 / scale).ceil() as usize);
        let reach = (scale / 2.0) as usize;
        let views: Vec<View> = (0..plan.photos.len())
            .map(|photo| View {
                pixels: (0..width * height)
                    .into_par_iter()
                    .map(|i| {
                        let at = |v: usize| (v as f64 + 0.5) * scale;
                        plan.photos[photo].coarse(plan.point(photo, at(i % width), at(i / width))?, reach)
                    })
                    .collect(),
            })
            .collect();
        plan.gains = balance(&views);
        let views: Vec<View> = views
            .into_iter()
            .zip(&plan.gains)
            .map(|(v, gain)| View {
                pixels: v.pixels.into_iter().map(|p| p.map(|p| p.map(|v| v * gain))).collect(),
            })
            .collect();
        let labels = seam::labels(width, height, &views, order);
        Self { width, height, scale, labels }
    }

    /// Photos in the order in which they are preferred at a pixel of the panorama.
    fn at(&self, x: f64, y: f64) -> [u8; 4] {
        let place = |v: f64, n: usize| {
            let p = (v / self.scale - 0.5).clamp(0.0, (n - 1) as f64);
            (p as usize, (p as usize + 1).min(n - 1), p.fract())
        };
        let ((x0, x1, fx), (y0, y1, fy)) = (place(x, self.width), place(y, self.height));
        let label = |x: usize, y: usize| self.labels[y * self.width + x];
        let near = [
            (label(x0, y0), (1.0 - fx) * (1.0 - fy)),
            (label(x1, y0), fx * (1.0 - fy)),
            (label(x0, y1), (1.0 - fx) * fy),
            (label(x1, y1), fx * fy),
        ];
        // Smooth lines instead of steps: whoever has the largest share.
        let mut shares = near.map(|(l, _)| (l, near.iter().filter(|n| n.0 == l).map(|n| n.1).sum::<f64>()));
        shares.sort_by(|a, b| b.1.total_cmp(&a.1));
        shares.map(|s| s.0)
    }
}

fn render(plan: &Plan, borders: &Borders) -> Vec<[f16; 3]> {
    let (width, height) = (plan.width, plan.height);
    let mut out = vec![[f16::ZERO; 3]; width * height];
    let all: Vec<u8> = (0..plan.photos.len() as u8).collect();
    let part = |left: usize, top: usize| -> Vec<Rgb> {
        let edge = PART + 2 * MARGIN;
        let at = |i: usize| {
            let x = left as f64 + (i % edge) as f64 - MARGIN as f64 + 0.5;
            (x, top as f64 + (i / edge) as f64 - MARGIN as f64 + 0.5)
        };
        // Outside of the panorama there may still be something to see.
        let wanted: Vec<[u8; 4]> = (0..edge * edge).map(&at).map(|(x, y)| borders.at(x, y)).collect();
        let mut used: Vec<u8> = wanted.iter().flatten().copied().filter(|l| *l != NOBODY).collect();
        used.sort_unstable();
        used.dedup();
        let mut layers: Vec<(u8, Layer)> = Vec::new();
        let layer = |photo: u8| {
            let (index, gain) = (photo as usize, plan.gains[photo as usize]);
            let pixels = (0..edge * edge)
                .map(|i| {
                    let (x, y) = at(i);
                    let color = plan.photos[index].sample(plan.point(index, x, y)?)?;
                    Some(color.map(|v| v * gain))
                })
                .collect();
            (photo, Layer { pixels, chosen: vec![false; edge * edge] })
        };
        layers.extend(used.iter().map(|p| layer(*p)));
        let mut single = layers.len() == 1;
        // The small version is not exact at the edges, there another photo may have to help out.
        let gaps = |layers: &[(u8, Layer)]| -> Vec<usize> {
            (0..edge * edge)
                .filter(|i| wanted[*i][0] != NOBODY && layers.iter().all(|l| l.1.pixels[*i].is_none()))
                .collect()
        };
        if !gaps(&layers).is_empty() {
            for photo in all.iter().filter(|p| !used.contains(p)) {
                let new = layer(*photo);
                if gaps(&layers).iter().any(|i| new.1.pixels[*i].is_some()) {
                    layers.push(new);
                    single = false;
                }
            }
        }
        for i in 0..edge * edge {
            let by_label = wanted[i].iter().filter_map(|l| layers.iter().position(|x| x.0 == *l));
            let choice = by_label.chain(0..layers.len()).find(|l| layers[*l].1.pixels[i].is_some());
            if let Some(choice) = choice {
                layers[choice].1.chosen[i] = true;
            }
        }
        let flat =
            || (0..edge * edge).map(|i| layers.iter().find(|l| l.1.chosen[i]).and_then(|l| l.1.pixels[i]));
        let covered: Vec<bool> = flat().map(|p| p.is_some()).collect();
        let colors: Vec<Rgb> = if single || layers.is_empty() {
            flat().map(Option::unwrap_or_default).collect()
        } else {
            let layers: Vec<Layer> = layers.into_iter().map(|l| l.1).collect();
            blend::blend(&layers, edge, edge)
        };
        (0..PART * PART)
            .map(|i| {
                let i = (i / PART + MARGIN) * edge + i % PART + MARGIN;
                if covered[i] { colors[i] } else { [0.0; 3] }
            })
            .collect()
    };
    let (columns, rows) = (width.div_ceil(PART), height.div_ceil(PART));
    for row in 0..rows {
        let parts: Vec<Vec<Rgb>> =
            (0..columns).into_par_iter().map(|column| part(column * PART, row * PART)).collect();
        for (column, part) in parts.iter().enumerate() {
            for y in 0..PART.min(height - row * PART) {
                let line = &mut out[(row * PART + y) * width + column * PART..];
                let count = PART.min(width - column * PART);
                for (target, color) in line[..count].iter_mut().zip(&part[y * PART..]) {
                    *target = color.map(f16::from_f32);
                }
            }
        }
    }
    out
}

/// The joined photo, and the edit that cuts off its uneven edges.
pub fn join_images(
    mut load: impl FnMut(usize) -> Result<SourceImage, ExportError>,
    count: usize,
    projection: Projection,
) -> Result<(SourceImage, EditState), ExportError> {
    if !(2..=MAX_PHOTOS).contains(&count) {
        return failed(rd_i18n::tr!("Select 2 to {n} overlapping photos", MAX_PHOTOS));
    }
    let mut first: Option<SourceImage> = None;
    let mut photos = Vec::new();
    let mut known = None;
    for i in 0..count {
        let mut image = load(i)?;
        match &first {
            Some(first) => {
                if (&image.info.make, &image.info.model) != (&first.info.make, &first.info.model) {
                    return failed(tr("The photos are from different cameras"));
                }
                let zoomed = |a: Option<f32>, b: Option<f32>| match (a, b) {
                    (Some(a), Some(b)) => (a / b).max(b / a) > 1.03,
                    _ => false,
                };
                if zoomed(image.info.focal_length, first.info.focal_length) {
                    return failed(tr("The photos have different focal lengths"));
                }
                // All of them get the colors of the first one.
                image.white_balance = first.white_balance;
            }
            None => known = focal(&image),
        }
        let geometry = rd_lens::geometry(&image, &EditState::default());
        let ([width, height], pixels) = rd_pipeline::aligned(&image, &geometry);
        photos.push(Photo {
            width: width as usize,
            height: height as usize,
            pixels: pixels.into_par_iter().map(|p| p.map(f16::from_f32)).collect(),
        });
        if first.is_none() {
            first = Some(image.with_pixels(Pixels::Rgb(Vec::new())));
        }
    }
    let Some(first) = first else { return failed(tr("The photos do not overlap")) };
    let (mut plan, order) = plan(photos, known, projection)?;
    let borders = Borders::new(&mut plan, &order);
    // The brightest photo decides how much room is needed upwards.
    let most = plan.gains.iter().copied().fold(0.0, f32::max);
    plan.gains.iter_mut().for_each(|g| *g /= most);
    let pixels = render(&plan, &borders);
    let (width, height) = (plan.width, plan.height);
    drop(plan);

    let [left, top, w, h] = seam::largest(borders.width, borders.height, |i| borders.labels[i] != NOBODY);
    let mut edit = EditState {
        // Lens errors have already been corrected.
        lens: LensEdit { enabled: Some(false), fringes: Some(false), ..Default::default() },
        ..Default::default()
    };
    if w > 4 && h > 4 {
        // One cell less on each side, the small version is not exact.
        let share = |start: usize, length: usize, full: usize| {
            let scale = borders.scale / full as f64;
            let from = ((start + 1) as f64 * scale).clamp(0.0, 1.0);
            let to = ((start + length - 1) as f64 * scale).clamp(from, 1.0);
            (((from + to) / 2.0) as f32, (to - from) as f32)
        };
        let ((cx, w), (cy, h)) = (share(left, w, width), share(top, h, height));
        edit.crop.rect = Some(CropRect { cx, cy, width: w, height: h });
    }
    let wb = first.white_balance;
    let pixels = pixels.into_par_iter().map(|p| std::array::from_fn(|c| p[c].to_f32() / wb[c])).collect();
    let mut image = first.with_pixels(Pixels::Rgb(pixels));
    (image.width, image.height) = (width, height);
    image.crop = Rect { x: 0, y: 0, width, height };
    image.orientation = Orientation::default();
    image.to_working = image.to_working.map(|row| row.map(|v| v * most));
    // There is no lens that has taken this picture.
    (image.info.focal_length, image.info.lens) = (None, None);
    Ok((image, edit))
}

/// Joins raw photos into the new file `target`, a DNG. Existing files are kept. Returns the edit the
/// photo should start with.
pub fn join(photos: &[PathBuf], target: &Path, projection: Projection) -> Result<EditState, ExportError> {
    if target.exists() {
        return Err(ExportError::Exists(target.to_owned()));
    }
    if !photos.iter().all(|p| rd_raw::is_raw(p)) {
        return failed(tr("Only raw photos can be joined"));
    }
    let (image, edit) = join_images(|i| Ok(rd_raw::load(&photos[i])?), photos.len(), projection)?;
    let small = Engine::cpu()
        .prepare(&image, &rd_lens::geometry(&image, &edit), &[], Some(1024))
        .and_then(|p| p.render(&edit))?;
    let preview = RgbImage::from_raw(small.width, small.height, crate::rgb(&small.data))
        .map(DynamicImage::ImageRgb8)
        .ok_or_else(|| ExportError::Merge(tr("Picture size is wrong").into()))?;
    let folder = target.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    let file = temporary(folder)?;
    rd_raw::write_linear_dng(&image, &preview, &photos[0], file.path())?;
    persist(file, target, false)?;
    Ok(edit)
}

#[cfg(test)]
mod tests {
    use rd_core::{PhotoInfo, SRGB_TO_REC2020, XYZ_TO_SRGB};

    use super::*;

    const SIZE: [usize; 2] = [720, 480];

    /// Color of the surroundings in a direction: many patches of different size.
    fn scene([x, y, z]: Vec3) -> Rgb {
        let (a, b) = (x.atan2(z) * 40.0, y.atan2(x.hypot(z)) * 40.0);
        let patch = |size: f64, salt: i64| {
            let (i, j) = ((a / size).floor() as i64, (b / size).floor() as i64);
            let n = ((i * 73_856_093) ^ (j * 19_349_663) ^ (salt * 83_492_791)).rem_euclid(1009);
            n as f32 / 1009.0
        };
        let light = 0.08 + 0.25 * patch(2.3, 1) * patch(0.9, 2) + 0.12 * patch(0.5, 3);
        [light, light * (0.7 + 0.3 * patch(3.1, 4)), light * (0.6 + 0.4 * patch(4.7, 5))]
    }

    fn photo(turn: Vec3, gain: f32) -> SourceImage {
        let rotation = adjust::turn(turn);
        let camera = Camera { focal: 0.95, bend: 0.0 };
        let [width, height] = SIZE;
        let long = width as f64;
        let pixels = (0..width * height)
            .into_par_iter()
            .map(|i| {
                // Several rays per pixel, a real sensor sees an area as well.
                let mut sum = [0.0f32; 3];
                for k in 0..9 {
                    let x = (i % width) as f64 + f64::from(k % 3) / 3.0 + 1.0 / 6.0 - width as f64 / 2.0;
                    let y = (i / width) as f64 + f64::from(k / 3) / 3.0 + 1.0 / 6.0 - height as f64 / 2.0;
                    let color = scene(adjust::back(&rotation, camera.ray([x / long, y / long])));
                    (0..3).for_each(|c| sum[c] += color[c] * gain / 9.0);
                }
                sum
            })
            .collect();
        SourceImage {
            width,
            height,
            pixels: Pixels::Rgb(pixels),
            white_balance: [1.0; 3],
            to_working: SRGB_TO_REC2020,
            xyz_to_camera: XYZ_TO_SRGB,
            crop: Rect { x: 0, y: 0, width, height },
            orientation: Orientation::default(),
            needs_base_curve: true,
            info: PhotoInfo::default(),
            fringes: Default::default(),
            noise: Default::default(),
        }
    }

    #[test]
    fn turned_photos_become_one() {
        // Out of order, held a little slanted, and one of them darker.
        let photos =
            [photo([0.02, 0.55, 0.02], 1.0), photo([-0.02, -0.55, 0.0], 0.8), photo([0.01, 0.0, -0.02], 1.0)];
        let load = |i: usize| Ok(photos[i].clone());
        let (image, edit) = join_images(load, 3, Projection::Cylinder).unwrap();
        assert!(image.width as f32 > SIZE[0] as f32 * 1.8, "{} x {}", image.width, image.height);
        assert_eq!(edit.lens.enabled, Some(false));
        let rect = edit.crop.rect.unwrap();
        assert!(rect.width > 0.85 && rect.height > 0.7, "{rect:?}");

        // Every place has the color of the direction it shows. The middle one looks straight ahead.
        let Pixels::Rgb(pixels) = &image.pixels else { panic!() };
        let brightness: f32 = image.to_working[1].iter().sum();
        let mut wrong: Vec<f32> = Vec::new();
        let density = f64::from(SIZE[0] as u32) * 0.95;
        // Which direction is where is only known up to a small shift: the best one counts.
        let error = |dx: i32, dy: i32| {
            let mut all = Vec::new();
            for y in (image.height / 4..image.height * 3 / 4).step_by(23) {
                for x in (image.width / 8..image.width * 7 / 8).step_by(29) {
                    let a = (x as f64 - image.width as f64 / 2.0 + f64::from(dx)) / density;
                    let b = (y as f64 - image.height as f64 / 2.0 + f64::from(dy)) / density;
                    let want = scene([a.sin(), b, a.cos()])[1];
                    all.push((pixels[y * image.width + x][1] * brightness / want).log2().abs());
                }
            }
            all.sort_by(f32::total_cmp);
            all[all.len() * 7 / 10]
        };
        for dy in -14..=14 {
            for dx in -14..=14 {
                wrong.push(error(dx * 2, dy * 2));
            }
        }
        let best = wrong.into_iter().fold(f32::INFINITY, f32::min);
        assert!(best < 0.25, "{best}");
    }

    #[test]
    fn photos_that_do_not_belong_together_are_refused() {
        let photos = [photo([0.0, 0.0, 0.0], 1.0), photo([0.0, 2.5, 0.0], 1.0)];
        assert!(matches!(
            join_images(|i| Ok(photos[i].clone()), 2, Projection::Automatic),
            Err(ExportError::Merge(_))
        ));
        assert!(join_images(|i| Ok(photos[i].clone()), 1, Projection::Automatic).is_err());
    }
}

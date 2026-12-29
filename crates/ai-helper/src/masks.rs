//! Masks for subject, sky and single objects. The models answer with small pictures, their edges are
//! moved to the edges in the photo afterwards.

use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail, ensure};
use image::imageops::{FilterType, resize};
use image::{GrayImage, ImageBuffer, Luma, RgbImage};
use ort::environment::Environment;
use ort::session::Session;
use ort::value::TensorRef;
use rd_ai::Wanted;
use rd_ai::files::{OBJECT_MASK, OBJECT_READER, SKY, SUBJECT};

use crate::model::session;

type Gray = ImageBuffer<Luma<f32>, Vec<f32>>;

/// Color values all of these models were trained with.
const MEAN: [f32; 3] = [0.485, 0.456, 0.406];
const SPREAD: [f32; 3] = [0.229, 0.224, 0.225];
/// Edge of the square pictures for subject and objects, and for the sky.
const FIELD: u32 = 1024;
const SKY_FIELD: u32 = 320;

pub struct Masks {
    environment: Environment,
    folder: PathBuf,
    gpu: bool,
    /// Models for subject and sky.
    simple: HashMap<&'static str, Session>,
    reader: Option<Session>,
    marker: Option<Session>,
    /// What the reader found in the picture used last, for more points in the same one.
    read: Option<(u64, [Vec<f32>; 3])>,
}

fn tensor(picture: &RgbImage, edge: u32) -> Vec<f32> {
    let small = resize(picture, edge, edge, FilterType::Triangle);
    let mut out = Vec::with_capacity((3 * edge * edge) as usize);
    for c in 0..3 {
        out.extend(small.pixels().map(|p| (f32::from(p[c]) / 255.0 - MEAN[c]) / SPREAD[c]));
    }
    out
}

fn sigmoid(v: f32) -> f32 {
    1.0 / (1.0 + (-v).exp())
}

/// Mean over a square around every pixel.
fn blurred(picture: &Gray, radius: usize) -> Gray {
    let (w, h) = (picture.width() as usize, picture.height() as usize);
    let line = |from: &dyn Fn(usize) -> f32, to: &mut dyn FnMut(usize, f32), length: usize| {
        let mut sum: f64 = (0..radius.min(length)).map(|i| f64::from(from(i))).sum();
        for i in 0..length {
            if i + radius < length {
                sum += f64::from(from(i + radius));
            }
            if i > radius {
                sum -= f64::from(from(i - radius - 1));
            }
            let count = (i + radius).min(length - 1) - i.saturating_sub(radius) + 1;
            to(i, (sum / count as f64) as f32);
        }
    };
    let mut rows = vec![0.0; w * h];
    for y in 0..h {
        line(&|x| picture.as_raw()[y * w + x], &mut |x, v| rows[y * w + x] = v, w);
    }
    let mut out = vec![0.0; w * h];
    for x in 0..w {
        line(&|y| rows[y * w + x], &mut |y, v| out[y * w + x] = v, h);
    }
    Gray::from_raw(w as u32, h as u32, out).expect("the size stays the same")
}

fn combined(a: &Gray, b: &Gray, f: impl Fn(f32, f32) -> f32) -> Gray {
    let values = a.iter().zip(b.iter()).map(|(a, b)| f(*a, *b)).collect();
    Gray::from_raw(a.width(), a.height(), values).expect("both have the same size")
}

/// Guided filter: within `radius` the mask follows the brightness of the photo, so that soft edges
/// of the model come to lie on the real ones.
fn refined(mask: &Gray, photo: &RgbImage, radius: usize, flat: f32) -> Gray {
    let guide = Gray::from_fn(photo.width(), photo.height(), |x, y| {
        let p = photo.get_pixel(x, y);
        Luma([(0.3 * f32::from(p[0]) + 0.59 * f32::from(p[1]) + 0.11 * f32::from(p[2])) / 255.0])
    });
    let mask = resize(mask, photo.width(), photo.height(), FilterType::Triangle);
    let (mean_g, mean_m) = (blurred(&guide, radius), blurred(&mask, radius));
    let both = blurred(&combined(&guide, &mask, |g, m| g * m), radius);
    let square = blurred(&combined(&guide, &guide, |g, h| g * h), radius);
    let common = combined(&both, &combined(&mean_g, &mean_m, |g, m| g * m), |b, p| b - p);
    let spread = combined(&square, &mean_g, |s, g| s - g * g);
    let a = combined(&common, &spread, |c, s| c / (s + flat));
    let b = combined(&mean_m, &combined(&a, &mean_g, |a, g| a * g), |m, p| m - p);
    let (a, b) = (blurred(&a, radius), blurred(&b, radius));
    let out = combined(&combined(&a, &guide, |a, g| a * g), &b, |p, b| p + b);
    // Far away from any edge the model knows better.
    combined(&out, &mean_m, |o, m| if m < 0.01 || m > 0.99 { m.round() } else { o.clamp(0.0, 1.0) })
}

fn to_picture(mask: &Gray) -> GrayImage {
    GrayImage::from_fn(mask.width(), mask.height(), |x, y| {
        // Traces of a mask far away would only disturb.
        let v = mask.get_pixel(x, y)[0].clamp(0.0, 1.0);
        Luma([((v - 0.02).max(0.0) / 0.96).min(1.0).mul_add(255.0, 0.5) as u8])
    })
}

/// The model has three answers: a part, a larger part and the whole. With a single point it cannot
/// know what is meant, people usually mean the whole. Further points make it clear.
fn choose(scores: &[f32], areas: &[f32], points: usize) -> usize {
    let best = (0..scores.len()).max_by(|a, b| scores[*a].total_cmp(&scores[*b])).unwrap_or(0);
    if points > 1 {
        return best;
    }
    let good = |i: &usize| scores[*i] > scores[best] - 0.25 && scores[*i] > 0.5 && areas[*i] < 0.6;
    (0..scores.len()).filter(good).max_by(|a, b| areas[*a].total_cmp(&areas[*b])).unwrap_or(best)
}

impl Masks {
    pub fn new(environment: &Environment, folder: &Path, gpu: bool) -> Self {
        Self {
            environment: environment.clone(),
            folder: folder.to_owned(),
            gpu,
            simple: HashMap::new(),
            reader: None,
            marker: None,
            read: None,
        }
    }

    /// Model with one picture as input. Always on the processor: the graphics card can only do parts of
    /// the large one and gains nothing, and the small one is fast anyway.
    fn single(
        &mut self,
        file: &'static str,
        name: &str,
        picture: &RgbImage,
        edge: u32,
    ) -> anyhow::Result<Gray> {
        let session = match self.simple.entry(file) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(session(&self.environment, &self.folder.join(file), false)?),
        };
        let input = tensor(picture, edge);
        let side = edge as usize;
        let input = TensorRef::from_array_view(([1, 3, side, side], input.as_slice()))?;
        let outputs = session.run(ort::inputs![name => input])?;
        let values = outputs[0].try_extract_tensor::<f32>()?.1.to_vec();
        Gray::from_raw(edge, edge, values).context("unexpected answer of the model")
    }

    fn subject(&mut self, picture: &RgbImage) -> anyhow::Result<Gray> {
        let found = self.single(SUBJECT, "input_image", picture, FIELD)?;
        // Depending on the version of the model the last step is included or not.
        let raw = found.iter().any(|v| !(-0.01..=1.01).contains(v));
        let found = if raw { combined(&found, &found, |v, _| sigmoid(v)) } else { found };
        Ok(refined(&found, picture, 3, 1e-4))
    }

    fn sky(&mut self, picture: &RgbImage) -> anyhow::Result<Gray> {
        let found = self.single(SKY, "input.1", picture, SKY_FIELD)?;
        if found.iter().all(|v| *v < 0.5) {
            bail!("no sky");
        }
        let radius = picture.width().max(picture.height()) as usize / 90;
        Ok(refined(&found, picture, radius, 1e-3))
    }

    fn read(&mut self, key: u64, picture: &RgbImage) -> anyhow::Result<()> {
        if self.read.as_ref().is_some_and(|r| r.0 == key) {
            return Ok(());
        }
        let input = tensor(picture, FIELD);
        let side = FIELD as usize;
        let run = |session: &mut Session| -> anyhow::Result<[Vec<f32>; 3]> {
            let input = TensorRef::from_array_view(([1, 3, side, side], input.as_slice()))?;
            let outputs = session.run(ort::inputs!["pixel_values" => input])?;
            let part = |i: usize| -> anyhow::Result<Vec<f32>> {
                let name = format!("image_embeddings.{i}");
                Ok(outputs[name.as_str()].try_extract_tensor::<f32>()?.1.to_vec())
            };
            Ok([part(0)?, part(1)?, part(2)?])
        };
        let found = match &mut self.reader {
            Some(session) => run(session)?,
            None => {
                let path = self.folder.join(OBJECT_READER);
                // Some graphics drivers compute nonsense, so both have to agree first.
                let mut slow = session(&self.environment, &path, false)?;
                let right = run(&mut slow)?;
                let mut chosen = slow;
                if self.gpu
                    && let Ok(mut fast) = session(&self.environment, &path, true)
                    && let Ok(found) = run(&mut fast)
                {
                    let off: f32 = found[2].iter().zip(&right[2]).map(|(a, b)| (a - b).abs()).sum();
                    let usual: f32 = right[2].iter().map(|v| v.abs()).sum();
                    if off < 0.02 * usual {
                        chosen = fast;
                    } else {
                        eprintln!("{OBJECT_READER}: graphics card not used, results differ");
                    }
                }
                self.reader = Some(chosen);
                right
            }
        };
        self.read = Some((key, found));
        Ok(())
    }

    /// `points` are fractions of the picture, `true` belongs to the object and `false` does not.
    fn object(&mut self, key: u64, picture: &RgbImage, points: &[([f32; 2], bool)]) -> anyhow::Result<Gray> {
        ensure!(points.iter().any(|p| p.1), "no point in the object");
        self.read(key, picture)?;
        if self.marker.is_none() {
            self.marker = Some(session(&self.environment, &self.folder.join(OBJECT_MASK), false)?);
        }
        let (Some(marker), Some((_, [fine, middle, coarse]))) = (&mut self.marker, &self.read) else {
            bail!("not loaded")
        };
        let places: Vec<f32> = points.iter().flat_map(|(p, _)| p.map(|v| v * FIELD as f32)).collect();
        let labels: Vec<i64> = points.iter().map(|(_, inside)| i64::from(*inside)).collect();
        let boxes: [f32; 0] = [];
        let outputs = marker.run(ort::inputs![
            "input_points" => TensorRef::from_array_view(([1, 1, points.len(), 2], places.as_slice()))?,
            "input_labels" => TensorRef::from_array_view(([1, 1, points.len()], labels.as_slice()))?,
            "input_boxes" => TensorRef::from_array_view(([1usize, 0, 4], boxes.as_slice()))?,
            "image_embeddings.0" => TensorRef::from_array_view(([1usize, 32, 256, 256], fine.as_slice()))?,
            "image_embeddings.1" => TensorRef::from_array_view(([1usize, 64, 128, 128], middle.as_slice()))?,
            "image_embeddings.2" => TensorRef::from_array_view(([1usize, 256, 64, 64], coarse.as_slice()))?,
        ])?;
        let scores = outputs["iou_scores"].try_extract_tensor::<f32>()?.1;
        let (shape, values) = outputs["pred_masks"].try_extract_tensor::<f32>()?;
        let edge = *shape.last().context("no size")? as usize;
        let area =
            |i: usize| values[i * edge * edge..(i + 1) * edge * edge].iter().filter(|v| **v > 0.0).count();
        ensure!(values.len() == scores.len() * edge * edge, "unexpected answer of the model");
        let areas: Vec<f32> = (0..scores.len()).map(|i| area(i) as f32 / (edge * edge) as f32).collect();
        let best = choose(scores, &areas, points.len());
        let values = &values[best * edge * edge..(best + 1) * edge * edge];
        let found = Gray::from_raw(edge as u32, edge as u32, values.iter().map(|v| sigmoid(*v)).collect());
        let radius = picture.width().max(picture.height()) as usize / 250;
        Ok(refined(&found.context("no mask")?, picture, radius, 3e-4))
    }

    /// `key` is the same for the same picture. The mask has its size.
    pub fn run(&mut self, key: u64, picture: &RgbImage, wanted: &Wanted) -> anyhow::Result<GrayImage> {
        let mask = match wanted {
            Wanted::Subject => self.subject(picture)?,
            Wanted::Sky => self.sky(picture)?,
            Wanted::Object { points } => self.object(key, picture, points)?,
        };
        let mask = to_picture(&mask);
        ensure!(mask.pixels().any(|p| p[0] > 127), "nothing found");
        Ok(mask)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soft_edges_move_to_the_photo() {
        // Dark on the left, bright on the right, the edge is at 60. The mask is soft and a bit off.
        let photo = RgbImage::from_fn(120, 40, |x, _| image::Rgb([if x < 60 { 30 } else { 200 }; 3]));
        let mask = Gray::from_fn(60, 20, |x, _| Luma([((x as f32 - 24.0) / 12.0).clamp(0.0, 1.0)]));
        let found = refined(&mask, &photo, 8, 1e-4);
        assert_eq!(found.dimensions(), (120, 40));
        assert!(found.get_pixel(57, 20)[0] < 0.35 && found.get_pixel(63, 20)[0] > 0.65);
        assert!(found.get_pixel(5, 20)[0] == 0.0 && found.get_pixel(115, 20)[0] == 1.0);
    }

    #[test]
    fn one_click_means_the_whole() {
        let (scores, areas) = ([0.95, 0.8, 0.85], [0.01, 0.05, 0.2]);
        assert_eq!((choose(&scores, &areas, 1), choose(&scores, &areas, 2)), (2, 0));
        // The whole is unlikely, or it is almost everything.
        assert_eq!(choose(&[0.95, 0.8, 0.4], &areas, 1), 1);
        assert_eq!(choose(&scores, &[0.01, 0.05, 0.9], 1), 1);
    }

    #[test]
    fn blurring_keeps_the_mean() {
        let picture = Gray::from_fn(9, 7, |x, y| Luma([(x * y) as f32]));
        let flat = blurred(&Gray::from_pixel(9, 7, Luma([3.0])), 2);
        assert!(flat.iter().all(|v| (v - 3.0).abs() < 1e-5));
        let mean = |x0: u32, x1: u32, y0: u32, y1: u32| {
            let all: Vec<f32> = (y0..=y1).flat_map(|y| (x0..=x1).map(move |x| (x * y) as f32)).collect();
            all.iter().sum::<f32>() / all.len() as f32
        };
        let found = blurred(&picture, 2);
        assert!((found.get_pixel(4, 3)[0] - mean(2, 6, 1, 5)).abs() < 1e-4);
        assert!((found.get_pixel(0, 0)[0] - mean(0, 2, 0, 2)).abs() < 1e-4);
    }
}

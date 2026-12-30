//! Finds faces with YuNet and turns each one into a fingerprint with SFace. Both models are small
//! and run on the processor.

use std::path::Path;

use anyhow::ensure;
use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use image::codecs::jpeg::JpegEncoder;
use image::imageops::{FilterType, crop_imm, resize};
use image::{Rgb, RgbImage};
use ort::environment::Environment;
use ort::session::Session;
use ort::value::TensorRef;
use rd_ai::files::{FACE_FINDER, FACE_READER};
use rd_ai::{Face, FacePrint, to_text};

use crate::model::session;

/// Input of the model that finds faces.
const FIELD: u32 = 640;
/// Long edge the photo is searched with, in overlapping fields.
pub const EDGE: u32 = 1600;
/// How certain a face has to be.
const CERTAIN: f32 = 0.75;
/// Smaller faces, such as those of spectators far away, cannot be told apart.
const SMALLEST: f32 = 36.0;
const INPUT: u32 = 112;
/// Where eyes, nose and mouth have to be for the second model.
const PLACES: [[f32; 2]; 5] =
    [[38.2946, 51.6963], [73.5318, 51.5014], [56.0252, 71.7366], [41.5493, 92.3655], [70.7299, 92.2041]];
/// Edge of the small pictures for the interface.
const PICTURE: u32 = 96;
/// Edge of the pictures for telling people from animals, with the whole head.
const HEAD: u32 = 384;
/// Blurred faces in the background all look the same to the model. Measured with photos of a
/// tournament: useful faces reach 0.15 to 0.6, blurred spectators 0.05 to 0.12.
const SHARP: f32 = 0.14;

pub struct Faces {
    finder: Session,
    reader: Session,
}

#[derive(Debug, Clone, Copy)]
struct Found {
    /// Left, top, right, bottom in pixels.
    area: [f32; 4],
    /// Right eye, left eye, nose, right and left corner of the mouth, as seen by the person.
    marks: [[f32; 2]; 5],
    certain: f32,
}

fn overlap(a: &Found, b: &Found) -> f32 {
    let size = |r: [f32; 4]| (r[2] - r[0]).max(0.0) * (r[3] - r[1]).max(0.0);
    let (a, b) = (a.area, b.area);
    let common = size([a[0].max(b[0]), a[1].max(b[1]), a[2].min(b[2]), a[3].min(b[3])]);
    // Compared to the smaller one: a field may cut a face at its edge.
    common / size(a).min(size(b)).max(1.0)
}

/// Keeps the most certain one of faces that were found several times.
fn distinct(mut found: Vec<Found>) -> Vec<Found> {
    found.sort_by(|a, b| b.certain.total_cmp(&a.certain));
    let mut kept: Vec<Found> = Vec::new();
    for face in found {
        if kept.iter().all(|k| overlap(k, &face) < 0.4) {
            kept.push(face);
        }
    }
    kept
}

/// Starts of fields that cover a length with some overlap.
fn starts(length: u32) -> Vec<u32> {
    if length <= FIELD {
        return vec![0];
    }
    let count = (length - 160).div_ceil(FIELD - 160).max(2);
    (0..count).map(|i| (length - FIELD) * i / (count - 1)).collect()
}

/// Rotation, scale and position that bring the marks of a face to where the model expects them, as
/// the way back from there into the photo.
fn alignment(marks: &[[f32; 2]; 5]) -> [f32; 4] {
    let mean = |p: &[[f32; 2]; 5]| [0, 1].map(|i| p.iter().map(|v| v[i]).sum::<f32>() / 5.0);
    let (from, to) = (mean(&PLACES), mean(marks));
    let (mut a, mut b, mut size) = (0.0, 0.0, 0.0);
    for (p, q) in PLACES.iter().zip(marks) {
        let (x, y, u, v) = (p[0] - from[0], p[1] - from[1], q[0] - to[0], q[1] - to[1]);
        a += x * u + y * v;
        b += x * v - y * u;
        size += x * x + y * y;
    }
    let (a, b) = (a / size, b / size);
    [a, b, to[0] - a * from[0] + b * from[1], to[1] - b * from[0] - a * from[1]]
}

fn sample(photo: &RgbImage, x: f32, y: f32) -> [f32; 3] {
    let (w, h) = (photo.width() as f32 - 1.0, photo.height() as f32 - 1.0);
    if x < 0.0 || y < 0.0 || x > w || y > h {
        return [0.0; 3];
    }
    let (x0, y0) = (x as u32, y as u32);
    let (x1, y1) = ((x0 + 1).min(photo.width() - 1), (y0 + 1).min(photo.height() - 1));
    let (fx, fy) = (x.fract(), y.fract());
    let at = |x, y| photo.get_pixel(x, y).0.map(f32::from);
    let (a, b, c, d) = (at(x0, y0), at(x1, y0), at(x0, y1), at(x1, y1));
    std::array::from_fn(|i| {
        (a[i] * (1.0 - fx) + b[i] * fx) * (1.0 - fy) + (c[i] * (1.0 - fx) + d[i] * fx) * fy
    })
}

/// How much fine detail there is compared to the contrast, in the middle of a picture.
fn sharpness(picture: &RgbImage) -> f32 {
    let (from, to) = (PICTURE / 6, PICTURE - PICTURE / 6);
    let light = |x: u32, y: u32| {
        let p = picture.get_pixel(x, y);
        0.3 * f32::from(p[0]) + 0.59 * f32::from(p[1]) + 0.11 * f32::from(p[2])
    };
    let places = || (from..to).flat_map(|y| (from..to).map(move |x| (x, y)));
    let count = ((to - from) * (to - from)) as f32;
    let mean = places().map(|(x, y)| light(x, y)).sum::<f32>() / count;
    let contrast = (places().map(|(x, y)| (light(x, y) - mean).powi(2)).sum::<f32>() / count).sqrt();
    let edges = places().map(|(x, y)| {
        let around = light(x - 1, y) + light(x + 1, y) + light(x, y - 1) + light(x, y + 1);
        (4.0 * light(x, y) - around).abs()
    });
    edges.sum::<f32>() / count / contrast.max(4.0)
}

impl Faces {
    pub fn load(environment: &Environment, folder: &Path) -> anyhow::Result<Self> {
        Ok(Self {
            finder: session(environment, &folder.join(FACE_FINDER), false)?,
            reader: session(environment, &folder.join(FACE_READER), false)?,
        })
    }

    /// Faces in one field. The model was trained with blue first.
    fn search(&mut self, field: &RgbImage) -> anyhow::Result<Vec<Found>> {
        let edge = FIELD as usize;
        let mut input = vec![0.0f32; 3 * edge * edge];
        for (x, y, p) in field.enumerate_pixels() {
            let i = y as usize * edge + x as usize;
            (0..3).for_each(|c| input[c * edge * edge + i] = f32::from(p[2 - c]));
        }
        let input = TensorRef::from_array_view(([1, 3, edge, edge], input.as_slice()))?;
        let outputs = self.finder.run(ort::inputs!["input" => input])?;
        let mut found = Vec::new();
        for step in [8usize, 16, 32] {
            let read = |name: &str| -> anyhow::Result<&[f32]> {
                Ok(outputs[format!("{name}_{step}").as_str()].try_extract_tensor::<f32>()?.1)
            };
            let (class, object, boxes, marks) = (read("cls")?, read("obj")?, read("bbox")?, read("kps")?);
            let columns = edge / step;
            ensure!(boxes.len() == columns * columns * 4, "unexpected answer of the model");
            for i in 0..columns * columns {
                let certain = (class[i].clamp(0.0, 1.0) * object[i].clamp(0.0, 1.0)).sqrt();
                if certain < CERTAIN {
                    continue;
                }
                let (column, row, s) = ((i % columns) as f32, (i / columns) as f32, step as f32);
                let b = &boxes[i * 4..i * 4 + 4];
                let (cx, cy) = ((column + b[0]) * s, (row + b[1]) * s);
                let (w, h) = (b[2].exp() * s, b[3].exp() * s);
                let mark =
                    |k: usize| [(marks[i * 10 + 2 * k] + column) * s, (marks[i * 10 + 2 * k + 1] + row) * s];
                found.push(Found {
                    area: [cx - w / 2.0, cy - h / 2.0, cx + w / 2.0, cy + h / 2.0],
                    marks: std::array::from_fn(mark),
                    certain,
                });
            }
        }
        Ok(found)
    }

    fn read(&mut self, photo: &RgbImage, marks: &[[f32; 2]; 5]) -> anyhow::Result<Option<FacePrint>> {
        let [a, b, tx, ty] = alignment(marks);
        let edge = INPUT as usize;
        let mut input = vec![0.0f32; 3 * edge * edge];
        for y in 0..edge {
            for x in 0..edge {
                let (px, py) = (x as f32, y as f32);
                let color = sample(photo, a * px - b * py + tx, b * px + a * py + ty);
                (0..3).for_each(|c| input[(c * edge + y) * edge + x] = color[c]);
            }
        }
        let input = TensorRef::from_array_view(([1, 3, edge, edge], input.as_slice()))?;
        let outputs = self.reader.run(ort::inputs!["data" => input])?;
        Ok(FacePrint::new(outputs["fc1"].try_extract_tensor::<f32>()?.1))
    }

    /// `photo` is upright, any size. `is_person` is asked with a picture of each face, because animals
    /// have faces too.
    pub fn run(
        &mut self,
        photo: &RgbImage,
        is_person: &mut dyn FnMut(&RgbImage) -> anyhow::Result<bool>,
    ) -> anyhow::Result<Vec<Face>> {
        let long = photo.width().max(photo.height());
        let scaled = |edge: u32| -> RgbImage {
            if long <= edge {
                return photo.clone();
            }
            let size = |v: u32| (v * edge / long).max(1);
            resize(photo, size(photo.width()), size(photo.height()), FilterType::Triangle)
        };
        let photo = scaled(EDGE);
        let long = photo.width().max(photo.height());
        // Once as a whole for large faces, then in parts for small ones.
        let small = scaled(FIELD);
        let factor = long as f32 / small.width().max(small.height()) as f32;
        let mut found: Vec<Found> = self.search(&small)?;
        for face in &mut found {
            face.area = face.area.map(|v| v * factor);
            face.marks = face.marks.map(|m| m.map(|v| v * factor));
        }
        if long > FIELD {
            for top in starts(photo.height()) {
                for left in starts(photo.width()) {
                    let field = crop_imm(&photo, left, top, FIELD, FIELD).to_image();
                    for mut face in self.search(&field)? {
                        let (x, y) = (left as f32, top as f32);
                        face.area = [face.area[0] + x, face.area[1] + y, face.area[2] + x, face.area[3] + y];
                        face.marks = face.marks.map(|m| [m[0] + x, m[1] + y]);
                        found.push(face);
                    }
                }
            }
        }
        let (w, h) = (photo.width() as f32, photo.height() as f32);
        let mut faces = Vec::new();
        for face in distinct(found) {
            let [left, top, right, bottom] = face.area;
            if (bottom - top).min(right - left) < SMALLEST * long as f32 / EDGE as f32 {
                continue;
            }
            let Some(print) = self.read(&photo, &face.marks)? else { continue };
            // A square with some room around the face.
            let half = (right - left).max(bottom - top) * 0.7;
            let (cx, cy) = ((left + right) / 2.0, (top + bottom) / 2.0);
            let cut = |edge: u32, half: f32| {
                RgbImage::from_fn(edge, edge, |x, y| {
                    let at = |v: u32| (v as f32 + 0.5) / edge as f32 * 2.0 - 1.0;
                    Rgb(sample(&photo, cx + at(x) * half, cy + at(y) * half).map(|v| v as u8))
                })
            };
            let picture = cut(PICTURE, half);
            if sharpness(&picture) < SHARP || !is_person(&cut(HEAD, half * 1.5))? {
                continue;
            }
            let mut file = Vec::new();
            JpegEncoder::new_with_quality(&mut file, 85).encode_image(&picture)?;
            faces.push(Face {
                area: [left / w, top / h, (right - left) / w, (bottom - top) / h],
                print: to_text(&print),
                picture: STANDARD.encode(file),
            });
        }
        Ok(faces)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fields_cover_everything() {
        for length in [100, 640, 641, 1066, 1600] {
            let all = starts(length);
            assert_eq!(all[0], 0);
            assert!(all.windows(2).all(|w| w[1] - w[0] <= FIELD - 100), "{length} {all:?}");
            assert!(all.last().unwrap() + FIELD >= length);
        }
    }

    #[test]
    fn faces_are_turned_upright() {
        // Turned by 30 degrees, twice as large and moved.
        let (sin, cos) = 30f32.to_radians().sin_cos();
        let turn =
            |p: [f32; 2]| [2.0 * (cos * p[0] - sin * p[1]) + 300.0, 2.0 * (sin * p[0] + cos * p[1]) + 40.0];
        let [a, b, x, y] = alignment(&PLACES.map(turn));
        for p in PLACES {
            let (found, right) = ([a * p[0] - b * p[1] + x, b * p[0] + a * p[1] + y], turn(p));
            assert!((found[0] - right[0]).abs() < 0.01 && (found[1] - right[1]).abs() < 0.01);
        }
    }

    #[test]
    fn blurred_faces_are_recognized_as_such() {
        let stripes = |width: f32| {
            RgbImage::from_fn(PICTURE, PICTURE, |x, _| {
                Rgb([(120.0 + 60.0 * (x as f32 / width).sin()) as u8; 3])
            })
        };
        assert!(sharpness(&stripes(1.5)) > SHARP && sharpness(&stripes(8.0)) < SHARP);
    }

    #[test]
    fn a_face_counts_once() {
        let face =
            |x: f32, certain| Found { area: [x, 0.0, x + 100.0, 100.0], marks: [[0.0; 2]; 5], certain };
        let kept = distinct(vec![face(0.0, 0.8), face(5.0, 0.9), face(300.0, 0.7)]);
        assert_eq!(kept.iter().map(|f| f.certain).collect::<Vec<_>>(), [0.9, 0.7]);
    }
}

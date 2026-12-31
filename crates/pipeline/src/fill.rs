//! Removes something by filling its place with what might be behind it.
//!
//! A model imagines that, but only in a small picture. It is the template: every place of the hole is
//! filled with real pixels from the surroundings that look like the template there. So the result is
//! as sharp as the photo and has the same noise.

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use image::codecs::jpeg::JpegEncoder;
use image::{DynamicImage, ImageFormat, RgbImage};
use rayon::prelude::*;
use rd_core::{Fill, Rect, Spot};

use crate::PipelineError;
use crate::retouch::{Canvas, to_pixels};
use crate::stroke;

type Rgb = [f32; 3];

/// Edge of the picture for the model.
pub const EDGE: usize = 512;
/// Half the edge of the areas that are compared.
const PATCH: isize = 3;
/// How often better places are looked for.
const ROUNDS: usize = 8;

/// What the model gets: the surroundings, and white where something is to be imagined.
pub struct Question {
    pub picture: RgbImage,
    pub mask: Vec<bool>,
    area: [f32; 4],
    gain: f32,
}

/// Width of the border around the painted area in which old and new fade into each other.
fn border(radius: f32) -> f32 {
    (radius * 0.18).clamp(4.0, 40.0)
}

/// Surroundings of a spot that help to imagine what is behind it, in pixels of the sensor.
fn surroundings(region: Rect, spot: &Spot, size: [usize; 2]) -> Option<Rect> {
    let (points, radius) = to_pixels(region, &spot.points, spot.radius)?;
    let inner = stroke::bounds(&points, radius + border(radius), size)?;
    let long = inner.width.max(inner.height);
    let side = ((long as f32 * 2.4) as usize).max(EDGE);
    let place = |start: usize, length: usize, limit: usize| {
        let wanted = side.min(limit);
        let middle = start + length / 2;
        (middle.saturating_sub(wanted / 2).min(limit - wanted), wanted)
    };
    let ((x, width), (y, height)) =
        (place(inner.x, inner.width, size[0]), place(inner.y, inner.height, size[1]));
    Some(Rect { x, y, width, height })
}

/// 0 in the painted area, rising to 1 at the end of the border.
fn distance(region: Rect, spot: &Spot, area: Rect) -> Option<Vec<f32>> {
    let (points, radius) = to_pixels(region, &spot.points, spot.radius)?;
    let outer = radius + border(radius);
    let inside = radius / outer;
    let field = stroke::field(&points, outer, area);
    Some(field.into_par_iter().map(|d| ((d - inside) / (1.0 - inside)).clamp(0.0, 1.0)).collect())
}

fn encode(v: f32, gain: f32) -> f32 {
    (v * gain).clamp(0.0, 1.0).powf(1.0 / 2.2)
}

fn decode(v: f32, gain: f32) -> f32 {
    v.max(0.0).powf(2.2) / gain
}

/// Mean colors of a small version. Pixels that `hidden` says do not count, `None` if nothing does.
fn small(pixels: &[Rgb], [w, h]: [usize; 2], hidden: impl Fn(usize) -> bool + Sync) -> Vec<Option<Rgb>> {
    (0..EDGE * EDGE)
        .into_par_iter()
        .map(|i| {
            let range = |v: usize, n: usize| {
                (v * n / EDGE)..((v + 1) * n).div_ceil(EDGE).max(v * n / EDGE + 1).min(n)
            };
            let (mut sum, mut count) = ([0.0f32; 3], 0.0f32);
            for y in range(i / EDGE, h) {
                for x in range(i % EDGE, w) {
                    let j = y * w + x;
                    if !hidden(j) {
                        (0..3).for_each(|c| sum[c] += pixels[j][c]);
                        count += 1.0;
                    }
                }
            }
            (count > 0.0).then(|| sum.map(|v| v / count))
        })
        .collect()
}

/// Prepares a spot for the model. `None` if it lies outside of the photo.
pub fn question(canvas: &impl Canvas, region: Rect, spot: &Spot) -> Result<Option<Question>, PipelineError> {
    let size = canvas.size();
    let Some(area) = surroundings(region, spot, size) else { return Ok(None) };
    let Some(field) = distance(region, spot, area) else { return Ok(None) };
    let pixels = canvas.read(area)?;
    let mut light: Vec<f32> = pixels.iter().step_by(17).map(|p| p[0].max(p[1]).max(p[2])).collect();
    light.sort_by(f32::total_cmp);
    let bright = light[(light.len() - 1) * 98 / 100];
    let gain = (0.9 / bright.max(1e-4)).clamp(0.5, 400.0);
    let shape = [area.width, area.height];
    let colors = small(&pixels, shape, |_| false);
    let clear = small(&pixels, shape, |i| field[i] < 1.0);
    let edge = EDGE as u32;
    let picture = RgbImage::from_fn(edge, edge, |x, y| {
        let color = colors[(y * edge + x) as usize].unwrap_or_default();
        image::Rgb(color.map(|v| (encode(v, gain) * 255.0 + 0.5) as u8))
    });
    // Everything that contains a little of what is to disappear.
    let whole: Vec<bool> = {
        let covered = small(
            &field.iter().map(|d| [f32::from(u8::from(*d < 1.0)); 3]).collect::<Vec<_>>(),
            shape,
            |_| false,
        );
        covered
            .iter()
            .zip(&clear)
            .map(|(c, clear)| clear.is_none() || c.is_some_and(|c| c[0] > 0.0))
            .collect()
    };
    let unit = region.width.max(region.height) as f32;
    let area = [
        (area.x as f32 - region.x as f32) / unit,
        (area.y as f32 - region.y as f32) / unit,
        area.width as f32 / unit,
        area.height as f32 / unit,
    ];
    Ok(Some(Question { picture, mask: whole, area, gain }))
}

impl Question {
    /// The answer of the model, small enough to be stored with the photo.
    pub fn answer(&self, picture: &RgbImage) -> Option<Fill> {
        if picture.dimensions() != (EDGE as u32, EDGE as u32) {
            return None;
        }
        let hit = |i: &usize| self.mask[*i];
        let columns = (0..self.mask.len()).filter(hit).map(|i| i % EDGE);
        let rows = (0..self.mask.len()).filter(hit).map(|i| i / EDGE);
        let (left, right) = (columns.clone().min()?, columns.max()?);
        let (top, bottom) = (rows.clone().min()?, rows.max()?);
        // Blocks of a JPEG must not mix the edge with something else.
        let grow = |low: usize, high: usize| (low.saturating_sub(8), (high + 9).min(EDGE));
        let ((left, right), (top, bottom)) = (grow(left, right), grow(top, bottom));
        let part = [left, top, right - left, bottom - top].map(|v| v as u32);
        let cut = image::imageops::crop_imm(picture, part[0], part[1], part[2], part[3]).to_image();
        let mut file = Vec::new();
        JpegEncoder::new_with_quality(&mut file, 94).encode_image(&DynamicImage::ImageRgb8(cut)).ok()?;
        Some(Fill {
            area: self.area,
            part: part.map(|v| v as u16),
            gain: self.gain,
            picture: STANDARD.encode(file).into(),
        })
    }
}

/// For each place in the hole the place in the surroundings that looks most like it, and how
/// different both are. `guide` is the small picture with the imagined part.
fn search(guide: &[Rgb], hole: &[bool]) -> Vec<(u32, f32)> {
    let edge = EDGE as isize;
    // Only places that are completely known may be used.
    let blocked = |reach: isize| -> Vec<bool> {
        let mut out = vec![false; hole.len()];
        for (i, _) in hole.iter().enumerate().filter(|h| *h.1) {
            let (x, y) = (i as isize % edge, i as isize / edge);
            for sy in (y - reach).max(0)..=(y + reach).min(edge - 1) {
                for v in &mut out[(sy * edge + (x - reach).max(0)) as usize
                    ..=(sy * edge + (x + reach).min(edge - 1)) as usize]
                {
                    *v = true;
                }
            }
        }
        out
    };
    let blocked = blocked(PATCH);
    let usable = |x: isize, y: isize| {
        x >= PATCH && y >= PATCH && x < edge - PATCH && y < edge - PATCH && !blocked[(y * edge + x) as usize]
    };
    let choices: Vec<u32> =
        (0..edge * edge).filter(|i| usable(i % edge, i / edge)).map(|i| i as u32).collect();
    let mut found = vec![(u32::MAX, f32::INFINITY); hole.len()];
    if choices.is_empty() {
        return found;
    }
    let cost = |at: isize, source: isize, limit: f32| -> f32 {
        let (x, y) = (at % edge, at / edge);
        let (sx, sy) = (source % edge, source / edge);
        let mut sum = 0.0;
        for dy in -PATCH..=PATCH {
            for dx in -PATCH..=PATCH {
                let (tx, ty) = ((x + dx).clamp(0, edge - 1), (y + dy).clamp(0, edge - 1));
                let (a, b) = (guide[(ty * edge + tx) as usize], guide[((sy + dy) * edge + sx + dx) as usize]);
                sum += (a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2) + (a[2] - b[2]).powi(2);
            }
            if sum > limit {
                return f32::INFINITY;
            }
        }
        // A little better the closer it is: light and texture change over the photo.
        sum + 2e-7 * ((x - sx).pow(2) + (y - sy).pow(2)) as f32
    };
    let places: Vec<u32> = (0..hole.len() as u32).filter(|i| hole[*i as usize]).collect();
    let random = |i: u32, salt: u32| {
        let mut v = (i ^ salt.wrapping_mul(0x9E37_79B9)).wrapping_mul(2_654_435_761) | 1;
        v ^= v << 13;
        v ^= v >> 17;
        v ^ (v << 5)
    };
    for round in 0..ROUNDS as u32 {
        // Whoever has found something good tells everybody at this distance.
        let far = [64, 32, 16, 8, 4, 2, 1, 1][round as usize % 8];
        let new: Vec<(u32, f32)> = places
            .par_iter()
            .map(|&i| {
                let at = i as isize;
                let mut best = found[i as usize];
                let mut try_it = |source: isize| {
                    if source >= 0 && source < edge * edge && usable(source % edge, source / edge) {
                        let new = cost(at, source, best.1);
                        if new < best.1 {
                            best = (source as u32, new);
                        }
                    }
                };
                for k in 0..if round == 0 { 24 } else { 4 } {
                    try_it(choices[random(i, round * 100 + k) as usize % choices.len()] as isize);
                }
                for (dx, dy) in [(-far, 0), (far, 0), (0, -far), (0, far), (-far, -far), (far, far)] {
                    let (x, y) = (at % edge + dx, at / edge + dy);
                    if x < 0 || y < 0 || x >= edge || y >= edge {
                        continue;
                    }
                    let near = (y * edge + x) as usize;
                    // At the edge the surroundings themselves are the best continuation.
                    let source = if hole[near] { found[near].0 } else { near as u32 };
                    if source != u32::MAX {
                        let (sx, sy) = (source as isize % edge - dx, source as isize / edge - dy);
                        if sx >= 0 && sy >= 0 && sx < edge && sy < edge {
                            try_it(sy * edge + sx);
                        }
                    }
                }
                // And around what is already good.
                if best.0 != u32::MAX {
                    let mut reach = 48;
                    let mut k = 50;
                    while reach >= 1 {
                        let v = random(i, round * 100 + k);
                        let (dx, dy) = ((v & 0xFFFF) as isize, (v >> 16) as isize);
                        let source = best.0 as isize;
                        let (sx, sy) = (
                            source % edge + dx % (2 * reach + 1) - reach,
                            source / edge + dy % (2 * reach + 1) - reach,
                        );
                        if sx >= 0 && sy >= 0 && sx < edge && sy < edge {
                            let source = sy * edge + sx;
                            if usable(sx, sy) {
                                let new = cost(at, source, best.1);
                                if new < best.1 {
                                    best = (source as u32, new);
                                }
                            }
                        }
                        reach /= 3;
                        k += 1;
                    }
                }
                best
            })
            .collect();
        for (i, best) in places.iter().zip(new) {
            found[*i as usize] = best;
        }
    }
    found
}

/// Between the pixels of a small picture.
fn between<T: Copy>(x: f32, y: f32, at: impl Fn(usize, usize) -> T) -> [(T, f32); 4] {
    let place = |v: f32| {
        let p = v.clamp(0.0, (EDGE - 1) as f32);
        (p as usize, (p as usize + 1).min(EDGE - 1), p.fract())
    };
    let ((x0, x1, fx), (y0, y1, fy)) = (place(x), place(y));
    [
        (at(x0, y0), (1.0 - fx) * (1.0 - fy)),
        (at(x1, y0), fx * (1.0 - fy)),
        (at(x0, y1), (1.0 - fx) * fy),
        (at(x1, y1), fx * fy),
    ]
}

/// New pixels for the surroundings of the spot, and how much they count.
type Filled = (Rect, Vec<Rgb>, Vec<f32>);

/// `None` if there is no usable answer of the model.
pub fn fill(canvas: &impl Canvas, region: Rect, spot: &Spot) -> Result<Option<Filled>, PipelineError> {
    let Some(fill) = &spot.fill else { return Ok(None) };
    let size = canvas.size();
    let unit = region.width.max(region.height) as f32;
    let [x, y, width, height] = fill.area;
    if ![x, y, width, height, fill.gain].iter().all(|v| v.is_finite()) || fill.gain <= 0.0 {
        return Ok(None);
    }
    let start = |v: f32, offset: usize| (v * unit + offset as f32).round().max(0.0) as usize;
    let area = Rect {
        x: start(x, region.x),
        y: start(y, region.y),
        width: (width * unit).round() as usize,
        height: (height * unit).round() as usize,
    };
    let inside = area.x + area.width <= size[0] && area.y + area.height <= size[1];
    if !inside || area.width < 16 || area.height < 16 {
        return Ok(None);
    }
    let Some(template) = STANDARD
        .decode(fill.picture.0.as_bytes())
        .ok()
        .and_then(|f| image::load_from_memory_with_format(&f, ImageFormat::Jpeg).ok())
        .map(DynamicImage::into_rgb8)
    else {
        return Ok(None);
    };
    let [left, top, w, h] = fill.part.map(usize::from);
    if template.dimensions() != (w as u32, h as u32) || left + w > EDGE || top + h > EDGE {
        return Ok(None);
    }
    let Some(field) = distance(region, spot, area) else { return Ok(None) };
    let old = canvas.read(area)?;
    let gain = fill.gain;
    let shape = [area.width, area.height];
    let encoded: Vec<Rgb> = old.par_iter().map(|p| p.map(|v| encode(v, gain))).collect();

    // The small picture: known where possible, otherwise imagined.
    let hidden = |i: usize| field[i] < 1.0;
    let all = small(&encoded, shape, |_| false);
    let touched = {
        let part: Vec<Rgb> = field.iter().map(|d| [f32::from(u8::from(*d < 1.0)); 3]).collect();
        small(&part, shape, |_| false)
    };
    let hole: Vec<bool> = touched.iter().map(|t| t.is_some_and(|t| t[0] > 0.0)).collect();
    let guide: Vec<Rgb> = (0..EDGE * EDGE)
        .map(|i| {
            let (x, y) = (i % EDGE, i / EDGE);
            if hole[i] && x >= left && y >= top && x < left + w && y < top + h {
                template.get_pixel((x - left) as u32, (y - top) as u32).0.map(|v| f32::from(v) / 255.0)
            } else {
                all[i].unwrap_or_default()
            }
        })
        .collect();
    let found = search(&guide, &hole);

    // What the found places look like in the small picture. The difference to the template is evened
    // out, that way large areas get exactly its color.
    let missing: Vec<Rgb> = (0..EDGE * EDGE)
        .map(|i| match found[i].0 {
            u32::MAX => [0.0; 3],
            source => std::array::from_fn(|c| guide[i][c] - guide[source as usize][c]),
        })
        .collect();
    let missing: Vec<Rgb> = (0..EDGE * EDGE)
        .into_par_iter()
        .map(|i| {
            if !hole[i] {
                return [0.0; 3];
            }
            let (x, y) = (i % EDGE, i / EDGE);
            let (mut sum, mut count) = ([0.0f32; 3], 0.0f32);
            for sy in y.saturating_sub(2)..(y + 3).min(EDGE) {
                for sx in x.saturating_sub(2)..(x + 3).min(EDGE) {
                    let j = sy * EDGE + sx;
                    if hole[j] {
                        (0..3).for_each(|c| sum[c] += missing[j][c]);
                        count += 1.0;
                    }
                }
            }
            sum.map(|v| v / count.max(1.0))
        })
        .collect();

    let scale = [area.width as f32 / EDGE as f32, area.height as f32 / EDGE as f32];
    let new: Vec<Rgb> = (0..old.len())
        .into_par_iter()
        .map(|i| {
            if !hidden(i) {
                return old[i];
            }
            let (x, y) = (i % shape[0], i / shape[0]);
            let (u, v) = ((x as f32 + 0.5) / scale[0] - 0.5, (y as f32 + 0.5) / scale[1] - 0.5);
            let mut color = [0.0f32; 3];
            let mut plain = [0.0f32; 3];
            let mut doubt = 0.0;
            for (j, weight) in between(u, v, |x, y| y * EDGE + x) {
                if weight == 0.0 {
                    continue;
                }
                (0..3).for_each(|c| plain[c] += guide[j][c] * weight);
                let (source, cost) = if hole[j] { found[j] } else { (j as u32, 0.0) };
                if source == u32::MAX {
                    doubt += weight;
                    continue;
                }
                doubt += weight * ((cost / 147.0).sqrt() * 9.0 - 0.5).clamp(0.0, 1.0);
                // The same step from there to the source, in full resolution.
                let step = |axis: usize| {
                    let difference = match axis {
                        0 => (source as usize % EDGE) as f32 - (j % EDGE) as f32,
                        _ => (source as usize / EDGE) as f32 - (j / EDGE) as f32,
                    };
                    (difference * scale[axis]).round() as isize
                };
                let place =
                    |v: usize, step: isize, n: usize| (v as isize + step).clamp(0, n as isize - 1) as usize;
                let from = place(y, step(1), shape[1]) * shape[0] + place(x, step(0), shape[0]);
                let real = encoded[from];
                (0..3).for_each(|c| color[c] += (real[c] + missing[j][c]) * weight);
            }
            // Where nothing similar exists the template itself is better.
            let doubt = doubt.min(1.0);
            let share = 1.0 - doubt;
            std::array::from_fn(|c| {
                let sharp = if share > 0.0 { color[c] } else { 0.0 };
                decode(sharp * share + plain[c] * doubt, gain)
            })
        })
        .collect();
    let weights = field
        .par_iter()
        .map(|d| {
            let t = 1.0 - d;
            t * t * (3.0 - 2.0 * t)
        })
        .collect();
    Ok(Some((area, new, weights)))
}

#[cfg(test)]
mod tests {
    use rd_core::SpotMode;

    use super::*;

    struct Wall(Vec<Rgb>);

    const SIZE: [usize; 2] = [1200, 900];

    impl Canvas for Wall {
        fn size(&self) -> [usize; 2] {
            SIZE
        }

        fn read(&self, area: Rect) -> Result<Vec<Rgb>, PipelineError> {
            let rows = self.0.chunks(SIZE[0]).skip(area.y).take(area.height);
            Ok(rows.flat_map(|r| &r[area.x..area.x + area.width]).copied().collect())
        }

        fn write(&mut self, _: Rect, _: &[Rgb]) -> Result<(), PipelineError> {
            Ok(())
        }
    }

    /// Bright and dark stripes with noise, brighter towards the right.
    fn wall(i: usize) -> Rgb {
        let (x, y) = (i % SIZE[0], i / SIZE[0]);
        let stripe = if y / 12 % 2 == 0 { 0.2 } else { 0.08 };
        let noise = ((i * 7919) % 101) as f32 / 101.0 * 0.03;
        let light = (stripe + noise) * (1.0 + x as f32 / 2400.0);
        [light, light * 0.8, light * 0.5]
    }

    #[test]
    fn a_hole_gets_the_texture_of_its_surroundings() {
        let region = Rect { x: 0, y: 0, width: SIZE[0], height: SIZE[1] };
        let spot = Spot {
            mode: SpotMode::Remove,
            points: vec![[0.45, 0.35], [0.55, 0.38]],
            radius: 0.05,
            feather: 0.0,
            opacity: 100.0,
            offset: [0.0; 2],
            fill: None,
        };
        let clean = Wall((0..SIZE[0] * SIZE[1]).map(wall).collect());
        // The model knows what the wall looks like.
        let ideal = question(&clean, region, &spot).unwrap().unwrap();
        let mut dirty = Wall(clean.0.clone());
        let field = stroke::field(&[[540.0, 420.0], [660.0, 456.0]], 55.0, region);
        dirty.0.iter_mut().zip(&field).filter(|(_, d)| **d < 1.0).for_each(|(p, _)| *p = [0.9, 0.0, 0.0]);
        let question = question(&dirty, region, &spot).unwrap().unwrap();
        assert!(question.mask.iter().filter(|m| **m).count() > 5000);
        // Both pictures differ in brightness, that has to be the same as asked for.
        let answer = RgbImage::from_fn(EDGE as u32, EDGE as u32, |x, y| {
            let p = ideal.picture.get_pixel(x, y).0;
            image::Rgb(p.map(|v| {
                (encode(decode(f32::from(v) / 255.0, ideal.gain), question.gain) * 255.0 + 0.5) as u8
            }))
        });
        assert!(question.answer(&RgbImage::new(3, 3)).is_none());
        let spot = Spot { fill: question.answer(&answer), ..spot };
        let (area, new, weights) = fill(&dirty, region, &spot).unwrap().unwrap();
        let (mut worst, mut noise, mut count) = (0.0f32, 0.0f32, 0.0f32);
        for (i, p) in new.iter().enumerate().filter(|(i, _)| weights[*i] >= 1.0) {
            let at = (area.y + i / area.width) * SIZE[0] + area.x + i % area.width;
            let row = (area.y + i / area.width) % 12;
            // Not directly at the edges of the stripes.
            if (2..10).contains(&row) {
                worst = worst.max((p[1] / clean.0[at][1]).log2().abs());
                noise += (p[1] - new[i - 1][1]).abs();
                count += 1.0;
            }
        }
        assert!(count > 5000.0 && worst < 0.8, "{worst}");
        // The template alone would be smooth.
        assert!(noise / count > 0.002, "{}", noise / count);
        // Broken data must not lead to a crash.
        let broken = |change: &dyn Fn(&mut Fill)| {
            let mut spot = spot.clone();
            change(spot.fill.as_mut().unwrap());
            fill(&dirty, region, &spot).unwrap().is_none()
        };
        assert!(broken(&|f| f.picture = "x".to_owned().into()));
        assert!(broken(&|f| f.area[0] = 5.0) && broken(&|f| f.gain = f32::NAN));
        assert!(broken(&|f| f.part[0] = 600));
    }
}

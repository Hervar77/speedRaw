//! Removes noise from raw photos with RawNIND or Okeinla. Both work on the values of the sensor,
//! where noise is still simple, and deliver all three colors for every pixel.

use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};

use anyhow::{Context, bail, ensure};
use half::f16;
use ort::environment::Environment;
use ort::session::Session;
use ort::value::TensorRef;
use rd_ai::denoise::{MARK, package};
use rd_ai::files::{BAYER, LINEAR};
use rd_core::{DenoiseModel, Mat3, Pixels, SourceImage, mat_inverse, mat_vec};
use rd_i18n::tr;

use crate::model::session;

/// Input edge of the models.
const TILE: usize = 512;
/// So much of a tile is only there to let it see its surroundings.
const BORDER: usize = 32;

type Rgb = [f32; 3];

pub struct Denoise<'a> {
    environment: &'a Environment,
    models: PathBuf,
    gpu: bool,
    /// Only one at a time, they need much memory.
    loaded: Option<((DenoiseModel, bool), Session)>,
}

/// Values for a model: some channels per pixel, `scale` times as large afterwards.
struct Input<'a> {
    width: usize,
    height: usize,
    channels: usize,
    scale: usize,
    at: &'a (dyn Fn(usize, usize, usize) -> f32 + Sync),
}

/// Beyond the edge the picture is mirrored.
fn mirrored(v: isize, length: usize) -> usize {
    let last = length as isize - 1;
    let v = v.abs();
    (if v > last { 2 * last - v } else { v }).clamp(0, last) as usize
}

fn compute(session: &mut Session, channels: usize, input: &[f32]) -> anyhow::Result<Vec<f32>> {
    let input = TensorRef::from_array_view(([1, channels, TILE, TILE], input))?;
    let outputs = session.run(ort::inputs!["input" => input])?;
    let found = outputs["output"].try_extract_tensor::<f32>()?.1;
    ensure!(found.iter().all(|v| v.is_finite()), "the model computed unusable numbers");
    Ok(found.to_vec())
}

/// Goes over the picture in overlapping tiles that fade into each other.
fn run(
    input: &Input,
    mut compute: impl FnMut(&[f32]) -> anyhow::Result<Vec<f32>>,
) -> anyhow::Result<Vec<Rgb>> {
    let (width, height) = (input.width * input.scale, input.height * input.scale);
    let mut sum = vec![[0.0f32; 4]; width * height];
    let step = TILE - 2 * BORDER;
    let edge = TILE * input.scale;
    let mut values = vec![0.0f32; input.channels * TILE * TILE];
    for row in 0..input.height.div_ceil(step) {
        for column in 0..input.width.div_ceil(step) {
            let [left, top] = [column, row].map(|v| (v * step) as isize - BORDER as isize);
            for (i, value) in values.iter_mut().enumerate() {
                let (channel, y, x) = (i / (TILE * TILE), i / TILE % TILE, i % TILE);
                let x = mirrored(left + x as isize, input.width);
                let y = mirrored(top + y as isize, input.height);
                *value = (input.at)(channel, x, y);
            }
            let found = compute(&values)?;
            ensure!(found.len() == 3 * edge * edge, "unexpected answer of the model");
            // The models do not keep the brightness, it has to be the same as before. Okeinla even
            // delivers negative numbers.
            let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
            let channel = |c: usize| mean(&values[c * TILE * TILE..][..TILE * TILE]);
            let before = match input.channels {
                4 => (channel(0) + (channel(1) + channel(2)) / 2.0 + channel(3)) / 3.0,
                _ => mean(&values),
            };
            let after = mean(&found);
            let gain = if after.abs() > 1e-7 { before / after } else { 0.0 };
            let fade = |v: usize| {
                let inside = v.min(edge - 1 - v) as f32 + 0.5;
                (inside / (2 * BORDER * input.scale) as f32).min(1.0)
            };
            for y in 0..edge {
                let target = top * input.scale as isize + y as isize;
                if target < 0 || target >= height as isize {
                    continue;
                }
                for x in 0..edge {
                    let across = left * input.scale as isize + x as isize;
                    if across < 0 || across >= width as isize {
                        continue;
                    }
                    let weight = fade(x) * fade(y);
                    let sum = &mut sum[target as usize * width + across as usize];
                    (0..3).for_each(|c| sum[c] += found[c * edge * edge + y * edge + x] * gain * weight);
                    sum[3] += weight;
                }
            }
        }
    }
    Ok(sum.into_iter().map(|s| [s[0] / s[3], s[1] / s[3], s[2] / s[3]]).collect())
}

impl<'a> Denoise<'a> {
    pub fn new(environment: &'a Environment, models: &Path, gpu: bool) -> Self {
        Self { environment, models: models.to_owned(), gpu, loaded: None }
    }

    fn open(&self, model: DenoiseModel, linear: bool, gpu: bool) -> anyhow::Result<Session> {
        let folder = package(model).folder(&self.models);
        session(self.environment, &folder.join(if linear { LINEAR } else { BAYER }), gpu)
    }

    /// Some graphics drivers compute nonsense, so the graphics card has to agree with the processor.
    fn checked(&self, model: DenoiseModel, linear: bool) -> anyhow::Result<Session> {
        let mut fast = self.open(model, linear, true)?;
        let mut slow = self.open(model, linear, false)?;
        let channels = if linear { 3 } else { 4 };
        let probe: Vec<f32> = (0..channels * TILE * TILE)
            .map(|i| 0.2 + 0.15 * (i as f32 * 0.013).sin() + 0.02 * ((i * 7919 % 101) as f32 / 50.0 - 1.0))
            .collect();
        let right = compute(&mut slow, channels, &probe)?;
        let found = compute(&mut fast, channels, &probe)?;
        let mean = right.iter().map(|v| v.abs()).sum::<f32>() / right.len() as f32;
        let worst = found.iter().zip(&right).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        ensure!(worst < mean * 0.1, "results differ from the processor by {worst}");
        Ok(fast)
    }

    fn prepare(&mut self, model: DenoiseModel, linear: bool) -> anyhow::Result<&mut Session> {
        if self.loaded.as_ref().is_none_or(|l| l.0 != (model, linear)) {
            self.loaded = None;
            let session = match self.gpu.then(|| self.checked(model, linear)) {
                Some(Ok(session)) => session,
                other => {
                    if let Some(Err(e)) = other {
                        eprintln!("graphics card not used: {e:#}");
                        self.gpu = false;
                    }
                    self.open(model, linear, false)?
                }
            };
            self.loaded = Some(((model, linear), session));
        }
        Ok(&mut self.loaded.as_mut().context("no model")?.1)
    }

    fn tiles(&mut self, model: DenoiseModel, input: &Input) -> anyhow::Result<Vec<Rgb>> {
        let (linear, channels) = (input.channels == 3, input.channels);
        let session = self.prepare(model, linear)?;
        match run(input, |values| compute(session, channels, values)) {
            Err(e) if self.gpu => {
                // For example too little memory.
                eprintln!("graphics card gave up: {e:#}");
                (self.gpu, self.loaded) = (false, None);
                let session = self.prepare(model, linear)?;
                run(input, |values| compute(session, channels, values))
            }
            result => result,
        }
    }

    /// Writes the photo without noise to `target`.
    pub fn run(&mut self, photo: &Path, model: DenoiseModel, target: &Path) -> anyhow::Result<()> {
        let image = rd_raw::load(photo)?;
        ensure!(image.needs_base_curve, "{}", tr("Only raw photos can be denoised by a model"));
        let clean = match &image.pixels {
            Pixels::Mosaic { cfa, .. } if cfa.is_bayer() => self.bayer(&image, model)?,
            _ if model == DenoiseModel::Rawnind => self.linear(&image)?,
            _ => bail!("{}", tr("Okeinla does not support this sensor, use RawNIND")),
        };
        let part = rd_ai::files::unfinished(target);
        let mut file = BufWriter::new(std::fs::File::create(&part)?);
        file.write_all(MARK)?;
        file.write_all(&(image.width as u32).to_le_bytes())?;
        file.write_all(&(image.height as u32).to_le_bytes())?;
        for pixel in &clean {
            let [r, g, b] = pixel.map(|v| f16::from_f32(v).to_le_bytes());
            file.write_all(&[r[0], r[1], g[0], g[1], b[0], b[1]])?;
        }
        file.into_inner().map_err(|e| e.into_error())?;
        std::fs::rename(&part, target)?;
        Ok(())
    }

    fn bayer(&mut self, image: &SourceImage, model: DenoiseModel) -> anyhow::Result<Vec<Rgb>> {
        let Pixels::Mosaic { cfa, data } = &image.pixels else { bail!("no mosaic") };
        // The models know only one order of the colors.
        let (left, top) = (0..4)
            .map(|i| (i % 2, i / 2))
            .find(|(x, y)| cfa.color(*x, *y) == 0 && cfa.color(x + 1, *y) == 1)
            .context("unknown color pattern")?;
        let (width, height) = ((image.width - left) / 2, (image.height - top) / 2);
        let at = |channel: usize, x: usize, y: usize| {
            let (x, y) = (left + x * 2 + channel % 2, top + y * 2 + channel / 2);
            data[y * image.width + x].clamp(0.0, 1.0)
        };
        let found = self.tiles(model, &Input { width, height, channels: 4, scale: 2, at: &at })?;
        // One row or column may be left over at the edges.
        let place = |v: usize, before: usize, length: usize| v.saturating_sub(before).min(length - 1);
        Ok((0..image.width * image.height)
            .map(|i| {
                let x = place(i % image.width, left, width * 2);
                let y = place(i / image.width, top, height * 2);
                found[y * width * 2 + x]
            })
            .collect())
    }

    /// For merged photos and other color patterns, in the color space the model was trained with.
    fn linear(&mut self, image: &SourceImage) -> anyhow::Result<Vec<Rgb>> {
        let full = rd_pipeline::full_color(image);
        // Merged photos can be very dark before they are developed.
        let step = (full.len() / 20_000).max(1);
        let mut light: Vec<f32> = full.iter().step_by(step).map(|p| p[1]).collect();
        light.sort_by(f32::total_cmp);
        let gain = (0.12 / light[light.len() / 2].max(1e-5)).clamp(1.0, 256.0);
        let brightness: f32 = image.to_working[1].iter().sum();
        let to_working: Mat3 = image.to_working.map(|row| row.map(|v| v / brightness * gain));
        let back = mat_inverse(&to_working).context("no color matrix")?;
        let width = image.width;
        let working: Vec<Rgb> = full.iter().map(|p| mat_vec(&to_working, *p)).collect();
        let at = |channel: usize, x: usize, y: usize| working[y * width + x][channel].clamp(0.0, 1.0);
        let input = Input { width, height: image.height, channels: 3, scale: 1, at: &at };
        let found = self.tiles(DenoiseModel::Rawnind, &input)?;
        let wb = image.white_balance;
        Ok(found
            .into_iter()
            .zip(working)
            .zip(full)
            .map(|((clean, before), original)| {
                // The model only knows values up to 1. What is brighter has hardly any noise anyway.
                let high = before.into_iter().fold(0.0, f32::max);
                let keep = ((high - 0.7) / 0.25).clamp(0.0, 1.0);
                let clean = mat_vec(&back, clean);
                std::array::from_fn(|c| (clean[c] * (1.0 - keep) + original[c] * keep) / wb[c])
            })
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A model that only doubles the size and changes the brightness, even to negative numbers, must
    /// return the picture.
    #[test]
    fn tiles_fit_together() {
        let light = |c: usize, x: usize, y: usize| {
            0.3 + 0.2 * (x as f32 * 0.02).sin() * (y as f32 * 0.03).cos() + 0.05 * (c / 2) as f32
        };
        let input = Input { width: 700, height: 530, channels: 4, scale: 2, at: &light };
        for scale in [0.4, -3.0] {
            let found = run(&input, |values| {
                let edge = TILE * 2;
                Ok((0..3 * edge * edge)
                    .map(|i| {
                        let (c, y, x) = (i / (edge * edge), i / edge % edge, i % edge);
                        // Red, the mean of both greens and blue.
                        let value = |channel: usize| values[channel * TILE * TILE + y / 2 * TILE + x / 2];
                        scale * [value(0), (value(1) + value(2)) / 2.0, value(3)][c]
                    })
                    .collect())
            })
            .unwrap();
            assert_eq!(found.len(), 1400 * 1060);
            for (i, p) in found.iter().enumerate().step_by(97) {
                let (x, y) = (i % 1400 / 2, i / 1400 / 2);
                let want = [light(0, x, y), (light(1, x, y) + light(2, x, y)) / 2.0, light(3, x, y)];
                assert!((0..3).all(|c| (p[c] - want[c]).abs() < 1e-3), "{x} {y}: {p:?} {want:?}");
            }
        }
    }

    #[test]
    fn edges_are_mirrored() {
        assert_eq!([-3, 0, 9, 10, 12].map(|v| mirrored(v, 10)), [3, 0, 9, 8, 6]);
        assert_eq!(mirrored(-600, 10), 0);
    }
}

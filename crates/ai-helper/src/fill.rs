//! Imagines what is behind something that is to disappear, with LaMa. There are two versions of it. The
//! small one runs on the processor, which takes a second or two: graphics cards get stuck with it.

use std::path::Path;

use anyhow::{anyhow, ensure};
use image::{GrayImage, Luma, Rgb, RgbImage};
use ort::environment::Environment;
use ort::session::Session;
use ort::value::TensorRef;
use rd_ai::Package;
use rd_ai::files::FILL;

use crate::model::session;

const EDGE: usize = 512;

pub struct Fill(Session);

impl Fill {
    /// `models` is the folder all models are in. The large version is for the graphics card, the small
    /// one for the processor. If only one of them is there, it has to do.
    pub fn load(environment: &Environment, models: &Path, gpu: bool) -> anyhow::Result<Self> {
        let file = |p: Package| p.folder(models).join(FILL);
        let (small, large) = (Package::Fill.is_ready(models), Package::FillFast.is_ready(models));
        if gpu && large {
            match Self::checked(environment, &file(Package::FillFast)) {
                Ok(fast) => return Ok(fast),
                Err(e) => eprintln!("graphics card not used: {e:#}"),
            }
        }
        let package = if small || !large { Package::Fill } else { Package::FillFast };
        Ok(Self(session(environment, &file(package), false)?))
    }

    /// Some graphics drivers compute nonsense, so the graphics card has to agree with the processor.
    fn checked(environment: &Environment, file: &Path) -> anyhow::Result<Self> {
        let edge = EDGE as u32;
        let picture =
            RgbImage::from_fn(edge, edge, |x, y| Rgb([(x / 3) as u8, (y / 3) as u8, (x ^ y) as u8 / 2 + 60]));
        let inside = |v: u32| (200..320).contains(&v);
        let mask =
            GrayImage::from_fn(edge, edge, |x, y| Luma([if inside(x) && inside(y) { 255 } else { 0 }]));
        let compute = |gpu| {
            let mut model = Self(session(environment, file, gpu)?);
            let found = model.run(&picture, &mask)?;
            anyhow::Ok((model, found))
        };
        // Both take a few seconds.
        let (fast, slow) = std::thread::scope(|s| {
            let slow = s.spawn(|| compute(false));
            (compute(true), slow.join())
        });
        let (fast, a) = fast?;
        let (_, b) = slow.map_err(|_| anyhow!("the check has crashed"))??;
        let far = a.iter().zip(b.iter()).filter(|(a, b)| a.abs_diff(**b) > 12).count();
        ensure!(far * 200 < a.len(), "results differ from the processor in {far} places");
        Ok(fast)
    }

    /// Everything white in the mask is imagined.
    pub fn run(&mut self, picture: &RgbImage, mask: &GrayImage) -> anyhow::Result<RgbImage> {
        let size = (EDGE as u32, EDGE as u32);
        ensure!(picture.dimensions() == size && mask.dimensions() == size, "wrong size");
        let mut colors = Vec::with_capacity(3 * EDGE * EDGE);
        for c in 0..3 {
            colors.extend(picture.pixels().map(|p| f32::from(p[c]) / 255.0));
        }
        let hidden: Vec<f32> = mask.pixels().map(|p| if p[0] > 127 { 1.0 } else { 0.0 }).collect();
        let outputs = self.0.run(ort::inputs![
            "image" => TensorRef::from_array_view(([1, 3, EDGE, EDGE], colors.as_slice()))?,
            "mask" => TensorRef::from_array_view(([1, 1, EDGE, EDGE], hidden.as_slice()))?,
        ])?;
        let found = outputs[0].try_extract_tensor::<f32>()?.1;
        ensure!(found.len() == 3 * EDGE * EDGE, "unexpected answer of the model");
        ensure!(found.iter().all(|v| v.is_finite()), "the model computed unusable numbers");
        Ok(RgbImage::from_fn(size.0, size.1, |x, y| {
            let i = y as usize * EDGE + x as usize;
            Rgb([0, 1, 2].map(|c| (found[c * EDGE * EDGE + i] + 0.5).clamp(0.0, 255.0) as u8))
        }))
    }
}

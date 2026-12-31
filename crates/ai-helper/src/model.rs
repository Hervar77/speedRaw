//! Both parts of SigLIP 2 with ONNX Runtime.

use std::path::Path;
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow, ensure};
use image::RgbImage;
use image::imageops::{FilterType, resize};
use ort::environment::Environment;
use ort::ep;
use ort::session::Session;
use ort::value::TensorRef;
use rd_ai::{Fingerprint, LENGTH};
use tokenizers::{EncodeOptions, Tokenizer};

use rd_ai::files::{PHOTOS, TEXTS, TOKENS};

const SIZE: usize = 384;
/// Length of all texts, shorter ones are filled up.
const WORDS: usize = 64;
const END: i64 = 1;

/// Only one per process is possible.
pub fn environment() -> anyhow::Result<Environment> {
    Ok(ort::init().build()?)
}

pub fn session(environment: &Environment, file: &Path, gpu: bool) -> anyhow::Result<Session> {
    let provider =
        if gpu { ep::WebGPU::default().build().error_on_failure() } else { ep::CPU::default().build() };
    let threads = std::thread::available_parallelism().map_or(4, |n| n.get() / 2).clamp(1, 12);
    Session::builder(environment)?
        .with_execution_providers([provider])
        .map_err(|e| anyhow!("{e}"))?
        .with_intra_threads(threads)
        .map_err(|e| anyhow!("{e}"))?
        .commit_from_file(file)
        .with_context(|| file.display().to_string())
}

fn split(numbers: &[f32], count: usize) -> anyhow::Result<Vec<Fingerprint>> {
    ensure!(numbers.len() == count * LENGTH, "unexpected answer of the model");
    let print = |n: &[f32]| Fingerprint::new(n).ok_or_else(|| anyhow!("the model computed unusable numbers"));
    numbers.as_chunks::<LENGTH>().0.iter().map(|n| print(n)).collect()
}

pub struct Photos {
    session: Session,
    gpu: bool,
}

/// From -1 to 1, first all red values, then green and blue. The model expects squeezed squares.
fn tensor(picture: &RgbImage, out: &mut Vec<f32>) {
    let small = resize(picture, SIZE as u32, SIZE as u32, FilterType::Triangle);
    for channel in 0..3 {
        out.extend(small.pixels().map(|p| f32::from(p[channel]) / 127.5 - 1.0));
    }
}

fn compute(session: &mut Session, pictures: &[RgbImage]) -> anyhow::Result<Vec<Fingerprint>> {
    let mut input = Vec::with_capacity(pictures.len() * 3 * SIZE * SIZE);
    pictures.iter().for_each(|p| tensor(p, &mut input));
    let input = TensorRef::from_array_view(([pictures.len(), 3, SIZE, SIZE], input.as_slice()))?;
    let outputs = session.run(ort::inputs!["pixel_values" => input])?;
    split(outputs["pooler_output"].try_extract_tensor::<f32>()?.1, pictures.len())
}

/// Some graphics drivers compute nonsense, so the graphics card has to agree with the processor. Some
/// only simulate a graphics card and are much slower.
fn checked(environment: &Environment, file: &Path, cpu: &mut Session) -> anyhow::Result<Session> {
    let mut fast = session(environment, file, true)?;
    let probe = |seed: u32| {
        RgbImage::from_fn(64, 64, |x, y| {
            image::Rgb([(x * 4) as u8, (y * 4 * seed) as u8, ((x ^ y) * (seed + 2)) as u8])
        })
    };
    let probes: Vec<RgbImage> = (1..=4).map(probe).collect();
    let start = Instant::now();
    let right = compute(cpu, &probes)?;
    let usual = start.elapsed();
    for round in 0..4 {
        let start = Instant::now();
        let found = compute(&mut fast, &probes)?;
        // The first time also prepares everything.
        let limit = if round == 0 { usual * 4 + Duration::from_secs(10) } else { usual * 3 };
        ensure!(start.elapsed() < limit, "slower than the processor");
        let worst = found.iter().zip(&right).map(|(a, b)| a.similarity(b)).fold(1.0, f32::min);
        ensure!(worst > 0.99, "results differ from the processor, similarity {worst}");
    }
    Ok(fast)
}

impl Photos {
    pub fn load(environment: &Environment, models: &Path, gpu: bool) -> anyhow::Result<Self> {
        let file = models.join(PHOTOS);
        let mut cpu = session(environment, &file, false)?;
        if gpu {
            match checked(environment, &file, &mut cpu) {
                Ok(fast) => return Ok(Self { session: fast, gpu: true }),
                Err(e) => eprintln!("graphics card not used: {e:#}"),
            }
        }
        Ok(Self { session: cpu, gpu: false })
    }

    pub fn is_gpu(&self) -> bool {
        self.gpu
    }

    pub fn device(&self) -> &'static str {
        if self.gpu { "WebGPU" } else { "CPU" }
    }

    pub fn run(&mut self, pictures: &[RgbImage]) -> anyhow::Result<Vec<Fingerprint>> {
        if pictures.is_empty() { Ok(Vec::new()) } else { compute(&mut self.session, pictures) }
    }
}

pub struct Texts {
    session: Session,
    tokenizer: Tokenizer,
}

impl Texts {
    /// Always on the processor: a single search is fast enough there, and the graphics memory
    /// belongs to the photos.
    pub fn load(environment: &Environment, models: &Path) -> anyhow::Result<Self> {
        let tokenizer = tokenizers::from_file(models.join(TOKENS)).map_err(|e| anyhow!("{e}"))?;
        Ok(Self { session: session(environment, &models.join(TEXTS), false)?, tokenizer })
    }

    pub fn run(&mut self, texts: &[impl AsRef<str>]) -> anyhow::Result<Vec<Fingerprint>> {
        let mut found = Vec::new();
        for group in texts.chunks(16) {
            let mut input = Vec::with_capacity(group.len() * WORDS);
            for text in group {
                // The model was trained with lower case only.
                let text = text.as_ref().to_lowercase();
                let answer = self.tokenizer.encode(text.as_str(), &EncodeOptions::default()).wait();
                let answer = answer.map_err(|e| anyhow!("{e}"))?;
                let mut ids: Vec<i64> = answer[0].ids().iter().map(|i| i64::from(*i)).collect();
                ids.retain(|i| *i != 0 && *i != END);
                ids.truncate(WORDS - 1);
                ids.push(END);
                ids.resize(WORDS, 0);
                input.extend(ids);
            }
            let input = TensorRef::from_array_view(([group.len(), WORDS], input.as_slice()))?;
            let outputs = self.session.run(ort::inputs!["input_ids" => input])?;
            found.extend(split(outputs["pooler_output"].try_extract_tensor::<f32>()?.1, group.len())?);
        }
        Ok(found)
    }
}

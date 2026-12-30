//! Removes noise with a model. The result replaces the pixels of the raw file before anything else
//! happens to them, and stays in the cache, because computing it takes seconds.

use std::fs::File;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant, SystemTime};

use half::f16;
use half::slice::HalfFloatSliceExt;
use rayon::prelude::*;
use rd_core::{AiNoise, DenoiseModel, Pixels, SourceImage};
use rd_i18n::tr;

use crate::{Event, Helper, Package, Request};

/// Camera RGB without white balance for every pixel of the sensor.
pub type Clean = Vec<[f16; 3]>;

/// Raise when the result changes.
const VERSION: u32 = 1;
/// About 150 MB per photo.
const MAX_CACHE: u64 = 3 << 30;
/// The models need much memory and are quickly loaded again.
const IDLE: Duration = Duration::from_secs(30);
/// First bytes of a result, followed by width and height.
pub const MARK: &[u8; 8] = b"RDCLEAN1";

pub fn package(model: DenoiseModel) -> Package {
    match model {
        DenoiseModel::Rawnind => Package::Rawnind,
        DenoiseModel::Okeinla => Package::Okeinla,
    }
}

/// Shared by everything that needs photos without noise. Computes one after another.
#[derive(Default)]
pub struct Denoiser {
    program: Option<PathBuf>,
    models: PathBuf,
    cache: PathBuf,
    cpu: AtomicBool,
    helper: Mutex<Option<(Helper, Instant)>>,
}

impl Denoiser {
    /// Models and cache of the user.
    pub fn for_user(gpu: bool) -> Self {
        let folder = |base: Option<PathBuf>| base.map(|d| d.join(rd_core::APP_FOLDER));
        let (Some(data), Some(cache)) = (folder(dirs::data_dir()), folder(dirs::cache_dir())) else {
            return Self::default();
        };
        Self {
            program: Helper::program(),
            models: data.join("models"),
            cache: cache.join("denoised"),
            cpu: AtomicBool::new(!gpu),
            helper: Mutex::default(),
        }
    }

    pub fn use_gpu(&self, on: bool) {
        self.cpu.store(!on, Ordering::Relaxed);
        *self.lock() = None;
    }

    fn lock(&self) -> MutexGuard<'_, Option<(Helper, Instant)>> {
        self.helper.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn is_ready(&self, model: DenoiseModel) -> bool {
        self.program.is_some() && package(model).is_ready(&self.models)
    }

    /// Releases the memory after some time without work. Never waits.
    pub fn rest(&self) {
        if let Ok(mut helper) = self.helper.try_lock()
            && helper.as_ref().is_some_and(|h| h.1.elapsed() > IDLE)
        {
            *helper = None;
        }
    }

    /// Changes with the file and with the model.
    fn file(&self, photo: &Path, model: DenoiseModel) -> io::Result<PathBuf> {
        let meta = std::fs::metadata(photo)?;
        let time = meta.modified()?.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
        let mut hash = blake3::Hasher::new();
        hash.update(photo.as_os_str().as_encoded_bytes());
        hash.update(&meta.len().to_le_bytes());
        hash.update(&time.as_nanos().to_le_bytes());
        hash.update(format!("{model:?} {VERSION}").as_bytes());
        Ok(self.cache.join(format!("{}.bin", hash.finalize().to_hex())))
    }

    /// Takes seconds, up to a minute without a graphics card. `None` as soon as `outdated` says so.
    pub fn run(
        &self,
        photo: &Path,
        model: DenoiseModel,
        outdated: &dyn Fn() -> bool,
    ) -> Result<Option<Clean>, String> {
        let file = self.file(photo, model).map_err(|e| e.to_string())?;
        let mut helper = self.lock();
        if outdated() {
            return Ok(None);
        }
        if let Ok(clean) = read(&file) {
            // The oldest results are removed first.
            let _ = File::open(&file).and_then(|f| f.set_modified(SystemTime::now()));
            return Ok(Some(clean));
        }
        let Some(program) = self.program.as_ref().filter(|_| self.is_ready(model)) else {
            return Err(tr("The model for noise reduction is missing, download it in the settings").into());
        };
        std::fs::create_dir_all(&self.cache).map_err(|e| e.to_string())?;
        prune(&self.cache, MAX_CACHE);
        if helper.is_none() {
            let gpu = !self.cpu.load(Ordering::Relaxed);
            let new = Helper::start(program, &self.models, gpu, || ()).map_err(|e| e.to_string())?;
            *helper = Some((new, Instant::now()));
        }
        let Some((running, used)) = helper.as_mut() else { return Ok(None) };
        running.send(&Request::Denoise { photo: photo.to_owned(), model, target: file.clone() });
        let result = loop {
            match running.wait() {
                Event::Denoised => break read(&file).map(Some).map_err(|e| e.to_string()),
                Event::DenoiseFailed { error } => break Err(error),
                Event::Failed { error } => {
                    *helper = None;
                    return Err(error);
                }
                Event::Ended => {
                    *helper = None;
                    return Err(tr("The AI program has ended unexpectedly").into());
                }
                _ => {}
            }
        };
        *used = Instant::now();
        result
    }

    /// Replaces the pixels of a photo if its edit asks for it.
    pub fn apply(&self, image: &mut SourceImage, photo: &Path, ai: Option<AiNoise>) -> Result<(), String> {
        let Some(ai) = ai.filter(|_| image.needs_base_curve) else { return Ok(()) };
        if let Some(clean) = self.run(photo, ai.model, &|| false)? {
            *image = mix(image, &clean, ai.strength)?;
        }
        Ok(())
    }
}

/// `strength` from 0 to 100 decides how much of the noise goes.
pub fn mix(image: &SourceImage, clean: &[[f16; 3]], strength: f32) -> Result<SourceImage, String> {
    if clean.len() != image.width * image.height {
        return Err(tr("unexpected picture size").into());
    }
    let share = if strength.is_finite() { strength.clamp(0.0, 100.0) / 100.0 } else { 1.0 };
    let new = |p: &[f16; 3]| p.map(f16::to_f32);
    let pixels = if share == 1.0 {
        clean.par_iter().map(new).collect()
    } else {
        let wb = image.white_balance;
        let old = rd_pipeline::full_color(image);
        let blend = |(old, clean): (&[f32; 3], &[f16; 3])| {
            let new = new(clean);
            std::array::from_fn(|c| old[c] / wb[c] * (1.0 - share) + new[c] * share)
        };
        old.par_iter().zip(clean).map(blend).collect()
    };
    Ok(image.with_pixels(Pixels::Rgb(pixels)))
}

fn read(file: &Path) -> io::Result<Clean> {
    let mut file = File::open(file)?;
    let mut head = [0; 16];
    file.read_exact(&mut head)?;
    let number =
        |at: usize| u32::from_le_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]) as usize;
    let count = number(8) * number(12);
    if &head[..8] != MARK || file.metadata()?.len() != 16 + count as u64 * 6 {
        return Err(io::Error::other(tr("File is damaged, the decoder failed")));
    }
    let mut clean = vec![[f16::ZERO; 3]; count];
    let numbers: &mut [u16] = clean.as_flattened_mut().reinterpret_cast_mut();
    let mut bytes = vec![0; 1 << 20];
    for part in numbers.chunks_mut(bytes.len() / 2) {
        let bytes = &mut bytes[..part.len() * 2];
        file.read_exact(bytes)?;
        part.iter_mut().zip(bytes.as_chunks::<2>().0).for_each(|(n, b)| *n = u16::from_le_bytes(*b));
    }
    Ok(clean)
}

/// Removes the oldest results until there is enough room again.
fn prune(folder: &Path, max: u64) {
    let Ok(entries) = std::fs::read_dir(folder) else { return };
    let mut files: Vec<(SystemTime, u64, PathBuf)> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "bin"))
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            Some((meta.modified().ok()?, meta.len(), e.path()))
        })
        .collect();
    files.sort();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    for (_, size, path) in files {
        if total <= max {
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            total -= size;
        }
    }
}

#[cfg(test)]
mod tests {
    use rd_core::{Orientation, PhotoInfo, Rect, SRGB_TO_REC2020, XYZ_TO_SRGB};

    use super::*;

    fn image() -> SourceImage {
        SourceImage {
            width: 4,
            height: 2,
            pixels: Pixels::Rgb(vec![[0.25, 0.5, 0.125]; 8]),
            white_balance: [2.0, 1.0, 1.5],
            to_working: SRGB_TO_REC2020,
            xyz_to_camera: XYZ_TO_SRGB,
            crop: Rect { x: 0, y: 0, width: 4, height: 2 },
            orientation: Orientation::default(),
            needs_base_curve: true,
            info: PhotoInfo::default(),
            fringes: Default::default(),
            noise: Default::default(),
        }
    }

    #[test]
    fn results_are_read_mixed_and_cleaned_up() {
        let dir = tempfile::tempdir().unwrap();
        let denoiser = Denoiser { cache: dir.path().join("cache"), ..Default::default() };
        let photo = dir.path().join("a.dng");
        std::fs::write(&photo, "raw").unwrap();
        let ai = |strength| Some(AiNoise { model: DenoiseModel::Rawnind, strength });
        // Without a model there is an error instead of a noisy picture, without a wish nothing happens.
        assert!(denoiser.apply(&mut image(), &photo, ai(100.0)).is_err());
        assert!(denoiser.apply(&mut image(), &photo, None).is_ok());

        let file = denoiser.file(&photo, DenoiseModel::Rawnind).unwrap();
        assert_ne!(file, denoiser.file(&photo, DenoiseModel::Okeinla).unwrap());
        let mut bytes = [&MARK[..], &4u32.to_le_bytes(), &2u32.to_le_bytes()].concat();
        bytes.extend([0.5f32, 0.25, 0.375].map(f16::from_f32).repeat(8).iter().flat_map(|v| v.to_le_bytes()));
        std::fs::create_dir_all(&denoiser.cache).unwrap();
        std::fs::write(&file, &bytes).unwrap();
        for (strength, want) in [(100.0, [0.5, 0.25, 0.375]), (50.0, [0.375, 0.375, 0.25])] {
            let mut image = image();
            denoiser.apply(&mut image, &photo, ai(strength)).unwrap();
            let Pixels::Rgb(pixels) = &image.pixels else { panic!() };
            assert!(pixels.iter().all(|p| (0..3).all(|c| (p[c] - want[c]).abs() < 1e-3)), "{pixels:?}");
        }
        // Whoever has moved on to another photo does not wait.
        assert!(denoiser.run(&photo, DenoiseModel::Rawnind, &|| true).unwrap().is_none());
        // Half a file does not count.
        std::fs::write(&file, &bytes[..40]).unwrap();
        assert!(denoiser.apply(&mut image(), &photo, ai(100.0)).is_err());

        prune(&denoiser.cache, 40);
        assert!(file.exists());
        prune(&denoiser.cache, 39);
        assert!(!file.exists());
    }
}

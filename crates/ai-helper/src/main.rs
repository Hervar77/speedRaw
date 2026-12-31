//! Turns photos and texts into fingerprints for `rd-ai`, and downloads the model for it. Reads
//! requests from standard input and answers on standard output.

mod denoise;
mod download;
mod faces;
mod fill;
mod masks;
mod model;

use std::collections::VecDeque;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use clap::Parser;
use image::RgbImage;
use rd_ai::{Event, Package, Request, Wanted, Words, to_text};
use rd_core::{DenoiseModel, EditState};
use rd_library::PhotoEntry;
use rd_pipeline::Engine;
use rd_previews::{Cache, thumbnail};

use crate::faces::Faces;
use crate::masks::Masks;

use crate::model::{Photos, Texts, environment};

/// Belongs to RawDeveloper, which starts it when needed.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Folder all models are in
    #[arg(long)]
    models: PathBuf,
    /// Do not use the graphics card
    #[arg(long)]
    cpu: bool,
    /// Computes keywords.bin in this folder again and quits (for development)
    #[arg(long, hide = true)]
    keywords: Option<PathBuf>,
}

/// So many photos at once make good use of the graphics card.
const BATCH: usize = 8;

#[derive(Default)]
struct Queue {
    masks: VecDeque<(u64, u64, String, Wanted)>,
    texts: VecDeque<(u64, Vec<String>)>,
    photos: VecDeque<PathBuf>,
    faces: VecDeque<PathBuf>,
    downloads: VecDeque<Package>,
    prepare_fill: bool,
    holes: VecDeque<(u64, String, String)>,
    noisy: VecDeque<(PathBuf, DenoiseModel, PathBuf)>,
    ended: bool,
}

#[derive(Default)]
struct Shared {
    queue: Mutex<Queue>,
    changed: Condvar,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

enum Work {
    Download(Package),
    Denoise(PathBuf, DenoiseModel, PathBuf),
    Fill(u64, String, String),
    PrepareFill,
    Mask(u64, u64, String, Wanted),
    Texts(u64, Vec<String>),
    Photos(Vec<PathBuf>),
    Faces(Vec<PathBuf>),
}

pub fn emit(event: &Event) {
    if let Ok(line) = serde_json::to_string(event) {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{line}").and_then(|()| out.flush());
    }
}

/// The program ends together with the one that started it.
fn listen(shared: &Shared) {
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let Ok(request) = serde_json::from_str(&line) else { continue };
        let mut queue = shared.lock();
        match request {
            Request::Download { package } => queue.downloads.push_back(package),
            Request::PrepareFill => queue.prepare_fill = true,
            Request::Fill { id, picture, mask } => queue.holes.push_back((id, picture, mask)),
            Request::Denoise { photo, model, target } => queue.noisy.push_back((photo, model, target)),
            Request::Faces { photos } => queue.faces.extend(photos),
            Request::Photos { photos } => queue.photos.extend(photos),
            Request::Stop => {
                queue.photos.clear();
                queue.faces.clear();
            }
            Request::Mask { id, key, picture, wanted } => queue.masks.push_back((id, key, picture, wanted)),
            Request::Texts { id, texts } => queue.texts.push_back((id, texts)),
        }
        drop(queue);
        shared.changed.notify_all();
    }
    // Whoever has no time to wait for running work ends the program from outside.
    shared.lock().ended = true;
    shared.changed.notify_all();
}

/// `None` when it is time to quit.
fn next(shared: &Shared) -> Option<Work> {
    let mut queue = shared.lock();
    loop {
        if queue.ended {
            return None;
        }
        if let Some(package) = queue.downloads.pop_front() {
            return Some(Work::Download(package));
        }
        if let Some((id, picture, mask)) = queue.holes.pop_front() {
            return Some(Work::Fill(id, picture, mask));
        }
        if std::mem::take(&mut queue.prepare_fill) {
            return Some(Work::PrepareFill);
        }
        if let Some((photo, model, target)) = queue.noisy.pop_front() {
            return Some(Work::Denoise(photo, model, target));
        }
        if let Some((id, key, picture, wanted)) = queue.masks.pop_front() {
            return Some(Work::Mask(id, key, picture, wanted));
        }
        if let Some((id, texts)) = queue.texts.pop_front() {
            return Some(Work::Texts(id, texts));
        }
        if !queue.photos.is_empty() {
            let count = queue.photos.len().min(BATCH);
            return Some(Work::Photos(queue.photos.drain(..count).collect()));
        }
        if !queue.faces.is_empty() {
            let count = queue.faces.len().min(BATCH);
            return Some(Work::Faces(queue.faces.drain(..count).collect()));
        }
        queue = shared.changed.wait(queue).unwrap_or_else(PoisonError::into_inner);
    }
}

/// The picture as the camera took it, small.
fn picture(path: &Path, cache: Option<&Cache>) -> Result<RgbImage, String> {
    let meta = std::fs::metadata(path).map_err(|e| e.to_string())?;
    let entry = PhotoEntry {
        path: path.to_owned(),
        name: path.file_name().unwrap_or_default().to_string_lossy().into_owned(),
        size: meta.len(),
        modified: meta.modified().ok(),
        has_sidecar: false,
    };
    thumbnail(entry, EditState::default(), cache)
}

/// Like [`picture`], but at least about as long as `edge`.
fn large(path: &Path, edge: u32) -> Result<RgbImage, String> {
    let preview = rd_raw::load_preview(path).map_err(|e| e.to_string())?;
    if let Some(preview) = preview.filter(|p| p.width().max(p.height()) * 4 >= edge * 3) {
        return Ok(preview.into_rgb8());
    }
    let source = rd_raw::load(path).map_err(|e| e.to_string())?;
    let edit = EditState::default();
    let developed = Engine::cpu()
        .prepare(&source, &rd_lens::geometry(&source, &edit), &[], Some(edge))
        .and_then(|p| p.render(&edit))
        .map_err(|e| e.to_string())?;
    let rgb = developed.data.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
    RgbImage::from_raw(developed.width, developed.height, rgb).ok_or_else(|| "Picture size is wrong".into())
}

/// Several at the same time. Reading takes longer than computing, especially on network drives.
fn read(
    paths: &[PathBuf],
    one: &(dyn Fn(&Path) -> Result<RgbImage, String> + Sync),
) -> Vec<Result<RgbImage, String>> {
    std::thread::scope(|scope| {
        let threads: Vec<_> = paths.iter().map(|path| scope.spawn(move || one(path))).collect();
        let broken = |_| Err("Decoder crashed".to_owned());
        threads.into_iter().map(|t| t.join().unwrap_or_else(broken)).collect()
    })
}

/// Picture and answer as text.
fn mask(model: &mut Masks, key: u64, picture: &str, wanted: &Wanted) -> anyhow::Result<String> {
    let picture = image::load_from_memory(&STANDARD.decode(picture)?)?.into_rgb8();
    let mut file = std::io::Cursor::new(Vec::new());
    model.run(key, &picture, wanted)?.write_to(&mut file, image::ImageFormat::Png)?;
    Ok(STANDARD.encode(file.into_inner()))
}

fn imagine(model: &mut fill::Fill, picture: &str, mask: &str) -> anyhow::Result<String> {
    let read = |text: &str| anyhow::Ok(image::load_from_memory(&STANDARD.decode(text)?)?);
    let found = model.run(&read(picture)?.into_rgb8(), &read(mask)?.into_luma8())?;
    let mut file = std::io::Cursor::new(Vec::new());
    found.write_to(&mut file, image::ImageFormat::Png)?;
    Ok(STANDARD.encode(file.into_inner()))
}

/// Loaded when first needed.
fn loaded<T>(place: &mut Option<T>, load: impl FnOnce() -> anyhow::Result<T>) -> anyhow::Result<&mut T> {
    match place {
        Some(value) => Ok(value),
        None => Ok(place.insert(load()?)),
    }
}

fn work(shared: &Shared, args: &Args) -> anyhow::Result<()> {
    let environment = environment()?;
    let cache = Cache::in_user_dir();
    let (mut photos, mut texts, mut faces) = (None::<Photos>, None::<Texts>, None::<Faces>);
    let mut masks = None::<Masks>;
    let mut fill = None::<fill::Fill>;
    let mut denoise = denoise::Denoise::new(&environment, &args.models, !args.cpu);
    let words = Words::load();
    let search = Package::Search.folder(&args.models);
    while let Some(work) = next(shared) {
        match work {
            Work::Download(package) => {
                let progress = |done, total| emit(&Event::Progress { package, done, total });
                match download::run(package, &args.models, &progress) {
                    Ok(()) => emit(&Event::Ready { package }),
                    Err(e) => emit(&Event::Failed { error: format!("{e:#}") }),
                }
            }
            Work::PrepareFill => {
                // Whatever goes wrong is reported as soon as the model is really needed.
                let _ = loaded(&mut fill, || fill::Fill::load(&environment, &args.models, !args.cpu));
            }
            Work::Fill(id, picture, mask) => {
                let done = loaded(&mut fill, || fill::Fill::load(&environment, &args.models, !args.cpu))
                    .and_then(|model| imagine(model, &picture, &mask));
                match done {
                    Ok(picture) => emit(&Event::Filled { id, picture }),
                    Err(e) => emit(&Event::FillFailed { id, error: format!("{e:#}") }),
                }
            }
            Work::Denoise(photo, model, target) => match denoise.run(&photo, model, &target) {
                Ok(()) => emit(&Event::Denoised),
                Err(e) => emit(&Event::DenoiseFailed { error: format!("{e:#}") }),
            },
            Work::Mask(id, key, picture, wanted) => {
                let folder = Package::Masks.folder(&args.models);
                let model = masks.get_or_insert_with(|| Masks::new(&environment, &folder, !args.cpu));
                match mask(model, key, &picture, &wanted) {
                    Ok(mask) => emit(&Event::Mask { id, mask }),
                    Err(e) => emit(&Event::MaskFailed { id, error: format!("{e:#}") }),
                }
            }
            Work::Texts(id, wanted) => {
                let model = loaded(&mut texts, || Texts::load(&environment, &search))?;
                let found = model.run(&wanted)?;
                emit(&Event::Texts { id, fingerprints: found.iter().map(to_text).collect() });
            }
            Work::Photos(paths) => {
                let model = loaded(&mut photos, || {
                    let model = Photos::load(&environment, &search, !args.cpu)?;
                    emit(&Event::Device { name: model.device().into(), gpu: model.is_gpu() });
                    Ok(model)
                })?;
                let pictures = read(&paths, &|path| picture(path, cache.as_ref()));
                let mut good = Vec::new();
                for (path, picture) in paths.into_iter().zip(pictures) {
                    match picture {
                        Ok(picture) => good.push((path, picture)),
                        Err(error) => emit(&Event::PhotoFailed { photo: path, error }),
                    }
                }
                let (paths, pictures): (Vec<PathBuf>, Vec<_>) = good.into_iter().unzip();
                for (photo, found) in paths.into_iter().zip(model.run(&pictures)?) {
                    emit(&Event::Photo { photo, fingerprint: to_text(&found) });
                }
            }
            Work::Faces(paths) => {
                let folder = Package::Faces.folder(&args.models);
                let model = loaded(&mut faces, || Faces::load(&environment, &folder))?;
                // Only possible with the model for keywords, it is not worth a download of its own.
                let mut judge = match (&words, Package::Search.is_ready(&args.models)) {
                    (Some(words), true) => {
                        Some((words, loaded(&mut photos, || Photos::load(&environment, &search, !args.cpu))?))
                    }
                    _ => None,
                };
                let mut is_person = |face: &RgbImage| -> anyhow::Result<bool> {
                    let Some((words, model)) = &mut judge else { return Ok(true) };
                    Ok(model.run(std::slice::from_ref(face))?.iter().all(|f| words.is_person(f)))
                };
                let pictures = read(&paths, &|path| large(path, faces::EDGE));
                for (photo, picture) in paths.into_iter().zip(pictures) {
                    match picture.and_then(|p| model.run(&p, &mut is_person).map_err(|e| format!("{e:#}"))) {
                        Ok(faces) => emit(&Event::Faces { photo, faces }),
                        Err(error) => emit(&Event::FacesFailed { photo, error }),
                    }
                }
            }
        }
    }
    Ok(())
}

/// Asks for each keyword in both languages.
fn keywords(models: &Path, folder: &Path) -> anyhow::Result<()> {
    let mut model = Texts::load(&environment()?, &Package::Search.folder(models))?;
    let mut answers = Vec::new();
    for question in Words::questions() {
        answers.extend(model.run(&question)?);
    }
    std::fs::write(folder.join("keywords.bin"), Words::file(&answers))?;
    eprintln!("{} keywords", answers.len() / 2);
    Ok(())
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();
    if let Some(folder) = &args.keywords {
        return keywords(&args.models, folder);
    }
    let shared = Arc::new(Shared::default());
    let listener = shared.clone();
    std::thread::spawn(move || listen(&listener));
    if let Err(e) = work(&shared, &args) {
        emit(&Event::Failed { error: format!("{e:#}") });
        std::process::exit(1);
    }
    Ok(())
}

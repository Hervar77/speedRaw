//! Turns photos and texts into fingerprints for `rd-ai`, and downloads the model for it. Reads
//! requests from standard input and answers on standard output.

mod download;
mod model;

use std::collections::VecDeque;
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use clap::Parser;
use rd_ai::{Event, Request, Words, to_text};
use rd_core::EditState;
use rd_library::PhotoEntry;
use rd_previews::{Cache, thumbnail};

use crate::model::{Photos, Texts, environment};

/// Belongs to RawDeveloper, which starts it when needed.
#[derive(Parser)]
#[command(version)]
struct Args {
    /// Folder of the model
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
    texts: VecDeque<(u64, Vec<String>)>,
    photos: VecDeque<PathBuf>,
    status: bool,
    download: bool,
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
    Status,
    Download,
    Texts(u64, Vec<String>),
    Photos(Vec<PathBuf>),
}

pub fn emit(event: &Event) {
    if let Ok(line) = serde_json::to_string(event) {
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{line}").and_then(|()| out.flush());
    }
}

/// The program ends together with the one that started it.
fn listen(shared: &Shared) -> ! {
    for line in std::io::stdin().lock().lines().map_while(Result::ok) {
        let Ok(request) = serde_json::from_str(&line) else { continue };
        let mut queue = shared.lock();
        match request {
            Request::Status => queue.status = true,
            Request::Download => queue.download = true,
            Request::Photos { photos } => queue.photos.extend(photos),
            Request::Stop => queue.photos.clear(),
            Request::Texts { id, texts } => queue.texts.push_back((id, texts)),
        }
        drop(queue);
        shared.changed.notify_all();
    }
    std::process::exit(0);
}

fn next(shared: &Shared) -> Work {
    let mut queue = shared.lock();
    loop {
        if std::mem::take(&mut queue.status) {
            return Work::Status;
        }
        if std::mem::take(&mut queue.download) {
            return Work::Download;
        }
        if let Some((id, texts)) = queue.texts.pop_front() {
            return Work::Texts(id, texts);
        }
        if !queue.photos.is_empty() {
            let count = queue.photos.len().min(BATCH);
            return Work::Photos(queue.photos.drain(..count).collect());
        }
        queue = shared.changed.wait(queue).unwrap_or_else(PoisonError::into_inner);
    }
}

/// The picture as the camera took it, small.
fn picture(path: &Path, cache: Option<&Cache>) -> Result<image::RgbImage, String> {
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
    let (mut photos, mut texts) = (None::<Photos>, None::<Texts>);
    loop {
        match next(shared) {
            Work::Status => emit(&Event::Status { ready: rd_ai::files::is_ready(&args.models) }),
            Work::Download => {
                match download::run(&args.models, &|done, total| emit(&Event::Progress { done, total })) {
                    Ok(()) => emit(&Event::Status { ready: true }),
                    Err(e) => emit(&Event::Failed { error: format!("{e:#}") }),
                }
            }
            Work::Texts(id, wanted) => {
                let model = loaded(&mut texts, || Texts::load(&environment, &args.models))?;
                let found = model.run(&wanted)?;
                emit(&Event::Texts { id, fingerprints: found.iter().map(to_text).collect() });
            }
            Work::Photos(paths) => {
                let model = loaded(&mut photos, || {
                    let model = Photos::load(&environment, &args.models, !args.cpu)?;
                    emit(&Event::Device { name: model.device().into(), gpu: model.is_gpu() });
                    Ok(model)
                })?;
                // Reading takes longer than computing, especially on network drives.
                let pictures: Vec<_> = std::thread::scope(|scope| {
                    let cache = cache.as_ref();
                    let read = |path: &PathBuf| {
                        let path = path.clone();
                        scope.spawn(move || picture(&path, cache))
                    };
                    let threads: Vec<_> = paths.iter().map(read).collect();
                    let broken = |_| Err("Decoder crashed".to_owned());
                    threads.into_iter().map(|t| t.join().unwrap_or_else(broken)).collect()
                });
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
        }
    }
}

/// Asks for each keyword in both languages.
fn keywords(models: &Path, folder: &Path) -> anyhow::Result<()> {
    let mut model = Texts::load(&environment()?, models)?;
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

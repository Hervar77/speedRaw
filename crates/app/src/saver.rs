//! Writes sidecars and exports in the background. When quitting, everything started is completed.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

use rd_ai::Denoiser;
use rd_core::EditState;
use rd_export::panorama::{self, Projection};
use rd_export::{Format, Options, export, export_dng, free_path};
use rd_export::{focus, hdr};
use rd_pipeline::Engine;
use rd_sidecar::{Place, Record, Store};

/// What becomes of several photos.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Merge {
    Hdr,
    Panorama(Projection),
    Focus,
}

pub enum Task {
    Save {
        photo: PathBuf,
        record: Box<Record>,
    },
    /// Answers once everything before it has been saved.
    Report(Sender<()>),
    Export {
        photo: PathBuf,
        record: Box<Record>,
        options: Box<Options>,
        folder: PathBuf,
        engine: Engine,
        /// Exports that have not started are dropped once this is set.
        cancel: Arc<AtomicBool>,
    },
    /// Several photos become one.
    Merge(Vec<PathBuf>, Merge),
}

pub enum Done {
    Saved {
        photo: PathBuf,
        record: Box<Record>,
        result: Result<Place, String>,
    },
    /// `Ok(None)`: canceled.
    Exported(Result<Option<PathBuf>, String>),
    Merged(Result<PathBuf, String>),
}

pub struct Saver {
    /// `None` only during `drop`. Sidecars and exports run separately, so that a long export does
    /// not hold up saving.
    lanes: Option<[Sender<Task>; 2]>,
    done: Receiver<Done>,
    /// How much of the photos being merged is done, in percent. 0 if that is not known.
    pub merged: Arc<AtomicUsize>,
    threads: Vec<JoinHandle<()>>,
}

impl Saver {
    pub fn start(store: Store, denoiser: Arc<Denoiser>, wake: impl Fn() + Send + Clone + 'static) -> Self {
        let (done_tx, done) = channel();
        let mut threads = Vec::new();
        let merged = Arc::new(AtomicUsize::new(0));
        let lanes = ["save", "export"].map(|name| {
            let (sender, tasks) = channel::<Task>();
            let (store, done, wake) = (store.clone(), done_tx.clone(), wake.clone());
            let (denoiser, merged) = (denoiser.clone(), merged.clone());
            let work = move || {
                let progress = |done: usize, all: usize| {
                    merged.store(done * 100 / all.max(1), Ordering::Relaxed);
                    wake();
                };
                for task in tasks {
                    if let Some(result) = run(&store, &denoiser, task, &progress) {
                        let _ = done.send(result);
                        wake();
                    }
                }
            };
            threads.push(std::thread::Builder::new().name(name.into()).spawn(work).expect("start thread"));
            sender
        });
        Self { lanes: Some(lanes), done, merged, threads }
    }

    pub fn send(&self, task: Task) {
        if let Some([save, export]) = &self.lanes {
            let lane = if matches!(task, Task::Export { .. } | Task::Merge(..)) { export } else { save };
            let _ = lane.send(task);
        }
    }

    /// Reports once all sidecars so far have been written.
    pub fn finished(&self) -> Receiver<()> {
        let (sender, receiver) = channel();
        self.send(Task::Report(sender));
        receiver
    }

    pub fn poll(&self) -> Option<Done> {
        self.done.try_recv().ok()
    }
}

impl Drop for Saver {
    fn drop(&mut self) {
        self.lanes = None;
        for thread in self.threads.drain(..) {
            let _ = thread.join();
        }
    }
}

/// One broken photo must not end the work on all others.
fn guarded<T>(work: impl FnOnce() -> Result<T, String>) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(work))
        .unwrap_or_else(|_| Err(rd_i18n::tr("Internal error, a report has been saved").into()))
}

type Steps<'a> = &'a dyn Fn(usize, usize);

fn merge(store: &Store, photos: &[PathBuf], kind: Merge, progress: Steps) -> Result<PathBuf, String> {
    progress(0, 1);
    let (target, edit) = match kind {
        Merge::Hdr => merge_hdr(photos)?,
        Merge::Panorama(projection) => {
            let target = panorama::target(photos.first().ok_or("")?);
            let edit = panorama::join(photos, &target, projection).map_err(|e| e.to_string())?;
            (target, edit)
        }
        Merge::Focus => {
            let infos = photos.iter().map(|p| rd_raw::load_info(p)).collect::<Result<Vec<_>, _>>();
            let first = focus::order(photos, &infos.map_err(|e| e.to_string())?)[0];
            let target = focus::target(&photos[first]);
            focus::stack(photos, &target, progress).map_err(|e| e.to_string())?;
            (target, EditState::default())
        }
    };
    let record = Record { edit, ..Default::default() };
    store.save(&target, &record).map_err(|e| e.to_string())?;
    Ok(target)
}

fn merge_hdr(photos: &[PathBuf]) -> Result<(PathBuf, EditState), String> {
    // The one that decides the position gives the name.
    let infos = photos.iter().map(|p| rd_raw::load_info(p)).collect::<Result<Vec<_>, _>>();
    let first = hdr::order(&infos.map_err(|e| e.to_string())?).map_err(|e| e.to_string())?[0].0;
    let target = hdr::target(&photos[first]);
    hdr::merge(photos, &target).map_err(|e| e.to_string())?;
    Ok((target, hdr::look()))
}

fn run(store: &Store, denoiser: &Denoiser, task: Task, progress: Steps) -> Option<Done> {
    Some(match task {
        Task::Report(sender) => {
            let _ = sender.send(());
            return None;
        }
        Task::Save { photo, record } => {
            let result = store.save(&photo, &record).map_err(|e| e.to_string());
            Done::Saved { photo, record, result }
        }
        Task::Merge(photos, kind) => Done::Merged(guarded(|| merge(store, &photos, kind, progress))),
        Task::Export { photo, record, options, folder, engine, cancel } => {
            let work = || {
                if cancel.load(Ordering::Relaxed) {
                    return Ok(None);
                }
                std::fs::create_dir_all(&folder).map_err(|e| format!("{}: {e}", folder.display()))?;
                let target = free_path(&folder, &photo, options.format);
                if options.format == Format::Dng {
                    export_dng(&photo, &target).map_err(|e| e.to_string())?;
                    store.save(&target, &record).map_err(|e| e.to_string())?;
                    return Ok(Some(target));
                }
                let mut image = rd_raw::load(&photo).map_err(|e| e.to_string())?;
                denoiser.apply(&mut image, &photo, record.edit.noise.ai)?;
                let credits = options.credits.for_photo(&photo, image.info.taken.as_deref());
                let options = Options { credits, ..*options };
                export(&engine, &image, &record.edit, &options, &target, false).map_err(|e| e.to_string())?;
                Ok(Some(target))
            };
            let name = photo.display();
            Done::Exported(guarded(work).map_err(|e: String| format!("{name}: {e}")))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::worker::support;

    #[test]
    fn dng_export_keeps_the_edit_and_other_files() {
        let dir = tempfile::tempdir().unwrap();
        let photo = dir.path().join("a.dng");
        std::fs::write(&photo, support::dng(64, 48, 1, |_, _| [0.2; 3])).unwrap();
        let picture = dir.path().join("b.jpg");
        image::RgbImage::new(8, 8).save(&picture).unwrap();
        let mut record = Record { rating: 4, ..Default::default() };
        record.edit.exposure = 1.5;
        let store = Store::new(None);
        let export = |photo: &PathBuf| {
            let task = Task::Export {
                photo: photo.clone(),
                record: Box::new(record.clone()),
                options: Options::new(Format::Dng).into(),
                folder: dir.path().join("out"),
                engine: Engine::cpu(),
                cancel: Arc::default(),
            };
            let Some(Done::Exported(result)) = run(&store, &Denoiser::default(), task, &|_, _| ()) else {
                panic!("no answer")
            };
            result
        };
        assert_eq!(export(&photo).unwrap(), Some(dir.path().join("out/a.dng")));
        let second = export(&photo).unwrap().unwrap();
        assert_eq!(second, dir.path().join("out/a-2.dng"));
        assert_eq!(store.load(&second).unwrap(), Some(record.clone()));
        assert!(export(&picture).is_err());
        assert_eq!(std::fs::read_dir(dir.path().join("out")).unwrap().count(), 4, "no leftovers");
    }
}

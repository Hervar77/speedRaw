//! The catalog in the background. The interface asks and receives answers later, it never touches
//! database or drives itself.

use rd_i18n::tr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rd_catalog::import::{self, Job, Progress};
use rd_catalog::lightroom::{self, Plan};
use rd_catalog::sync::{self, Change};
use rd_catalog::{Album, Catalog, FolderInfo, Rule, Scope, Version};
use rd_library::folder_name;
use rd_sidecar::{Record, Store, stamp};

use crate::folder::{Folder, Origin};

pub enum Ask {
    Overview,
    Load(Scope),
    /// A sidecar was saved, `beside` means: next to the photo.
    Saved {
        photo: PathBuf,
        record: Box<Record>,
        beside: bool,
    },
    CreateAlbum {
        name: String,
        photos: Vec<i64>,
    },
    /// An album that fills itself.
    CreateFilling {
        name: String,
        rule: Rule,
    },
    SetRule {
        album: i64,
        rule: Rule,
    },
    RenameAlbum {
        album: i64,
        name: String,
    },
    DeleteAlbum(i64),
    AddToAlbum {
        album: i64,
        photos: Vec<i64>,
    },
    RemoveFromAlbum {
        album: i64,
        photos: Vec<i64>,
    },
    Remove(Vec<i64>),
    RemoveFolder(i64),
    /// Photos of a folder whose files are gone.
    RemoveMissing(i64),
    Relocate {
        from: PathBuf,
        to: PathBuf,
    },
    Versions(i64),
    Import(Job),
    ImportLightroom(Plan),
    /// A photo the program has created.
    Add(PathBuf),
    /// Reconcile with the files on disk.
    Sync,
}

#[derive(Default, Clone)]
pub struct Overview {
    pub total: usize,
    /// Folder and whether it is reachable right now.
    pub folders: Vec<(FolderInfo, bool)>,
    pub albums: Vec<Album>,
    pub keywords: Vec<String>,
}

pub enum Answer {
    Overview(Overview),
    Loaded {
        scope: Scope,
        folder: Box<Folder>,
        records: Vec<Record>,
    },
    /// The change is stored in the catalog.
    Stored {
        photo: PathBuf,
        record: Box<Record>,
    },
    /// Contents changed, reload the shown lists.
    Changed,
    /// State of individual photos after a sync.
    Records(Vec<(i64, Record)>),
    Synced {
        conflicts: usize,
    },
    Importing(Progress),
    Imported(Result<Progress, String>),
    Versions {
        photo: i64,
        versions: Vec<Version>,
    },
    Failed(String),
}

struct Shared {
    catalog: Mutex<Catalog>,
    store: Store,
    answers: Sender<Answer>,
    wake: Box<dyn Fn() + Send + Sync>,
    /// Cancel the import.
    cancel: AtomicBool,
    /// The program is quitting.
    stop: AtomicBool,
    /// Waiting imports. The sync makes room for them.
    imports: AtomicUsize,
    /// A sync is already scheduled.
    sync_queued: AtomicBool,
}

impl Shared {
    fn catalog(&self) -> MutexGuard<'_, Catalog> {
        self.catalog.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn answer(&self, answer: Answer) {
        let _ = self.answers.send(answer);
        (self.wake)();
    }
}

pub struct Library {
    asks: Option<Sender<Ask>>,
    answers: Receiver<Answer>,
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}

impl Library {
    /// `path` is `None` for a catalog that only lives in memory.
    pub fn open(
        path: Option<&Path>,
        store: Store,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self, String> {
        let catalog = match path {
            Some(path) => Catalog::open(path),
            None => Catalog::in_memory(),
        };
        let (answers_tx, answers) = channel();
        let shared = Arc::new(Shared {
            catalog: Mutex::new(catalog.map_err(|e| e.to_string())?),
            store,
            answers: answers_tx,
            wake: Box::new(wake),
            cancel: AtomicBool::new(false),
            stop: AtomicBool::new(false),
            imports: AtomicUsize::new(0),
            sync_queued: AtomicBool::new(false),
        });
        let (asks, receiver) = channel();
        let worker = shared.clone();
        let thread = std::thread::Builder::new()
            .name("katalog".into())
            .spawn(move || run(&worker, &receiver))
            .map_err(|e| e.to_string())?;
        Ok(Self { asks: Some(asks), answers, shared, thread: Some(thread) })
    }

    pub fn ask(&self, ask: Ask) {
        if let Some(asks) = &self.asks {
            let _ = asks.send(ask);
        }
    }

    pub fn poll(&self) -> Option<Answer> {
        self.answers.try_recv().ok()
    }

    pub fn cancel_import(&self) {
        self.shared.cancel.store(true, Ordering::Relaxed);
    }
}

impl Drop for Library {
    /// Waits until everything started is stored in the database.
    fn drop(&mut self) {
        self.cancel_import();
        self.shared.stop.store(true, Ordering::Relaxed);
        self.asks = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn run(shared: &Arc<Shared>, asks: &Receiver<Ask>) {
    // Long jobs run one after another in their own thread, so that ratings and albums take effect
    // immediately.
    let (long, jobs) = channel();
    let worker = shared.clone();
    let thread = std::thread::spawn(move || {
        while let Ok(job) = jobs.recv() {
            match job {
                Some(job) => {
                    import(&worker, &job);
                    worker.imports.fetch_sub(1, Ordering::AcqRel);
                }
                None => {
                    worker.sync_queued.store(false, Ordering::Release);
                    // Interrupted: start over after the waiting imports.
                    while !sync(&worker) {
                        while worker.imports.load(Ordering::Acquire) > 0 {
                            let Ok(next) = jobs.recv() else { return };
                            match next {
                                Some(job) => {
                                    import(&worker, &job);
                                    worker.imports.fetch_sub(1, Ordering::AcqRel);
                                }
                                // The sync is about to start over anyway.
                                None => worker.sync_queued.store(false, Ordering::Release),
                            }
                        }
                    }
                }
            }
        }
    });
    while let Ok(ask) = asks.recv() {
        match ask {
            Ask::Import(job) => {
                shared.imports.fetch_add(1, Ordering::AcqRel);
                let _ = long.send(Some(Long::Photos(job)));
            }
            Ask::ImportLightroom(plan) => {
                shared.imports.fetch_add(1, Ordering::AcqRel);
                let _ = long.send(Some(Long::Lightroom(plan)));
            }
            Ask::Sync => {
                if !shared.sync_queued.swap(true, Ordering::AcqRel) {
                    let _ = long.send(None);
                }
            }
            ask => {
                if let Err(e) = handle(shared, ask) {
                    shared.answer(Answer::Failed(e.to_string()));
                }
            }
        }
    }
    drop(long);
    let _ = thread.join();
}

fn handle(shared: &Shared, ask: Ask) -> rd_catalog::Result<()> {
    let mut catalog = shared.catalog();
    match ask {
        Ask::Add(path) => {
            // Reading may take long, the database stays available meanwhile.
            drop(catalog);
            match import::single(&path, &shared.store) {
                Ok(photo) => _ = shared.catalog().insert(&[photo])?,
                Err(e) => shared.answer(Answer::Failed(e)),
            }
        }
        Ask::Overview => {
            let (total, folders) = (catalog.count()?, catalog.folders()?);
            let (albums, keywords) = (catalog.albums()?, catalog.keywords()?);
            // Network drives may hang here, the database stays available meanwhile.
            drop(catalog);
            let folders = folders.into_iter().map(|f| (f.path.is_dir(), f)).map(|(ok, f)| (f, ok)).collect();
            shared.answer(Answer::Overview(Overview { total, folders, albums, keywords }));
            return Ok(());
        }
        Ask::Load(scope) => {
            let mut rule = None;
            let title = match scope {
                Scope::All => tr("All photos").to_owned(),
                Scope::Folder(id) => {
                    let folder = catalog.folders()?.into_iter().find(|f| f.id == id);
                    folder.map(|f| folder_name(&f.path)).unwrap_or_default()
                }
                Scope::Album(id) => {
                    let album = catalog.albums()?.into_iter().find(|a| a.id == id);
                    rule = album.as_ref().and_then(|a| a.rule.clone());
                    album.map(|a| a.name).unwrap_or_default()
                }
            };
            let rows = catalog.photos(scope)?;
            let (mut folder, records) = Folder::from_catalog(title, Origin::Catalog(scope), rows);
            folder.rule = rule;
            shared.answer(Answer::Loaded { scope, folder: Box::new(folder), records });
            // Only now, otherwise news from a sync could arrive before this older state and get lost.
            drop(catalog);
            return Ok(());
        }
        Ask::Saved { photo, record, beside } => {
            let stamp = stamp(&photo);
            catalog.saved(&photo, &record, stamp.as_deref(), beside)?;
            shared.answer(Answer::Stored { photo, record });
            return Ok(());
        }
        Ask::Versions(photo) => {
            let versions = catalog.versions(photo)?;
            shared.answer(Answer::Versions { photo, versions });
            return Ok(());
        }
        Ask::CreateAlbum { name, photos } => {
            let album = catalog.create_album(&name)?;
            catalog.add_to_album(album, &photos)?;
        }
        Ask::CreateFilling { name, rule } => _ = catalog.create_filling_album(&name, &rule)?,
        Ask::SetRule { album, rule } => catalog.set_rule(album, &rule)?,
        Ask::RenameAlbum { album, name } => catalog.rename_album(album, &name)?,
        Ask::DeleteAlbum(album) => catalog.delete_album(album)?,
        Ask::AddToAlbum { album, photos } => catalog.add_to_album(album, &photos)?,
        Ask::RemoveFromAlbum { album, photos } => catalog.remove_from_album(album, &photos)?,
        Ask::Remove(photos) => catalog.remove(&photos)?,
        Ask::RemoveFolder(folder) => catalog.remove_folder(folder)?,
        Ask::RemoveMissing(id) => {
            let Some(info) = catalog.folders()?.into_iter().find(|f| f.id == id) else { return Ok(()) };
            let state = catalog.expected()?.into_iter().find(|f| f.path == info.path);
            drop(catalog);
            // Look again, the files may be back since the last sync.
            let Some(missing) = state.as_ref().and_then(sync::missing) else {
                let name = info.path.display();
                shared.answer(Answer::Failed(tr!("{name} is not reachable, nothing was removed", name)));
                return Ok(());
            };
            shared.catalog().remove(&missing)?;
        }
        Ask::Relocate { from, to } => {
            catalog.relocate(&from, &to)?;
        }
        Ask::Import(_) | Ask::ImportLightroom(_) | Ask::Sync => {}
    }
    shared.answer(Answer::Changed);
    Ok(())
}

/// Imports run one after another.
enum Long {
    Photos(Job),
    Lightroom(Plan),
}

fn import(shared: &Shared, job: &Long) {
    shared.cancel.store(shared.stop.load(Ordering::Relaxed), Ordering::Relaxed);
    let result = match job {
        Long::Photos(job) => import_photos(shared, job),
        Long::Lightroom(plan) => import_lightroom(shared, plan),
    };
    shared.answer(Answer::Imported(result));
    shared.answer(Answer::Changed);
}

fn import_lightroom(shared: &Shared, plan: &Plan) -> Result<Progress, String> {
    let last = Mutex::new(Instant::now());
    let emit = |progress: &Progress| {
        let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
        if progress.done == 0 || last.elapsed() > Duration::from_millis(100) {
            *last = Instant::now();
            shared.answer(Answer::Importing(progress.clone()));
        }
    };
    let access = |work: &mut dyn FnMut(&mut Catalog) -> rd_catalog::Result<()>| work(&mut shared.catalog());
    lightroom::run(plan, &shared.store, &shared.cancel, &access, &emit).map_err(|e| e.to_string())
}

fn import_photos(shared: &Shared, job: &Job) -> Result<Progress, String> {
    {
        let known = shared.catalog().known().map_err(|e| e.to_string())?;
        let failure = Mutex::new(None);
        let last = Mutex::new(Instant::now());
        let emit = |photos: Vec<import::NewPhoto>, progress: &Progress| {
            if !photos.is_empty()
                && let Err(e) = shared.catalog().insert(&photos)
            {
                *failure.lock().unwrap_or_else(PoisonError::into_inner) = Some(e.to_string());
                shared.cancel.store(true, Ordering::Relaxed);
            }
            let mut last = last.lock().unwrap_or_else(PoisonError::into_inner);
            if progress.done == 0 || last.elapsed() > Duration::from_millis(100) {
                *last = Instant::now();
                shared.answer(Answer::Importing(progress.clone()));
            }
        };
        let progress = import::run(job, known, &shared.store, &shared.cancel, &emit)
            .map_err(|e| format!("{}: {e}", job.source.display()))?;
        match failure.into_inner().unwrap_or_else(PoisonError::into_inner) {
            Some(error) => Err(error),
            None => Ok(progress),
        }
    }
}

/// `false` if an import came in between and the rest is still missing.
fn sync(shared: &Shared) -> bool {
    let folders = match shared.catalog().expected() {
        Ok(folders) => folders,
        Err(e) => {
            shared.answer(Answer::Failed(e.to_string()));
            return true;
        }
    };
    let mut conflicts = 0;
    let mut structure = false;
    for folder in folders {
        if shared.stop.load(Ordering::Relaxed) {
            return true;
        }
        if shared.imports.load(Ordering::Acquire) > 0 {
            return false;
        }
        let current = |id| shared.catalog().record(id).ok().flatten();
        let Some(mut changes) = sync::check(&folder, &shared.store, &current) else { continue };
        // Whatever changed again since it was read is handled next time.
        let mut catalog = shared.catalog();
        changes.retain(|(id, change)| match change {
            Change::Record { stamp: read, .. } => folder
                .photos
                .iter()
                .find(|p| p.id == *id)
                .is_some_and(|p| stamp(&folder.path.join(&p.name)) == *read),
            _ => true,
        });
        if changes.is_empty() {
            continue;
        }
        if let Err(e) = catalog.apply(&changes) {
            shared.answer(Answer::Failed(e.to_string()));
            return true;
        }
        drop(catalog);
        let mut records = Vec::new();
        for (id, change) in changes {
            match change {
                Change::Record { record, replaced, .. } => {
                    conflicts += usize::from(replaced.is_some());
                    records.push((id, *record));
                }
                _ => structure = true,
            }
        }
        if !records.is_empty() {
            shared.answer(Answer::Records(records));
        }
    }
    if structure {
        shared.answer(Answer::Changed);
    }
    shared.answer(Answer::Synced { conflicts });
    true
}

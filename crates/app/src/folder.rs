//! Reads folders in the background, because network drives can take long.

use lrc_i18n::tr;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use lrc_catalog::{Row, Scope};
use lrc_core::PhotoInfo;
use lrc_library::{FolderSource, PhotoEntry, PhotoSource, Surroundings, compare_names, folder_name};
use lrc_sidecar::{Record, Store};

/// Where the shown photos come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Origin {
    /// Directly from a folder.
    Folder,
    Catalog(Scope),
}

/// The open list of photos. All lists in it have one entry per photo.
pub struct Folder {
    pub origin: Origin,
    /// Empty for photos from the catalog.
    pub path: PathBuf,
    pub title: String,
    pub photos: Vec<PhotoEntry>,
    pub around: Surroundings,
    /// Photo to open if the user picked a file.
    pub open: Option<usize>,
    /// Text for the search, in lower case.
    pub search: Vec<String>,
    /// Position in the order by date and by name.
    pub date_rank: Vec<u32>,
    pub name_rank: Vec<u32>,
    /// Only for photos from the catalog.
    pub ids: Vec<i64>,
    pub infos: Vec<PhotoInfo>,
    pub missing: Vec<bool>,
}

impl Folder {
    pub fn new(title: String, photos: Vec<PhotoEntry>) -> Self {
        let infos = Vec::new();
        Self::build(Origin::Folder, title, photos, infos)
    }

    pub fn from_catalog(title: String, origin: Origin, rows: Vec<Row>) -> (Self, Vec<Record>) {
        let (mut photos, mut infos, mut records) = (Vec::new(), Vec::new(), Vec::new());
        let (mut ids, mut missing) = (Vec::new(), Vec::new());
        for row in rows {
            photos.push(row.photo);
            infos.push(row.info);
            records.push(row.record);
            ids.push(row.id);
            missing.push(row.missing);
        }
        (Self { ids, missing, ..Self::build(origin, title, photos, infos) }, records)
    }

    fn build(origin: Origin, title: String, photos: Vec<PhotoEntry>, infos: Vec<PhotoInfo>) -> Self {
        let search = photos
            .iter()
            .enumerate()
            .map(|(i, p)| {
                let folder = p.path.parent().map(folder_name).unwrap_or_default();
                let mut text = format!("{} {folder}", p.name);
                if let Some(info) = infos.get(i) {
                    let lens = info.lens.as_deref().unwrap_or("");
                    // "2024:03:09" should also be found as "2024-03-09".
                    let taken = info.taken.as_deref().unwrap_or("").get(..10).unwrap_or("").replace(':', "-");
                    text.push_str(&format!(" {} {} {lens} {taken}", info.make, info.model));
                }
                text.to_lowercase()
            })
            .collect();
        let rank = |mut order: Vec<u32>, compare: &dyn Fn(usize, usize) -> std::cmp::Ordering| {
            order.sort_by(|a, b| compare(*a as usize, *b as usize));
            let mut rank = vec![0; order.len()];
            order.iter().enumerate().for_each(|(place, i)| rank[*i as usize] = place as u32);
            rank
        };
        let all: Vec<u32> = (0..photos.len() as u32).collect();
        let names = |a: usize, b: usize| compare_names(&photos[a].name, &photos[b].name).then(a.cmp(&b));
        let name_rank = rank(all.clone(), &names);
        // The catalog already delivers them sorted by capture time.
        let date_rank = match origin {
            Origin::Catalog(_) => all,
            Origin::Folder => {
                rank(all, &|a, b| photos[a].modified.cmp(&photos[b].modified).then(names(a, b)))
            }
        };
        Self {
            origin,
            path: PathBuf::new(),
            title,
            photos,
            around: Surroundings::default(),
            open: None,
            search,
            date_rank,
            name_rank,
            ids: Vec::new(),
            infos,
            missing: Vec::new(),
        }
    }
}

pub enum Message {
    Folder(Result<Box<Folder>, String>),
    /// Stored data about photos of this folder, `None` if there is none.
    Records(Vec<(usize, RecordResult)>),
}

pub type RecordResult = Result<Option<Record>, String>;

pub struct FolderLoader {
    token: u64,
    store: Store,
    sender: Sender<(u64, Message)>,
    receiver: Receiver<(u64, Message)>,
}

impl FolderLoader {
    pub fn new(store: Store) -> Self {
        let (sender, receiver) = channel();
        Self { token: 0, store, sender, receiver }
    }

    /// `path` is a folder or a photo inside it. Earlier requests become obsolete. Starts only once
    /// `after` reports.
    pub fn load(&mut self, path: PathBuf, after: Receiver<()>, wake: impl Fn() + Send + Sync + 'static) {
        self.token += 1;
        let (token, sender, store) = (self.token, self.sender.clone(), self.store.clone());
        std::thread::spawn(move || {
            let _ = after.recv();
            let folder = read(path);
            let photos = folder.as_ref().map(|f| f.photos.clone()).unwrap_or_default();
            let _ = sender.send((token, Message::Folder(folder.map(Box::new))));
            wake();
            read_records(&store, &photos, &|records| {
                let _ = sender.send((token, Message::Records(records)));
                wake();
            });
        });
    }

    pub fn poll(&self) -> Option<Message> {
        self.receiver.try_iter().find(|(token, _)| *token == self.token).map(|(_, message)| message)
    }
}

/// Reads with several threads, because latency dominates on network drives.
fn read_records(store: &Store, photos: &[PhotoEntry], emit: &(dyn Fn(Vec<(usize, RecordResult)>) + Sync)) {
    let next = AtomicUsize::new(0);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                let mut batch = Vec::new();
                loop {
                    let index = next.fetch_add(1, Ordering::Relaxed);
                    let Some(photo) = photos.get(index) else { break };
                    batch.push((index, read_record(store, photo)));
                    if batch.len() >= 64 {
                        emit(std::mem::take(&mut batch));
                    }
                }
                if !batch.is_empty() {
                    emit(batch);
                }
            });
        }
    });
}

pub fn read_record(store: &Store, photo: &PhotoEntry) -> RecordResult {
    if !photo.has_sidecar && !store.has_fallback(&photo.path) {
        return Ok(None);
    }
    store.load(&photo.path).map_err(|e| e.to_string())
}

fn read(path: PathBuf) -> Result<Folder, String> {
    // Absolute, so that parent folders are found for "." as well.
    let path = std::path::absolute(&path).unwrap_or(path);
    let error = |e: std::io::Error| format!("{}: {e}", path.display());
    let file = !std::fs::metadata(&path).map_err(error)?.is_dir();
    let folder = if file { path.parent().map(PathBuf::from).unwrap_or_default() } else { path.clone() };
    let source = FolderSource::new(&folder);
    let photos = source.photos().map_err(error)?;
    let open = photos.iter().position(|p| p.path == path);
    if file && open.is_none() {
        return Err(tr!("{}: This file format is not supported", path.display()));
    }
    let around = Surroundings::of(&folder);
    Ok(Folder { path: folder, around, open, ..Folder::new(source.title(), photos) })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_opens_its_folder() {
        let dir = std::env::temp_dir().join(format!("lrc-folder-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a.jpg", "b.arw", "c.txt"] {
            std::fs::write(dir.join(name), b"x").unwrap();
        }
        let folder = read(dir.join("b.arw")).unwrap();
        assert_eq!((folder.path.as_path(), folder.open, folder.photos.len()), (dir.as_path(), Some(1), 2));
        assert_eq!(read(dir.clone()).unwrap().open, None);
        assert!(read(dir.join("c.txt")).is_err());
        assert!(read(dir.join("missing")).is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}

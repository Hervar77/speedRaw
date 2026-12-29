//! Reconciles the catalog with the files. The sidecar wins. If catalog and sidecar changed
//! independently, the state of the catalog is kept as an earlier version.

use std::collections::HashMap;
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use lrc_library::{FolderSource, PhotoEntry, PhotoSource};
use lrc_sidecar::{Place, Record, Store, stamp};

/// What the catalog knows about a photo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Expected {
    pub id: i64,
    pub name: String,
    pub size: u64,
    pub modified: Option<i64>,
    pub stamp: Option<String>,
    pub pending: bool,
    pub missing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderState {
    pub path: PathBuf,
    pub photos: Vec<Expected>,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Missing(bool),
    /// The photo file itself was replaced.
    File {
        size: u64,
        modified: Option<i64>,
    },
    /// New state. `replaced` is a state of the catalog that would otherwise be lost.
    Record {
        record: Box<Record>,
        stamp: Option<String>,
        replaced: Option<Box<Record>>,
    },
}

/// Photos on the disk by name. `None` if the folder is not reachable.
fn files(folder: &FolderState) -> Option<HashMap<String, PhotoEntry>> {
    let files: HashMap<String, PhotoEntry> =
        FolderSource::new(&folder.path).photos().ok()?.into_iter().map(|p| (p.name.clone(), p)).collect();
    if files.is_empty() && !folder.photos.is_empty() && std::fs::read_dir(&folder.path).ok()?.next().is_none()
    {
        // A completely empty folder is usually a drive that is not mounted right now.
        return None;
    }
    Some(files)
}

/// Photos whose files are gone at this moment. `None` if the folder is not reachable.
pub fn missing(folder: &FolderState) -> Option<Vec<i64>> {
    let files = files(folder)?;
    Some(folder.photos.iter().filter(|p| !files.contains_key(&p.name)).map(|p| p.id).collect())
}

/// Checks a folder. `None` if it is not reachable, then everything stays as it is. `current`
/// delivers the catalog's state of a photo.
pub fn check(
    folder: &FolderState,
    store: &Store,
    current: &dyn Fn(i64) -> Option<Record>,
) -> Option<Vec<(i64, Change)>> {
    let files = files(folder)?;
    let mut changes = Vec::new();
    for photo in &folder.photos {
        let Some(file) = files.get(&photo.name) else {
            if !photo.missing {
                changes.push((photo.id, Change::Missing(true)));
            }
            continue;
        };
        let modified =
            file.modified.and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_nanos() as i64);
        if file.size != photo.size || modified != photo.modified {
            changes.push((photo.id, Change::File { size: file.size, modified }));
        } else if photo.missing {
            changes.push((photo.id, Change::Missing(false)));
        }
        if let Some(change) = record(photo, file, store, current) {
            changes.push((photo.id, change));
        }
    }
    Some(changes)
}

fn record(
    photo: &Expected,
    file: &PhotoEntry,
    store: &Store,
    current: &dyn Fn(i64) -> Option<Record>,
) -> Option<Change> {
    let found = stamp(&file.path);
    let unchanged = found == photo.stamp;
    if !photo.pending {
        // A vanished sidecar does not mean "reset", the catalog keeps its state.
        if unchanged || found.is_none() {
            return None;
        }
        let record = store.load_beside(&file.path).ok()?;
        return Some(Change::Record { record: Box::new(record), stamp: found, replaced: None });
    }

    let ours = current(photo.id)?;
    if unchanged || found.is_none() {
        // Only the catalog has news: catch up on what did not work before.
        return match store.save(&file.path, &ours) {
            Ok(Place::Beside | Place::Nowhere) => {
                Some(Change::Record { record: Box::new(ours), stamp: stamp(&file.path), replaced: None })
            }
            _ => None,
        };
    }
    let theirs = store.load_beside(&file.path).ok()?;
    // Otherwise the fallback file would take precedence again later.
    store.discard_fallback(&file.path);
    let replaced = (theirs != ours).then(|| Box::new(ours));
    Some(Change::Record { record: Box::new(theirs), stamp: found, replaced })
}

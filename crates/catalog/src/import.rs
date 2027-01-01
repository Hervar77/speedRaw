//! Adds photos to the catalog, in place or as a verified copy from a card.

use rd_i18n::tr;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use rd_core::PhotoInfo;
use rd_library::{FolderSource, PhotoEntry, PhotoSource, folder_name, subfolders};
use rd_sidecar::{Record, Store, beside, copy_companions, stamp};

pub type Hash = [u8; 32];

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Job {
    pub source: PathBuf,
    pub recursive: bool,
    /// `None`: photos stay where they are.
    pub copy: Option<CopyTo>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CopyTo {
    pub folder: PathBuf,
    /// Subfolders `YYYY/YYYY-MM-DD` by capture date.
    pub by_date: bool,
    /// Convert raw photos to DNG. The originals on the card stay as they are.
    pub to_dng: bool,
}

/// What is already in the catalog.
#[derive(Debug, Default)]
pub struct Known {
    pub paths: HashSet<PathBuf>,
    pub hashes: HashMap<Hash, PathBuf>,
}

/// A photo to be added.
#[derive(Debug, Clone)]
pub struct NewPhoto {
    pub photo: PhotoEntry,
    pub hash: Hash,
    pub info: PhotoInfo,
    pub record: Record,
    pub stamp: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Progress {
    pub total: usize,
    pub done: usize,
    /// Already in the catalog or a duplicate.
    pub duplicates: usize,
    /// File and reason.
    pub failed: Vec<(PathBuf, String)>,
}

/// Runs with several threads. `emit` receives finished photos in small groups and the progress.
pub fn run(
    job: &Job,
    known: Known,
    store: &Store,
    cancel: &AtomicBool,
    emit: &(dyn Fn(Vec<NewPhoto>, &Progress) + Sync),
) -> io::Result<Progress> {
    let photos = collect(job, cancel)?;
    let progress = Mutex::new(Progress { total: photos.len(), ..Default::default() });
    // The same photo may occur only once within an import as well.
    let hashes = Mutex::new(known.hashes.into_keys().collect::<HashSet<Hash>>());
    let next = AtomicUsize::new(0);
    let locked = |progress: &Mutex<Progress>| progress.lock().unwrap_or_else(|e| e.into_inner()).clone();
    emit(Vec::new(), &locked(&progress));

    // When copying, parallel access rather slows cards down.
    let threads = if job.copy.is_some() { 2 } else { 8 };
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| {
                let mut batch = Vec::new();
                while let Some(photo) = photos.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let result = match known.paths.contains(&photo.path) {
                        true => Ok(None),
                        false => import(photo, job, store, &hashes),
                    };
                    {
                        let mut progress = progress.lock().unwrap_or_else(|e| e.into_inner());
                        progress.done += 1;
                        match result {
                            Ok(Some(new)) => batch.push(new),
                            Ok(None) => progress.duplicates += 1,
                            Err(e) => progress.failed.push((photo.path.clone(), e)),
                        }
                    }
                    if batch.len() >= 32 {
                        emit(std::mem::take(&mut batch), &locked(&progress));
                    }
                }
                emit(batch, &locked(&progress));
            });
        }
    });
    Ok(locked(&progress))
}

/// A single photo that stays where it is, for example one the program has just created.
pub fn single(path: &Path, store: &Store) -> Result<NewPhoto, String> {
    let folder = path.parent().unwrap_or(Path::new("."));
    let photos = FolderSource::new(folder).photos().map_err(|e| e.to_string())?;
    let photo = photos.iter().find(|p| p.path == path).ok_or_else(|| tr("File missing").to_owned())?;
    known_photo(photo, store)
}

/// A photo that stays where it is and was already found.
pub(crate) fn known_photo(photo: &PhotoEntry, store: &Store) -> Result<NewPhoto, String> {
    let job = Job { source: PathBuf::new(), recursive: false, copy: None };
    import(photo, &job, store, &Mutex::default())?.ok_or_else(|| tr("File missing").to_owned())
}

fn collect(job: &Job, cancel: &AtomicBool) -> io::Result<Vec<PhotoEntry>> {
    let mut photos = FolderSource::new(&job.source).photos()?;
    let mut folders = if job.recursive { subfolders(&job.source) } else { Vec::new() };
    while let Some(folder) = folders.pop() {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        // A locked subfolder should not prevent the whole import.
        photos.extend(FolderSource::new(&folder).photos().unwrap_or_default());
        // Links could lead in circles.
        folders.extend(subfolders(&folder).into_iter().filter(|f| !f.is_symlink()));
    }
    Ok(photos)
}

/// `Ok(None)`: duplicate.
fn import(
    photo: &PhotoEntry,
    job: &Job,
    store: &Store,
    hashes: &Mutex<HashSet<Hash>>,
) -> Result<Option<NewPhoto>, String> {
    if photo.path.to_str().is_none() {
        return Err(tr("The file name contains invalid characters").into());
    }
    let hash = fingerprint(&photo.path).map_err(|e| e.to_string())?;
    // When copying, the content counts. In place, the same shot may deliberately lie in two
    // folders, so only the path counts.
    if job.copy.is_some() && !hashes.lock().unwrap_or_else(|e| e.into_inner()).insert(hash) {
        return Ok(None);
    }
    // The photo can be managed even without capture data.
    let info = rd_raw::load_info(&photo.path).unwrap_or_default();
    let photo = match &job.copy {
        None => photo.clone(),
        Some(target) => copy(photo, target, &info).map_err(|e| {
            // After an error, a second attempt must not count as a duplicate.
            hashes.lock().unwrap_or_else(|e| e.into_inner()).remove(&hash);
            e.to_string()
        })?,
    };
    // A broken sidecar does not prevent the import, it is left unchanged.
    let record = store.load(&photo.path).ok().flatten().unwrap_or_default();
    let stamp = stamp(&photo.path);
    Ok(Some(NewPhoto { photo, hash, info, record, stamp }))
}

/// Recognizes identical files without reading them completely: size, beginning and end. The
/// beginning contains capture time and preview and is therefore different for every shot.
pub fn fingerprint(path: &Path) -> io::Result<Hash> {
    const HEAD: u64 = 256 << 10;
    const TAIL: u64 = 64 << 10;
    let mut file = File::open(path)?;
    let size = file.metadata()?.len();
    let mut data = Vec::new();
    Read::by_ref(&mut file).take(HEAD).read_to_end(&mut data)?;
    if size > HEAD + TAIL {
        file.seek(SeekFrom::End(-(TAIL as i64)))?;
    }
    file.read_to_end(&mut data)?;
    let mut hash = blake3::Hasher::new();
    hash.update(&size.to_le_bytes());
    hash.update(&data);
    Ok(*hash.finalize().as_bytes())
}

/// Copies photo and sidecar and reads the copy back for verification. Never overwrites anything.
fn copy(photo: &PhotoEntry, target: &CopyTo, info: &PhotoInfo) -> io::Result<PhotoEntry> {
    let folder = match (target.by_date, info.taken.as_deref().and_then(date_folder)) {
        (true, Some(date)) => target.folder.join(date),
        (true, None) => target.folder.join(tr("No date")),
        (false, _) => target.folder.clone(),
    };
    std::fs::create_dir_all(&folder)?;

    let mut temp = tempfile::Builder::new().prefix(".import-").suffix(".tmp").tempfile_in(&folder)?;
    let convert = target.to_dng && rd_raw::is_raw(&photo.path);
    if convert {
        rd_raw::convert_to_dng(&photo.path, temp.path()).map_err(io::Error::other)?;
    } else {
        copy_verified(&photo.path, &mut temp)?;
    }
    if let Some(time) = photo.modified {
        // Fails on some network drives and is not important.
        let _ = temp.as_file().set_modified(time);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = temp.as_file().set_permissions(std::fs::Permissions::from_mode(0o644));
    }

    // Same name, different photo: append a number.
    let original = Path::new(&photo.name);
    let stem = original.file_stem().unwrap_or_default().to_string_lossy();
    let extension = original.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    let extension = if convert { ".dng".to_owned() } else { extension };
    let mut number = 1;
    let path = loop {
        let name =
            if number == 1 { format!("{stem}{extension}") } else { format!("{stem}-{number}{extension}") };
        let path = folder.join(name);
        match temp.persist_noclobber(&path) {
            Ok(_) => break path,
            Err(e) if e.error.kind() == io::ErrorKind::AlreadyExists => {
                temp = e.file;
                number += 1;
            }
            Err(e) => return Err(e.error),
        }
    };
    copy_companions(&photo.path, &path)?;
    let meta = std::fs::metadata(&path)?;
    Ok(PhotoEntry {
        name: folder_name(&path),
        size: meta.len(),
        modified: meta.modified().ok(),
        has_sidecar: beside(&path).exists(),
        path,
    })
}

fn copy_verified(from: &Path, temp: &mut tempfile::NamedTempFile) -> io::Result<()> {
    let mut source = File::open(from)?;
    let mut hash = blake3::Hasher::new();
    let mut buffer = vec![0; 1 << 20];
    loop {
        let n = source.read(&mut buffer)?;
        if n == 0 {
            break;
        }
        hash.update(&buffer[..n]);
        temp.write_all(&buffer[..n])?;
    }
    temp.as_file().sync_all()?;
    let mut check = blake3::Hasher::new();
    check.update_reader(File::open(temp.path())?)?;
    if check.finalize() != hash.finalize() {
        return Err(io::Error::other(tr("The copy does not match the original")));
    }
    Ok(())
}

/// "2024:03:09 14:21:07" to `2024/2024-03-09`.
fn date_folder(taken: &str) -> Option<PathBuf> {
    let date = taken.get(..10)?;
    let parts: Vec<&str> = date.split([':', '-']).collect();
    let digits = |s: &str, n: usize| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    match parts.as_slice() {
        [y, m, d] if digits(y, 4) && digits(m, 2) && digits(d, 2) && *y != "0000" => {
            Some(Path::new(y).join(format!("{y}-{m}-{d}")))
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn date_folders_are_safe() {
        assert_eq!(date_folder("2024:03:09 14:21:07"), Some("2024/2024-03-09".into()));
        for bad in ["", "0000:00:00 00:00:00", "../../etc/x", "2024:3:9 1:1:1", "äöü"] {
            assert_eq!(date_folder(bad), None, "{bad}");
        }
    }
}

//! Takes over what a catalog of Lightroom Classic knows about photos. It is only read, never changed,
//! and photos count only if they really are where the user says.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use rd_i18n::tr;
use rd_library::{FolderSource, PhotoEntry, PhotoSource};
use rd_sidecar::{Flag, Label, Place, Record, Store, stamp};
use rusqlite::{Connection, OpenFlags, Row};

use crate::import::{NewPhoto, Progress, known_photo};
use crate::{Catalog, Error, Result};

/// Folder the user has added in Lightroom, often a drive.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Root {
    pub id: i64,
    /// As Lightroom knows it, perhaps from another computer.
    pub path: String,
    pub photos: usize,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Summary {
    pub roots: Vec<Root>,
    pub photos: usize,
    pub rated: usize,
    /// Flags and color labels.
    pub marked: usize,
    pub edited: usize,
    /// Names of the collections that become albums.
    pub albums: Vec<String>,
}

/// Where the photos are now, for each [`Root`] that is to be taken over.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Plan {
    pub catalog: PathBuf,
    pub folders: Vec<(i64, PathBuf)>,
}

pub struct Lightroom {
    db: Connection,
    /// Older versions do not tell which photos were developed.
    edits: &'static str,
}

/// A photo of the catalog that was found.
struct Found {
    photo: PhotoEntry,
    image: i64,
    record: Record,
    /// Settings and EXIF orientation, only if it was developed.
    settings: Option<(String, Option<u16>)>,
}

const PHOTOS: &str = "FROM Adobe_images i JOIN AgLibraryFile f ON f.id_local = i.rootFile
     JOIN AgLibraryFolder o ON o.id_local = f.folder
     LEFT JOIN Adobe_imageDevelopSettings s ON s.image = i.id_local
     WHERE i.masterImage IS NULL AND i.fileFormat IS NOT 'VIDEO'";
const ALBUM: &str = "com.adobe.ag.library.collection";

/// EXIF number for the two corners the catalog notes. Mirrored ones are so rare that nobody has checked
/// them yet, for these the camera decides.
fn orientation(text: &str) -> Option<u16> {
    Some(match text {
        "AB" => 1,
        "BC" => 6,
        "CD" => 3,
        "DA" => 8,
        _ => return None,
    })
}

impl Lightroom {
    pub fn open(path: &Path) -> Result<Self> {
        // Changes that are not in the file yet would be missing.
        let beside = |ending: &str| {
            let mut name = path.as_os_str().to_owned();
            name.push(ending);
            std::fs::metadata(PathBuf::from(name)).is_ok_and(|m| ending == ".lock" || m.len() > 0)
        };
        if beside(".lock") || beside("-wal") || beside("-journal") {
            return Err(Error::Refused(tr("The catalog is in use. Please quit Lightroom first.").into()));
        }
        // "Immutable" leaves no traces next to the file either.
        let text = path
            .to_str()
            .ok_or_else(|| Error::Refused(tr("The file name contains invalid characters").into()))?;
        let text: String = text.replace('\\', "/").chars().fold(String::new(), |mut out, c| {
            match c {
                '%' | '?' | '#' | ' ' => out.push_str(&format!("%{:02X}", c as u32)),
                c => out.push(c),
            }
            out
        });
        let slash = if text.starts_with('/') { "" } else { "/" };
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI;
        let db = Connection::open_with_flags(format!("file:{slash}{text}?mode=ro&immutable=1"), flags)?;
        let has = |table: &str, column: &str| {
            let sql = "SELECT count(*) FROM pragma_table_info(?1) WHERE name = ?2";
            db.query_row(sql, [table, column], |r| r.get::<_, i64>(0)).is_ok_and(|n| n > 0)
        };
        if !has("AgLibraryFile", "baseName") || !has("Adobe_images", "rootFile") {
            return Err(Error::Refused(tr("This is not a catalog of Lightroom Classic").into()));
        }
        let table = "Adobe_imageDevelopSettings";
        let edits = match (has(table, "hasDevelopAdjustmentsEx"), has(table, "hasDevelopAdjustments")) {
            (true, _) => "coalesce(s.hasDevelopAdjustmentsEx, 0) > 0",
            (_, true) => "coalesce(s.hasDevelopAdjustments, 0) > 0",
            _ => "s.text IS NOT NULL",
        };
        Ok(Self { db, edits })
    }

    pub fn summary(&self) -> Result<Summary> {
        let count = |condition: &str| -> Result<usize> {
            let sql = format!("SELECT count(*) {PHOTOS} AND {condition}");
            Ok(self.db.query_row(&sql, [], |r| r.get::<_, i64>(0))? as usize)
        };
        let mut statement = self.db.prepare(&format!(
            "SELECT r.id_local, r.absolutePath, (SELECT count(*) {PHOTOS} AND o.rootFolder = r.id_local) AS photos
             FROM AgLibraryRootFolder r ORDER BY photos DESC"
        ))?;
        let roots = statement.query_map([], |r| {
            Ok(Root { id: r.get(0)?, path: r.get(1)?, photos: r.get::<_, i64>(2)? as usize })
        })?;
        let roots: Vec<Root> = roots.collect::<rusqlite::Result<_>>()?;
        let mut albums =
            self.db.prepare("SELECT name FROM AgLibraryCollection WHERE creationId = ?1 ORDER BY name")?;
        let albums = albums.query_map([ALBUM], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?;
        Ok(Summary {
            roots: roots.into_iter().filter(|r| r.photos > 0).collect(),
            photos: count("1")?,
            rated: count("i.rating > 0")?,
            marked: count("(i.pick <> 0 OR coalesce(i.colorLabels, '') <> '')")?,
            edited: count(self.edits)?,
            albums,
        })
    }

    /// How many photos of each root are in the folder given for it.
    pub fn count(&self, plan: &Plan) -> Result<Vec<(i64, usize)>> {
        plan.folders.iter().map(|(root, folder)| Ok((*root, self.find(*root, folder)?.len()))).collect()
    }

    /// Photos of a root that exist below this folder. It may also be a part of what the root was.
    fn find(&self, root: i64, folder: &Path) -> Result<Vec<Found>> {
        struct Entry {
            name: String,
            size: Option<u64>,
            image: i64,
            record: Record,
            settings: Option<(String, Option<u16>)>,
        }
        let mut statement = self.db.prepare(&format!(
            "SELECT o.pathFromRoot, f.baseName, f.extension, f.importHash, i.id_local, i.rating, i.pick,
                    i.colorLabels, i.orientation, CASE WHEN {} THEN s.text END {PHOTOS} AND o.rootFolder = ?1",
            self.edits
        ))?;
        let entry = |r: &Row| {
            let extension: Option<String> = r.get(2)?;
            let base: String = r.get(1)?;
            // "time:name:size"
            let hash: Option<String> = r.get(3)?;
            let pick = r.get::<_, Option<f64>>(6)?.unwrap_or(0.0);
            let turned: Option<String> = r.get(8)?;
            let settings: Option<String> = r.get(9)?;
            let record = Record {
                rating: r.get::<_, Option<f64>>(5)?.unwrap_or(0.0).clamp(0.0, 5.0) as u8,
                flag: if pick > 0.0 {
                    Flag::Pick
                } else if pick < 0.0 {
                    Flag::Reject
                } else {
                    Flag::None
                },
                label: Label::from_name(&r.get::<_, Option<String>>(7)?.unwrap_or_default()),
                ..Record::default()
            };
            Ok((
                r.get::<_, String>(0)?,
                Entry {
                    name: extension.map_or(base.clone(), |e| format!("{base}.{e}")).to_lowercase(),
                    size: hash.and_then(|h| h.rsplit(':').next()?.parse().ok()),
                    image: r.get(4)?,
                    record,
                    settings: settings.map(|s| (s, turned.as_deref().and_then(orientation))),
                },
            ))
        };
        let mut folders: HashMap<String, Vec<Entry>> = HashMap::new();
        for row in statement.query_map([root], entry)? {
            let (path, entry) = row?;
            folders.entry(path).or_default().push(entry);
        }

        let keywords = self.keywords()?;
        let mut found = Vec::new();
        for (path, entries) in folders {
            let Some(photos) = place(folder, &path) else { continue };
            let mut photos: HashMap<String, PhotoEntry> =
                photos.into_iter().map(|p| (p.name.to_lowercase(), p)).collect();
            for mut entry in entries {
                let Some(photo) = photos.remove(&entry.name) else { continue };
                // Cameras use the same names again and again. Lightroom itself changes the size of
                // pictures and DNG files when it stores something in them.
                let inside = rd_sidecar::can_contain_xmp(&photo.path);
                if !inside && entry.size.is_some_and(|s| s != photo.size) {
                    continue;
                }
                entry.record.set_keywords(keywords.get(&entry.image).cloned().unwrap_or_default());
                found.push(Found {
                    photo,
                    image: entry.image,
                    record: entry.record,
                    settings: entry.settings,
                });
            }
        }
        found.sort_by(|a, b| a.photo.path.cmp(&b.photo.path));
        Ok(found)
    }

    fn keywords(&self) -> Result<HashMap<i64, Vec<String>>> {
        let mut statement = self.db.prepare(
            "SELECT k.image, w.name FROM AgLibraryKeywordImage k JOIN AgLibraryKeyword w ON w.id_local = k.tag
             WHERE w.name IS NOT NULL",
        )?;
        let mut keywords: HashMap<i64, Vec<String>> = HashMap::new();
        for row in statement.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))? {
            let (image, name) = row?;
            keywords.entry(image).or_default().push(name);
        }
        Ok(keywords)
    }

    /// Collections with their photos.
    fn albums(&self) -> Result<Vec<(String, Vec<i64>)>> {
        let mut names =
            self.db.prepare("SELECT id_local, name FROM AgLibraryCollection WHERE creationId = ?1")?;
        let mut images =
            self.db.prepare("SELECT image FROM AgLibraryCollectionImage WHERE collection = ?1")?;
        let names: Vec<(i64, String)> =
            names.query_map([ALBUM], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<_>>()?;
        let photos = names.into_iter().map(|(id, name)| {
            Ok((name, images.query_map([id], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?))
        });
        photos.collect()
    }
}

/// Photos of a folder Lightroom knows as `path`. If the user has chosen a part of the drive, the
/// beginning of the path is not there any more.
fn place(folder: &Path, path: &str) -> Option<Vec<PhotoEntry>> {
    let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty() && *p != "." && *p != "..").collect();
    let whole = (0..parts.len().max(1)).map(|skip| parts.iter().skip(skip).collect::<PathBuf>());
    let found = whole.map(|rest| folder.join(rest)).find(|p| p.is_dir())?;
    FolderSource::new(found).photos().ok()
}

/// Only fills what is still empty, so that nothing the user has done here is lost.
fn fill(own: &mut Record, theirs: &Record) {
    if own.rating == 0 {
        own.rating = theirs.rating;
    }
    if own.flag == Flag::None {
        own.flag = theirs.flag;
    }
    if own.label == Label::None {
        own.label = theirs.label;
    }
    if own.keywords.is_empty() {
        own.keywords.clone_from(&theirs.keywords);
    }
}

/// Access to our catalog while other threads use it as well.
pub type Access<'a> = &'a (dyn Fn(&mut dyn FnMut(&mut Catalog) -> Result<()>) -> Result<()> + Sync);

/// Runs with several threads, `emit` receives the progress.
pub fn run(
    plan: &Plan,
    store: &Store,
    cancel: &AtomicBool,
    catalog: Access,
    emit: &(dyn Fn(&Progress) + Sync),
) -> Result<Progress> {
    let source = Lightroom::open(&plan.catalog)?;
    let mut photos = Vec::new();
    for (root, folder) in &plan.folders {
        photos.extend(source.find(*root, folder)?);
    }
    let mut known = HashSet::new();
    catalog(&mut |c| {
        known = c.known()?.paths;
        Ok(())
    })?;
    let progress = Mutex::new(Progress { total: photos.len(), ..Default::default() });
    let lock = || progress.lock().unwrap_or_else(|e| e.into_inner());
    emit(&lock().clone());
    let next = AtomicUsize::new(0);
    let broken = Mutex::new(None);
    std::thread::scope(|scope| {
        for _ in 0..8 {
            scope.spawn(|| {
                while let Some(found) = photos.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if cancel.load(Ordering::Relaxed) {
                        break;
                    }
                    let known = known.contains(&found.photo.path);
                    let result = take(found, known, store, catalog);
                    let mut progress = lock();
                    progress.done += 1;
                    progress.duplicates += usize::from(known);
                    match result {
                        Ok(()) => {}
                        Err(Error::Refused(e)) => progress.failed.push((found.photo.path.clone(), e)),
                        Err(e) => {
                            // Without our catalog there is no point in going on.
                            *broken.lock().unwrap_or_else(|e| e.into_inner()) = Some(e);
                            cancel.store(true, Ordering::Relaxed);
                        }
                    }
                    emit(&progress.clone());
                }
            });
        }
    });
    if let Some(error) = broken.into_inner().unwrap_or_else(|e| e.into_inner()) {
        return Err(error);
    }
    if !cancel.load(Ordering::Relaxed) {
        let places: HashMap<i64, &Path> = photos.iter().map(|f| (f.image, f.photo.path.as_path())).collect();
        let albums = source.albums()?;
        catalog(&mut |c| {
            for (name, images) in &albums {
                let photos: Vec<&Path> = images.iter().filter_map(|i| places.get(i).copied()).collect();
                c.fill_album(name, &photos)?;
            }
            Ok(())
        })?;
    }
    Ok(progress.into_inner().unwrap_or_else(|e| e.into_inner()))
}

/// Errors of a single photo are [`Error::Refused`].
fn take(found: &Found, known: bool, store: &Store, catalog: Access) -> Result<()> {
    let refused = |e: &dyn std::fmt::Display| Error::Refused(e.to_string());
    let path = &found.photo.path;
    let mut new: Option<NewPhoto> = None;
    let mut own = Record::default();
    if known {
        catalog(&mut |c| {
            own = c.record_of(path)?.unwrap_or_default();
            Ok(())
        })?;
    } else {
        let photo = known_photo(&found.photo, store).map_err(|e| refused(&e))?;
        own = photo.record.clone();
        new = Some(photo);
    }
    let before = own.clone();
    fill(&mut own, &found.record);
    let mut place = Place::Beside;
    if own != before {
        place = store.save(path, &own).map_err(|e| refused(&e))?;
    }
    if let Some((settings, orientation)) = &found.settings
        && own.edit == Default::default()
        && place == Place::Beside
    {
        // A folder that cannot be written to only loses the offer to take the settings over.
        let _ = store.add_lightroom(path, settings, *orientation);
    }
    let stamp = stamp(path);
    catalog(&mut |c| {
        if let Some(photo) = new.take() {
            c.insert(&[NewPhoto { record: own.clone(), stamp: stamp.clone(), ..photo }])?;
        }
        if place == Place::Fallback || known {
            c.saved(path, &own, stamp.as_deref(), place == Place::Beside)?;
        }
        Ok(())
    })
}

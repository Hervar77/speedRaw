use rd_i18n::tr;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use rd_core::{EditState, PhotoInfo};
use rd_library::PhotoEntry;
use rd_sidecar::{Flag, Label, Record, Snapshot};
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use crate::import::{Known, NewPhoto};
use crate::sync::{Change, Expected, FolderState};
use crate::{Error, Result, Rule, search_text};

/// Each entry raises the database by one version. Never change existing ones, only append.
const MIGRATIONS: &[&str] = &[
    "
CREATE TABLE folders (id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE);
CREATE TABLE photos (
    id INTEGER PRIMARY KEY,
    folder_id INTEGER NOT NULL REFERENCES folders(id) ON DELETE CASCADE,
    name TEXT NOT NULL,
    size INTEGER NOT NULL,
    modified INTEGER,
    hash BLOB NOT NULL,
    taken TEXT,
    make TEXT NOT NULL,
    model TEXT NOT NULL,
    lens TEXT,
    iso INTEGER,
    shutter REAL,
    aperture REAL,
    focal REAL,
    rating INTEGER NOT NULL DEFAULT 0,
    flag INTEGER NOT NULL DEFAULT 0,
    -- JSON as in the sidecar, NULL if unedited
    edit TEXT,
    -- Snapshots taken by the user, as JSON
    snapshots TEXT,
    -- State of the sidecar this data comes from
    sidecar_stamp TEXT,
    -- 1: a change could not be written next to the photo yet
    pending INTEGER NOT NULL DEFAULT 0,
    missing INTEGER NOT NULL DEFAULT 0,
    UNIQUE (folder_id, name)
);
CREATE INDEX photos_hash ON photos(hash);
CREATE TABLE versions (
    id INTEGER PRIMARY KEY,
    photo_id INTEGER NOT NULL REFERENCES photos(id) ON DELETE CASCADE,
    created INTEGER NOT NULL,
    edit TEXT,
    rating INTEGER NOT NULL,
    flag INTEGER NOT NULL
);
CREATE INDEX versions_photo ON versions(photo_id);
CREATE TABLE albums (id INTEGER PRIMARY KEY, name TEXT NOT NULL);
CREATE TABLE album_photos (
    album_id INTEGER NOT NULL REFERENCES albums(id) ON DELETE CASCADE,
    photo_id INTEGER NOT NULL REFERENCES photos(id) ON DELETE CASCADE,
    PRIMARY KEY (album_id, photo_id)
) WITHOUT ROWID;
CREATE INDEX album_photos_photo ON album_photos(photo_id);
CREATE TABLE keywords (id INTEGER PRIMARY KEY, name TEXT NOT NULL UNIQUE);
CREATE TABLE photo_keywords (
    photo_id INTEGER NOT NULL REFERENCES photos(id) ON DELETE CASCADE,
    keyword_id INTEGER NOT NULL REFERENCES keywords(id) ON DELETE CASCADE,
    PRIMARY KEY (photo_id, keyword_id)
) WITHOUT ROWID;
CREATE INDEX photo_keywords_keyword ON photo_keywords(keyword_id);
",
    "
-- For keywords that were added automatically, which did not last
ALTER TABLE photos ADD COLUMN recognized INTEGER NOT NULL DEFAULT 0;
",
    "
ALTER TABLE photos DROP COLUMN recognized;
",
    "
-- Conditions as JSON of albums that fill themselves, NULL for the others
ALTER TABLE albums ADD COLUMN rule TEXT;
",
    "
-- Color label, 0 for none
ALTER TABLE photos ADD COLUMN label INTEGER NOT NULL DEFAULT 0;
ALTER TABLE versions ADD COLUMN label INTEGER NOT NULL DEFAULT 0;
",
];

/// Which photos are meant.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    All,
    Folder(i64),
    Album(i64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FolderInfo {
    pub id: i64,
    pub path: PathBuf,
    pub photos: usize,
    /// Files that were gone during the last sync.
    pub missing: usize,
    /// Photos whose edits are only in the catalog, because the drive could not be written to.
    pub pending: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Album {
    pub id: i64,
    pub name: String,
    pub photos: usize,
    /// Only for albums that fill themselves.
    pub rule: Option<Rule>,
}

/// A photo with everything the overview needs.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    pub id: i64,
    pub photo: PhotoEntry,
    pub record: Record,
    pub info: PhotoInfo,
    /// The file was missing during the last sync.
    pub missing: bool,
}

/// Earlier state of a photo, for example after a conflict.
#[derive(Debug, Clone, PartialEq)]
pub struct Version {
    pub id: i64,
    pub created: SystemTime,
    pub record: Record,
}

pub struct Catalog {
    db: Connection,
}

fn nanos(time: Option<SystemTime>) -> Option<i64> {
    Some(time?.duration_since(UNIX_EPOCH).ok()?.as_nanos() as i64)
}

/// Unreadable conditions show nothing instead of everything.
fn rule_from(text: String) -> Rule {
    serde_json::from_str(&text).unwrap_or_else(|_| Rule { stars: u8::MAX, ..Rule::default() })
}

fn flag_number(flag: Flag) -> i64 {
    match flag {
        Flag::None => 0,
        Flag::Pick => 1,
        Flag::Reject => 2,
    }
}

fn flag_from(number: i64) -> Flag {
    match number {
        1 => Flag::Pick,
        2 => Flag::Reject,
        _ => Flag::None,
    }
}

fn edit_text(edit: &EditState) -> Option<String> {
    (*edit != EditState::default())
        .then(|| serde_json::to_string(edit).expect("numbers and text can always be written"))
}

fn edit_from(text: Option<String>) -> EditState {
    text.and_then(|t| serde_json::from_str::<EditState>(&t).ok()).unwrap_or_default()
}

fn snapshots_text(snapshots: &[Snapshot]) -> Option<String> {
    (!snapshots.is_empty())
        .then(|| serde_json::to_string(snapshots).expect("numbers and text can always be written"))
}

fn snapshots_from(text: Option<String>) -> Vec<Snapshot> {
    text.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// Paths that are not valid Unicode cannot be stored in the catalog. The same folder always gives the
/// same text, on Windows also with `/` instead of `\`.
pub(crate) fn path_text(path: &Path) -> Option<String> {
    path.components().collect::<PathBuf>().into_os_string().into_string().ok()
}

impl Catalog {
    pub fn open(path: &Path) -> Result<Self> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(folder)?;
        }
        let db = Connection::open(path)?;
        db.busy_timeout(Duration::from_secs(10))?;
        // Writing does not block reading, and a crash damages nothing.
        db.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
        Self::prepare(db, Some(path))
    }

    pub fn in_memory() -> Result<Self> {
        Self::prepare(Connection::open_in_memory()?, None)
    }

    fn prepare(mut db: Connection, path: Option<&Path>) -> Result<Self> {
        db.execute_batch("PRAGMA foreign_keys = ON; PRAGMA synchronous = NORMAL;")?;
        let version: usize = db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? as usize;
        if version > MIGRATIONS.len() {
            return Err(Error::Newer);
        }
        if version > 0
            && version < MIGRATIONS.len()
            && let Some(path) = path
        {
            // A backup before every migration, in case something goes wrong.
            let copy = path.with_extension(format!("v{version}.backup.sqlite"));
            if !copy.exists() {
                db.execute("VACUUM INTO ?1", [copy.to_string_lossy()])?;
            }
        }
        for (i, migration) in MIGRATIONS.iter().enumerate().skip(version) {
            let transaction = db.transaction()?;
            transaction.execute_batch(migration)?;
            transaction.pragma_update(None, "user_version", (i + 1) as i64)?;
            transaction.commit()?;
        }
        Ok(Self { db })
    }

    pub fn count(&self) -> Result<usize> {
        Ok(self.db.query_row("SELECT count(*) FROM photos", [], |r| r.get::<_, i64>(0))? as usize)
    }

    pub fn folders(&self) -> Result<Vec<FolderInfo>> {
        let mut statement = self.db.prepare(
            "SELECT f.id, f.path, count(p.id), coalesce(sum(p.missing), 0), coalesce(sum(p.pending), 0)
             FROM folders f LEFT JOIN photos p ON p.folder_id = f.id
             GROUP BY f.id ORDER BY f.path",
        )?;
        let rows = statement.query_map([], |r| {
            let (path, photos): (String, i64) = (r.get(1)?, r.get(2)?);
            let count = |column| r.get::<_, i64>(column).map(|n| n as usize);
            Ok(FolderInfo {
                id: r.get(0)?,
                path: path.into(),
                photos: photos as usize,
                missing: count(3)?,
                pending: count(4)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    pub fn albums(&self) -> Result<Vec<Album>> {
        let mut statement = self.db.prepare(
            "SELECT a.id, a.name, count(p.photo_id), a.rule FROM albums a
             LEFT JOIN album_photos p ON p.album_id = a.id
             GROUP BY a.id ORDER BY a.name COLLATE NOCASE",
        )?;
        let rows = statement.query_map([], |r| {
            let photos = r.get::<_, i64>(2)? as usize;
            Ok(Album {
                id: r.get(0)?,
                name: r.get(1)?,
                photos,
                rule: r.get::<_, Option<String>>(3)?.map(rule_from),
            })
        })?;
        let mut albums: Vec<Album> = rows.collect::<rusqlite::Result<_>>()?;
        for album in &mut albums {
            if let Some(rule) = &album.rule {
                album.photos = self.matching(rule)?.len();
            }
        }
        Ok(albums)
    }

    /// Photos that fit the conditions.
    fn matching(&self, rule: &Rule) -> Result<Vec<i64>> {
        let conditions = "p.rating >= ?1 AND (?2 IS NULL OR p.flag = ?2) AND (?3 = 0 OR p.edit IS NOT NULL)
             AND (?4 IS NULL OR p.id IN (SELECT k.photo_id FROM photo_keywords k
                  JOIN keywords w ON w.id = k.keyword_id WHERE w.name = ?4))
             AND (?5 IS NULL OR p.folder_id = ?5) AND (?6 IS NULL OR p.label = ?6)";
        let (flag, label) = (rule.flag.map(flag_number), rule.label.map(Label::number));
        let values = params![rule.stars, flag, rule.edited, rule.keyword, rule.folder, label];
        let words = rule.words();
        if words.is_empty() {
            let mut statement = self.db.prepare(&format!("SELECT p.id FROM photos p WHERE {conditions}"))?;
            return Ok(statement.query_map(values, |r| r.get(0))?.collect::<rusqlite::Result<_>>()?);
        }
        let mut statement = self.db.prepare(&format!(
            "SELECT p.id, f.path, p.name, p.taken, p.make, p.model, p.lens,
                    (SELECT group_concat(w.name, char(10)) FROM photo_keywords k
                     JOIN keywords w ON w.id = k.keyword_id WHERE k.photo_id = p.id)
             FROM photos p JOIN folders f ON f.id = p.folder_id WHERE {conditions}"
        ))?;
        let rows = statement.query_map(values, |r| {
            let photo = PathBuf::from(r.get::<_, String>(1)?).join(r.get::<_, String>(2)?);
            let info = PhotoInfo {
                taken: r.get(3)?,
                make: r.get(4)?,
                model: r.get(5)?,
                lens: r.get(6)?,
                ..PhotoInfo::default()
            };
            let keywords: Vec<String> =
                r.get::<_, Option<String>>(7)?.unwrap_or_default().lines().map(str::to_owned).collect();
            let fits = Rule::names(&words, &search_text(&photo, Some(&info)), &keywords);
            Ok(fits.then_some(r.get(0)?))
        })?;
        Ok(rows
            .filter_map(|r: rusqlite::Result<Option<i64>>| r.transpose())
            .collect::<rusqlite::Result<_>>()?)
    }

    fn rule(&self, album: i64) -> Result<Option<Rule>> {
        let sql = "SELECT rule FROM albums WHERE id = ?1";
        let text: Option<Option<String>> = self.db.query_row(sql, [album], |r| r.get(0)).optional()?;
        Ok(text.flatten().map(rule_from))
    }

    pub fn keywords(&self) -> Result<Vec<String>> {
        let mut statement = self.db.prepare(
            "SELECT name FROM keywords WHERE id IN (SELECT keyword_id FROM photo_keywords)
             ORDER BY name COLLATE NOCASE",
        )?;
        Ok(statement.query_map([], |r| r.get(0))?.collect::<rusqlite::Result<_>>()?)
    }

    /// All photos of a scope, oldest first.
    pub fn photos(&self, scope: Scope) -> Result<Vec<Row>> {
        let rule = if let Scope::Album(id) = scope { self.rule(id)? } else { None };
        let (condition, id) = match (scope, rule) {
            (_, Some(rule)) => {
                let ids = serde_json::Value::from(self.matching(&rule)?).to_string();
                ("p.id IN (SELECT value FROM json_each(?1))", Value::from(ids))
            }
            (Scope::All, _) => ("?1 IS NOT NULL", Value::from(0)),
            (Scope::Folder(id), _) => ("p.folder_id = ?1", Value::from(id)),
            (Scope::Album(id), _) => {
                ("p.id IN (SELECT photo_id FROM album_photos WHERE album_id = ?1)", Value::from(id))
            }
        };
        let mut keywords: HashMap<i64, Vec<String>> = HashMap::new();
        let mut statement = self.db.prepare(&format!(
            "SELECT k.photo_id, w.name FROM photo_keywords k JOIN keywords w ON w.id = k.keyword_id
             JOIN photos p ON p.id = k.photo_id WHERE {condition}"
        ))?;
        for row in statement.query_map([&id], |r| Ok((r.get(0)?, r.get(1)?)))? {
            let (photo, name): (i64, String) = row?;
            keywords.entry(photo).or_default().push(name);
        }

        let folders: HashMap<i64, PathBuf> = self.folders()?.into_iter().map(|f| (f.id, f.path)).collect();
        let mut statement = self.db.prepare(&format!(
            "SELECT p.id, p.folder_id, p.name, p.size, p.modified, p.taken, p.make, p.model, p.lens, p.iso,
                    p.shutter, p.aperture, p.focal, p.rating, p.flag, p.edit, p.sidecar_stamp, p.missing, p.snapshots,
                    p.label
             FROM photos p WHERE {condition}
             ORDER BY p.taken IS NULL, p.taken, p.folder_id, p.name"
        ))?;
        let rows = statement.query_map([&id], |r| {
            let id: i64 = r.get(0)?;
            let name: String = r.get(2)?;
            let folder: i64 = r.get(1)?;
            let model: String = r.get(7)?;
            let mut record = Record {
                edit: edit_from(r.get(15)?),
                rating: r.get::<_, i64>(13)?.clamp(0, 5) as u8,
                flag: flag_from(r.get(14)?),
                label: Label::from_number(r.get(19)?),
                keywords: Vec::new(),
                snapshots: snapshots_from(r.get(18)?),
            };
            record.set_keywords(keywords.remove(&id).unwrap_or_default());
            Ok(Row {
                id,
                photo: PhotoEntry {
                    path: folders.get(&folder).map(|f| f.join(&name)).unwrap_or_default(),
                    name,
                    size: r.get::<_, i64>(3)? as u64,
                    modified: r
                        .get::<_, Option<i64>>(4)?
                        .map(|n| UNIX_EPOCH + Duration::from_nanos(n.max(0) as u64)),
                    has_sidecar: r.get::<_, Option<String>>(16)?.is_some(),
                },
                record,
                info: PhotoInfo {
                    taken: r.get(5)?,
                    make: r.get(6)?,
                    exif_model: model.clone(),
                    model,
                    lens: r.get(8)?,
                    iso: r.get(9)?,
                    shutter_seconds: r.get(10)?,
                    aperture: r.get(11)?,
                    focal_length: r.get(12)?,
                },
                missing: r.get(17)?,
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    fn find(&self, photo: &Path) -> Result<Option<i64>> {
        let (Some(folder), Some(name)) = (photo.parent().and_then(path_text), photo.file_name()) else {
            return Ok(None);
        };
        let sql = "SELECT p.id FROM photos p JOIN folders f ON f.id = p.folder_id
                   WHERE f.path = ?1 AND p.name = ?2";
        let name = name.to_string_lossy();
        Ok(self.db.prepare_cached(sql)?.query_row(params![folder, name], |r| r.get(0)).optional()?)
    }

    pub fn record_of(&self, photo: &Path) -> Result<Option<Record>> {
        self.find(photo)?.map_or(Ok(None), |id| self.record(id))
    }

    // --- Import

    /// What already exists, so that the import adds nothing twice.
    pub fn known(&self) -> Result<Known> {
        let mut statement = self
            .db
            .prepare("SELECT f.path, p.name, p.hash FROM photos p JOIN folders f ON f.id = p.folder_id")?;
        let mut known = Known::default();
        let rows = statement.query_map([], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?, r.get::<_, Vec<u8>>(2)?))
        })?;
        for row in rows {
            let (folder, name, hash) = row?;
            let path = Path::new(&folder).join(name);
            if let Ok(hash) = hash.try_into() {
                known.hashes.insert(hash, path.clone());
            }
            known.paths.insert(path);
        }
        Ok(known)
    }

    /// Adds photos. Existing paths stay unchanged. Returns the number of new ones.
    pub fn insert(&mut self, photos: &[NewPhoto]) -> Result<usize> {
        let transaction = self.db.transaction()?;
        let mut added = 0;
        for new in photos {
            let (Some(folder), photo, info) =
                (new.photo.path.parent().and_then(path_text), &new.photo, &new.info)
            else {
                continue;
            };
            transaction
                .prepare_cached("INSERT OR IGNORE INTO folders (path) VALUES (?1)")?
                .execute([&folder])?;
            let folder: i64 = transaction
                .prepare_cached("SELECT id FROM folders WHERE path = ?1")?
                .query_row([folder], |r| r.get(0))?;
            let changed = transaction
                .prepare_cached(
                    "INSERT OR IGNORE INTO photos (folder_id, name, size, modified, hash, taken, make, model,
                         lens, iso, shutter, aperture, focal, rating, flag, edit, sidecar_stamp, snapshots, label)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17, ?18, ?19)",
                )?
                .execute(params![
                    folder,
                    photo.name,
                    photo.size as i64,
                    nanos(photo.modified),
                    new.hash,
                    info.taken,
                    info.make,
                    info.model,
                    info.lens,
                    info.iso,
                    info.shutter_seconds,
                    info.aperture,
                    info.focal_length,
                    new.record.rating,
                    flag_number(new.record.flag),
                    edit_text(&new.record.edit),
                    new.stamp,
                    snapshots_text(&new.record.snapshots),
                    new.record.label.number(),
                ])?;
            if changed == 1 {
                added += 1;
                set_keywords(&transaction, transaction.last_insert_rowid(), &new.record.keywords)?;
            }
        }
        transaction.commit()?;
        Ok(added)
    }

    // --- Changes

    /// After a sidecar was saved. `beside` is false if the file could not be written next to the
    /// photo. Photos outside the catalog are ignored.
    pub fn saved(
        &mut self,
        photo: &Path,
        record: &Record,
        stamp: Option<&str>,
        beside: bool,
    ) -> Result<bool> {
        let Some(id) = self.find(photo)? else { return Ok(false) };
        let transaction = self.db.transaction()?;
        set_record(&transaction, id, record)?;
        if beside {
            let sql = "UPDATE photos SET sidecar_stamp = ?2, pending = 0 WHERE id = ?1";
            transaction.execute(sql, params![id, stamp])?;
        } else {
            transaction.execute("UPDATE photos SET pending = 1 WHERE id = ?1", [id])?;
        }
        transaction.commit()?;
        Ok(true)
    }

    /// Expected state of all folders for syncing with the disk.
    pub fn expected(&self) -> Result<Vec<FolderState>> {
        let mut states: Vec<FolderState> = Vec::new();
        for folder in self.folders()? {
            let mut statement = self.db.prepare_cached(
                "SELECT id, name, size, modified, sidecar_stamp, pending, missing
                 FROM photos WHERE folder_id = ?1",
            )?;
            let photos = statement
                .query_map([folder.id], |r| {
                    Ok(Expected {
                        id: r.get(0)?,
                        name: r.get(1)?,
                        size: r.get::<_, i64>(2)? as u64,
                        modified: r.get(3)?,
                        stamp: r.get(4)?,
                        pending: r.get(5)?,
                        missing: r.get(6)?,
                    })
                })?
                .collect::<rusqlite::Result<_>>()?;
            states.push(FolderState { path: folder.path, photos });
        }
        Ok(states)
    }

    pub fn record(&self, id: i64) -> Result<Option<Record>> {
        let sql = "SELECT edit, rating, flag, snapshots, label FROM photos WHERE id = ?1";
        let found = self.db.query_row(sql, [id], |r| {
            Ok(Record {
                edit: edit_from(r.get(0)?),
                rating: r.get::<_, i64>(1)? as u8,
                flag: flag_from(r.get(2)?),
                label: Label::from_number(r.get(4)?),
                keywords: Vec::new(),
                snapshots: snapshots_from(r.get(3)?),
            })
        });
        let Some(mut record) = found.optional()? else { return Ok(None) };
        let mut statement = self.db.prepare(
            "SELECT w.name FROM photo_keywords k JOIN keywords w ON w.id = k.keyword_id WHERE k.photo_id = ?1",
        )?;
        record.set_keywords(statement.query_map([id], |r| r.get(0))?.collect::<rusqlite::Result<Vec<_>>>()?);
        Ok(Some(record))
    }

    /// Applies the results of a sync.
    pub fn apply(&mut self, changes: &[(i64, Change)]) -> Result<()> {
        let transaction = self.db.transaction()?;
        for (id, change) in changes {
            match change {
                Change::Missing(missing) => {
                    transaction
                        .execute("UPDATE photos SET missing = ?2 WHERE id = ?1", params![id, missing])?;
                }
                Change::File { size, modified } => {
                    let sql = "UPDATE photos SET size = ?2, modified = ?3, missing = 0 WHERE id = ?1";
                    transaction.execute(sql, params![id, *size as i64, modified])?;
                }
                Change::Record { record, stamp, replaced } => {
                    if let Some(old) = replaced {
                        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
                        transaction.execute(
                            "INSERT INTO versions (photo_id, created, edit, rating, flag, label)
                             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                            params![
                                id,
                                now.as_secs() as i64,
                                edit_text(&old.edit),
                                old.rating,
                                flag_number(old.flag),
                                old.label.number()
                            ],
                        )?;
                    }
                    set_record(&transaction, *id, record)?;
                    let sql = "UPDATE photos SET sidecar_stamp = ?2, pending = 0 WHERE id = ?1";
                    transaction.execute(sql, params![id, stamp])?;
                }
            }
        }
        transaction.commit()?;
        Ok(())
    }

    pub fn versions(&self, photo: i64) -> Result<Vec<Version>> {
        let mut statement = self.db.prepare(
            "SELECT id, created, edit, rating, flag, label FROM versions WHERE photo_id = ?1 ORDER BY id DESC",
        )?;
        let rows = statement.query_map([photo], |r| {
            Ok(Version {
                id: r.get(0)?,
                created: UNIX_EPOCH + Duration::from_secs(r.get::<_, i64>(1)?.max(0) as u64),
                record: Record {
                    edit: edit_from(r.get(2)?),
                    rating: r.get::<_, i64>(3)? as u8,
                    flag: flag_from(r.get(4)?),
                    label: Label::from_number(r.get(5)?),
                    ..Record::default()
                },
            })
        })?;
        Ok(rows.collect::<rusqlite::Result<_>>()?)
    }

    /// Removes photos from the catalog. Files and sidecars stay untouched.
    pub fn remove(&mut self, photos: &[i64]) -> Result<()> {
        let transaction = self.db.transaction()?;
        for id in photos {
            transaction.prepare_cached("DELETE FROM photos WHERE id = ?1")?.execute([id])?;
        }
        transaction.execute("DELETE FROM folders WHERE id NOT IN (SELECT folder_id FROM photos)", [])?;
        transaction.commit()?;
        Ok(())
    }

    /// Removes a folder with all its photos from the catalog. Files and sidecars stay untouched.
    pub fn remove_folder(&mut self, folder: i64) -> Result<()> {
        let photos: Vec<i64> = self.photos(Scope::Folder(folder))?.iter().map(|row| row.id).collect();
        self.remove(&photos)
    }

    /// A moved or renamed folder, including subfolders. Returns the number of adapted folders.
    pub fn relocate(&mut self, from: &Path, to: &Path) -> Result<usize> {
        let folders: Vec<FolderInfo> =
            self.folders()?.into_iter().filter(|f| f.path.starts_with(from)).collect();
        let transaction = self.db.transaction()?;
        for folder in &folders {
            let rest = folder.path.strip_prefix(from).unwrap_or(Path::new(""));
            // `join` with an empty rest would append a slash.
            let new = if rest.as_os_str().is_empty() { to.to_owned() } else { to.join(rest) };
            let Some(text) = path_text(&new) else {
                return Err(Error::Refused(tr!("{}: path cannot be represented", new.display())));
            };
            let taken: Option<i64> = transaction
                .query_row("SELECT id FROM folders WHERE path = ?1", [&text], |r| r.get(0))
                .optional()?;
            if taken.is_some_and(|id| id != folder.id) {
                return Err(Error::Refused(tr!("{} is already in the catalog", new.display())));
            }
            transaction.execute("UPDATE folders SET path = ?2 WHERE id = ?1", params![folder.id, text])?;
        }
        transaction.commit()?;
        Ok(folders.len())
    }

    // --- Albums

    pub fn create_album(&mut self, name: &str) -> Result<i64> {
        self.db.execute("INSERT INTO albums (name) VALUES (?1)", [name.trim()])?;
        Ok(self.db.last_insert_rowid())
    }

    /// Adds photos to the album with this name, which is created if there is none. Photos that are not
    /// in the catalog are left out.
    pub fn fill_album(&mut self, name: &str, photos: &[&Path]) -> Result<()> {
        let found: Vec<Option<i64>> = photos.iter().map(|p| self.find(p)).collect::<Result<_>>()?;
        let photos: Vec<i64> = found.into_iter().flatten().collect();
        if photos.is_empty() {
            return Ok(());
        }
        let same = |a: &Album| a.rule.is_none() && a.name.eq_ignore_ascii_case(name.trim());
        let album = match self.albums()?.iter().find(|a| same(a)) {
            Some(album) => album.id,
            None => self.create_album(name)?,
        };
        self.add_to_album(album, &photos)
    }

    /// The album fills itself with the photos that fit the conditions.
    pub fn create_filling_album(&mut self, name: &str, rule: &Rule) -> Result<i64> {
        let album = self.create_album(name)?;
        self.set_rule(album, rule)?;
        Ok(album)
    }

    pub fn set_rule(&mut self, album: i64, rule: &Rule) -> Result<()> {
        let rule = serde_json::to_string(rule).map_err(|e| Error::Refused(e.to_string()))?;
        self.db.execute("UPDATE albums SET rule = ?2 WHERE id = ?1", params![album, rule])?;
        Ok(())
    }

    pub fn rename_album(&mut self, album: i64, name: &str) -> Result<()> {
        self.db.execute("UPDATE albums SET name = ?2 WHERE id = ?1", params![album, name.trim()])?;
        Ok(())
    }

    /// Deletes only the album, not the photos.
    pub fn delete_album(&mut self, album: i64) -> Result<()> {
        self.db.execute("DELETE FROM albums WHERE id = ?1", [album])?;
        Ok(())
    }

    pub fn add_to_album(&mut self, album: i64, photos: &[i64]) -> Result<()> {
        self.each(album, photos, "INSERT OR IGNORE INTO album_photos (album_id, photo_id) VALUES (?1, ?2)")
    }

    pub fn remove_from_album(&mut self, album: i64, photos: &[i64]) -> Result<()> {
        self.each(album, photos, "DELETE FROM album_photos WHERE album_id = ?1 AND photo_id = ?2")
    }

    fn each(&mut self, album: i64, photos: &[i64], sql: &str) -> Result<()> {
        let transaction = self.db.transaction()?;
        for photo in photos {
            transaction.prepare_cached(sql)?.execute([album, *photo])?;
        }
        transaction.commit()?;
        Ok(())
    }
}

fn set_record(db: &Transaction, id: i64, record: &Record) -> rusqlite::Result<()> {
    let sql = "UPDATE photos SET rating = ?2, flag = ?3, edit = ?4, snapshots = ?5, label = ?6 WHERE id = ?1";
    db.prepare_cached(sql)?.execute(params![
        id,
        record.rating,
        flag_number(record.flag),
        edit_text(&record.edit),
        snapshots_text(&record.snapshots),
        record.label.number()
    ])?;
    set_keywords(db, id, &record.keywords)
}

fn set_keywords(db: &Transaction, id: i64, keywords: &[String]) -> rusqlite::Result<()> {
    db.prepare_cached("DELETE FROM photo_keywords WHERE photo_id = ?1")?.execute([id])?;
    for keyword in keywords {
        db.prepare_cached("INSERT OR IGNORE INTO keywords (name) VALUES (?1)")?.execute([keyword])?;
        db.prepare_cached(
            "INSERT OR IGNORE INTO photo_keywords (photo_id, keyword_id)
             SELECT ?1, id FROM keywords WHERE name = ?2",
        )?
        .execute(params![id, keyword])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Catalogs out there have run the first ones already. A new one belongs at the end, with its
    /// fingerprint here. The others never change.
    #[test]
    fn migrations_are_only_appended() {
        let known = [
            "f443d66581f05745",
            "68e5b1d9e2a4699f",
            "3f7ad408277fdf61",
            "8f414236511943c2",
            "2c630c37d3ea871f",
        ];
        let found: Vec<String> =
            MIGRATIONS.iter().map(|m| blake3::hash(m.as_bytes()).to_hex()[..16].to_owned()).collect();
        assert_eq!(found, known);
    }

    #[test]
    fn catalogs_of_every_version_can_be_opened() {
        for version in 1..=MIGRATIONS.len() {
            let dir = tempfile::tempdir().unwrap();
            let path = dir.path().join("catalog.sqlite");
            let db = Connection::open(&path).unwrap();
            MIGRATIONS[..version].iter().for_each(|m| db.execute_batch(m).unwrap());
            db.execute("INSERT INTO albums (name) VALUES ('Kept')", []).unwrap();
            db.pragma_update(None, "user_version", version as i64).unwrap();
            drop(db);
            let mut catalog = Catalog::open(&path).unwrap();
            assert_eq!(catalog.albums().unwrap()[0].name, "Kept");
            assert!(catalog.photos(Scope::All).unwrap().is_empty());
            catalog.create_filling_album("New", &Rule::default()).unwrap();
        }
    }
}

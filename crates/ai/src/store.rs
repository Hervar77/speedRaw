//! Fingerprints of photos on disk. They can be computed again at any time, so they live in the cache
//! and work for the catalog and for folders alike.

use std::collections::HashMap;
use std::path::Path;
use std::time::{Duration, UNIX_EPOCH};

use rd_library::PhotoEntry;
use rusqlite::{Connection, params};

use crate::{Face, Fingerprint, MODEL};

type Key = [u8; 16];

pub struct Store {
    db: Connection,
}

/// Changes with the file, but not with edits: those do not change what is in the photo.
fn key(photo: &PhotoEntry) -> Key {
    let mut hash = blake3::Hasher::new();
    hash.update(MODEL.as_bytes());
    hash.update(photo.path.as_os_str().as_encoded_bytes());
    hash.update(&photo.size.to_le_bytes());
    let modified = photo.modified.and_then(|t| t.duration_since(UNIX_EPOCH).ok()).unwrap_or_default();
    hash.update(&modified.as_nanos().to_le_bytes());
    hash.finalize().as_bytes()[..16].try_into().expect("a hash has 32 bytes")
}

impl Store {
    pub fn open(path: Option<&Path>) -> rusqlite::Result<Self> {
        let db = match path {
            Some(path) => {
                if let Some(folder) = path.parent() {
                    let _ = std::fs::create_dir_all(folder);
                }
                Connection::open(path)?
            }
            None => Connection::open_in_memory()?,
        };
        db.busy_timeout(Duration::from_secs(5))?;
        db.query_row("PRAGMA journal_mode = WAL", [], |_| Ok(()))?;
        // Faces from before animals were left out are searched again.
        if db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0))? < 1 {
            db.execute_batch(
                "PRAGMA secure_delete = ON; DROP TABLE IF EXISTS faces; PRAGMA user_version = 1;",
            )?;
        }
        db.execute_batch(
            "PRAGMA synchronous = NORMAL;
             CREATE TABLE IF NOT EXISTS fingerprints (key BLOB PRIMARY KEY, value BLOB NOT NULL) WITHOUT ROWID;
             -- JSON, an empty list if there are no faces
             CREATE TABLE IF NOT EXISTS faces (key BLOB PRIMARY KEY, value TEXT NOT NULL) WITHOUT ROWID;",
        )?;
        Ok(Self { db })
    }

    /// In the order of the photos.
    pub fn load(&self, photos: &[PhotoEntry]) -> rusqlite::Result<Vec<Option<Fingerprint>>> {
        let keys: HashMap<Key, usize> = photos.iter().enumerate().map(|(i, p)| (key(p), i)).collect();
        let mut found = vec![None; photos.len()];
        // Reading everything once is faster than thousands of single questions.
        let total: usize =
            self.db.query_row("SELECT count(*) FROM fingerprints", [], |r| r.get::<_, i64>(0))? as usize;
        if photos.len() * 4 > total {
            let mut all = self.db.prepare_cached("SELECT key, value FROM fingerprints")?;
            let mut rows = all.query([])?;
            while let Some(row) = rows.next()? {
                let place = row.get_ref(0)?.as_blob()?.try_into().ok().and_then(|k: Key| keys.get(&k));
                if let Some(&i) = place {
                    found[i] = Fingerprint::from_bytes(row.get_ref(1)?.as_blob()?);
                }
            }
        } else {
            let mut one = self.db.prepare_cached("SELECT value FROM fingerprints WHERE key = ?1")?;
            for (key, i) in keys {
                let mut rows = one.query([&key[..]])?;
                if let Some(row) = rows.next()? {
                    found[i] = Fingerprint::from_bytes(row.get_ref(0)?.as_blob()?);
                }
            }
        }
        Ok(found)
    }

    /// `None` for photos that have not been searched yet.
    pub fn load_faces(&self, photos: &[PhotoEntry]) -> rusqlite::Result<Vec<Option<Vec<Face>>>> {
        let keys: HashMap<Key, usize> = photos.iter().enumerate().map(|(i, p)| (key(p), i)).collect();
        let mut found = vec![None; photos.len()];
        let mut all = self.db.prepare_cached("SELECT key, value FROM faces")?;
        let mut rows = all.query([])?;
        while let Some(row) = rows.next()? {
            let place = row.get_ref(0)?.as_blob()?.try_into().ok().and_then(|k: Key| keys.get(&k));
            if let Some(&i) = place {
                found[i] = serde_json::from_str(row.get_ref(1)?.as_str()?).ok();
            }
        }
        Ok(found)
    }

    pub fn save_faces(&mut self, photo: &PhotoEntry, faces: &[Face]) -> rusqlite::Result<()> {
        let text = serde_json::to_string(faces).expect("numbers and text can always be written");
        self.db
            .prepare_cached("INSERT OR REPLACE INTO faces (key, value) VALUES (?1, ?2)")?
            .execute(params![&key(photo)[..], text])?;
        Ok(())
    }

    /// Forgets all faces, really: the space is overwritten.
    pub fn remove_faces(&mut self) -> rusqlite::Result<()> {
        self.db.execute_batch(
            "PRAGMA secure_delete = ON; DELETE FROM faces; VACUUM; PRAGMA wal_checkpoint(TRUNCATE);",
        )
    }

    pub fn save<'a>(
        &mut self,
        photos: impl IntoIterator<Item = (&'a PhotoEntry, &'a Fingerprint)>,
    ) -> rusqlite::Result<()> {
        let transaction = self.db.transaction()?;
        for (photo, fingerprint) in photos {
            transaction
                .prepare_cached("INSERT OR REPLACE INTO fingerprints (key, value) VALUES (?1, ?2)")?
                .execute(params![&key(photo)[..], fingerprint.bytes()])?;
        }
        transaction.commit()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::LENGTH;

    #[test]
    fn fingerprints_belong_to_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("cache/fingerprints.sqlite");
        let photo = |name: &str, size| PhotoEntry {
            path: name.into(),
            name: name.into(),
            size,
            modified: Some(UNIX_EPOCH + Duration::from_secs(5)),
            has_sidecar: false,
        };
        let photos: Vec<PhotoEntry> = (0..40).map(|i| photo(&format!("/a/{i}.jpg"), i)).collect();
        let print = |i: usize| {
            let mut values = [0.0; LENGTH];
            values[i] = 2.0;
            Fingerprint::new(&values).unwrap()
        };
        let prints: Vec<Fingerprint> = (0..40).map(print).collect();
        Store::open(Some(&path)).unwrap().save(photos.iter().zip(&prints).skip(1)).unwrap();

        let store = Store::open(Some(&path)).unwrap();
        let all = store.load(&photos).unwrap();
        assert!(all[0].is_none() && all[1..].iter().flatten().eq(&prints[1..]));
        // A few, and one whose file has changed.
        assert_eq!(
            store.load(&[photos[7].clone(), photo("/a/8.jpg", 99)]).unwrap(),
            [Some(prints[7].clone()), None]
        );
        assert!(
            (prints[3].similarity(&prints[3]) - 1.0).abs() < 1e-3 && prints[3].similarity(&prints[4]) == 0.0
        );
        assert!(Fingerprint::new(&[0.0; LENGTH]).is_none() && Fingerprint::new(&[1.0; 3]).is_none());

        // Photos without faces are remembered as well, and forgetting leaves nothing.
        let mut store = store;
        let face = Face { area: [0.1, 0.2, 0.3, 0.4], print: "abc".into(), picture: "SecretFace".into() };
        store.save_faces(&photos[1], std::slice::from_ref(&face)).unwrap();
        store.save_faces(&photos[2], &[]).unwrap();
        assert_eq!(store.load_faces(&photos[..3]).unwrap(), [None, Some(vec![face]), Some(Vec::new())]);
        store.remove_faces().unwrap();
        assert_eq!(store.load_faces(&photos[1..2]).unwrap(), [None]);
        drop(store);
        for file in std::fs::read_dir(path.parent().unwrap()).unwrap().flatten() {
            let bytes = std::fs::read(file.path()).unwrap();
            assert!(!bytes.windows(10).any(|w| w == b"SecretFace"), "{:?}", file.path());
        }
    }
}

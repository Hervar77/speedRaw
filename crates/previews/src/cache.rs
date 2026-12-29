use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use image::RgbImage;
use image::codecs::jpeg::JpegEncoder;
use lrc_core::EditState;
use lrc_library::PhotoEntry;

/// Raise when size or look of the thumbnails changes.
const VERSION: u32 = 1;
const MAX_BYTES: u64 = 4 << 30;

/// Thumbnails on disk. Can be deleted at any time, errors are never serious.
#[derive(Clone)]
pub struct Cache {
    dir: PathBuf,
}

impl Cache {
    pub fn new(dir: PathBuf) -> std::io::Result<Self> {
        std::fs::create_dir_all(&dir)?;
        Ok(Self { dir })
    }

    /// Cache folder of the system.
    pub fn in_user_dir() -> Option<Self> {
        Self::new(dirs::cache_dir()?.join(lrc_core::APP_FOLDER).join("previews")).ok()
    }

    /// Size and modification time belong to the key: changed files get a new picture.
    fn file(&self, photo: &PhotoEntry, edit: &EditState) -> PathBuf {
        let time = photo.modified.and_then(|t| t.duration_since(UNIX_EPOCH).ok()).unwrap_or_default();
        let mut hash = blake3::Hasher::new();
        hash.update(photo.path.as_os_str().as_encoded_bytes());
        hash.update(&[0]);
        hash.update(&photo.size.to_le_bytes());
        hash.update(&time.as_nanos().to_le_bytes());
        hash.update(&VERSION.to_le_bytes());
        if *edit != EditState::default() {
            hash.update(format!("{edit:?}").as_bytes());
        }
        self.dir.join(format!("{}.jpg", hash.finalize().to_hex()))
    }

    pub fn contains(&self, photo: &PhotoEntry, edit: &EditState) -> bool {
        self.file(photo, edit).exists()
    }

    pub fn load(&self, photo: &PhotoEntry, edit: &EditState) -> Option<RgbImage> {
        Some(image::open(self.file(photo, edit)).ok()?.into_rgb8())
    }

    /// Writes to a temporary file first, so that the cache never contains half a picture.
    pub fn store(&self, photo: &PhotoEntry, edit: &EditState, image: &RgbImage) -> std::io::Result<()> {
        let mut temp = tempfile::Builder::new().prefix("neu-").tempfile_in(&self.dir)?;
        {
            let mut writer = BufWriter::new(temp.as_file_mut());
            JpegEncoder::new_with_quality(&mut writer, 85)
                .encode_image(image)
                .map_err(std::io::Error::other)?;
            writer.flush()?;
        }
        temp.persist(self.file(photo, edit)).map_err(|e| e.error)?;
        Ok(())
    }

    /// Removes the oldest pictures once the cache gets too large.
    pub fn prune(&self) {
        prune(&self.dir, MAX_BYTES);
    }
}

fn prune(dir: &Path, max: u64) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    let mut files: Vec<(SystemTime, u64, PathBuf)> = entries
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|ext| ext == "jpg"))
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            Some((meta.modified().ok()?, meta.len(), e.path()))
        })
        .collect();
    let mut total: u64 = files.iter().map(|f| f.1).sum();
    if total <= max {
        return;
    }
    files.sort();
    for (_, size, path) in files {
        if total <= max / 10 * 8 {
            break;
        }
        if std::fs::remove_file(path).is_ok() {
            total -= size;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stores_and_notices_changed_files() {
        let dir = tempfile::tempdir().unwrap();
        let cache = Cache::new(dir.path().join("neu")).unwrap();
        let plain = EditState::default();
        let mut photo = PhotoEntry {
            path: "/a/b.arw".into(),
            name: "b.arw".into(),
            size: 5,
            modified: Some(UNIX_EPOCH),
            has_sidecar: false,
        };
        assert!(cache.load(&photo, &plain).is_none());
        cache.store(&photo, &plain, &RgbImage::from_pixel(30, 20, image::Rgb([200, 10, 10]))).unwrap();
        assert!(cache.contains(&photo, &plain));
        assert_eq!(cache.load(&photo, &plain).unwrap().dimensions(), (30, 20));
        assert!(!cache.contains(&photo, &EditState { exposure: 1.0, ..plain.clone() }));
        photo.size = 6;
        assert!(!cache.contains(&photo, &plain));
    }

    #[test]
    fn prune_removes_only_own_oldest_files() {
        let dir = tempfile::tempdir().unwrap();
        for i in 0..10u64 {
            let path = dir.path().join(format!("{i}.jpg"));
            std::fs::write(&path, [0; 100]).unwrap();
            let file = std::fs::File::options().write(true).open(&path).unwrap();
            file.set_modified(UNIX_EPOCH + std::time::Duration::from_secs(i)).unwrap();
        }
        std::fs::write(dir.path().join("foreign.txt"), [0; 5000]).unwrap();
        prune(dir.path(), 1000);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 11);
        prune(dir.path(), 500);
        assert!(dir.path().join("foreign.txt").exists());
        assert!(!dir.path().join("0.jpg").exists());
        assert!(dir.path().join("9.jpg").exists());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 5);
    }
}

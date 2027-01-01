//! Where photos come from. The interface only knows [`PhotoSource`], not whether a folder or the
//! catalog is behind it.

use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// A photo in an overview, still without content.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct PhotoEntry {
    pub path: PathBuf,
    pub name: String,
    pub size: u64,
    pub modified: Option<SystemTime>,
    /// There is an XMP file next to the photo.
    pub has_sidecar: bool,
}

pub trait PhotoSource: Send {
    fn title(&self) -> String;
    /// May take long on network drives, so never call it on the UI thread.
    fn photos(&self) -> io::Result<Vec<PhotoEntry>>;
}

/// Photos directly from a folder, without subfolders and without import.
/// Files next to photos that say something about them, ours and those of other programs.
const SIDECARS: [&str; 5] = ["xmp", "dop", "pp3", "arp", "cos"];
/// Folder in which Capture One keeps files such as `Settings1690/IMG_1234.CR3.cos`.
const CAPTURE_ONE: &str = "CaptureOne";

pub struct FolderSource {
    path: PathBuf,
}

impl FolderSource {
    pub fn new(path: impl Into<PathBuf>) -> Self {
        Self { path: path.into() }
    }
}

impl PhotoSource for FolderSource {
    fn title(&self) -> String {
        folder_name(&self.path)
    }

    fn photos(&self) -> io::Result<Vec<PhotoEntry>> {
        let mut photos = Vec::new();
        let mut sidecars = HashSet::new();
        for entry in std::fs::read_dir(&self.path)? {
            let entry = entry?;
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            if path.extension().is_some_and(|e| SIDECARS.iter().any(|s| e.eq_ignore_ascii_case(s))) {
                sidecars.insert(name.to_lowercase());
                continue;
            }
            if is_hidden(&name) || !rd_raw::is_supported(&path) {
                continue;
            }
            // Follows links. Files that are gone by now do not count.
            let Ok(meta) = std::fs::metadata(&path) else { continue };
            if meta.is_file() {
                let (size, modified) = (meta.len(), meta.modified().ok());
                photos.push(PhotoEntry { path, name, size, modified, has_sidecar: false });
            }
        }
        for folder in subfolders(&self.path.join(CAPTURE_ONE)) {
            let files = std::fs::read_dir(folder).into_iter().flatten().flatten();
            sidecars.extend(files.map(|e| e.file_name().to_string_lossy().to_lowercase()));
        }
        for photo in &mut photos {
            let name = photo.name.to_lowercase();
            let stem = name.rsplit_once('.').map_or(name.as_str(), |(stem, _)| stem);
            // Our own spelling `a.cr3.xmp` and Adobe's `a.xmp`.
            let after_name = SIDECARS.iter().any(|e| sidecars.contains(&format!("{name}.{e}")));
            photo.has_sidecar = after_name || sidecars.contains(&format!("{stem}.xmp"));
        }
        photos.sort_by(|a, b| compare_names(&a.name, &b.name));
        Ok(photos)
    }
}

/// Surroundings of a folder for navigation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Surroundings {
    pub parent: Option<PathBuf>,
    pub siblings: Vec<PathBuf>,
    pub children: Vec<PathBuf>,
}

impl Surroundings {
    /// Unreadable levels stay empty, because the folder itself may still be usable.
    pub fn of(folder: &Path) -> Self {
        let parent = folder.parent().map(Path::to_path_buf);
        let siblings = parent.as_deref().map(subfolders).unwrap_or_default();
        Self { parent, siblings, children: subfolders(folder) }
    }
}

/// Direct subfolders. Empty if the folder is not readable.
pub fn subfolders(folder: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(folder) else { return Vec::new() };
    let mut folders: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| !is_hidden(&e.file_name().to_string_lossy()))
        // Only links need an additional access.
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir() || (t.is_symlink() && e.path().is_dir())))
        .map(|e| e.path())
        .collect();
    folders.sort_by(|a, b| compare_names(&folder_name(a), &folder_name(b)));
    folders
}

pub fn folder_name(path: &Path) -> String {
    path.file_name().unwrap_or(path.as_os_str()).to_string_lossy().into_owned()
}

/// Hidden files and administrative folders of Synology (`@eaDir`, `#recycle`).
fn is_hidden(name: &str) -> bool {
    name.starts_with(['.', '@', '#'])
}

/// As in a file manager: `IMG_2` before `IMG_10`, ties are resolved.
pub fn compare_names(a: &str, b: &str) -> std::cmp::Ordering {
    natord::compare_ignore_case(a, b).then_with(|| a.cmp(b))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lists_only_photos_in_natural_order() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir_all(dir.path().join("CaptureOne/Settings1690")).unwrap();
        std::fs::write(dir.path().join("CaptureOne/Settings1690/img_10.cr2.cos"), b"x").unwrap();
        for name in [
            "IMG_10.CR2",
            "IMG_2.cr2",
            "img_1.JPG",
            "img_1.jpg.dop",
            "IMG_2.CR2.xmp",
            ".hidden.jpg",
            "note.txt",
        ] {
            std::fs::write(dir.path().join(name), b"x").unwrap();
        }
        std::fs::create_dir(dir.path().join("Folder.jpg")).unwrap();
        let photos = FolderSource::new(dir.path()).photos().unwrap();
        let names: Vec<_> = photos.iter().map(|p| p.name.as_str()).collect();
        assert_eq!(names, ["img_1.JPG", "IMG_2.cr2", "IMG_10.CR2"]);
        assert_eq!(photos[0].size, 1);
        assert_eq!(photos.iter().map(|p| p.has_sidecar).collect::<Vec<_>>(), [true, true, true]);
        assert!(FolderSource::new(dir.path().join("missing")).photos().is_err());
    }

    #[test]
    fn surroundings_skip_system_folders() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["2024/Tag 10", "2024/Tag 9", "2024/@eaDir", "2023"] {
            std::fs::create_dir_all(dir.path().join(name)).unwrap();
        }
        let around = Surroundings::of(&dir.path().join("2024"));
        let names = |v: &[PathBuf]| v.iter().map(|p| folder_name(p)).collect::<Vec<_>>();
        assert_eq!(around.parent.as_deref(), Some(dir.path()));
        assert_eq!(names(&around.siblings), ["2023", "2024"]);
        assert_eq!(names(&around.children), ["Tag 9", "Tag 10"]);
    }
}

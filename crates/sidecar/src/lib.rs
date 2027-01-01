//! Edits, rating and flag in XMP files next to the photos.
//!
//! `IMG_1234.CR3` belongs to `IMG_1234.CR3.xmp`. Files in Adobe style (`IMG_1234.xmp`) are only
//! read, and so is what other programs have written into pictures. Foreign entries in our files are preserved when writing.

mod adobe;
mod capture_one;
mod darktable;
mod dxo;
mod embedded;
mod frame;
mod label;
mod lua;
mod rawtherapee;
mod xmp;

pub use embedded::can_contain as can_contain_xmp;
pub use label::Label;

use adobe::Adobe;
use capture_one::CaptureOne;
use darktable::Darktable;
use dxo::Dxo;
use rawtherapee::RawTherapee;

use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use rd_core::{EditState, PROCESS_VERSION};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Flag {
    #[default]
    None,
    Pick,
    Reject,
}

/// Named state of an edit, created by the user.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Snapshot {
    pub name: String,
    pub edit: EditState,
}

/// Everything we remember about a photo.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Record {
    pub edit: EditState,
    /// 0 to 5 stars.
    pub rating: u8,
    pub flag: Flag,
    pub label: Label,
    /// Sorted and without duplicates, see [`Record::set_keywords`].
    pub keywords: Vec<String>,
    /// Snapshots created by the user, oldest first.
    pub snapshots: Vec<Snapshot>,
}

impl Record {
    pub fn set_keywords(&mut self, keywords: impl IntoIterator<Item = String>) {
        let mut list: Vec<String> =
            keywords.into_iter().map(|k| k.trim().to_owned()).filter(|k| !k.is_empty()).collect();
        list.sort_by_cached_key(|k| (k.to_lowercase(), k.clone()));
        list.dedup_by(|a, b| a.to_lowercase() == b.to_lowercase());
        self.keywords = list;
    }

    pub fn add_keyword(&mut self, keyword: &str) {
        let all = std::mem::take(&mut self.keywords);
        // The existing spelling stays.
        if all.iter().any(|k| k.to_lowercase() == keyword.trim().to_lowercase()) {
            self.keywords = all;
        } else {
            self.set_keywords(all.into_iter().chain([keyword.to_owned()]));
        }
    }

    pub fn remove_keyword(&mut self, keyword: &str) {
        self.keywords.retain(|k| k != keyword);
    }
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("{path}: {error}")]
    Io { path: PathBuf, error: io::Error },
    #[error("{}", rd_i18n::tr!("{0}: not a valid XMP file, it is left unchanged", .0.display()))]
    Invalid(PathBuf),
    #[error("{}", rd_i18n::tr!("{0}: created by a newer version of the program, it is left unchanged", .0.display()))]
    Newer(PathBuf),
}

/// Where it was saved.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Place {
    /// Next to the photo.
    Beside,
    /// In the application folder, because writing next to the photo is not allowed.
    Fallback,
    /// Nothing to save.
    Nowhere,
}

/// Develop settings of another program.
#[derive(Debug, Clone, PartialEq)]
pub enum Foreign {
    Adobe(Adobe),
    CaptureOne(CaptureOne),
    Darktable(Darktable),
    Dxo(Dxo),
    RawTherapee(RawTherapee),
    /// Made from RawTherapee, its files are almost the same.
    Art(RawTherapee),
}

impl Foreign {
    pub fn program(&self) -> &'static str {
        match self {
            Self::Adobe(_) => "Adobe",
            Self::CaptureOne(_) => "Capture One",
            Self::Darktable(_) => "darktable",
            Self::Dxo(_) => "DxO PhotoLab",
            Self::RawTherapee(_) => "RawTherapee",
            Self::Art(_) => "ART",
        }
    }

    /// Many photos only contain the defaults.
    fn changes_something(&self) -> bool {
        match self {
            Self::Adobe(adobe) => adobe.changes_something(),
            Self::CaptureOne(file) => file.changes_something(),
            Self::Darktable(darktable) => darktable.changes_something(),
            Self::Dxo(dxo) => dxo.changes_something(),
            Self::RawTherapee(file) | Self::Art(file) => file.changes_something(),
        }
    }

    /// `size` is the one of the photo as the camera wants it to be shown, `camera` its orientation in
    /// the file.
    pub fn edit(&self, size: Option<[u32; 2]>, camera: Option<u16>) -> EditState {
        match self {
            Self::Adobe(adobe) => adobe.edit(size, camera),
            Self::CaptureOne(file) => file.edit(camera),
            Self::Darktable(darktable) => darktable.edit(size, camera),
            Self::Dxo(dxo) => dxo.edit(size, camera),
            Self::RawTherapee(file) | Self::Art(file) => file.edit(size),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Store {
    fallback: Option<PathBuf>,
}

/// Detects whether the file next to the photo has changed, without reading it.
pub fn stamp(photo: &Path) -> Option<String> {
    let meta = std::fs::metadata(beside(photo)).ok()?;
    let time = meta.modified().ok()?.duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
    Some(format!("{}:{}", time.as_nanos(), meta.len()))
}

pub fn beside(photo: &Path) -> PathBuf {
    let mut name = photo.as_os_str().to_owned();
    name.push(".xmp");
    name.into()
}

impl Store {
    /// Fallback storage in the user's data folder.
    pub fn for_user() -> Self {
        Self { fallback: dirs::data_dir().map(|d| d.join(rd_core::APP_FOLDER).join("sidecars")) }
    }

    pub fn new(fallback: Option<PathBuf>) -> Self {
        Self { fallback }
    }

    fn fallback(&self, photo: &Path) -> Option<PathBuf> {
        let name = blake3::hash(photo.as_os_str().as_encoded_bytes()).to_hex();
        Some(self.fallback.as_ref()?.join(format!("{name}.xmp")))
    }

    /// Whether there is a fallback file for the photo.
    pub fn has_fallback(&self, photo: &Path) -> bool {
        self.fallback(photo).is_some_and(|p| p.exists())
    }

    /// `None` if there is nothing about the photo.
    pub fn load(&self, photo: &Path) -> Result<Option<Record>, Error> {
        let newest = [Some(beside(photo)), self.fallback(photo)]
            .into_iter()
            .flatten()
            .filter_map(|path| {
                let time = std::fs::metadata(&path).ok()?.modified().unwrap_or(SystemTime::UNIX_EPOCH);
                Some((time, path))
            })
            .max_by_key(|(time, _)| *time);
        if let Some((_, path)) = newest {
            let text = read(&path)?;
            return parse(&path, &text).map(Some);
        }
        Ok(foreign(photo))
    }

    /// Develop settings another program has stored for the photo. They are never taken over by
    /// themselves, because its sliders compute differently.
    pub fn foreign_settings(&self, photo: &Path) -> Option<Foreign> {
        let own = || {
            let file = |extension, kind: fn(RawTherapee) -> Foreign| {
                rawtherapee::read(&read(&added(photo, extension)).ok()?).map(kind)
            };
            [dxo_file(photo).map(Foreign::Dxo), file("pp3", Foreign::RawTherapee), file("arp", Foreign::Art)]
        };
        let darktable = || darktable::read(&read(&beside(photo)).ok()?).map(Foreign::Darktable);
        let first = own()
            .into_iter()
            .chain([capture_one_file(photo).map(Foreign::CaptureOne), darktable()])
            .flatten()
            .find(Foreign::changes_something);
        first.or_else(|| {
            let files = [beside(photo)].into_iter().filter_map(|p| read(&p).ok());
            let mut texts = files.chain(next_to(photo)).chain(embedded::read(photo));
            texts.find_map(|text| adobe::read(&text)).map(Foreign::Adobe).filter(Foreign::changes_something)
        })
    }

    /// Writes settings from the catalog of Lightroom next to the photo, where [`Self::foreign_settings`]
    /// finds them. `false` if the photo has settings of another program already. `orientation` is the
    /// EXIF number.
    pub fn add_lightroom(
        &self,
        photo: &Path,
        settings: &str,
        orientation: Option<u16>,
    ) -> Result<bool, Error> {
        if self.foreign_settings(photo).is_some() {
            return Ok(false);
        }
        let path = beside(photo);
        let old = match read(&path) {
            Ok(text) => text,
            Err(Error::Io { error, .. }) if error.kind() == io::ErrorKind::NotFound => xmp::EMPTY.to_owned(),
            Err(e) => return Err(e),
        };
        let invalid = || Error::Invalid(path.clone());
        let new = adobe::add_from_catalog(&old, settings, orientation).ok_or_else(invalid)?;
        // Many photos only contain the defaults.
        if !adobe::read(&new).is_some_and(|a| a.changes_something()) {
            return Ok(false);
        }
        store(&path, new.as_bytes()).map_err(|error| Error::Io { path: path.clone(), error })?;
        Ok(true)
    }

    /// Only the file next to the photo.
    pub fn load_beside(&self, photo: &Path) -> Result<Record, Error> {
        let path = beside(photo);
        parse(&path, &read(&path)?)
    }

    pub fn discard_fallback(&self, photo: &Path) {
        if let Some(path) = self.fallback(photo) {
            let _ = std::fs::remove_file(path);
        }
    }

    pub fn save(&self, photo: &Path, record: &Record) -> Result<Place, Error> {
        let (main, fallback) = (beside(photo), self.fallback(photo));
        let exists = |p: &Path| p.exists();
        if *record == Record::default()
            && !exists(&main)
            && !fallback.as_deref().is_some_and(exists)
            && foreign(photo).is_none()
        {
            return Ok(Place::Nowhere);
        }
        match write(&main, record) {
            Ok(()) => {
                // From now on the file next to the photo counts.
                if let Some(old) = fallback.filter(|p| p.exists()) {
                    let _ = std::fs::remove_file(old);
                }
                Ok(Place::Beside)
            }
            Err(Error::Io { path, error }) => {
                let Some(target) = fallback else { return Err(Error::Io { path, error }) };
                if let Some(dir) = target.parent() {
                    std::fs::create_dir_all(dir)
                        .map_err(|error| Error::Io { path: dir.to_owned(), error })?;
                }
                write(&target, record)?;
                Ok(Place::Fallback)
            }
            Err(e) => Err(e),
        }
    }
}

/// The file Adobe programs write next to raw photos, without the kind of the photo in its name.
fn next_to(photo: &Path) -> Option<String> {
    let text = ["xmp", "XMP"].iter().find_map(|e| read(&photo.with_extension(e)).ok())?;
    // With a raw photo and a JPEG of the same name it only belongs to one of them.
    let fits = |kind: String| photo.extension().is_some_and(|e| e.eq_ignore_ascii_case(kind));
    xmp::written_for(&text).is_none_or(fits).then_some(text)
}

/// What other programs say about the photo, as long as there is no file of ours.
fn foreign(photo: &Path) -> Option<Record> {
    let xmp = next_to(photo).or_else(|| embedded::read(photo)).and_then(|text| parse(photo, &text).ok());
    xmp.filter(|r| *r != Record::default()).or_else(|| {
        let mut record = Record::default();
        if let Some(dxo) = dxo_file(photo) {
            record.rating = dxo.rating;
            record.set_keywords(dxo.keywords);
        }
        if let Some(file) = capture_one_file(photo) {
            record.rating = record.rating.max(file.rating);
            let keywords = std::mem::take(&mut record.keywords);
            record.set_keywords(keywords.into_iter().chain(file.keywords));
        }
        let others = ["pp3", "arp"].iter().filter_map(|e| rawtherapee::read(&read(&added(photo, e)).ok()?));
        for file in others {
            record.rating = record.rating.max(file.rating);
            let keywords = std::mem::take(&mut record.keywords);
            record.set_keywords(keywords.into_iter().chain(file.keywords));
            record.label = if record.label == Label::None { file.label } else { record.label };
            record.flag = if record.flag == Flag::None { file.flag } else { record.flag };
        }
        Some(record).filter(|r| *r != Record::default())
    })
}

/// Copies everything that belongs to a photo and lies next to it. Existing files stay as they are.
pub fn copy_companions(photo: &Path, target: &Path) -> io::Result<()> {
    let mut files = vec![(beside(photo), beside(target))];
    files.extend(FOREIGN_FILES.map(|e| (added(photo, e), added(target, e))));
    if next_to(photo).is_some() {
        files.extend(["xmp", "XMP"].map(|e| (photo.with_extension(e), target.with_extension(e))));
    }
    for (from, to) in files {
        if from.exists() && !to.exists() {
            std::fs::copy(from, to)?;
        }
    }
    Ok(())
}

/// Files other programs place next to photos, with this after the full name of the photo.
pub const FOREIGN_FILES: [&str; 3] = ["dop", "pp3", "arp"];

fn added(photo: &Path, extension: &str) -> PathBuf {
    let mut name = photo.as_os_str().to_owned();
    name.push(".");
    name.push(extension);
    name.into()
}

fn capture_one_file(photo: &Path) -> Option<CaptureOne> {
    capture_one::read(&read(&capture_one::path(photo)?).ok()?)
}

fn dxo_file(photo: &Path) -> Option<Dxo> {
    let name = photo.file_name()?.to_string_lossy();
    dxo::read(&read(&added(photo, "dop")).ok()?, &name)
}

fn read(path: &Path) -> Result<String, Error> {
    let bytes = std::fs::read(path).map_err(|error| Error::Io { path: path.to_owned(), error })?;
    String::from_utf8(bytes).map_err(|_| Error::Invalid(path.to_owned()))
}

fn with_rating(mut record: Record, rating: i32) -> Record {
    // -1 means "rejected" for Adobe.
    if rating < 0 {
        record.flag = Flag::Reject;
    } else {
        record.rating = rating.min(5) as u8;
    }
    record
}

fn parse(path: &Path, text: &str) -> Result<Record, Error> {
    let found = xmp::read(text).ok_or_else(|| Error::Invalid(path.to_owned()))?;
    let mut record = with_rating(Record::default(), found.rating.unwrap_or(0));
    record.set_keywords(found.keywords);
    record.label = found.label;
    match found.flag.as_deref() {
        Some("pick") => record.flag = Flag::Pick,
        Some("reject") => record.flag = Flag::Reject,
        _ => {}
    }
    if let Some(edit) = found.edit {
        record.edit = serde_json::from_str(&edit).map_err(|_| Error::Invalid(path.to_owned()))?;
        if record.edit.process_version > PROCESS_VERSION {
            return Err(Error::Newer(path.to_owned()));
        }
        record.edit.process_version = PROCESS_VERSION;
    }
    if let Some(snapshots) = found.snapshots {
        record.snapshots = serde_json::from_str(&snapshots).map_err(|_| Error::Invalid(path.to_owned()))?;
        if record.snapshots.iter().any(|s| s.edit.process_version > PROCESS_VERSION) {
            return Err(Error::Newer(path.to_owned()));
        }
    }
    Ok(record)
}

fn write(path: &Path, record: &Record) -> Result<(), Error> {
    let old = match read(path) {
        Ok(text) => {
            // Never overwrite anything we do not understand.
            parse(path, &text)?;
            Some(text)
        }
        Err(Error::Io { error, .. }) if error.kind() == io::ErrorKind::NotFound => None,
        Err(e) => return Err(e),
    };
    let snapshots = (!record.snapshots.is_empty())
        .then(|| serde_json::to_string(&record.snapshots).expect("numbers and text can always be written"));
    let edit = (record.edit != EditState::default())
        .then(|| serde_json::to_string(&record.edit).expect("numbers and text can always be written"));
    let content = xmp::Content {
        rating: Some(i32::from(record.rating)),
        flag: match record.flag {
            Flag::None => None,
            Flag::Pick => Some("pick".into()),
            Flag::Reject => Some("reject".into()),
        },
        edit,
        snapshots,
        label: record.label,
        keywords: record.keywords.clone(),
    };
    let text = xmp::update(old.as_deref().unwrap_or(xmp::EMPTY), &content)
        .ok_or_else(|| Error::Invalid(path.to_owned()))?;
    if old.as_deref() == Some(text.as_str()) {
        return Ok(());
    }
    store(path, text.as_bytes()).map_err(|error| Error::Io { path: path.to_owned(), error })
}

/// Write it completely next to the target first, then rename: there is never half a file.
fn store(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path.parent().unwrap_or(Path::new("."));
    let mut builder = tempfile::Builder::new();
    builder.prefix(".rd-").suffix(".tmp");
    #[cfg(unix)]
    {
        // Like every normal new file, otherwise other users could not read it.
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(std::fs::Permissions::from_mode(0o666));
    }
    let mut file = builder.tempfile_in(dir)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|e| e.error)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use rd_core::{CropEdit, CropRect, Curves, WhiteBalance};

    use super::*;

    fn record() -> Record {
        Record {
            edit: EditState {
                exposure: 0.73,
                white_balance: Some(WhiteBalance { kelvin: 5321.5, tint: -7.25 }),
                curves: Curves { master: vec![[0.0, 0.1], [1.0, 0.9]], ..Default::default() },
                crop: CropEdit {
                    turns: 1,
                    angle: 2.5,
                    flip: true,
                    vertical: -12.5,
                    horizontal: 3.0,
                    rect: Some(CropRect { cx: 0.4, cy: 0.5, width: 0.3, height: 0.2 }),
                },
                ..Default::default()
            },
            rating: 4,
            flag: Flag::Pick,
            label: Label::Blue,
            keywords: vec!["Horse".into(), "Müller & Sons".into()],
            snapshots: vec![Snapshot {
                name: "Black <white>".into(),
                edit: EditState { saturation: -100.0, ..Default::default() },
            }],
        }
    }

    fn setup() -> (tempfile::TempDir, PathBuf, Store) {
        let dir = tempfile::tempdir().unwrap();
        let photo = dir.path().join("IMG & Co (1).CR3");
        std::fs::write(&photo, b"raw").unwrap();
        let store = Store::new(Some(dir.path().join("fallback")));
        (dir, photo, store)
    }

    #[test]
    fn round_trip_is_lossless() {
        let (_dir, photo, store) = setup();
        assert_eq!(store.load(&photo).unwrap(), None);
        assert_eq!(store.save(&photo, &Record::default()).unwrap(), Place::Nowhere);
        assert!(!beside(&photo).exists());

        assert_eq!(store.save(&photo, &record()).unwrap(), Place::Beside);
        assert_eq!(store.load(&photo).unwrap(), Some(record()));
        // Reset means reset, not "old state".
        store.save(&photo, &Record::default()).unwrap();
        assert_eq!(store.load(&photo).unwrap(), Some(Record::default()));
        assert_eq!(std::fs::read(&photo).unwrap(), b"raw");
        let files = std::fs::read_dir(photo.parent().unwrap()).unwrap().count();
        assert_eq!(files, 2, "only photo and sidecar");
    }

    /// Special for a shell, for XML or for a database, but allowed everywhere.
    #[test]
    fn unusual_names_work() {
        let (dir, _, store) = setup();
        for name in [
            "a & b; c.cr3",
            "$HOME `x` %PATH% !1.cr3",
            "it's 100 % #1 [x]{y}.cr3",
            "-rf ~.cr3",
            "Zoë 日本 📷.cr3",
            "two.dots.cr3",
        ] {
            let photo = dir.path().join(name);
            std::fs::write(&photo, b"raw").unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(store.save(&photo, &record()).unwrap(), Place::Beside, "{name}");
            assert!(dir.path().join(format!("{name}.xmp")).is_file(), "{name}");
            assert_eq!(store.load(&photo).unwrap(), Some(record()), "{name}");
        }
    }

    /// Linux and macOS allow these characters, Windows does not.
    #[test]
    fn names_that_windows_forbids() {
        let (dir, _, _) = setup();
        let store = Store::new(None);
        for name in ["IMG <1>.cr3", "a > b.cr3", "a | b.cr3", "what?.cr3", "all*.cr3", "\"quoted\".cr3"] {
            let photo = dir.path().join(name);
            let written = std::fs::write(&photo, b"raw");
            let saved = store.save(&photo, &record());
            if cfg!(windows) {
                assert!(written.is_err(), "{name}");
                assert!(matches!(saved, Err(Error::Io { .. })), "{name}: {saved:?}");
                assert_eq!(store.load(&photo).unwrap(), None, "{name}");
            } else {
                written.unwrap_or_else(|e| panic!("{name}: {e}"));
                assert_eq!(saved.unwrap(), Place::Beside, "{name}");
                assert_eq!(store.load(&photo).unwrap(), Some(record()), "{name}");
            }
        }
        let left = std::fs::read_dir(dir.path()).unwrap().count();
        assert_eq!(left, if cfg!(windows) { 1 } else { 13 }, "no leftovers");
    }

    #[test]
    fn foreign_content_survives() {
        let (_dir, photo, store) = setup();
        // A color would replace the name the user has made up.
        let plain = Record { label: Label::None, ..record() };
        let foreign = r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about="" xmlns:xap="http://ns.adobe.com/xap/1.0/" xmlns:dc="http://purl.org/dc/elements/1.1/"
    xap:Rating="2" xap:Label="Red &amp; Blue">
   <!-- important -->
   <dc:subject><rdf:Bag><rdf:li>Horse</rdf:li></rdf:Bag></dc:subject>
  </rdf:Description>
 </rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>"#;
        std::fs::write(beside(&photo), foreign).unwrap();
        assert_eq!(store.load(&photo).unwrap().unwrap().rating, 2);
        assert_eq!(store.load(&photo).unwrap().unwrap().keywords, ["Horse"]);
        for _ in 0..3 {
            store.save(&photo, &plain).unwrap();
        }
        assert_eq!(store.load(&photo).unwrap(), Some(plain.clone()));
        let text = std::fs::read_to_string(beside(&photo)).unwrap();
        for part in [
            "xap:Label=\"Red &amp; Blue\"",
            "<!-- important -->",
            "<rdf:li>Horse</rdf:li>",
            "Müller &amp; Sons",
            "<?xpacket end",
        ] {
            assert!(text.contains(part), "{part} is missing in {text}");
        }
        assert_eq!(text.matches("Rating").count(), 1);
        assert_eq!(text.matches("dc:subject").count(), 2);
        let without = Record { keywords: Vec::new(), ..plain.clone() };
        store.save(&photo, &without).unwrap();
        assert_eq!(store.load(&photo).unwrap(), Some(without));
    }

    #[test]
    fn rating_as_element_is_understood() {
        let (_dir, photo, store) = setup();
        let text = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description xmlns:xmp="http://ns.adobe.com/xap/1.0/"><xmp:Rating>3</xmp:Rating></rdf:Description></rdf:RDF></x:xmpmeta>"#;
        std::fs::write(beside(&photo), text).unwrap();
        assert_eq!(store.load(&photo).unwrap().unwrap().rating, 3);
        store.save(&photo, &record()).unwrap();
        assert_eq!(store.load(&photo).unwrap(), Some(record()));
    }

    #[test]
    fn adobe_files_are_read_but_never_written() {
        let (_dir, photo, store) = setup();
        let adobe = photo.with_extension("xmp");
        let text = xmp::update(
            xmp::EMPTY,
            &xmp::Content {
                rating: Some(-1),
                flag: None,
                edit: None,
                keywords: Vec::new(),
                snapshots: None,
                label: Label::None,
            },
        )
        .unwrap();
        std::fs::write(&adobe, &text).unwrap();
        assert_eq!(store.load(&photo).unwrap().unwrap().flag, Flag::Reject);
        // A removed rejection must count although the Adobe file still contains it.
        store.save(&photo, &Record::default()).unwrap();
        assert_eq!(store.load(&photo).unwrap(), Some(Record::default()));
        assert_eq!(std::fs::read_to_string(adobe).unwrap(), text);
    }

    fn foreign_text(entries: &str) -> String {
        format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
            <rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/"
            xmlns:xmpDM="http://ns.adobe.com/xmp/1.0/DynamicMedia/" xmlns:lr="http://ns.adobe.com/lightroom/1.0/"
            xmlns:digiKam="http://www.digikam.org/ns/1.0/" xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/"
            xmlns:photomechanic="http://ns.camerabits.com/photomechanic/1.0/" {entries}</rdf:Description></rdf:RDF></x:xmpmeta>"#
        )
    }

    #[test]
    fn flags_and_keywords_of_other_programs() {
        let (_dir, photo, store) = setup();
        let nested = |name: &str, paths: &str| format!("><{name}><rdf:Bag>{paths}</rdf:Bag></{name}>");
        for (entries, flag, keywords) in [
            (r#"xmpDM:pick="1">"#.to_owned(), Flag::Pick, vec![]),
            (r#"xmpDM:pick="-1">"#.to_owned(), Flag::Reject, vec![]),
            (r#"digiKam:PickLabel="3">"#.to_owned(), Flag::Pick, vec![]),
            (r#"digiKam:PickLabel="1">"#.to_owned(), Flag::Reject, vec![]),
            (r#"photomechanic:Tagged="True">"#.to_owned(), Flag::Pick, vec![]),
            (r#"xmp:Rating="-1">"#.to_owned(), Flag::Reject, vec![]),
            (
                nested(
                    "lr:hierarchicalSubject",
                    "<rdf:li>Animals|Horse</rdf:li><rdf:li>darktable|format|cr3</rdf:li>",
                ),
                Flag::None,
                vec!["Horse"],
            ),
            (nested("digiKam:TagsList", "<rdf:li>People/Anna</rdf:li>"), Flag::None, vec!["Anna"]),
        ] {
            let text = foreign_text(&entries);
            // Next to the photo in both ways.
            for file in [beside(&photo), photo.with_extension("xmp")] {
                std::fs::write(&file, &text).unwrap();
                let found = store.load(&photo).unwrap().unwrap();
                assert_eq!(
                    (found.flag, found.keywords),
                    (flag, keywords.iter().map(|k| k.to_string()).collect())
                );
                // What has been removed here does not come back.
                store.save(&photo, &Record::default()).unwrap();
                assert_eq!(store.load(&photo).unwrap(), Some(Record::default()), "{entries}");
                std::fs::remove_file(beside(&photo)).unwrap();
                let _ = std::fs::remove_file(&file);
            }
        }
    }

    #[test]
    fn files_of_photolab_are_read() {
        let (_dir, photo, store) = setup();
        let text = "Sidecar = {Source = {Items = {{Name = \"x\", Rating = 4, Keywords = {{\"Animals\", \"Horse\"}}, \
                    Settings = {Base = {ExposureActive = true, ExposureBias = 1}, Overrides = {}}}}}}";
        std::fs::write(added(&photo, "dop"), text).unwrap();
        let found = store.load(&photo).unwrap().unwrap();
        assert_eq!(
            (found.rating, found.keywords, found.edit),
            (4, vec!["Horse".to_owned()], EditState::default())
        );
        let settings = store.foreign_settings(&photo).unwrap();
        assert_eq!((settings.program(), settings.edit(None, None).exposure), ("DxO PhotoLab", 1.0));
        store.save(&photo, &Record::default()).unwrap();
        assert_eq!(store.load(&photo).unwrap(), Some(Record::default()));
        assert_eq!(std::fs::read_to_string(added(&photo, "dop")).unwrap(), text);
    }

    #[test]
    fn color_labels_of_other_programs() {
        let (_dir, photo, store) = setup();
        let list = |v: &str| {
            format!(
                r#"xmlns:darktable="http://darktable.sf.net/"><darktable:colorlabels><rdf:Seq>{v}</rdf:Seq></darktable:colorlabels>"#
            )
        };
        for (entries, label) in [
            (r#"xmp:Label="Gelb">"#.to_owned(), Label::Yellow),
            (r#"xmp:Label="red">"#.to_owned(), Label::Red),
            (r#"xmp:Label="To print">"#.to_owned(), Label::None),
            (r#"digiKam:ColorLabel="5">"#.to_owned(), Label::Blue),
            (list("<rdf:li>0</rdf:li>"), Label::Red),
        ] {
            let text = foreign_text(&entries);
            std::fs::write(beside(&photo), &text).unwrap();
            let found = store.load(&photo).unwrap().unwrap_or_default();
            assert_eq!(found.label, label, "{entries}");
            // Saved without a change, the name another program has given stays.
            store.save(&photo, &Record { rating: 2, ..found }).unwrap();
            let saved = std::fs::read_to_string(beside(&photo)).unwrap();
            assert_eq!(saved.contains("xmp:Label=\"Gelb\""), text.contains("Gelb"));
            assert_eq!(saved.contains("To print"), text.contains("To print"));
            assert_eq!(store.load(&photo).unwrap().unwrap().label, label);
            // What is removed or changed here does not come back.
            for new in [Label::None, Label::Green] {
                store.save(&photo, &Record { label: new, ..Record::default() }).unwrap();
                assert_eq!(store.load(&photo).unwrap().unwrap().label, new, "{entries}");
            }
        }
        for label in Label::COLORS {
            assert_eq!(Label::from_name(label.name().unwrap()), label);
            assert_eq!(Label::from_number(label.number().into()), label);
        }
        assert_eq!((Label::None.number(), Label::from_number(9)), (0, Label::None));
    }

    #[test]
    fn adobe_files_belong_to_one_kind_of_photo() {
        let (dir, photo, store) = setup();
        let picture = dir.path().join("IMG & Co (1).jpg");
        std::fs::write(&picture, b"\xff\xd8\xff\xd9").unwrap();
        let text = foreign_text(r#"photoshop:SidecarForExtension="CR3" xmp:Rating="4">"#);
        std::fs::write(photo.with_extension("xmp"), text).unwrap();
        assert_eq!(store.load(&photo).unwrap().unwrap().rating, 4);
        assert_eq!(store.load(&picture).unwrap(), None);
    }

    #[test]
    fn pictures_contain_xmp_themselves() {
        let (dir, _, store) = setup();
        let text = foreign_text(r#"xmp:Rating="3" xmpDM:pick="1">"#);
        let mut jpeg = b"\xff\xd8\xff\xe0\x00\x04ab".to_vec();
        let block = [b"http://ns.adobe.com/xap/1.0/\0", text.as_bytes()].concat();
        jpeg.extend([0xff, 0xe1]);
        jpeg.extend((block.len() as u16 + 2).to_be_bytes());
        jpeg.extend(&block);
        jpeg.extend(b"\xff\xda\x00\x02\xff\xd9");
        // Two entries, the second one is the block after the list.
        let tiff = |little: bool| {
            let short = |v: u16| if little { v.to_le_bytes() } else { v.to_be_bytes() };
            let long = |v: u32| if little { v.to_le_bytes() } else { v.to_be_bytes() };
            let mut data = if little { b"II".to_vec() } else { b"MM".to_vec() };
            data.extend(short(42));
            data.extend(long(8));
            data.extend(short(2));
            data.extend([&short(256)[..], &short(4), &long(1), &long(100)].concat());
            data.extend([&short(700)[..], &short(1), &long(text.len() as u32), &long(38)].concat());
            data.extend(long(0));
            data.extend(text.as_bytes());
            data
        };
        for (name, data) in [("a.jpg", jpeg), ("b.dng", tiff(true)), ("c.TIF", tiff(false))] {
            let photo = dir.path().join(name);
            std::fs::write(&photo, &data).unwrap();
            let found = store.load(&photo).unwrap().unwrap();
            assert_eq!((found.rating, found.flag), (3, Flag::Pick), "{name}");
            store.save(&photo, &Record::default()).unwrap();
            assert_eq!(store.load(&photo).unwrap(), Some(Record::default()), "{name}");
            assert_eq!(std::fs::read(&photo).unwrap(), data, "the photo itself stays as it is");
        }
        // Cut off in the middle, and without anything in it.
        for data in [&b"\xff\xd8\xff\xe1\x40\x00http"[..], b"II*\0\xff\xff\xff\x7f", b"", b"\xff\xd8\xff\xd9"]
        {
            let photo = dir.path().join("d.jpg");
            std::fs::write(&photo, data).unwrap();
            assert_eq!(store.load(&photo).unwrap(), None);
            assert_eq!(store.save(&photo, &Record::default()).unwrap(), Place::Nowhere);
        }
    }

    #[test]
    fn broken_or_newer_files_are_left_alone() {
        let (_dir, photo, store) = setup();
        std::fs::write(beside(&photo), "<broken").unwrap();
        assert!(matches!(store.load(&photo), Err(Error::Invalid(_))));
        assert!(matches!(store.save(&photo, &record()), Err(Error::Invalid(_))));
        assert_eq!(std::fs::read_to_string(beside(&photo)).unwrap(), "<broken");

        let edit = Some(format!("{{\"process_version\":{}}}", PROCESS_VERSION + 1));
        let newer = xmp::update(
            xmp::EMPTY,
            &xmp::Content {
                rating: None,
                flag: None,
                edit,
                keywords: Vec::new(),
                snapshots: None,
                label: Label::None,
            },
        )
        .unwrap();
        std::fs::write(beside(&photo), &newer).unwrap();
        assert!(matches!(store.load(&photo), Err(Error::Newer(_))));
        assert!(matches!(store.save(&photo, &record()), Err(Error::Newer(_))));
        assert_eq!(std::fs::read_to_string(beside(&photo)).unwrap(), newer);
    }

    #[cfg(unix)]
    #[test]
    fn read_only_folder_uses_the_fallback_and_moves_back() {
        use std::os::unix::fs::PermissionsExt;
        let (dir, _, _) = setup();
        let folder = dir.path().join("read only");
        std::fs::create_dir(&folder).unwrap();
        let photo = folder.join("a.arw");
        std::fs::write(&photo, b"raw").unwrap();
        let store = Store::new(Some(dir.path().join("fallback")));
        let mode = |m| std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(m)).unwrap();
        mode(0o555);
        let place = store.save(&photo, &record());
        let loaded = store.load(&photo);
        mode(0o755);
        // Write permissions do not apply to root.
        if place.as_ref().unwrap() == &Place::Beside {
            return;
        }
        assert_eq!(place.unwrap(), Place::Fallback);
        assert_eq!(loaded.unwrap(), Some(record()));
        let changed = Record { rating: 1, ..record() };
        assert_eq!(store.save(&photo, &changed).unwrap(), Place::Beside);
        assert_eq!(store.load(&photo).unwrap(), Some(changed));
        assert_eq!(std::fs::read_dir(dir.path().join("fallback")).unwrap().count(), 0);
    }
}

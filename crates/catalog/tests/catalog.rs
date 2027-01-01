use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use rd_catalog::import::{self, CopyTo, Job, NewPhoto, Progress};
use rd_catalog::{Catalog, Rule, Scope, sync};
use rd_core::EditState;
use rd_sidecar::{Flag, Label, Place, Record, Snapshot, Store, beside, stamp};

#[path = "../../raw/tests/support/mod.rs"]
mod support;

struct Setup {
    dir: tempfile::TempDir,
    catalog: Catalog,
    store: Store,
}

impl Setup {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let catalog = Catalog::open(&dir.path().join("data/catalog.sqlite")).unwrap();
        let store = Store::new(Some(dir.path().join("fallback")));
        Self { dir, catalog, store }
    }

    fn photo(&self, name: &str, shade: f32) -> PathBuf {
        let path = self.dir.path().join(name);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(&path, support::dng(64, 48, 1, |_, _| [shade; 3])).unwrap();
        path
    }

    fn import(&mut self, job: Job) -> Progress {
        let found: Mutex<Vec<NewPhoto>> = Mutex::default();
        let known = self.catalog.known().unwrap();
        let emit = |batch: Vec<NewPhoto>, _: &Progress| found.lock().unwrap().extend(batch);
        let progress = import::run(&job, known, &self.store, &AtomicBool::new(false), &emit).unwrap();
        self.catalog.insert(&found.into_inner().unwrap()).unwrap();
        progress
    }

    fn add(&mut self, folder: &str) -> Progress {
        self.import(Job { source: self.dir.path().join(folder), recursive: true, copy: None })
    }

    fn sync(&mut self) {
        for folder in self.catalog.expected().unwrap() {
            let current = |id| self.catalog.record(id).unwrap();
            if let Some(changes) = sync::check(&folder, &self.store, &current) {
                self.catalog.apply(&changes).unwrap();
            }
        }
    }

    fn all(&self) -> Vec<rd_catalog::Row> {
        self.catalog.photos(Scope::All).unwrap()
    }

    fn save(&mut self, photo: &Path, record: &Record) {
        let place = self.store.save(photo, record).unwrap();
        let stamp = stamp(photo);
        self.catalog.saved(photo, record, stamp.as_deref(), place == Place::Beside).unwrap();
    }
}

fn record(exposure: f32, rating: u8, keywords: &[&str]) -> Record {
    let mut record =
        Record { edit: EditState { exposure, ..Default::default() }, rating, ..Default::default() };
    record.label = Label::Purple;
    record.set_keywords(keywords.iter().map(|k| k.to_string()));
    record
}

#[test]
fn import_in_place_reads_sidecars_and_skips_known() {
    let mut s = Setup::new();
    let a = s.photo("photos/a.dng", 0.1);
    s.photo("photos/day 2/b.dng", 0.2);
    s.store.save(&a, &record(1.0, 4, &["Horse", "Arena"])).unwrap();
    let progress = s.add("photos");
    assert_eq!((progress.total, progress.duplicates, progress.failed.len()), (2, 0, 0));
    let rows = s.all();
    assert_eq!(rows.len(), 2);
    let row = rows.iter().find(|r| r.photo.path == a).unwrap();
    assert_eq!(row.record, record(1.0, 4, &["Arena", "Horse"]));
    assert_eq!(row.info.model, "Synthetic 1");
    assert_eq!(s.catalog.keywords().unwrap(), ["Arena", "Horse"]);
    assert_eq!(s.catalog.folders().unwrap().len(), 2);
    assert_eq!(s.add("photos").duplicates, 2);
    assert_eq!(s.catalog.count().unwrap(), 2);
}

#[test]
fn copying_verifies_never_overwrites_and_skips_duplicates() {
    let mut s = Setup::new();
    let first = s.photo("card/DCIM/100/IMG_1.dng", 0.1);
    // Same name, different photo. And a real duplicate under another name.
    s.photo("card/DCIM/101/IMG_1.dng", 0.3);
    std::fs::copy(&first, s.dir.path().join("card/DCIM/copy.dng")).unwrap();
    s.store.save(&first, &record(0.5, 3, &[])).unwrap();
    std::fs::write(s.dir.path().join("card/DCIM/101/IMG_1.dng.dop"), "Sidecar = {}").unwrap();
    std::fs::create_dir_all(s.dir.path().join("target/No date")).unwrap();
    std::fs::write(s.dir.path().join("target/No date/IMG_1.dng"), b"foreign").unwrap();

    let job = Job {
        source: s.dir.path().join("card"),
        recursive: true,
        copy: Some(CopyTo { folder: s.dir.path().join("target"), by_date: true, to_dng: false }),
    };
    let progress = s.import(job.clone());
    assert_eq!((progress.total, progress.duplicates, progress.failed.len()), (3, 1, 0));
    let mut names: Vec<String> = s.all().iter().map(|r| r.photo.name.clone()).collect();
    names.sort();
    // Which of the two identical files comes first is not defined.
    assert_eq!((names.len(), names[0].as_str()), (2, "IMG_1-2.dng"));
    assert_eq!(std::fs::read(s.dir.path().join("target/No date/IMG_1.dng")).unwrap(), b"foreign");
    assert!(first.exists(), "the original stays on the card");
    let others = std::fs::read_dir(s.dir.path().join("target/No date")).unwrap().flatten();
    let others = others.filter(|e| e.path().extension().is_some_and(|e| e == "dop")).count();
    assert_eq!(others, 1, "files of other programs come along");
    for row in s.all() {
        assert_eq!(std::fs::metadata(&row.photo.path).unwrap().len(), row.photo.size);
    }
    // Insert the card again: nothing new.
    assert_eq!(s.import(job).duplicates, 3);
    let rest = std::fs::read_dir(s.dir.path().join("target/No date")).unwrap();
    assert!(rest.flatten().all(|e| !e.file_name().to_string_lossy().starts_with('.')), "no leftovers");
}

#[test]
fn edit_made_directly_in_the_folder_appears() {
    let mut s = Setup::new();
    let a = s.photo("photos/a.dng", 0.1);
    s.add("photos");
    s.store.save(&a, &record(0.7, 5, &["Zoo"])).unwrap();
    s.sync();
    assert_eq!(s.all()[0].record, record(0.7, 5, &["Zoo"]));
    // A deleted sidecar does not count as reset.
    std::fs::remove_file(beside(&a)).unwrap();
    s.sync();
    assert_eq!(s.all()[0].record.rating, 5);
}

#[test]
fn offline_changes_are_written_later() {
    let mut s = Setup::new();
    let a = s.photo("photos/a.dng", 0.1);
    s.add("photos");
    let ours = record(1.5, 2, &["New"]);
    // Saving did not work, the drive was gone.
    s.catalog.saved(&a, &ours, None, false).unwrap();
    assert!(!beside(&a).exists());
    s.sync();
    assert_eq!(s.store.load(&a).unwrap(), Some(ours.clone()));
    assert_eq!(s.all()[0].record, ours);
    assert!(s.catalog.expected().unwrap()[0].photos.iter().all(|p| !p.pending));
}

#[test]
fn folders_and_missing_photos_can_be_removed() {
    let mut s = Setup::new();
    let a = s.photo("photos/a.dng", 0.1);
    s.photo("photos/b.dng", 0.2);
    let c = s.photo("other/c.dng", 0.3);
    s.save(&a, &record(1.0, 3, &["Kept"]));
    s.add("photos");
    s.add("other");
    std::fs::remove_file(a.with_file_name("b.dng")).unwrap();
    s.sync();
    let folders = s.catalog.folders().unwrap();
    let photos = folders.iter().find(|f| f.path.ends_with("photos")).unwrap().clone();
    assert_eq!((photos.photos, photos.missing, photos.pending), (2, 1, 0));

    let state =
        |s: &Setup| s.catalog.expected().unwrap().into_iter().find(|f| f.path.ends_with("photos")).unwrap();
    let missing = sync::missing(&state(&s)).unwrap();
    assert_eq!(missing.len(), 1);
    s.catalog.remove(&missing).unwrap();
    assert_eq!(s.catalog.count().unwrap(), 2);

    // An unreachable or completely empty folder does not count as missing photos.
    let away = s.dir.path().join("away");
    std::fs::rename(a.parent().unwrap(), &away).unwrap();
    assert_eq!(sync::missing(&state(&s)), None);
    std::fs::create_dir(a.parent().unwrap()).unwrap();
    assert_eq!(sync::missing(&state(&s)), None);

    s.catalog.remove_folder(photos.id).unwrap();
    let left = s.catalog.folders().unwrap();
    assert_eq!((left.len(), left[0].path.as_path()), (1, c.parent().unwrap()));
    assert!(away.join("a.dng").exists() && away.join("a.dng.xmp").exists(), "files stay");
}

#[test]
fn conflicts_keep_both_states() {
    let mut s = Setup::new();
    let a = s.photo("photos/a.dng", 0.1);
    s.save(&a, &record(0.1, 1, &[]));
    s.add("photos");
    let (ours, theirs) = (record(1.0, 2, &[]), record(-1.0, 4, &["There"]));
    s.catalog.saved(&a, &ours, None, false).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(5));
    s.store.save(&a, &theirs).unwrap();
    s.sync();
    let row = &s.all()[0];
    assert_eq!(row.record, theirs);
    let versions = s.catalog.versions(row.id).unwrap();
    assert_eq!(versions.len(), 1);
    assert_eq!(versions[0].record, ours);
    // A second sync changes nothing.
    s.sync();
    assert_eq!(s.catalog.versions(row.id).unwrap().len(), 1);
}

#[test]
fn unreachable_and_moved_folders() {
    let mut s = Setup::new();
    s.photo("photos/2024/a.dng", 0.1);
    s.photo("photos/2024/may/b.dng", 0.2);
    s.add("photos");
    let (old, new) = (s.dir.path().join("photos/2024"), s.dir.path().join("archive/Year 24"));
    std::fs::create_dir_all(new.parent().unwrap()).unwrap();
    std::fs::rename(&old, &new).unwrap();
    s.sync();
    assert!(s.all().iter().all(|r| !r.missing), "unreachable does not mean deleted");
    // Empty folder: drive not mounted.
    std::fs::create_dir(&old).unwrap();
    s.sync();
    assert!(s.all().iter().all(|r| !r.missing));

    assert_eq!(s.catalog.relocate(&old, &new).unwrap(), 2);
    assert!(s.all().iter().all(|r| r.photo.path.exists()));
    // A single deleted file is detected, and so is one that returned.
    let b = new.join("may/b.dng");
    std::fs::write(new.join("may/c.txt"), b"x").unwrap();
    let data = std::fs::read(&b).unwrap();
    std::fs::remove_file(&b).unwrap();
    s.sync();
    assert_eq!(s.all().iter().filter(|r| r.missing).count(), 1);
    std::fs::write(&b, data).unwrap();
    s.sync();
    assert_eq!(s.all().iter().filter(|r| r.missing).count(), 0);

    s.photo("photos/2024/x.dng", 0.4);
    s.add("photos");
    assert!(s.catalog.relocate(&new, &old).is_err(), "the target is already in the catalog");
    assert!(s.all().iter().filter(|r| r.photo.path.starts_with(&new)).count() == 2, "nothing half changed");
}

#[test]
fn albums_and_removal() {
    let mut s = Setup::new();
    s.photo("photos/a.dng", 0.1);
    s.photo("photos/b.dng", 0.2);
    s.add("photos");
    let ids: Vec<i64> = s.all().iter().map(|r| r.id).collect();
    let album = s.catalog.create_album(" Tournament ").unwrap();
    s.catalog.add_to_album(album, &ids).unwrap();
    s.catalog.add_to_album(album, &ids).unwrap();
    s.catalog.remove_from_album(album, &ids[..1]).unwrap();
    s.catalog.rename_album(album, "Tournament 2024").unwrap();
    let albums = s.catalog.albums().unwrap();
    assert_eq!((albums[0].name.as_str(), albums[0].photos), ("Tournament 2024", 1));
    assert_eq!(s.catalog.photos(Scope::Album(album)).unwrap()[0].id, ids[1]);
    s.catalog.remove(&ids).unwrap();
    assert_eq!(s.catalog.albums().unwrap()[0].photos, 0);
    assert!(s.catalog.folders().unwrap().is_empty());
    assert!(s.dir.path().join("photos/a.dng").exists(), "files stay");
    s.catalog.delete_album(album).unwrap();
    assert!(s.catalog.albums().unwrap().is_empty());
}

#[test]
fn albums_fill_themselves() {
    let mut s = Setup::new();
    s.photo("photos/a.dng", 0.1);
    s.photo("photos/b.dng", 0.2);
    s.photo("other/c.dng", 0.3);
    s.add("photos");
    s.add("other");
    let rows = s.all();
    let row = |name: &str| rows.iter().find(|r| r.photo.name == name).unwrap();
    let mut wanted = record(0.3, 4, &["Island Ponies"]);
    wanted.flag = Flag::Pick;
    for name in ["a.dng", "c.dng"] {
        s.catalog.saved(&row(name).photo.path, &wanted, None, false).unwrap();
    }
    let album = s.catalog.create_filling_album("Good", &Rule::default()).unwrap();
    let mut fits = |rule: Rule| -> Vec<String> {
        s.catalog.set_rule(album, &rule).unwrap();
        let found = s.catalog.photos(Scope::Album(album)).unwrap();
        let listed = s.catalog.albums().unwrap().remove(0);
        assert_eq!((listed.photos, listed.rule.as_ref()), (found.len(), Some(&rule)));
        let mut names: Vec<String> = found.into_iter().map(|r| r.photo.name).collect();
        names.sort();
        names
    };
    let all = Rule::default;
    assert_eq!(fits(all()).len(), 3);
    assert_eq!(fits(Rule { stars: 4, ..all() }), ["a.dng", "c.dng"]);
    assert!(fits(Rule { stars: 5, ..all() }).is_empty());
    assert_eq!(fits(Rule { flag: Some(Flag::None), ..all() }), ["b.dng"]);
    assert!(fits(Rule { label: Some(Label::Green), ..all() }).is_empty());
    assert!(fits(Rule { label: Some(Label::Purple), ..all() }).contains(&"a.dng".to_owned()));
    assert_eq!(fits(Rule { edited: true, flag: Some(Flag::Pick), ..all() }).len(), 2);
    assert_eq!(fits(Rule { keyword: Some("Island Ponies".into()), ..all() }).len(), 2);
    assert!(fits(Rule { keyword: Some("Island".into()), ..all() }).is_empty());
    assert_eq!(fits(Rule { text: " PONIES  other".into(), ..all() }), ["c.dng"]);
    assert_eq!(fits(Rule { text: "b.dng".into(), ..all() }), ["b.dng"]);
    let folder = s.catalog.folders().unwrap().into_iter().find(|f| f.path.ends_with("photos")).unwrap().id;
    let inside = Rule { stars: 1, folder: Some(folder), ..all() };
    let good = s.catalog.create_filling_album("Inside", &inside).unwrap();
    assert_eq!(s.catalog.photos(Scope::Album(good)).unwrap().len(), 1);
}

#[test]
fn catalog_survives_reopening_and_refuses_newer_versions() {
    let mut s = Setup::new();
    let a = s.photo("photos/a.dng", 0.1);
    s.add("photos");
    let mut wanted = record(0.3, 1, &["Ä"]);
    wanted.flag = Flag::Reject;
    wanted.snapshots =
        vec![Snapshot { name: "Bright".into(), edit: EditState { exposure: 2.0, ..Default::default() } }];
    s.save(&a, &wanted);
    let path = s.dir.path().join("data/catalog.sqlite");
    drop(std::mem::replace(&mut s.catalog, Catalog::in_memory().unwrap()));
    s.catalog = Catalog::open(&path).unwrap();
    assert_eq!(s.all()[0].record, wanted);
    drop(std::mem::replace(&mut s.catalog, Catalog::in_memory().unwrap()));
    rusqlite::Connection::open(&path).unwrap().pragma_update(None, "user_version", 999).unwrap();
    assert!(matches!(Catalog::open(&path), Err(rd_catalog::Error::Newer)));
}

/// Names that are special for a shell or for SQL go through import, saving and syncing unchanged.
#[test]
fn unusual_names_work() {
    let mut names = vec!["it's; DROP TABLE photos --.dng", "100 %_[x] & $HOME.dng", "Zoë 日本 📷.dng"];
    if cfg!(not(windows)) {
        names.extend(["a <1> | b.dng", "\"what?\" *.dng", "back\\slash.dng"]);
    }
    let mut s = Setup::new();
    for (i, name) in names.iter().enumerate() {
        s.photo(&format!("it's & 100 %/{name}"), 0.1 + i as f32 / 10.0);
    }
    assert_eq!(s.add("it's & 100 %").failed.len(), 0);
    let wanted = record(0.5, 4, &["it's <b> & \"c\""]);
    for name in &names {
        s.save(&s.dir.path().join("it's & 100 %").join(name), &wanted);
    }
    s.sync();
    let rows = s.all();
    assert_eq!(rows.len(), names.len());
    for row in rows {
        assert!(names.contains(&row.photo.name.as_str()), "{}", row.photo.name);
        assert!(!row.missing, "{}", row.photo.name);
        assert_eq!(s.catalog.record(row.id).unwrap().as_ref(), Some(&wanted), "{}", row.photo.name);
    }
}

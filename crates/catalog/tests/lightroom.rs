use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use rd_catalog::lightroom::{Lightroom, Plan, run};
use rd_catalog::{Catalog, Error, Scope};
use rd_sidecar::{Flag, Label, Record, Store, beside};
use rusqlite::Connection;

/// The parts of a catalog that are read, as Lightroom 6 writes them.
fn lightroom(path: &Path, size: u64) {
    let db = Connection::open(path).unwrap();
    db.execute_batch(
        "CREATE TABLE AgLibraryRootFolder (id_local INTEGER PRIMARY KEY, absolutePath);
         CREATE TABLE AgLibraryFolder (id_local INTEGER PRIMARY KEY, pathFromRoot, rootFolder);
         CREATE TABLE AgLibraryFile (id_local INTEGER PRIMARY KEY, baseName, extension, folder, importHash);
         CREATE TABLE Adobe_images (id_local INTEGER PRIMARY KEY, rootFile, rating, pick, colorLabels,
             orientation, masterImage, fileFormat);
         CREATE TABLE Adobe_imageDevelopSettings (image, hasDevelopAdjustmentsEx, text);
         CREATE TABLE AgLibraryKeyword (id_local INTEGER PRIMARY KEY, name);
         CREATE TABLE AgLibraryKeywordImage (image, tag);
         CREATE TABLE AgLibraryCollection (id_local INTEGER PRIMARY KEY, creationId, name);
         CREATE TABLE AgLibraryCollectionImage (collection, image);
         INSERT INTO AgLibraryRootFolder VALUES (1, '/Volumes/Photos/'), (2, 'D:/Empty/');
         INSERT INTO AgLibraryFolder VALUES (1, '2017/Trip/', 1), (2, '2017/Gone/', 1);
         INSERT INTO AgLibraryKeyword VALUES (1, NULL), (2, 'Horse');
         INSERT INTO AgLibraryKeywordImage VALUES (1, 2), (1, 1);
         INSERT INTO AgLibraryCollection VALUES (1, 'com.adobe.ag.library.collection', 'Best'),
             (2, 'com.adobe.ag.library.smart_collection', 'Five Stars'),
             (3, 'com.adobe.ag.library.collection', 'Nothing here');
         INSERT INTO AgLibraryCollectionImage VALUES (1, 1), (1, 2), (1, 5), (3, 5);",
    )
    .unwrap();
    let text = "s = { ProcessVersion = \"6.7\",\nExposure2012 = 0.5,\nCropLeft = 0.5,\nToneCurvePV2012 = { 0,\n0,\n255,\n255 } }\n";
    let plain = "s = { ProcessVersion = \"6.7\",\nExposure2012 = 0,\nLensProfileEnable = 1 }\n";
    type Photo<'a> = (i64, &'a str, i64, Option<f64>, f64, &'a str, u64, f64, &'a str);
    let photos: [Photo; 5] = [
        (1, "a", 1, Some(4.0), 1.0, "Rot", size, 1.0, text),
        (2, "b", 1, None, -1.0, "", size, -1.0, plain),
        // The same name, but another photo.
        (3, "c", 1, Some(5.0), 0.0, "", size + 1, 1.0, text),
        (4, "missing", 1, Some(5.0), 0.0, "", size, 1.0, text),
        (5, "a", 2, Some(1.0), 0.0, "", size, 1.0, text),
    ];
    for (id, name, folder, rating, pick, label, size, edited, text) in photos {
        let hash = format!("526690268:{name}.ARW:{size}");
        let values = rusqlite::params![id, name, folder, hash];
        db.execute("INSERT INTO AgLibraryFile VALUES (?1, ?2, 'ARW', ?3, ?4)", values).unwrap();
        let values = rusqlite::params![id, rating, pick, label];
        let sql = "INSERT INTO Adobe_images VALUES (?1, ?1, ?2, ?3, ?4, 'AB', NULL, 'RAW')";
        db.execute(sql, values).unwrap();
        let values = rusqlite::params![id, edited, text];
        db.execute("INSERT INTO Adobe_imageDevelopSettings VALUES (?1, ?2, ?3)", values).unwrap();
    }
    db.execute("INSERT INTO Adobe_images VALUES (9, 1, 5, 0, '', 'AB', 1, 'RAW')", []).unwrap();
}

fn take_over(ours: &Mutex<Catalog>, plan: &Plan, store: &Store) -> rd_catalog::import::Progress {
    let access =
        |work: &mut dyn FnMut(&mut Catalog) -> rd_catalog::Result<()>| work(&mut ours.lock().unwrap());
    run(plan, store, &AtomicBool::new(false), &access, &|_| ()).unwrap()
}

#[test]
fn photos_are_found_and_taken_over() {
    let dir = tempfile::tempdir().unwrap();
    // The user only has a part of the drive, without the year.
    let folder = dir.path().join("moved");
    std::fs::create_dir_all(folder.join("Trip")).unwrap();
    let photo = |name: &str| folder.join("Trip").join(name);
    for name in ["a.ARW", "b.arw", "c.ARW"] {
        std::fs::write(photo(name), vec![name.as_bytes()[0]; 1000]).unwrap();
    }
    let path = dir.path().join("My catalog #1.lrcat");
    lightroom(&path, 1000);
    let before = std::fs::read(&path).unwrap();

    let source = Lightroom::open(&path).unwrap();
    let summary = source.summary().unwrap();
    assert_eq!((summary.photos, summary.rated, summary.marked, summary.edited), (5, 4, 2, 4));
    assert_eq!((summary.roots.len(), summary.roots[0].photos), (1, 5));
    assert_eq!(summary.albums, ["Best", "Nothing here"]);
    let plan = Plan { catalog: path.clone(), folders: vec![(1, folder.clone())] };
    assert_eq!(source.count(&plan).unwrap(), [(1, 2)]);
    let elsewhere = Plan { folders: vec![(1, dir.path().to_owned())], ..plan.clone() };
    assert_eq!(source.count(&elsewhere).unwrap(), [(1, 0)]);

    // One photo has stars of ours already, they stay.
    let store = Store::new(None);
    store.save(&photo("b.arw"), &Record { rating: 2, ..Record::default() }).unwrap();
    let ours = Mutex::new(Catalog::open(Path::new(":memory:")).unwrap());
    for round in 0..2 {
        let progress = take_over(&ours, &plan, &store);
        assert_eq!((progress.total, progress.duplicates, progress.failed.len()), (2, round * 2, 0));
        let ours = ours.lock().unwrap();
        let rows = ours.photos(Scope::All).unwrap();
        let find = |name: &str| rows.iter().find(|r| r.photo.name == name).unwrap();
        let (a, b) = (find("a.ARW"), find("b.arw"));
        assert_eq!((a.record.rating, a.record.flag, a.record.label), (4, Flag::Pick, Label::Red));
        assert_eq!(a.record.keywords, ["Horse"]);
        assert_eq!((b.record.rating, b.record.flag), (2, Flag::Reject));
        // Albums contain the photos that were found, and are not created twice.
        let albums = ours.albums().unwrap();
        assert_eq!((albums.len(), albums[0].name.as_str(), albums[0].photos), (1, "Best", 2));
    }
    // Both is next to the photo as well, and the settings are only offered.
    assert_eq!(store.load(&photo("a.ARW")).unwrap().unwrap().rating, 4);
    let edit = store.foreign_settings(&photo("a.ARW")).unwrap().edit(Some([300, 200]), Some(1));
    assert_eq!((edit.exposure, edit.crop.rect.unwrap().width), (0.5, 0.5));
    assert_eq!(store.foreign_settings(&photo("b.arw")), None);
    assert!(!beside(&photo("c.ARW")).exists());

    assert_eq!(std::fs::read(&path).unwrap(), before);
    let files: Vec<PathBuf> = std::fs::read_dir(dir.path()).unwrap().flatten().map(|e| e.path()).collect();
    assert_eq!(files.len(), 2, "no traces next to the catalog: {files:?}");
}

#[test]
fn other_files_and_open_catalogs_are_refused() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x.lrcat");
    std::fs::write(&path, "no database").unwrap();
    assert!(Lightroom::open(&path).is_err());
    std::fs::remove_file(&path).unwrap();
    Connection::open(&path).unwrap().execute_batch("CREATE TABLE other (id)").unwrap();
    assert!(matches!(Lightroom::open(&path), Err(Error::Refused(_))));
    std::fs::write(dir.path().join("x.lrcat.lock"), "").unwrap();
    assert!(matches!(Lightroom::open(&path), Err(Error::Refused(e)) if e.contains("Lightroom")));
}

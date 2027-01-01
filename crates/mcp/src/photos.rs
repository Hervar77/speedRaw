//! Which photos may be used, searching them, and saving changes.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, PoisonError};

use rd_ai::Denoiser;
use rd_catalog::{Catalog, Scope};
use rd_core::{AiNoise, EditState, PhotoInfo, SourceImage};
use rd_i18n::tr;
use rd_library::{FolderSource, PhotoSource, subfolders};
use rd_pipeline::{BackendChoice, Engine};
use rd_presets::{Collection, Preset, built_in};
use rd_sidecar::{Flag, Label, Place, Record, Snapshot, Store, stamp};
use serde::Deserialize;

pub type Result<T, E = String> = std::result::Result<T, E>;

pub fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

/// What the user has allowed on the command line.
pub struct Access {
    pub edit: bool,
    pub export_folder: Option<PathBuf>,
    pub folders: Vec<PathBuf>,
    pub location: bool,
}

/// The few settings of the program that change how photos look.
#[derive(Deserialize)]
#[serde(default)]
struct Settings {
    language: String,
    use_gpu: bool,
    lens_correction: bool,
}

impl Default for Settings {
    fn default() -> Self {
        Self { language: rd_i18n::DEFAULT.to_owned(), use_gpu: true, lens_correction: true }
    }
}

type Opened = (PathBuf, Option<AiNoise>, Arc<SourceImage>);

pub struct Library {
    pub access: Access,
    catalog: Option<Mutex<Catalog>>,
    store: Store,
    presets: Collection,
    settings: Settings,
    engine: OnceLock<Engine>,
    /// Decoded photo used last, for trying several settings in a row.
    denoiser: Denoiser,
    /// The photo opened last, with the noise reduction it was opened with.
    source: Mutex<Option<Opened>>,
    /// State in which this server left a photo. Whatever else is found was made by the user and is
    /// kept as a snapshot before it is changed.
    left: Mutex<HashMap<PathBuf, EditState>>,
    /// One change at a time, reading and saving belong together.
    changing: Mutex<()>,
}

/// A panic elsewhere does not make the data unusable.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

pub struct Found {
    pub path: PathBuf,
    pub record: Record,
    pub info: PhotoInfo,
    pub missing: bool,
}

/// What to look for. Everything given has to match.
#[derive(Default)]
pub struct Wanted {
    pub words: Vec<String>,
    pub folder: Option<PathBuf>,
    pub album: Option<String>,
    pub keyword: Option<String>,
    pub min_rating: u8,
    pub flag: Option<Flag>,
    pub label: Option<Label>,
    pub edited: Option<bool>,
    /// Beginning of the capture time in EXIF format, inclusive.
    pub from: Option<String>,
    pub to: Option<String>,
}

impl Wanted {
    fn matches(&self, photo: &Found) -> bool {
        let (record, info) = (&photo.record, &photo.info);
        let same = |a: &str, b: &str| a.to_lowercase() == b.to_lowercase();
        let taken = info.taken.as_deref();
        let after = |from: &String| taken.is_some_and(|t| t >= from.as_str());
        // "2024:03:09" as the end includes the whole day.
        let before = |to: &String| taken.is_some_and(|t| t.get(..to.len()).unwrap_or(t) <= to.as_str());
        record.rating >= self.min_rating
            && self.flag.is_none_or(|f| f == record.flag)
            && self.label.is_none_or(|l| l == record.label)
            && self.edited.is_none_or(|e| e == (record.edit != EditState::default()))
            && self.keyword.as_ref().is_none_or(|k| record.keywords.iter().any(|r| same(r, k)))
            && self.from.as_ref().is_none_or(after)
            && self.to.as_ref().is_none_or(before)
            && (self.words.is_empty() || {
                let all = format!(
                    "{} {} {} {} {} {}",
                    photo.path.display(),
                    info.make,
                    info.model,
                    info.lens.as_deref().unwrap_or_default(),
                    taken.unwrap_or_default().replacen(':', "-", 2),
                    record.keywords.join(" "),
                )
                .to_lowercase();
                self.words.iter().all(|w| all.contains(&w.to_lowercase()))
            })
    }
}

impl Library {
    pub fn open(catalog: Option<&Path>, config: Option<&Path>, mut access: Access) -> anyhow::Result<Self> {
        let settings: Settings = config
            .and_then(|c| std::fs::read_to_string(c.join("settings.json")).ok())
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_default();
        rd_i18n::select(&settings.language);
        for folder in access.folders.iter_mut().chain(&mut access.export_folder) {
            *folder = std::path::absolute(&*folder)?;
        }
        // Looking must not create an empty catalog.
        let catalog = catalog.filter(|c| c.exists()).map(Catalog::open).transpose()?.map(Mutex::new);
        Ok(Self {
            access,
            catalog,
            // Tests must not touch the user's data.
            store: if cfg!(test) { Store::new(None) } else { Store::for_user() },
            presets: Collection::new(config.map(|c| c.join("presets"))),
            settings,
            engine: OnceLock::new(),
            denoiser: Denoiser::for_user(true),
            source: Mutex::default(),
            left: Mutex::default(),
            changing: Mutex::default(),
        })
    }

    fn catalog(&self) -> Option<MutexGuard<'_, Catalog>> {
        self.catalog.as_ref().map(lock)
    }

    fn need_catalog(&self) -> Result<MutexGuard<'_, Catalog>> {
        self.catalog().ok_or_else(|| "There is no catalog, only the folders given with --folder.".into())
    }

    /// The user's own presets first.
    pub fn presets(&self) -> Vec<Preset> {
        self.presets.load().into_iter().chain(built_in()).collect()
    }

    pub fn engine(&self) -> &Engine {
        self.engine.get_or_init(|| {
            let choice = if self.settings.use_gpu { BackendChoice::Auto } else { BackendChoice::Cpu };
            Engine::new(choice).unwrap_or_else(|_| Engine::cpu())
        })
    }

    /// The edit as it has to be rendered, see the setting for lens correction in the program.
    pub fn resolve(&self, mut edit: EditState) -> EditState {
        if !self.settings.lens_correction && edit.lens.enabled.is_none() {
            edit.lens.enabled = Some(false);
        }
        edit
    }

    /// Whether a folder is in the catalog or below a folder given on the command line.
    fn allows(&self, folder: &Path) -> Result<()> {
        let plain = folder.is_absolute() && !folder.components().any(|c| c == Component::ParentDir);
        if plain && let Some(catalog) = self.catalog() {
            let folders = catalog.folders().map_err(text)?;
            if folders.iter().any(|f| f.path == folder) {
                return Ok(());
            }
        }
        // Links must not lead out of the folders.
        let real = folder.canonicalize().map_err(|e| format!("{}: {e}", folder.display()))?;
        let below = |root: &PathBuf| root.canonicalize().is_ok_and(|r| real.starts_with(r));
        if self.access.folders.iter().any(below) {
            return Ok(());
        }
        Err(format!(
            "{}: neither in the catalog nor in a folder given with --folder. Only the user can change that.",
            folder.display()
        ))
    }

    /// Checks that a photo exists and may be used.
    pub fn photo(&self, path: &str) -> Result<PathBuf> {
        let path = PathBuf::from(path);
        self.allows(path.parent().unwrap_or(&path))?;
        if !rd_raw::is_supported(&path) || !path.is_file() {
            return Err(format!("{}: no such photo", path.display()));
        }
        Ok(path)
    }

    /// Folders of the catalog with their number of photos, albums and keywords.
    pub fn overview(&self) -> Result<serde_json::Value> {
        let mut answer = serde_json::json!({ "extra_folders": self.access.folders });
        if let Some(catalog) = self.catalog() {
            let folders = catalog.folders().map_err(text)?;
            let folders: Vec<_> = folders
                .iter()
                .map(|f| serde_json::json!({ "path": f.path, "photos": f.photos, "missing": f.missing }))
                .collect();
            let albums = catalog.albums().map_err(text)?;
            let albums: Vec<_> =
                albums.iter().map(|a| serde_json::json!({ "name": a.name, "photos": a.photos, "fills_itself": a.rule.is_some() })).collect();
            answer["catalog"] = serde_json::json!({
                "photos": catalog.count().map_err(text)?,
                "folders": folders,
                "albums": albums,
                "keywords": catalog.keywords().map_err(text)?,
            });
        }
        Ok(answer)
    }

    pub fn subfolders(&self, folder: &str) -> Result<Vec<PathBuf>> {
        let folder = Path::new(folder);
        self.allows(folder)?;
        Ok(subfolders(folder))
    }

    /// Photos that match, oldest first.
    pub fn search(&self, wanted: &Wanted) -> Result<Vec<Found>> {
        let mut scope = Scope::All;
        if let Some(folder) = &wanted.folder {
            let listed = match self.catalog() {
                Some(c) => c.folders().map_err(text)?.into_iter().find(|f| f.path == *folder),
                None => None,
            };
            match listed {
                Some(folder) => scope = Scope::Folder(folder.id),
                None => return self.search_folder(folder, wanted),
            }
        }
        let catalog = self.need_catalog()?;
        let in_album = match &wanted.album {
            None => None,
            Some(name) => {
                let albums = catalog.albums().map_err(text)?;
                let album = albums.iter().find(|a| a.name == *name);
                let id = album.ok_or_else(|| format!("There is no album “{name}”."))?.id;
                let rows = catalog.photos(Scope::Album(id)).map_err(text)?;
                Some(rows.into_iter().map(|r| r.id).collect::<HashSet<i64>>())
            }
        };
        let rows = catalog.photos(scope).map_err(text)?;
        Ok(rows
            .into_iter()
            .filter(|r| in_album.as_ref().is_none_or(|a| a.contains(&r.id)))
            .map(|r| Found { path: r.photo.path, record: r.record, info: r.info, missing: r.missing })
            .filter(|f| wanted.matches(f))
            .collect())
    }

    fn search_folder(&self, folder: &Path, wanted: &Wanted) -> Result<Vec<Found>> {
        self.allows(folder)?;
        if wanted.album.is_some() {
            return Err("Albums only contain photos of the catalog.".into());
        }
        let photos = FolderSource::new(folder).photos().map_err(text)?;
        let mut found: Vec<Found> = photos
            .into_iter()
            .map(|p| Found {
                // Unreadable ones are reported once they are used.
                record: self.store.load(&p.path).ok().flatten().unwrap_or_default(),
                info: rd_raw::load_info(&p.path).unwrap_or_default(),
                path: p.path,
                missing: false,
            })
            .filter(|f| wanted.matches(f))
            .collect();
        found.sort_by(|a, b| (&a.info.taken, &a.path).cmp(&(&b.info.taken, &b.path)));
        Ok(found)
    }

    pub fn record(&self, photo: &Path) -> Result<Record> {
        Ok(self.store.load(photo).map_err(text)?.unwrap_or_default())
    }

    pub fn source(&self, photo: &Path) -> Result<Arc<SourceImage>> {
        let ai = self.record(photo)?.edit.noise.ai;
        if let Some((path, noise, image)) = &*lock(&self.source)
            && path == photo
            && *noise == ai
        {
            return Ok(image.clone());
        }
        let mut image = rd_raw::load(photo).map_err(|e| format!("{}: {e}", photo.display()))?;
        self.denoiser.apply(&mut image, photo, ai)?;
        let image = Arc::new(image);
        *lock(&self.source) = Some((photo.to_owned(), ai, image.clone()));
        Ok(image)
    }

    /// Changes what is stored about a photo. The state of the user is kept as a snapshot if the edit
    /// changes. Returns its name.
    pub fn change(
        &self,
        photo: &Path,
        change: impl FnOnce(&mut Record) -> Result<()>,
    ) -> Result<Option<String>> {
        if !self.access.edit {
            return Err("Changes are not allowed. The user can start the server with --allow-edit.".into());
        }
        let _changing = lock(&self.changing);
        let mut record = self.record(photo)?;
        let before = record.clone();
        change(&mut record)?;
        if record == before {
            return Ok(None);
        }
        let mut kept = None;
        if record.edit != before.edit && lock(&self.left).get(photo) != Some(&before.edit) {
            let used = |name: &String| before.snapshots.iter().any(|s| s.name == *name);
            let name = (1..).map(|n| rd_i18n::tr!("Before AI edit {n}", n)).find(|n| !used(n));
            let name = name.unwrap_or_else(|| tr("Before AI edit").to_owned());
            record.snapshots.push(Snapshot { name: name.clone(), edit: before.edit });
            kept = Some(name);
        }
        let place = self.store.save(photo, &record).map_err(text)?;
        lock(&self.left).insert(photo.to_owned(), record.edit.clone());
        if let Some(mut catalog) = self.catalog() {
            let beside = place != Place::Fallback;
            catalog.saved(photo, &record, stamp(photo).as_deref(), beside).map_err(text)?;
        }
        Ok(kept)
    }

    /// Creates the album if there is none of this name. Returns the number of photos added.
    pub fn add_to_album(&self, name: &str, photos: &[PathBuf]) -> Result<usize> {
        if !self.access.edit {
            return Err("Changes are not allowed. The user can start the server with --allow-edit.".into());
        }
        if name.trim().is_empty() {
            return Err("The album needs a name.".into());
        }
        let mut catalog = self.need_catalog()?;
        let wanted: HashSet<&PathBuf> = photos.iter().collect();
        let rows = catalog.photos(Scope::All).map_err(text)?;
        let ids: Vec<i64> = rows.iter().filter(|r| wanted.contains(&r.photo.path)).map(|r| r.id).collect();
        if ids.is_empty() {
            return Err("None of these photos is in the catalog. The user has to import them first.".into());
        }
        let albums = catalog.albums().map_err(text)?;
        let album = match albums.iter().find(|a| a.name == name.trim()) {
            Some(album) if album.rule.is_some() => {
                return Err(format!(
                    "The album “{}” fills itself, photos cannot be added to it.",
                    album.name
                ));
            }
            Some(album) => album.id,
            None => catalog.create_album(name).map_err(text)?,
        };
        catalog.add_to_album(album, &ids).map_err(text)?;
        Ok(ids.len())
    }
}

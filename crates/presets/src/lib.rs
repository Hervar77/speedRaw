//! Presets: stored slider values to apply to other photos. Your own ones are individual JSON files
//! in the settings folder, so they can be passed on.

mod built_in;

pub use built_in::{Group, built_in, groups};
use rd_i18n::tr;
use std::io::{self, Write};
use std::path::PathBuf;

use rd_core::{EditState, Parts};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Preset {
    pub name: String,
    /// Which groups of sliders the preset sets.
    pub parts: Parts,
    pub edit: EditState,
}

impl Preset {
    pub fn apply(&self, edit: &EditState) -> EditState {
        edit.with(&self.edit, self.parts)
    }

    /// 1 is the preset as it was saved, see [`EditState::toward`].
    pub fn apply_with(&self, edit: &EditState, strength: f32) -> EditState {
        edit.toward(&self.apply(edit), strength)
    }
}

/// A user's own presets.
#[derive(Debug, Clone)]
pub struct Collection {
    folder: Option<PathBuf>,
}

impl Collection {
    pub fn for_user() -> Self {
        Self { folder: dirs::config_dir().map(|d| d.join(rd_core::APP_FOLDER).join("presets")) }
    }

    /// `None`: read nothing and store nothing.
    pub fn new(folder: Option<PathBuf>) -> Self {
        Self { folder }
    }

    /// Alphabetically. Unreadable files are skipped.
    pub fn load(&self) -> Vec<Preset> {
        let files = self.folder.as_ref().and_then(|f| std::fs::read_dir(f).ok());
        let mut presets: Vec<Preset> = files
            .into_iter()
            .flatten()
            .flatten()
            .filter(|e| e.path().extension().is_some_and(|x| x == "json"))
            .filter_map(|e| serde_json::from_str(&std::fs::read_to_string(e.path()).ok()?).ok())
            .collect();
        presets.sort_by_key(|p: &Preset| p.name.to_lowercase());
        presets
    }

    fn file(&self, name: &str) -> io::Result<PathBuf> {
        let folder = self.folder.as_ref().ok_or_else(|| io::Error::other(tr("No folder for presets")))?;
        // Only harmless characters in the file name, the real name is in the file. The suffix
        // separates names that differ only in special characters.
        let safe: String = name.chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).take(60).collect();
        let mark = name.bytes().fold(5381u32, |h, b| h.wrapping_mul(33) ^ u32::from(b));
        Ok(folder.join(format!("{safe}-{mark:08x}.json")))
    }

    /// Replaces a preset of the same name.
    pub fn save(&self, preset: &Preset) -> io::Result<()> {
        let path = self.file(&preset.name)?;
        let folder = path.parent().expect("always lies in a folder");
        std::fs::create_dir_all(folder)?;
        let mut file = tempfile::Builder::new().prefix(".new-").tempfile_in(folder)?;
        file.write_all(&serde_json::to_vec_pretty(preset)?)?;
        file.persist(path).map_err(|e| e.error)?;
        Ok(())
    }

    pub fn delete(&self, name: &str) -> io::Result<()> {
        std::fs::remove_file(self.file(name)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_load_replace_delete() {
        let dir = tempfile::tempdir().unwrap();
        let collection = Collection::new(Some(dir.path().join("presets")));
        assert!(collection.load().is_empty());
        let mut preset = Preset {
            name: "../Bad: näme?".into(),
            parts: Parts { light: true, ..Parts::NONE },
            edit: EditState { exposure: 0.7, ..Default::default() },
        };
        collection.save(&preset).unwrap();
        collection.save(&Preset { name: "Other".into(), ..preset.clone() }).unwrap();
        preset.edit.exposure = -1.0;
        collection.save(&preset).unwrap();
        std::fs::write(dir.path().join("presets/broken.json"), "{").unwrap();
        let loaded = collection.load();
        assert_eq!(loaded.len(), 2);
        assert_eq!(loaded.iter().find(|p| p.name == preset.name), Some(&preset));
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1, "nothing outside the folder");
        collection.delete(&preset.name).unwrap();
        assert_eq!(collection.load().len(), 1);
    }

    #[test]
    fn groups_are_short_and_names_unique() {
        let groups = groups();
        assert!(groups.iter().all(|g| (2..=8).contains(&g.presets.len())));
        let mut names: Vec<String> = built_in().into_iter().map(|p| p.name).collect();
        let count = names.len();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), count);
    }

    #[test]
    fn film_keeps_the_light_the_user_has_set() {
        let edit = EditState { exposure: 0.7, highlights: -40.0, ..Default::default() };
        for group in &groups()[3..] {
            for preset in &group.presets {
                let new = preset.apply(&edit);
                assert_eq!((new.exposure, new.highlights), (0.7, -40.0), "{}", preset.name);
                assert_ne!(preset.apply_with(&edit, 0.5), new);
            }
        }
    }

    #[test]
    fn built_in_presets_leave_the_rest_alone() {
        let mut edit = EditState { exposure: 1.0, ..Default::default() };
        edit.crop.angle = 2.0;
        for preset in built_in() {
            let new = preset.apply(&edit);
            assert_ne!(new, edit, "{} changes nothing", preset.name);
            assert_eq!(new.crop, edit.crop);
            assert_eq!(new.white_balance, edit.white_balance);
        }
    }
}

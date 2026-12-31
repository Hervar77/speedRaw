//! Presets: stored slider values to apply to other photos. Your own ones are individual JSON files
//! in the settings folder, so they can be passed on.

use rd_i18n::{mark, tr};
use std::io::{self, Write};
use std::path::PathBuf;

use rd_core::{EditState, Grading, Grain, NoiseEdit, Parts, Sharpening, Tint, Vignette};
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
        let mut file = tempfile::Builder::new().prefix(".neu-").tempfile_in(folder)?;
        file.write_all(&serde_json::to_vec_pretty(preset)?)?;
        file.persist(path).map_err(|e| e.error)?;
        Ok(())
    }

    pub fn delete(&self, name: &str) -> io::Result<()> {
        std::fs::remove_file(self.file(name)?)
    }
}

/// Presets that ship with the program, all designed independently.
pub fn built_in() -> Vec<Preset> {
    let look = Parts { light: true, curve: true, color: true, effects: true, ..Parts::NONE };
    let color = Parts { color: true, ..Parts::NONE };
    let make = |name: &str, parts: Parts, edit: EditState| Preset { name: name.into(), parts, edit };
    let plain = EditState::default;
    let tint = |hue, saturation| Tint { hue, saturation, luminance: 0.0 };

    let mut gray = EditState { saturation: -100.0, contrast: 12.0, ..plain() };
    gray.mixer.luminance = [10.0, 15.0, 10.0, -5.0, -10.0, -25.0, 0.0, 0.0];
    let mut strong_gray = EditState {
        saturation: -100.0,
        contrast: 35.0,
        clarity: 30.0,
        blacks: -20.0,
        whites: 15.0,
        grain: Grain { amount: 25.0, size: 30.0 },
        ..plain()
    };
    strong_gray.mixer.luminance = [25.0, 20.0, 15.0, -20.0, -30.0, -60.0, -20.0, 0.0];
    let mut landscape = EditState {
        clarity: 20.0,
        texture: 20.0,
        dehaze: 12.0,
        vibrance: 25.0,
        highlights: -30.0,
        shadows: 20.0,
        ..plain()
    };
    landscape.mixer.luminance[5] = -20.0;
    landscape.mixer.saturation[3] = 10.0;
    let mut matte = EditState { contrast: -10.0, vibrance: -10.0, ..plain() };
    matte.curves.master = vec![[0.0, 0.08], [0.25, 0.24], [0.75, 0.77], [1.0, 0.96]];
    matte.grading =
        Grading { shadows: tint(240.0, 12.0), highlights: tint(75.0, 10.0), ..Grading::default() };

    vec![
        make(mark("Vivid"), look, EditState { contrast: 20.0, vibrance: 35.0, clarity: 12.0, ..plain() }),
        make(
            mark("Soft"),
            look,
            EditState { contrast: -15.0, highlights: -25.0, shadows: 25.0, clarity: -10.0, ..plain() },
        ),
        make(mark("Landscape"), look, landscape),
        make(
            mark("Portrait"),
            look,
            EditState {
                texture: -25.0,
                clarity: -10.0,
                shadows: 15.0,
                highlights: -15.0,
                vibrance: 8.0,
                ..plain()
            },
        ),
        make(mark("Matte"), look, matte),
        make(mark("Black and white"), look, gray),
        make(mark("Black and white, strong"), look, strong_gray),
        make(
            mark("Warm light"),
            color,
            EditState {
                grading: Grading {
                    midtones: tint(65.0, 15.0),
                    highlights: tint(80.0, 30.0),
                    ..Grading::default()
                },
                vibrance: 10.0,
                ..plain()
            },
        ),
        make(
            mark("Cool shadows"),
            color,
            EditState { grading: Grading { shadows: tint(245.0, 35.0), ..Grading::default() }, ..plain() },
        ),
        make(
            mark("High ISO"),
            Parts { detail: true, ..Parts::NONE },
            EditState {
                noise: NoiseEdit { luminance: 45.0, detail: 50.0, color: Some(40.0), ai: None },
                sharpening: Sharpening { amount: Some(40.0), masking: 30.0, ..Sharpening::default() },
                ..plain()
            },
        ),
        make(
            mark("Dark corners"),
            Parts { effects: true, ..Parts::NONE },
            EditState { vignette: Vignette { amount: -35.0, ..Vignette::default() }, ..plain() },
        ),
    ]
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

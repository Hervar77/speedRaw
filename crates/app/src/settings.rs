//! The user's settings and their window.

use std::io;
use std::path::{Path, PathBuf};

use eframe::egui::{self, ComboBox};
use rd_core::EditState;
use rd_i18n::tr;
use serde::{Deserialize, Serialize};

use crate::app::App;
use crate::develop::name_list;
use crate::dialog;
use crate::export_dialog::ExportSettings;
use crate::imprint::{Author, Watermark};
use crate::manage::Purpose;
use crate::proof::ProofSettings;

/// Folder name for settings, catalog and cache.
pub const FOLDER: &str = rd_core::APP_FOLDER;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    /// Language code, see [`rd_i18n::languages`].
    pub language: String,
    pub monitor: MonitorProfile,
    /// Compute on the graphics card, if there is a usable one.
    pub use_gpu: bool,
    /// Correct the lens of raw photos without being asked.
    pub lens_correction: bool,
    /// Analyze photos for keywords and search by content, if the model is there.
    pub ai: bool,
    /// Find faces and recognize people. Has to be switched on by the user.
    pub people: bool,
    /// Offer settings other programs have stored with the photos.
    pub offer_settings: bool,
    pub proof: ProofSettings,
    /// Written into exported photos.
    pub author: Author,
    pub watermark: Watermark,
    pub export: ExportSettings,
}

/// Where the color profile of the monitor comes from.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub enum MonitorProfile {
    /// From the system.
    #[default]
    Automatic,
    /// Show sRGB unchanged.
    Off,
    File(PathBuf),
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            language: rd_i18n::DEFAULT.to_owned(),
            monitor: MonitorProfile::default(),
            use_gpu: true,
            lens_correction: true,
            ai: true,
            people: false,
            offer_settings: true,
            proof: ProofSettings::default(),
            author: Author::default(),
            watermark: Watermark::default(),
            export: ExportSettings::default(),
        }
    }
}

pub fn folder() -> Option<PathBuf> {
    // Tests must not touch the user's settings.
    if cfg!(test) { None } else { dirs::config_dir().map(|d| d.join(FOLDER)) }
}

impl Settings {
    /// Missing or broken files result in the defaults.
    pub fn load(folder: Option<&Path>) -> Self {
        folder
            .and_then(|f| std::fs::read_to_string(f.join("settings.json")).ok())
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    /// The edit as it has to be rendered. What is stored stays open where the user decided nothing.
    pub fn resolve(&self, mut edit: EditState) -> EditState {
        if !self.lens_correction && edit.lens.enabled.is_none() {
            edit.lens.enabled = Some(false);
        }
        edit
    }

    /// Like [`Self::resolve`] for thumbnails. Untouched photos show the picture from the camera.
    pub fn resolve_thumbnail(&self, edit: EditState) -> EditState {
        if edit == EditState::default() { edit } else { self.resolve(edit) }
    }

    pub fn save(&self, folder: Option<&Path>) -> io::Result<()> {
        let Some(folder) = folder else { return Ok(()) };
        std::fs::create_dir_all(folder)?;
        // Never leave half a file behind.
        let temporary = folder.join("settings.json.new");
        std::fs::write(&temporary, serde_json::to_vec_pretty(self)?)?;
        std::fs::rename(temporary, folder.join("settings.json"))
    }
}

/// Page of the settings window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Page {
    General,
    Export,
    Ai,
}

/// Enough for the longer page with all of its buttons.
const PAGE_HEIGHT: f32 = 580.0;

impl App {
    pub fn settings_window(&mut self, ctx: &egui::Context) {
        if !self.settings_open {
            return;
        }
        let before = self.settings.clone();
        let mut open = true;
        let mut choose = false;
        let mut use_gpu = self.use_gpu;
        dialog::show(ctx, tr("Settings"), &mut open, 480.0, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut self.settings_page, Page::General, tr("General"));
                ui.selectable_value(&mut self.settings_page, Page::Export, tr("Author and watermark"));
                ui.selectable_value(&mut self.settings_page, Page::Ai, tr("Artificial intelligence"));
            });
            ui.add_space(8.0);
            dialog::page(ui, PAGE_HEIGHT, |ui| {
                match self.settings_page {
                    Page::General => {}
                    Page::Export => return self.imprint_settings(ui),
                    Page::Ai => return self.ai_settings(ui),
                }
                dialog::group(ui, tr("Language"), |ui| {
                    let languages = rd_i18n::languages();
                    let name =
                        |code: &str| languages.iter().find(|l| l.0 == code).map_or("English", |l| &l.1);
                    let list = ComboBox::from_id_salt("language")
                        .selected_text(name(&self.settings.language))
                        .width(240.0)
                        .show_ui(ui, |ui| {
                            for (code, name) in &languages {
                                ui.selectable_value(&mut self.settings.language, code.clone(), name);
                            }
                        });
                    name_list(&list.response, tr("Language"));
                });
                dialog::group(ui, tr("Color profile of the monitor"), |ui| {
                    let monitor = &mut self.settings.monitor;
                    ui.radio_value(monitor, MonitorProfile::Automatic, tr("From the system"));
                    ui.radio_value(monitor, MonitorProfile::Off, tr("None, show sRGB"));
                    if ui.radio(matches!(monitor, MonitorProfile::File(_)), tr("From a file")).clicked() {
                        choose = true;
                    }
                    if let MonitorProfile::File(path) = monitor {
                        choose |= dialog::folder(ui, Some(path), tr("Change"));
                    }
                    dialog::hint(ui, self.screen.description());
                });
                dialog::group(ui, tr("Lens correction"), |ui| {
                    let text = tr("Correct raw photos automatically");
                    ui.checkbox(&mut self.settings.lens_correction, text);
                    dialog::hint(
                        ui,
                        tr(
                            "Applies to all raw photos for which you have not decided it yourself under “Optics”. JPEG and other finished pictures have usually been corrected by the camera.",
                        ),
                    );
                });
                dialog::group(ui, tr("Other programs"), |ui| {
                    let text = tr("Offer develop settings of other programs");
                    ui.checkbox(&mut self.settings.offer_settings, text);
                });
                dialog::group(ui, tr("Compute on"), |ui| {
                    ui.add_enabled_ui(self.gpu.is_some(), |ui| {
                        ui.radio_value(&mut use_gpu, true, tr("Graphics card (GPU), much faster"))
                            .on_disabled_hover_text(tr("No usable graphics card found"));
                    });
                    ui.radio_value(&mut use_gpu, false, tr("Processor (CPU)"));
                });
            });
        });
        if choose {
            self.pick(ctx, Purpose::MonitorProfile, false);
        }
        self.settings_open = open;
        if self.settings != before {
            self.apply_settings();
        }
        if self.settings.lens_correction != before.lens_correction {
            self.lens_correction_changed();
        }
        if use_gpu != self.use_gpu {
            self.use_gpu(use_gpu);
        }
    }

    pub fn apply_settings(&mut self) {
        rd_i18n::select(&self.settings.language);
        self.screen.forget();
        self.save_settings();
    }

    pub fn save_settings(&mut self) {
        if let Err(e) = self.settings.save(folder().as_deref()) {
            self.notice = Some((rd_i18n::tr!("Settings not saved: {e}", e), true));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_survive_and_broken_files_are_ignored() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("new/folder");
        assert_eq!(Settings::load(Some(&folder)), Settings::default());
        let settings = Settings {
            language: "de".into(),
            monitor: MonitorProfile::File("/x.icc".into()),
            use_gpu: false,
            lens_correction: false,
            ai: false,
            people: true,
            offer_settings: false,
            proof: ProofSettings { profile: Some("/p.icc".into()), paper: true, ..Default::default() },
            author: Author { name: "A".into(), ..Default::default() },
            watermark: Watermark { text: "B".into(), size: 30.0, ..Default::default() },
            export: ExportSettings { fixed: true, folder: Some("/e".into()), ..Default::default() },
        };
        settings.save(Some(&folder)).unwrap();
        assert_eq!(Settings::load(Some(&folder)), settings);
        std::fs::write(folder.join("settings.json"), "{\"language\":").unwrap();
        assert_eq!(Settings::load(Some(&folder)), Settings::default());
    }
    #[test]
    fn automatic_lens_correction_can_be_turned_off() {
        let (on, off) = (Settings::default(), Settings { lens_correction: false, ..Settings::default() });
        let edited = |enabled| {
            let mut edit = EditState { exposure: 1.0, ..Default::default() };
            edit.lens.enabled = enabled;
            edit
        };
        assert_eq!(on.resolve(edited(None)), edited(None));
        assert_eq!(off.resolve(edited(None)), edited(Some(false)));
        // A decision for one photo counts more.
        assert_eq!(off.resolve(edited(Some(true))), edited(Some(true)));
        assert_eq!(off.resolve_thumbnail(EditState::default()), EditState::default());
        assert_eq!(off.resolve_thumbnail(edited(None)), edited(Some(false)));
    }
}

//! Bar above the grid with the most common commands for the selected photos.

use eframe::egui::{self, Id, Ui};
use rd_export::{focus, hdr, panorama};
use rd_i18n::tr;

use crate::app::App;
use crate::browser::{Action, can_merge, projections};
use crate::looks::preset_menu;
use crate::saver::Merge;
use crate::survey;
use crate::widgets::{Icon, icon_button};

impl App {
    pub fn action_bar(&mut self, ui: &mut Ui) {
        let count = self.targets().len();
        let edited = self.targets().iter().any(|i| self.is_edited(*i));
        let targets = self.targets();
        let mergeable = |most| can_merge(targets.iter().map(|i| &self.photos()[*i]), most);
        let comparable = self.can_survey();
        let deep = mergeable(focus::MAX_PHOTOS);
        let (hdr, wide) = (mergeable(hdr::MAX_PHOTOS), mergeable(panorama::MAX_PHOTOS));
        let mut action = None;
        // Without enough room, the less common commands move into a menu. Texts are wider in some
        // languages, so the width is measured.
        let id = Id::unique("actions width").with(&self.settings.language);
        let needed: [f32; 2] = ui.data(|d| d.get_temp(id)).unwrap_or_default();
        let stage = needed.iter().take_while(|width| **width > ui.available_width()).count();
        let narrow = stage > 0;
        ui.horizontal_centered(|ui| {
            let start = ui.cursor().left();
            if icon_button(ui, Icon::Folder, tr("Left panel on/off"), self.folders_open).clicked() {
                self.folders_open = !self.folders_open;
            }
            ui.separator();
            ui.add_enabled_ui(count > 0, |ui| {
                if icon_button(ui, Icon::RotateLeft, tr("Rotate left (Shift + R)"), false).clicked() {
                    action = Some(Action::Rotate(false));
                }
                if icon_button(ui, Icon::RotateRight, tr("Rotate right (R)"), false).clicked() {
                    action = Some(Action::Rotate(true));
                }
                ui.separator();
                ui.menu_button(tr("Apply preset"), |ui| {
                    if let Some(i) = preset_menu(ui, &self.looks.names()) {
                        action = Some(Action::Preset(i));
                    }
                });
                let mut command = |ui: &mut Ui, enabled: bool, text: &str, hint: &str, chosen: Action| {
                    if ui.add_enabled(enabled, egui::Button::new(text)).on_hover_text(hint).clicked() {
                        action = Some(chosen);
                    }
                };
                let paste = self.looks.copied.is_some();
                let edits = |ui: &mut Ui| {
                    command(ui, true, tr("Copy settings …"), tr("Ctrl + Shift + C"), Action::CopyEdit);
                    command(ui, paste, tr("Paste settings"), tr("Ctrl + Shift + V"), Action::PasteEdit);
                    command(ui, edited, tr("Reset edits"), tr("Ctrl + Z undoes it"), Action::ResetEdit);
                };
                if narrow {
                    ui.menu_button(tr("Edits"), edits);
                } else {
                    let mut edits = edits;
                    edits(ui);
                }
                ui.separator();
                let hint = tr!("Shows 2 to {n} selected photos side by side (N)", survey::MAX_PHOTOS);
                let compare = ui.add_enabled(comparable, egui::Button::new(tr("Compare")));
                if compare.on_hover_text(&hint).on_disabled_hover_text(&hint).clicked() {
                    action = Some(Action::Survey);
                }
                let mut merge = None;
                let mut merges = |ui: &mut Ui| {
                let hint = tr!("Merges 2 to {n} raw photos with different exposures", hdr::MAX_PHOTOS);
                let button = ui.add_enabled(hdr, egui::Button::new("HDR"));
                if button.on_hover_text(&hint).on_disabled_hover_text(&hint).clicked() {
                    merge = Some(Action::Merge(Merge::Hdr));
                }
                ui.add_enabled_ui(wide, |ui| {
                    let hint = tr!("Joins 2 to {n} overlapping raw photos", panorama::MAX_PHOTOS);
                    let menu = ui.menu_button(tr("Panorama"), |ui| {
                        for (projection, name, hint) in projections() {
                            if ui.button(name).on_hover_text(hint).clicked() {
                                merge = Some(Action::Merge(Merge::Panorama(projection)));
                                ui.close();
                            }
                        }
                    });
                    menu.response.on_hover_text(&hint).on_disabled_hover_text(&hint);
                });
                let hint = tr!(
                    "Joins 2 to {n} raw photos with the focus at different distances into one that is sharp all over",
                    focus::MAX_PHOTOS
                );
                let join = ui.add_enabled(deep, egui::Button::new(tr("Focus stacking")));
                if join.on_hover_text(&hint).on_disabled_hover_text(&hint).clicked() {
                    merge = Some(Action::Merge(Merge::Focus));
                }
                };
                if stage > 1 {
                    ui.menu_button(tr("Merge"), merges);
                } else {
                    merges(ui);
                }
                action = merge.or(action.take());
            });
            let width = ui.min_rect().right() - start;
            if needed.get(stage).is_some_and(|needed| *needed != width) {
                let mut needed = needed;
                needed[stage] = width;
                ui.data_mut(|d| d.insert_temp(id, needed));
                ui.ctx().request_repaint();
            }
        });
        if let Some(action) = action {
            self.act(action);
        }
    }
}

//! Soft proof: shows the open photo as it will look in another color space or on paper.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};

use eframe::egui::{self, Align, Color32, ComboBox, Layout, Ui};
use rd_core::Lut;
use rd_export::{Color, Intent, OwnProfile, installed_print_profiles};
use rd_i18n::tr;
use rd_pipeline::Proof;
use serde::{Deserialize, Serialize};

use crate::app::{App, View};
use crate::compare::Compare;
use crate::develop::name_list;
use crate::manage::Purpose;
use crate::theme;

/// What is remembered for the next time.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ProofSettings {
    pub profile: Option<PathBuf>,
    pub perceptual: bool,
    /// Show the tone of the paper and how weak black is on it.
    pub paper: bool,
    /// Mark colors that cannot be printed.
    pub mark: bool,
}

/// What a table was computed for.
type Key = (Color, bool, Option<Arc<Lut>>);

#[derive(Default)]
pub struct Proofing {
    pub on: bool,
    pub color: Color,
    table: Option<(Key, Arc<Lut>)>,
    /// Profiles of printers and papers on this computer.
    installed: Vec<(String, PathBuf)>,
    search: Option<Receiver<Vec<(String, PathBuf)>>>,
    error: Option<String>,
}

pub fn name(color: &Color) -> String {
    match color {
        Color::Srgb => "sRGB".to_owned(),
        Color::DisplayP3 => "Display P3".to_owned(),
        Color::AdobeRgb => tr("Compatible with Adobe RGB (1998)").to_owned(),
        Color::ProPhoto => "ProPhoto RGB".to_owned(),
        Color::Own(profile, _) => profile.name.clone(),
    }
}

impl App {
    /// The proof, unless the photo is shown without it.
    pub fn proof(&self) -> Option<Proof> {
        let shown = self.proofing.on && self.crop.is_none() && self.compare != Compare::Before;
        let (_, table) = self.proofing.table.as_ref().filter(|_| shown)?;
        Some(Proof { table: table.clone(), mark: self.settings.proof.mark })
    }

    /// Color of the paper, for the area around the photo.
    pub fn paper_color(&self) -> Option<Color32> {
        let proof = self.proof().filter(|_| self.settings.proof.paper && self.proofing.color.is_print())?;
        let [r, g, b] = proof.table.apply([1.0; 3]).map(|v| (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8);
        Some(Color32::from_rgb(r, g, b))
    }

    pub fn toggle_proof(&mut self) {
        self.proofing.on = !self.proofing.on;
        if self.proofing.on && self.proofing.search.is_none() && self.proofing.installed.is_empty() {
            let (sender, receiver) = channel();
            self.proofing.search = Some(receiver);
            std::thread::spawn(move || {
                let _ = sender.send(installed_print_profiles());
            });
            if let Some(path) = self.settings.proof.profile.clone() {
                self.proof_with(path);
            }
        }
        self.proof_changed();
    }

    /// Uses a profile from a file.
    pub fn proof_with(&mut self, path: PathBuf) {
        match OwnProfile::load(&path) {
            Ok(profile) => {
                let intent =
                    if self.settings.proof.perceptual { Intent::Perceptual } else { Intent::Relative };
                self.proofing.color = Color::Own(profile.into(), intent);
                self.proofing.error = None;
                self.settings.proof.profile = Some(path);
                self.save_settings();
            }
            Err(e) => self.proofing.error = Some(format!("{}: {e}", path.display())),
        }
        self.proof_changed();
    }

    fn proof_changed(&mut self) {
        self.update_proof();
        // The other picture of a comparison is another one now.
        self.before_detail.shown = None;
        if self.view == View::Photo {
            self.render(false);
        }
    }

    /// Once per frame, because the monitor may have changed as well.
    pub fn update_proof(&mut self) {
        if let Some(found) = self.proofing.search.as_ref().and_then(|s| s.try_recv().ok()) {
            (self.proofing.installed, self.proofing.search) = (found, None);
        }
        if !self.proofing.on {
            return;
        }
        let paper = self.settings.proof.paper;
        let same = |(color, was, monitor): &Key| {
            let pointer = |m: &Option<Arc<Lut>>| m.as_ref().map(Arc::as_ptr);
            *color == self.proofing.color && *was == paper && pointer(monitor) == pointer(&self.screen.table)
        };
        if self.proofing.table.as_ref().is_some_and(|(key, _)| same(key)) {
            return;
        }
        let key = (self.proofing.color.clone(), paper, self.screen.table.clone());
        let table = key.0.proof(paper, key.2.as_deref());
        if table.is_none() {
            self.proofing.error = Some(tr("This is not a usable color profile").into());
        }
        self.proofing.table = table.map(|table| (key, Arc::new(table)));
        if self.view == View::Photo {
            self.render(false);
        }
    }

    /// Whoever looks at a proof wants to export with the same profile.
    pub fn open_export(&mut self) {
        let color = &self.proofing.color;
        let possible = !matches!(color, Color::Own(profile, _) if !profile.for_export);
        if self.view == View::Photo && self.proofing.on && possible {
            self.export.use_color(color.clone());
        }
        self.export.open = true;
    }

    /// Settings of the proof, above the photo.
    pub fn proof_bar(&mut self, ui: &mut Ui) {
        if !self.proofing.on || self.crop.is_some() {
            return;
        }
        let (old, before) = (self.proofing.color.clone(), self.settings.proof.clone());
        let (mut file, mut choose, mut close) = (None, false, false);
        let frame = egui::Frame::new().fill(theme::BAR).inner_margin(egui::Margin::symmetric(12, 0));
        egui::Panel::top("proof").exact_size(40.0).frame(frame).show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                let list = ComboBox::from_id_salt("proof profile").selected_text(name(&old)).width(190.0);
                let list = list.truncate().height(420.0).show_ui(ui, |ui| {
                    for color in [Color::Srgb, Color::DisplayP3, Color::AdobeRgb] {
                        let text = name(&color);
                        ui.selectable_value(&mut self.proofing.color, color, text);
                    }
                    if matches!(old, Color::Own(..)) {
                        let _ = ui.selectable_label(true, name(&old));
                    }
                    ui.separator();
                    choose = ui.selectable_label(false, tr("Own profile …")).clicked();
                    if !self.proofing.installed.is_empty() {
                        ui.separator();
                        ui.weak(tr("Printers and papers on this computer"));
                        for (name, path) in &self.proofing.installed {
                            if ui.selectable_label(false, name).clicked() {
                                file = Some(path.clone());
                            }
                        }
                    }
                });
                name_list(&list.response, tr("Profile for the soft proof"));
                if let Some(error) = &self.proofing.error {
                    ui.add(egui::Label::new(egui::RichText::new(error).color(theme::ERROR)).truncate());
                }
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    close = ui.button(tr("Done")).clicked();
                    let proof = &mut self.settings.proof;
                    let mut options = |ui: &mut Ui| {
                        ui.checkbox(&mut proof.mark, tr("Mark colors"))
                            .on_hover_text(tr("Colors that cannot be printed become magenta"));
                        if let Color::Own(profile, _) = &old {
                            if profile.print {
                                ui.checkbox(&mut proof.paper, tr("Show paper")).on_hover_text(tr(
                                    "Shows the tone of the paper and how weak black is on it",
                                ));
                            }
                            if profile.has_intents {
                                ui.checkbox(&mut proof.perceptual, tr("Keep gradations")).on_hover_text(tr(
                                    "All colors move closer together, so that gradations remain in strong colors. Otherwise only the colors that cannot be printed are replaced (perceptual instead of relative colorimetric).",
                                ));
                            }
                        }
                    };
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        if ui.available_width() < 430.0 {
                            ui.menu_button(tr("Options"), options);
                        } else {
                            options(ui);
                        }
                    });
                });
            });
        });
        if let Color::Own(_, intent) = &mut self.proofing.color {
            *intent = if self.settings.proof.perceptual { Intent::Perceptual } else { Intent::Relative };
        }
        if choose {
            self.pick(ui.ctx(), Purpose::ProofProfile, false);
        }
        if let Some(path) = file {
            self.proof_with(path);
        }
        if self.settings.proof != before {
            self.save_settings();
        }
        if self.settings.proof != before || self.proofing.color != old {
            self.proofing.error = None;
            self.proof_changed();
        }
        if close {
            self.toggle_proof();
        }
    }
}

//! Noise reduction by a model: runs in the background, the photo is shown with its noise until then.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use eframe::egui::{self, ComboBox, Ui};
use rd_ai::denoise::Clean;
use rd_core::{AiNoise, DenoiseModel};
use rd_i18n::tr;

use crate::app::App;
use crate::develop::{Changes, name_list, positive};
use crate::widgets::Slider;
use crate::worker::Command;

/// Number of the job, model and result.
type Done = (u64, DenoiseModel, Result<Option<Clean>, String>);

pub struct Denoising {
    results: (Sender<Done>, Receiver<Done>),
    /// Only the last job counts, older ones that have not started yet are dropped.
    last: Arc<AtomicU64>,
    /// Photo and model that are being worked on.
    running: Option<(PathBuf, DenoiseModel)>,
}

impl Default for Denoising {
    fn default() -> Self {
        Self { results: channel(), last: Arc::default(), running: None }
    }
}

pub fn name(model: DenoiseModel) -> &'static str {
    match model {
        DenoiseModel::Rawnind => "RawNIND",
        DenoiseModel::Okeinla => "Okeinla",
    }
}

impl App {
    /// The open photo is needed without noise.
    pub fn denoise(&mut self, ctx: &egui::Context, model: DenoiseModel) {
        let Some(photo) = self.photo.as_ref().map(|p| p.path.clone()) else { return };
        let number = self.denoising.last.fetch_add(1, Ordering::Relaxed) + 1;
        self.denoising.running = Some((photo.clone(), model));
        let (denoiser, last) = (self.denoiser.clone(), self.denoising.last.clone());
        let (results, ctx) = (self.denoising.results.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            let outdated = || last.load(Ordering::Relaxed) != number;
            let result = denoiser.run(&photo, model, &outdated);
            let _ = results.send((number, model, result));
            ctx.request_repaint();
        });
    }

    /// Once per frame.
    pub fn receive_denoised(&mut self) {
        self.denoiser.rest();
        while let Ok((number, model, result)) = self.denoising.results.1.try_recv() {
            if number != self.denoising.last.load(Ordering::Relaxed) {
                continue;
            }
            let photo = self.denoising.running.take().map(|r| r.0);
            match result {
                Ok(Some(clean)) if photo == self.photo.as_ref().map(|p| p.path.clone()) => {
                    self.worker.send(Command::Denoised { model, clean });
                }
                Ok(_) => {}
                Err(e) => self.notice = Some((e, true)),
            }
        }
    }

    pub fn is_denoising(&self) -> bool {
        let photo = self.photo.as_ref().map(|p| &p.path);
        self.denoising.running.as_ref().is_some_and(|r| Some(&r.0) == photo)
    }

    /// Choice of the model and its strength, only for raw photos.
    pub fn ai_noise(&mut self, ui: &mut Ui, changes: &mut Changes) {
        let Some(opened) = self.photo.as_ref().and_then(|p| p.opened.as_ref()).filter(|o| o.raw) else {
            return;
        };
        let bayer = opened.bayer;
        let models = [DenoiseModel::Rawnind, DenoiseModel::Okeinla];
        let used = self.edit.noise.ai;
        if used.is_none() && !models.iter().any(|m| self.denoiser.is_ready(*m)) {
            // Without a model there is no trace of it, apart from the settings.
            return;
        }
        ui.label(tr("AI noise reduction"));
        let list = ComboBox::from_id_salt("ai-noise")
            .selected_text(used.map_or(tr("Off"), |ai| name(ai.model)))
            .width(ui.available_width())
            .show_ui(ui, |ui| {
                let mut chosen = used.map(|ai| ai.model);
                ui.selectable_value(&mut chosen, None, tr("Off"));
                for model in models {
                    let fits = bayer || model == DenoiseModel::Rawnind;
                    let hint = match (fits, self.denoiser.is_ready(model)) {
                        (false, _) => Some(tr("Does not support this sensor")),
                        (_, false) => Some(tr("Download it in the settings first")),
                        _ => None,
                    };
                    ui.add_enabled_ui(hint.is_none(), |ui| {
                        let entry = ui.selectable_value(&mut chosen, Some(model), name(model));
                        entry.on_disabled_hover_text(hint.unwrap_or_default());
                    });
                }
                if chosen != used.map(|ai| ai.model) {
                    let strength = used.map_or(100.0, |ai| ai.strength);
                    self.edit.noise.ai = chosen.map(|model| AiNoise { model, strength });
                    changes.click(true);
                }
            });
        name_list(&list.response, tr("AI noise reduction"));
        if let Some(ai) = &mut self.edit.noise.ai {
            let strength = Slider { default: 100.0, ..positive(tr("Strength")) };
            changes.slider(ui, &strength, &mut ai.strength);
        }
        if self.is_denoising() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(tr("Removing noise …"));
            });
        }
        ui.add_space(4.0);
    }
}

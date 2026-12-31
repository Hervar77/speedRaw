//! Removes things from the photo: a model imagines what is behind them. One after another, because a
//! later one may lie on top of an earlier one.

use std::collections::VecDeque;
use std::io::Cursor;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use eframe::egui::Ui;
use image::{GrayImage, ImageFormat, Luma};
use rd_ai::{Package, Request};
use rd_core::Spot;
use rd_i18n::tr;
use rd_pipeline::fill::{EDGE, Question};

use crate::ai::Model;
use crate::app::App;
use crate::worker::Command;

/// The same model twice, their results are equally good.
const VERSIONS: [Package; 2] = [Package::Fill, Package::FillFast];

struct Job {
    id: u64,
    spot: Spot,
    /// Spot that gets the answer. `None`: a new one.
    replace: Option<usize>,
    /// Known as soon as the helper has been asked.
    question: Option<Box<Question>>,
}

#[derive(Default)]
pub struct Removing {
    jobs: VecDeque<Job>,
    count: u64,
}

impl Removing {
    pub fn is_busy(&self) -> bool {
        !self.jobs.is_empty()
    }

    /// Gives up everything, after an error or for another photo.
    pub fn cancel(&mut self) {
        self.jobs.clear();
    }

    #[cfg(test)]
    pub fn waits_for_answer(&self) -> Option<u64> {
        self.jobs.front().filter(|j| j.question.is_some()).map(|j| j.id)
    }
}

fn png(picture: &image::DynamicImage) -> Option<String> {
    let mut file = Cursor::new(Vec::new());
    picture.write_to(&mut file, ImageFormat::Png).ok()?;
    Some(STANDARD.encode(file.into_inner()))
}

impl App {
    /// Whether things can be removed. One of the two versions is enough.
    pub fn removing_model(&self) -> Model {
        let states = VERSIONS.map(|p| self.ai.model(p));
        if states.contains(&Model::Ready) { Model::Ready } else { states[0].clone() }
    }

    /// Both versions with what they differ in, for downloading.
    pub fn removing_packages(&mut self, ui: &mut Ui) {
        let texts = [
            tr("Small model for the processor, about 2 seconds"),
            tr("Large model for the graphics card, well below a second"),
        ];
        for (package, text) in VERSIONS.into_iter().zip(texts) {
            ui.label(text);
            self.package_settings(ui, package);
        }
    }

    /// Loads the model while the user is still painting.
    pub fn prepare_removing(&mut self) {
        if self.removing_model() == Model::Ready {
            self.ai.send(&Request::PrepareFill);
        }
    }

    pub fn remove_spot(&mut self, spot: Spot, replace: Option<usize>) {
        if self.removing_model() != Model::Ready {
            return;
        }
        self.removing.count += 1;
        let id = self.removing.count;
        if let Some(index) = replace {
            // Only the last position counts.
            self.removing.jobs.retain(|j| j.replace != Some(index));
        }
        self.removing.jobs.push_back(Job { id, spot, replace, question: None });
        if self.removing.jobs.len() == 1 {
            self.ask_for_spot();
        }
    }

    /// The first job needs a picture of its surroundings.
    fn ask_for_spot(&mut self) {
        let Some(job) = self.removing.jobs.front() else { return };
        let end = job.replace.unwrap_or(self.edit.spots.len()).min(self.edit.spots.len());
        let before = self.edit.spots[..end].to_vec();
        self.worker.send(Command::Question { id: job.id, spot: job.spot.clone(), before });
    }

    pub fn spot_question(&mut self, id: u64, question: Option<Box<Question>>) {
        let Some(job) = self.removing.jobs.front_mut().filter(|j| j.id == id) else { return };
        let request = question.as_ref().and_then(|q| {
            let edge = EDGE as u32;
            let mask = GrayImage::from_fn(edge, edge, |x, y| {
                Luma([if q.mask[(y * edge + x) as usize] { 255 } else { 0 }])
            });
            let (picture, mask) = (png(&q.picture.clone().into())?, png(&mask.into())?);
            Some(Request::Fill { id, picture, mask })
        });
        let Some(request) = request else {
            self.removing.jobs.pop_front();
            return self.ask_for_spot();
        };
        job.question = question;
        self.ai.send(&request);
    }

    /// Answer of the helper: PNG in Base64.
    pub fn spot_filled(&mut self, id: u64, picture: &str) {
        let Some(job) = self.removing.jobs.pop_front_if(|j| j.id == id) else { return };
        let fill = STANDARD
            .decode(picture)
            .ok()
            .and_then(|f| image::load_from_memory(&f).ok())
            .and_then(|p| job.question.as_ref()?.answer(&p.into_rgb8()));
        if fill.is_some() {
            let spot = Spot { fill, ..job.spot };
            match job.replace {
                Some(index) => {
                    // It may have been deleted in the meantime.
                    if let Some(old) = self.edit.spots.get_mut(index).filter(|s| s.points == spot.points) {
                        *old = spot;
                        self.edited(true);
                    }
                }
                None => self.placed_spot(spot),
            }
        }
        self.ask_for_spot();
    }

    pub fn spot_failed(&mut self, error: &str) {
        self.removing.cancel();
        self.notice = Some((tr!("This could not be removed: {error}", error), true));
    }

    /// Below the choice of the repair.
    pub fn removing_state(&mut self, ui: &mut Ui) {
        if self.removing_model() != Model::Ready {
            ui.weak(tr("Needs a model that is downloaded once. Everything is computed on this computer."));
            self.removing_packages(ui);
        } else if self.removing.is_busy() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(tr("Removing …"));
            });
        }
    }
}

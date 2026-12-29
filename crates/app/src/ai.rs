//! Keywords that fit a photo, and search by what is in it. Everything is computed on this computer,
//! see [`rd_ai`]. Without the model the program works as if this did not exist.

use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use eframe::egui::{self, Key, ProgressBar, TextEdit, Ui};
use rd_ai::{DOWNLOAD, Event, Fingerprint, Helper, Request, Words, files};
use rd_i18n::tr;
use rd_library::PhotoEntry;

use crate::app::{App, Saved};
use crate::filter::Found;
use crate::{dialog, settings};

/// So many photos are handed over at once, the others can still change their order.
const HANDED: usize = 32;
/// The helper needs much memory and is quickly started again.
const IDLE: Duration = Duration::from_secs(60);
/// Least similarity for the search by content. Measured with 300 photos: things that are in a photo
/// reach 0.11 to 0.16, things that are not stay below 0.09 almost always. See `examples/search.rs`.
const LEAST: f32 = 0.088;
/// Photos this much worse than the best one only have a little in common with the text.
const SHARE: f32 = 0.75;
const MAX_FOUND: usize = 300;
/// Buttons for single keywords, more would not be read any more.
const MAX_SHOWN: usize = 12;
/// Photos per frame whose keywords are looked up.
const PER_FRAME: usize = 1500;

#[derive(Default, Clone, PartialEq)]
pub enum Model {
    /// The helper is not part of this version.
    #[default]
    Unavailable,
    Missing,
    /// Bytes so far.
    Loading(u64),
    Ready,
}

/// Keywords and how certain each one is.
type Fitting = Box<[(usize, f32)]>;

#[derive(Default)]
pub struct Ai {
    pub model: Model,
    program: Option<PathBuf>,
    models: PathBuf,
    store: Option<rd_ai::Store>,
    words: Option<Words>,
    helper: Option<Helper>,
    used: Option<Instant>,
    wake: Option<egui::Context>,
    gpu: bool,
    /// For each photo of the folder.
    prints: Vec<Option<Fingerprint>>,
    /// Keywords that fit, computed when first needed.
    fitting: Vec<Option<Fitting>>,
    /// Photos without fingerprint, the next one last.
    waiting: Vec<usize>,
    handed: HashMap<PathBuf, usize>,
    /// Photos that could not be read.
    failed: usize,
    /// What the helper computes on, known after its start.
    device: Option<bool>,
    pub query: String,
    /// Number of the last search, and whether its answer is still missing.
    asked: u64,
    searching: bool,
    /// Fingerprint of the text that is shown.
    wanted: Option<Fingerprint>,
    error: Option<String>,
}

impl Ai {
    pub fn new(ctx: &egui::Context, gpu: bool) -> Self {
        // Tests must not touch the user's data.
        if cfg!(test) {
            return Self::default();
        }
        let program = Helper::program();
        let models = dirs::data_dir().map(|d| d.join(settings::FOLDER).join("models").join(rd_ai::MODEL));
        let (Some(program), Some(models)) = (program, models) else { return Self::default() };
        let cache = dirs::cache_dir().map(|d| d.join(settings::FOLDER).join("fingerprints.sqlite"));
        Self {
            model: if files::is_ready(&models) { Model::Ready } else { Model::Missing },
            program: Some(program),
            models,
            store: rd_ai::Store::open(cache.as_deref()).ok(),
            words: Words::load(),
            wake: Some(ctx.clone()),
            gpu,
            ..Self::default()
        }
    }

    /// Photos analyzed so far and all of them. `None` if nothing is being done.
    pub fn progress(&self) -> Option<(usize, usize)> {
        let left = self.waiting.len() + self.handed.len();
        (left > 0).then(|| (self.prints.len() - left, self.prints.len()))
    }

    pub fn is_busy(&self) -> bool {
        self.progress().is_some() || self.searching || matches!(self.model, Model::Loading(_))
    }

    fn send(&mut self, request: &Request) {
        self.used = Some(Instant::now());
        if self.helper.is_none()
            && let (Some(program), Some(ctx)) = (&self.program, self.wake.clone())
        {
            match Helper::start(program, &self.models, self.gpu, move || ctx.request_repaint()) {
                Ok(helper) => self.helper = Some(helper),
                Err(e) => self.fail(e.to_string()),
            }
        }
        if let Some(helper) = &mut self.helper {
            helper.send(request);
        }
    }

    /// Gives up for now, everything else keeps working.
    fn fail(&mut self, error: String) {
        self.error = Some(error);
        self.helper = None;
        self.waiting.clear();
        self.handed.clear();
        self.searching = false;
        if let Model::Loading(_) = self.model {
            self.model = Model::Missing;
        }
    }

    pub fn set_photos(&mut self, photos: &[PhotoEntry], on: bool) {
        self.waiting.clear();
        self.handed.clear();
        self.failed = 0;
        self.prints = vec![None; photos.len()];
        self.fitting = vec![None; photos.len()];
        if self.helper.is_some() {
            self.send(&Request::Stop);
        }
        if self.model != Model::Ready || !on {
            return;
        }
        if let Some(Ok(found)) = self.store.as_ref().map(|s| s.load(photos)) {
            self.prints = found;
        }
        self.waiting = (0..photos.len()).rev().filter(|i| self.prints[*i].is_none()).collect();
    }

    /// Starts work that is waiting.
    fn hand_over(&mut self, photos: &[PhotoEntry]) {
        if self.waiting.is_empty() || self.handed.len() > HANDED / 2 {
            return;
        }
        let next: Vec<usize> = (0..HANDED).filter_map(|_| self.waiting.pop()).collect();
        let paths: Vec<PathBuf> = next.iter().map(|i| photos[*i].path.clone()).collect();
        self.handed.extend(paths.iter().cloned().zip(next));
        self.send(&Request::Photos { photos: paths });
    }

    /// Keywords the selected photos could get, with the number of photos each one fits. `None` while
    /// that is still being looked up.
    fn suggestions(
        &mut self,
        targets: &[usize],
        records: &[Saved],
        language: &str,
    ) -> Option<Vec<(&'static str, Vec<usize>)>> {
        let words = self.words.as_ref()?;
        let mut left = PER_FRAME;
        let mut all: BTreeMap<usize, (f32, Vec<usize>)> = BTreeMap::new();
        for &photo in targets {
            let Some(print) = self.prints.get(photo)?.as_ref() else { continue };
            if self.fitting[photo].is_none() {
                left = left.checked_sub(1)?;
                self.fitting[photo] = Some(words.suggest(print).into());
            }
            let Saved::Known(record) = &records[photo] else { continue };
            for (word, certain) in self.fitting[photo].iter().flatten() {
                let name = words.name(*word, language).to_lowercase();
                if !record.keywords.iter().any(|k| k.to_lowercase() == name) {
                    let entry = all.entry(*word).or_default();
                    entry.0 += certain;
                    entry.1.push(photo);
                }
            }
        }
        let mut all: Vec<_> = all.into_iter().collect();
        all.sort_by(|a, b| b.1.0.total_cmp(&a.1.0));
        Some(all.into_iter().map(|(word, (_, photos))| (words.name(word, language), photos)).collect())
    }

    /// The photos that fit a text, the best first. Often there are none.
    fn closest(&self, text: &Fingerprint) -> Found {
        let mut scores: Vec<(usize, f32)> = self
            .prints
            .iter()
            .enumerate()
            .filter_map(|(i, p)| Some((i, p.as_ref()?.similarity(text))))
            .collect();
        scores.sort_by(|a, b| b.1.total_cmp(&a.1));
        let least = scores.first().map_or(LEAST, |s| (s.1 * SHARE).max(LEAST));
        scores.into_iter().take_while(|s| s.1 >= least).take(MAX_FOUND).map(|s| s.0).collect()
    }
}

impl App {
    fn ai_on(&self) -> bool {
        self.ai.model == Model::Ready && self.settings.ai
    }

    /// After a folder was opened, or the setting was changed.
    pub fn ai_photos(&mut self) {
        let on = self.settings.ai;
        let photos = self.folder.as_ref().map_or(&[][..], |f| &f.photos);
        self.ai.set_photos(photos, on);
        if self.filter.found.take().is_some() {
            self.filter_changed = true;
        }
    }

    /// Once per frame.
    pub fn receive_ai(&mut self) {
        let mut new = Vec::new();
        while let Some(event) = self.ai.helper.as_ref().and_then(Helper::poll) {
            self.ai_event(event, &mut new);
        }
        let photos = self.folder.as_ref().map_or(&[][..], |f| &f.photos);
        if !new.is_empty()
            && let Some(store) = &mut self.ai.store
        {
            let prints = &self.ai.prints;
            let new = new.iter().filter_map(|i| Some((photos.get(*i)?, prints[*i].as_ref()?)));
            if let Err(e) = store.save(new) {
                self.ai.error = Some(e.to_string());
            }
        }
        self.ai.hand_over(photos);
        // The last photos may fit the search as well.
        if !new.is_empty()
            && self.ai.progress().is_none()
            && let (Some(text), true) = (&self.ai.wanted, self.filter.found.is_some())
        {
            self.filter.found = Some(self.ai.closest(text));
            self.filter_changed = true;
        }
        if !self.ai.is_busy() && self.ai.used.is_some_and(|t| t.elapsed() > IDLE) {
            self.ai.helper = None;
            self.ai.used = None;
        }
    }

    /// Photos with a new fingerprint are added to `new`.
    pub fn ai_event(&mut self, event: Event, new: &mut Vec<usize>) {
        let ai = &mut self.ai;
        ai.used = Some(Instant::now());
        match event {
            Event::Progress { done, .. } => ai.model = Model::Loading(done),
            Event::Status { ready: true } => {
                if ai.model != Model::Ready {
                    ai.model = Model::Ready;
                    ai.error = None;
                    self.ai_photos();
                }
            }
            Event::Status { ready: false } => ai.model = Model::Missing,
            Event::Device { gpu, .. } => ai.device = Some(gpu),
            Event::Photo { photo, fingerprint } => {
                // Answers for a folder that is no longer open are not known here.
                if let Some(i) = ai.handed.remove(&photo) {
                    ai.prints[i] = rd_ai::from_text(&fingerprint);
                    ai.fitting[i] = None;
                    new.push(i);
                }
            }
            Event::PhotoFailed { photo, .. } => ai.failed += usize::from(ai.handed.remove(&photo).is_some()),
            Event::Texts { id, fingerprints } => {
                if id == ai.asked && ai.searching {
                    ai.searching = false;
                    if let Some(text) = fingerprints.first().and_then(|t| rd_ai::from_text(t)) {
                        self.filter.found = Some(ai.closest(&text));
                        ai.wanted = Some(text);
                        self.filter_changed = true;
                    }
                }
            }
            Event::Failed { error } => ai.fail(error),
            Event::Ended => {
                if ai.helper.is_some() {
                    ai.fail(tr("The AI program has ended unexpectedly").into());
                }
            }
        }
    }

    /// Field for searching by content, below the one for names.
    pub fn content_search(&mut self, ui: &mut Ui) {
        if !self.ai_on() {
            return;
        }
        let field = TextEdit::singleline(&mut self.ai.query)
            .hint_text(tr("What is in the photo? Enter searches"))
            .desired_width(f32::INFINITY);
        let hint = tr("Describe it in your own words, for example “rider in a red jacket”");
        let response = ui.add(field).on_hover_text(hint);
        self.manage.typing |= response.has_focus();
        if response.has_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
            self.ai.query.clear();
            response.surrender_focus();
            self.end_content_search();
        } else if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            let text = self.ai.query.trim().to_owned();
            if text.is_empty() {
                self.end_content_search();
            } else {
                self.search_content(text);
            }
        }
        if self.ai.searching {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(tr("Searching …"));
            });
        } else if let Some(found) = &self.filter.found {
            if self.ai.progress().is_some() {
                ui.weak(tr("Not all photos have been analyzed yet"));
            } else if found.is_empty() {
                ui.weak(tr("Nothing like that is in these photos"));
            }
        }
    }

    pub fn search_content(&mut self, text: String) {
        self.ai.query.clone_from(&text);
        self.ai.asked += 1;
        self.ai.searching = true;
        self.ai.send(&Request::Texts { id: self.ai.asked, texts: vec![text] });
    }

    pub fn end_content_search(&mut self) {
        self.ai.searching = false;
        self.ai.wanted = None;
        if self.filter.found.take().is_some() {
            self.filter_changed = true;
        }
    }

    /// Keywords that fit the selected photos, a click adds one of them.
    pub fn keyword_suggestions(&mut self, ui: &mut Ui, targets: &[usize]) {
        if !self.ai_on() {
            return;
        }
        let language = self.settings.language.clone();
        let Some(found) = self.ai.suggestions(targets, &self.records, &language) else {
            ui.ctx().request_repaint();
            return;
        };
        if found.is_empty() {
            return;
        }
        ui.add_space(4.0);
        ui.weak(tr("Suggestions"));
        let mut add: Vec<(&str, Vec<usize>)> = Vec::new();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().button_padding = egui::vec2(8.0, 3.0);
            for (name, photos) in found.iter().take(MAX_SHOWN) {
                let text = match targets.len() {
                    1 => format!("+ {name}"),
                    _ => format!("+ {name}  {}", photos.len()),
                };
                let hint = tr!("Fits {n} of the selected photos", photos.len());
                if ui.button(text).on_hover_text(hint).clicked() {
                    add.push((name, photos.clone()));
                }
            }
        });
        if found.len() > 1 && ui.button(tr!("Add all {n} suggestions", found.len())).clicked() {
            add = found;
        }
        if add.is_empty() {
            return;
        }
        // Each photo is saved only once.
        let mut words: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
        for (name, photos) in &add {
            photos.iter().for_each(|i| words.entry(*i).or_default().push(name));
        }
        self.save();
        for (photo, words) in words {
            self.change_and_save(photo, &|record| words.iter().for_each(|w| record.add_keyword(w)));
        }
        self.filter_changed = true;
    }

    /// Part of the settings window.
    pub fn ai_settings(&mut self, ui: &mut Ui) {
        dialog::hint(
            ui,
            tr(
                "Suggests keywords and finds photos by what is in them. Everything is computed on this computer, photos never leave it.",
            ),
        );
        let megabytes = |bytes: u64| bytes / 1_000_000;
        match self.ai.model.clone() {
            Model::Unavailable => dialog::hint(ui, tr("This version does not contain the AI program.")),
            Model::Missing => {
                if ui.button(tr!("Download model ({size} MB)", megabytes(DOWNLOAD))).clicked() {
                    self.ai.error = None;
                    self.ai.model = Model::Loading(0);
                    self.ai.send(&Request::Download);
                }
                dialog::hint(
                    ui,
                    tr("Once from huggingface.co. The only time the program uses the internet."),
                );
            }
            Model::Loading(done) => {
                let text = tr!("{done} of {total} MB", megabytes(done), megabytes(DOWNLOAD));
                ui.add(ProgressBar::new(done as f32 / DOWNLOAD as f32).text(text).desired_width(320.0));
                if ui.button(tr("Cancel download")).clicked() {
                    // Continues where it stopped next time.
                    self.ai.helper = None;
                    self.ai.model = Model::Missing;
                }
            }
            Model::Ready => {
                let on = self.settings.ai;
                ui.checkbox(&mut self.settings.ai, tr("Analyze photos in the background"));
                if self.settings.ai != on {
                    self.ai_photos();
                }
                if self.settings.ai {
                    let analyzed = self.ai.prints.iter().flatten().count();
                    let mut text = tr!("{} of {} photos analyzed", analyzed, self.ai.prints.len());
                    match self.ai.device {
                        Some(true) => text += &format!(", {}", tr("on the graphics card")),
                        Some(false) => text += &format!(", {}", tr("on the processor")),
                        None => {}
                    }
                    dialog::hint(ui, &text);
                    if self.ai.failed > 0 {
                        dialog::hint(ui, &tr!("{n} photos could not be read", self.ai.failed));
                    }
                }
                if ui.button(tr("Remove model")).on_hover_text(tr("Keywords stay as they are")).clicked() {
                    self.ai.helper = None;
                    match files::remove(&self.ai.models) {
                        Ok(()) => self.ai.model = Model::Missing,
                        Err(e) => self.ai.error = Some(e.to_string()),
                    }
                    self.ai_photos();
                }
            }
        }
        if let Some(error) = &self.ai.error {
            ui.colored_label(crate::theme::ERROR, error);
        }
    }
}

#[cfg(test)]
impl Ai {
    /// As if the model was there, without the helper.
    ///
    /// For each photo its fingerprint and the keywords that fit.
    pub fn pretend(&mut self, photos: Vec<Option<(Fingerprint, &[&str])>>) {
        self.model = Model::Ready;
        let words = Words::load().unwrap();
        let fitting = |names: &[&str]| names.iter().map(|n| (words.place(n).unwrap(), 0.5)).collect();
        self.fitting = photos.iter().map(|p| p.as_ref().map(|p| fitting(p.1))).collect();
        self.prints = photos.into_iter().map(|p| p.map(|p| p.0)).collect();
        self.words = Some(words);
    }

    pub fn pretend_search(&mut self, number: u64) {
        (self.asked, self.searching) = (number, true);
    }
}

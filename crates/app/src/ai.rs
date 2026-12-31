//! Keywords that fit a photo, and search by what is in it. Everything is computed on this computer,
//! see [`rd_ai`]. Without the model the program works as if this did not exist.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{self, ProgressBar, Ui};
use rd_ai::{Event, Fingerprint, Helper, Package, Request, Words};
use rd_i18n::tr;
use rd_library::PhotoEntry;

use crate::app::{App, Saved};
use crate::filter::Found;
use crate::people::Crowd;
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

/// Photos that still have to be analyzed.
#[derive(Default)]
struct Queue {
    /// Places in the folder, the next one last.
    waiting: Vec<usize>,
    /// Given to the helper, not answered yet.
    handed: HashMap<PathBuf, usize>,
    failed: usize,
}

impl Queue {
    fn left(&self) -> usize {
        self.waiting.len() + self.handed.len()
    }

    fn clear(&mut self) {
        *self = Self::default();
    }

    /// The next photos, if the helper has almost nothing left to do.
    fn next(&mut self, photos: &[PhotoEntry]) -> Option<Vec<PathBuf>> {
        if self.waiting.is_empty() || self.handed.len() > HANDED / 2 {
            return None;
        }
        let next: Vec<usize> = (0..HANDED).filter_map(|_| self.waiting.pop()).collect();
        let paths: Vec<PathBuf> = next.iter().map(|i| photos[*i].path.clone()).collect();
        self.handed.extend(paths.iter().cloned().zip(next));
        Some(paths)
    }

    /// Whoever had the photos is gone.
    fn take_back(&mut self) {
        self.waiting.extend(self.handed.drain().map(|(_, place)| place));
    }

    /// Answers for a folder that is no longer open are not known.
    fn answered(&mut self, photo: &Path, good: bool) -> Option<usize> {
        let place = self.handed.remove(photo)?;
        self.failed += usize::from(!good);
        Some(place)
    }
}

#[derive(Default)]
pub struct Ai {
    /// State of each package, [`Model::Unavailable`] if it is not in here.
    states: HashMap<Package, Model>,
    program: Option<PathBuf>,
    models: PathBuf,
    pub store: Option<rd_ai::Store>,
    words: Option<Words>,
    helper: Option<Helper>,
    used: Option<Instant>,
    wake: Option<egui::Context>,
    gpu: bool,
    /// For each photo of the folder.
    prints: Vec<Option<Fingerprint>>,
    /// Keywords that fit, computed when first needed.
    fitting: Vec<Option<Fitting>>,
    content: Queue,
    faces: Queue,
    pub crowd: Crowd,
    /// What the helper computes on, known after its start.
    device: Option<bool>,
    /// Number of the last search, and whether its answer is still missing.
    asked: u64,
    searching: bool,
    /// Fingerprint of the text that is shown.
    wanted: Option<Fingerprint>,
    pub error: Option<String>,
}

impl Ai {
    pub fn new(ctx: &egui::Context, gpu: bool) -> Self {
        // Tests must not touch the user's data.
        if cfg!(test) {
            return Self::default();
        }
        let data = dirs::data_dir().map(|d| d.join(settings::FOLDER));
        let (Some(program), Some(data)) = (Helper::program(), data) else { return Self::default() };
        let models = data.join("models");
        let state = |p: Package| if p.is_ready(&models) { Model::Ready } else { Model::Missing };
        let cache = dirs::cache_dir().map(|d| d.join(settings::FOLDER).join("fingerprints.sqlite"));
        Self {
            states: Package::ALL.map(|p| (p, state(p))).into(),
            program: Some(program),
            store: rd_ai::Store::open(cache.as_deref()).ok(),
            words: Words::load(),
            wake: Some(ctx.clone()),
            gpu,
            crowd: Crowd::new(Some(data.join("people.json"))),
            models,
            ..Self::default()
        }
    }

    /// Models run on something else from now on. A download or search is not interrupted for that,
    /// photos are handed over again.
    pub fn use_gpu(&mut self, on: bool) {
        self.gpu = on;
        if !self.searching && !self.is_loading() {
            self.helper = None;
            self.content.take_back();
            self.faces.take_back();
        }
    }

    pub fn model(&self, package: Package) -> Model {
        self.states.get(&package).cloned().unwrap_or_default()
    }

    fn is_ready(&self, package: Package) -> bool {
        self.model(package) == Model::Ready
    }

    /// Photos analyzed so far and all of them. `None` if nothing is being done.
    pub fn progress(&self) -> Option<(usize, usize)> {
        let left = self.content.left().max(self.faces.left());
        (left > 0).then(|| (self.prints.len() - left, self.prints.len()))
    }

    pub fn finds_faces(&self) -> bool {
        self.faces.left() > 0
    }

    fn is_loading(&self) -> bool {
        self.states.values().any(|m| matches!(m, Model::Loading(_)))
    }

    pub fn is_busy(&self) -> bool {
        self.progress().is_some() || self.searching || self.is_loading()
    }

    pub fn send(&mut self, request: &Request) {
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
        self.content.clear();
        self.faces.clear();
        self.searching = false;
        for state in self.states.values_mut().filter(|s| matches!(s, Model::Loading(_))) {
            *state = Model::Missing;
        }
    }

    pub fn set_photos(&mut self, photos: &[PhotoEntry], content: bool, faces: bool) {
        self.content.clear();
        self.faces.clear();
        self.prints = vec![None; photos.len()];
        self.fitting = vec![None; photos.len()];
        self.crowd.set_photos(photos.len());
        if self.helper.is_some() {
            self.send(&Request::Stop);
        }
        let missing =
            |known: &dyn Fn(usize) -> bool| (0..photos.len()).rev().filter(|i| !known(*i)).collect();
        if content && self.is_ready(Package::Search) {
            if let Some(Ok(found)) = self.store.as_ref().map(|s| s.load(photos)) {
                self.prints = found;
            }
            self.content.waiting = missing(&|i| self.prints[i].is_some());
        }
        if faces && self.is_ready(Package::Faces) {
            if let Some(Ok(found)) = self.store.as_ref().map(|s| s.load_faces(photos)) {
                for (i, faces) in found.into_iter().enumerate() {
                    faces.into_iter().for_each(|f| self.crowd.set(i, &f));
                }
            }
            self.faces.waiting = missing(&|i| self.crowd.is_known(i));
        }
    }

    /// Starts work that is waiting.
    fn hand_over(&mut self, photos: &[PhotoEntry]) {
        if let Some(photos) = self.content.next(photos) {
            self.send(&Request::Photos { photos });
        }
        if let Some(photos) = self.faces.next(photos) {
            self.send(&Request::Faces { photos });
        }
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
    pub fn ai_on(&self) -> bool {
        self.settings.ai && self.ai.is_ready(Package::Search)
    }

    pub fn people_on(&self) -> bool {
        self.settings.people && self.ai.is_ready(Package::Faces)
    }

    /// After a folder was opened, or the setting was changed.
    pub fn ai_photos(&mut self) {
        let photos = self.folder.as_ref().map_or(&[][..], |f| &f.photos);
        self.ai.set_photos(photos, self.settings.ai, self.settings.people);
        if self.filter.found.take().is_some() {
            self.filter_changed = true;
        }
        self.search_again();
    }

    /// Other photos may fit the text that was searched for.
    fn search_again(&mut self) {
        if let Some(text) = &self.ai.wanted {
            self.filter.content = self.ai.closest(text);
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
        self.ai.crowd.refresh(self.ai.faces.left() > 0);
        // The last photos may fit the search as well.
        if !new.is_empty() && self.ai.progress().is_none() {
            self.search_again();
        }
        if !self.ai.is_busy()
            && !self.smart.is_busy()
            && !self.removing.is_busy()
            && self.ai.used.is_some_and(|t| t.elapsed() > IDLE)
        {
            self.ai.helper = None;
            self.ai.used = None;
        }
    }

    /// Photos with a new fingerprint are added to `new`.
    pub fn ai_event(&mut self, event: Event, new: &mut Vec<usize>) {
        let ai = &mut self.ai;
        ai.used = Some(Instant::now());
        match event {
            Event::Progress { package, done, .. } => _ = ai.states.insert(package, Model::Loading(done)),
            Event::Ready { package } => {
                // With this model animals can be told apart from people.
                if package == Package::Search
                    && let Some(Err(e)) = ai.store.as_mut().map(rd_ai::Store::remove_faces)
                {
                    eprintln!("faces not removed: {e}");
                }
                ai.states.insert(package, Model::Ready);
                ai.error = None;
                self.ai_photos();
            }
            Event::Device { gpu, .. } => ai.device = Some(gpu),
            Event::Photo { photo, fingerprint } => {
                if let Some(i) = ai.content.answered(&photo, true) {
                    ai.prints[i] = rd_ai::from_text(&fingerprint);
                    ai.fitting[i] = None;
                    new.push(i);
                }
            }
            Event::PhotoFailed { photo, .. } => _ = ai.content.answered(&photo, false),
            Event::Faces { photo, faces } => {
                let photos = self.folder.as_ref().map_or(&[][..], |f| &f.photos);
                if let Some(i) = ai.faces.answered(&photo, true) {
                    if let Some(Err(e)) = ai.store.as_mut().map(|s| s.save_faces(&photos[i], &faces)) {
                        ai.error = Some(e.to_string());
                    }
                    ai.crowd.set(i, &faces);
                }
            }
            Event::FacesFailed { photo, .. } => _ = ai.faces.answered(&photo, false),
            Event::Texts { id, fingerprints } => {
                // The filter may have been cleared in the meantime.
                if id == ai.asked && ai.searching && !self.filter.text.trim().is_empty() {
                    ai.searching = false;
                    if let Some(text) = fingerprints.first().and_then(|t| rd_ai::from_text(t)) {
                        ai.wanted = Some(text);
                        self.search_again();
                    }
                }
            }
            Event::Mask { id, mask } => self.mask_found(id, &mask),
            Event::MaskFailed { error, .. } => self.smart_failed(&error),
            Event::Filled { id, picture } => self.spot_filled(id, &picture),
            Event::FillFailed { error, .. } => self.spot_failed(&error),
            // The noise reduction has a helper of its own.
            Event::Denoised | Event::DenoiseFailed { .. } => {}
            Event::Failed { error } => {
                ai.fail(error);
                self.smart.cancel();
                self.removing.cancel();
            }
            Event::Ended => {
                if ai.helper.is_some() {
                    ai.fail(tr("The AI program has ended unexpectedly").into());
                    self.smart.cancel();
                    self.removing.cancel();
                }
            }
        }
    }

    /// Below the search field: what Enter does, and how the search by content is going.
    pub fn content_search(&mut self, ui: &mut Ui) {
        if !self.ai_on() || self.filter.text.trim().is_empty() {
            return;
        }
        if self.ai.searching {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(tr("Searching …"));
            });
        } else if self.ai.wanted.is_none() {
            ui.weak(tr("Enter also searches the pictures"));
        } else if self.ai.progress().is_some() {
            ui.weak(tr("Not all photos have been analyzed yet"));
        } else if self.filter.content.is_empty() {
            ui.weak(tr("No picture looks like that"));
        }
    }

    /// Looks for photos that show what the text of the filter says.
    pub fn search_content(&mut self) {
        let text = self.filter.text.trim().to_owned();
        self.end_content_search();
        if self.ai_on() && !text.is_empty() {
            self.ai.asked += 1;
            self.ai.searching = true;
            self.ai.send(&Request::Texts { id: self.ai.asked, texts: vec![text] });
        }
    }

    /// The result no longer belongs to the text.
    pub fn end_content_search(&mut self) {
        self.ai.searching = false;
        self.ai.wanted = None;
        if !std::mem::take(&mut self.filter.content).is_empty() {
            self.filter_changed = true;
        }
    }

    /// Keywords that fit the selected photos, a click adds one of them.
    pub fn keyword_suggestions(&mut self, ui: &mut Ui, targets: &[usize]) {
        let mut found: Vec<(String, Vec<usize>)> = Vec::new();
        if self.people_on() {
            found = self.ai.crowd.names(targets, &self.records);
        }
        if self.ai_on() {
            let language = self.settings.language.clone();
            let Some(words) = self.ai.suggestions(targets, &self.records, &language) else {
                ui.ctx().request_repaint();
                return;
            };
            found.extend(words.into_iter().map(|(word, photos)| (word.to_owned(), photos)));
        }
        if found.is_empty() {
            return;
        }
        ui.add_space(4.0);
        ui.weak(tr("Suggestions"));
        let mut add: Vec<(String, Vec<usize>)> = Vec::new();
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().button_padding = egui::vec2(8.0, 3.0);
            for (name, photos) in found.iter().take(MAX_SHOWN) {
                let text = match targets.len() {
                    1 => format!("+ {name}"),
                    _ => format!("+ {name}  {}", photos.len()),
                };
                let hint = tr!("Fits {n} of the selected photos", photos.len());
                if ui.button(text).on_hover_text(hint).clicked() {
                    add.push((name.clone(), photos.clone()));
                }
            }
        });
        if found.len() > 1 && ui.button(tr!("Add all {n} suggestions", found.len())).clicked() {
            add = found;
        }
        self.add_keywords(&add);
    }

    /// Adds each keyword to its photos.
    pub fn add_keywords(&mut self, add: &[(String, Vec<usize>)]) {
        if add.is_empty() {
            return;
        }
        // Each photo is saved only once.
        let mut words: BTreeMap<usize, Vec<&str>> = BTreeMap::new();
        for (name, photos) in add {
            photos.iter().for_each(|i| words.entry(*i).or_default().push(name));
        }
        self.save();
        for (photo, words) in words {
            self.change_and_save(photo, &|record| words.iter().for_each(|w| record.add_keyword(w)));
        }
        self.filter_changed = true;
    }

    /// Second page of the settings window.
    pub fn ai_settings(&mut self, ui: &mut Ui) {
        if self.ai.program.is_none() {
            return dialog::hint(ui, tr("This version does not contain the AI program."));
        }
        dialog::hint(
            ui,
            tr(
                "Everything is computed on this computer, photos never leave it. Models are downloaded once from huggingface.co or github.com. The only time the program uses the internet.",
            ),
        );
        if let Some(error) = &self.ai.error {
            ui.colored_label(crate::theme::ERROR, error);
        }
        let before = (self.settings.ai, self.settings.people);
        dialog::group(ui, tr("Keywords and search by content"), |ui| {
            dialog::hint(ui, tr("Suggests keywords and finds photos by what is in them."));
            if self.package_settings(ui, Package::Search) {
                ui.checkbox(&mut self.settings.ai, tr("Analyze photos in the background"));
                if self.settings.ai {
                    self.analyzed(ui);
                }
            }
        });
        dialog::group(ui, tr("People"), |ui| {
            dialog::hint(
                ui,
                tr(
                    "Finds faces and recognizes people you have named. Faces and names are only stored on this computer. Before naming others, consider whether they would agree.",
                ),
            );
            if self.package_settings(ui, Package::Faces) {
                ui.checkbox(&mut self.settings.people, tr("Find faces in the background"));
            }
            let removed = self.ai.crowd.dismissed();
            let text = match removed {
                1 => tr("Show 1 removed face again").to_owned(),
                n => tr!("Show {n} removed faces again", n),
            };
            if removed > 0 && ui.button(text).clicked() {
                self.restore_faces();
            }
            if !self.ai.crowd.is_empty()
                && ui
                    .button(tr("Delete all faces and names"))
                    .on_hover_text(tr("Keywords stay as they are"))
                    .clicked()
            {
                self.settings.people = false;
                self.forget_people();
            }
        });
        dialog::group(ui, tr("Masks"), |ui| {
            dialog::hint(ui, tr("Finds subject, background, sky and single objects for masks."));
            self.package_settings(ui, Package::Masks);
        });
        dialog::group(ui, tr("Remove things"), |ui| {
            dialog::hint(ui, tr("Lets people, wires or other things disappear. Choose it under “Heal”."));
            self.removing_packages(ui);
        });
        dialog::group(ui, tr("AI noise reduction"), |ui| {
            dialog::hint(
                ui,
                tr(
                    "Removes noise from raw photos much better than the slider. Choose the model for each photo under “Detail”.",
                ),
            );
            let models = [
                (Package::Rawnind, tr("RawNIND: fast, for all sensors and merged photos")),
                (Package::Okeinla, tr("Okeinla: slower, usually a little cleaner")),
            ];
            for (package, text) in models {
                ui.label(text);
                self.package_settings(ui, package);
            }
        });
        if (self.settings.ai, self.settings.people) != before {
            self.ai_photos();
        }
    }

    fn analyzed(&mut self, ui: &mut Ui) {
        let analyzed = self.ai.prints.iter().flatten().count();
        let mut text = match self.ai.prints.len() {
            1 => tr!("{} of 1 photo analyzed", analyzed),
            total => tr!("{} of {} photos analyzed", analyzed, total),
        };
        match self.ai.device {
            Some(true) => text += &format!(", {}", tr("on the graphics card")),
            Some(false) => text += &format!(", {}", tr("on the processor")),
            None => {}
        }
        dialog::hint(ui, &text);
        if self.ai.content.failed > 0 {
            let text = match self.ai.content.failed {
                1 => tr("1 photo could not be read").to_owned(),
                n => tr!("{n} photos could not be read", n),
            };
            dialog::hint(ui, &text);
        }
    }

    /// Downloading and removing models. `true` if they are ready.
    pub fn package_settings(&mut self, ui: &mut Ui, package: Package) -> bool {
        let megabytes = |bytes: u64| bytes / 1_000_000;
        match self.ai.model(package) {
            Model::Unavailable => {}
            Model::Missing => {
                let text = tr!("Download model ({size} MB)", megabytes(package.size()));
                // One after another, there is only one connection.
                if ui.add_enabled(!self.ai.is_loading(), egui::Button::new(text)).clicked() {
                    self.download(package);
                }
            }
            Model::Loading(done) => {
                let total = package.size();
                let text = tr!("{done} of {total} MB", megabytes(done), megabytes(total));
                // The side panel is narrower than the settings.
                let width = ui.available_width().min(320.0);
                ui.add(ProgressBar::new(done as f32 / total as f32).text(text).desired_width(width));
                if ui.button(tr("Cancel download")).clicked() {
                    // Continues where it stopped next time.
                    self.ai.helper = None;
                    self.ai.states.insert(package, Model::Missing);
                    self.ai_photos();
                }
            }
            Model::Ready => {
                let mut button = ui.button(tr("Remove model"));
                if package == Package::Search {
                    button = button.on_hover_text(tr("Keywords stay as they are"));
                }
                if button.clicked() {
                    self.ai.helper = None;
                    match package.remove(&self.ai.models) {
                        Ok(()) => _ = self.ai.states.insert(package, Model::Missing),
                        Err(e) => self.ai.error = Some(e.to_string()),
                    }
                    self.ai_photos();
                    return false;
                }
                return true;
            }
        }
        false
    }

    fn download(&mut self, package: Package) {
        if package == Package::Faces {
            // Whoever downloads it wants to use it.
            self.settings.people = true;
        }
        self.ai.error = None;
        self.ai.states.insert(package, Model::Loading(0));
        self.ai.send(&Request::Download { package });
    }
}

#[cfg(test)]
impl Ai {
    /// As if the model was there, without the helper.
    ///
    /// For each photo its fingerprint and the keywords that fit.
    pub fn pretend(&mut self, photos: Vec<Option<(Fingerprint, &[&str])>>) {
        self.states = Package::ALL.map(|p| (p, Model::Ready)).into();
        self.crowd.set_photos(photos.len());
        let words = Words::load().unwrap();
        let fitting = |names: &[&str]| names.iter().map(|n| (words.place(n).unwrap(), 0.5)).collect();
        self.fitting = photos.iter().map(|p| p.as_ref().map(|p| fitting(p.1))).collect();
        self.prints = photos.into_iter().map(|p| p.map(|p| p.0)).collect();
        self.words = Some(words);
    }

    pub fn pretend_loading(&mut self) {
        self.states = Package::ALL.map(|p| (p, Model::Loading(p.size() / 5))).into();
    }

    pub fn pretend_search(&mut self, number: u64) {
        (self.asked, self.searching) = (number, true);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Otherwise the photos the old program had would stay unanswered forever.
    #[test]
    fn photos_are_handed_over_again() {
        let mut ai = Ai::default();
        ai.content.waiting = vec![1];
        ai.content.handed = [(PathBuf::from("a"), 2), (PathBuf::from("b"), 3)].into();
        ai.use_gpu(false);
        ai.content.waiting.sort_unstable();
        assert_eq!((ai.content.waiting.as_slice(), ai.content.handed.len()), (&[1, 2, 3][..], 0));
    }
}

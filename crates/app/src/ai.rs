//! Sets keywords for what is in the photos. Everything is computed on this computer,
//! see [`rd_ai`]. Without the model the program works as if this did not exist.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use eframe::egui::{self, ProgressBar, Ui};
use rd_ai::{Event, Fingerprint, Helper, Package, Request, Words};
use rd_i18n::tr;
use rd_library::PhotoEntry;

use crate::app::{App, Saved};
use crate::people::Crowd;
use crate::{dialog, settings};

/// So many photos are handed over at once, the others can still change their order.
const HANDED: usize = 32;
/// The helper needs much memory and is quickly started again.
const IDLE: Duration = Duration::from_secs(60);
/// Buttons for names, more would not be read any more.
const MAX_SHOWN: usize = 12;
/// Photos per frame whose keywords are looked up.
const PER_FRAME: usize = 32;
/// So many photos at once wait for being saved, so that changes by the user come soon after.
const UNSAVED: usize = 16;
/// Keywords arrive one photo at a time, lists are only updated this often.
const REFRESH: Duration = Duration::from_secs(1);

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
    /// Photos with a fingerprint that may not have their keywords yet.
    unset: Vec<usize>,
    /// Lists do not show the newest keywords yet.
    outdated: bool,
    refreshed: Option<Instant>,
    #[cfg(test)]
    pretended: HashMap<usize, &'static [&'static str]>,
    content: Queue,
    faces: Queue,
    pub crowd: Crowd,
    /// What the helper computes on, known after its start.
    device: Option<bool>,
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
        self.progress().is_some() || self.is_loading()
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
        for state in self.states.values_mut().filter(|s| matches!(s, Model::Loading(_))) {
            *state = Model::Missing;
        }
    }

    pub fn set_photos(&mut self, photos: &[PhotoEntry], content: bool, faces: bool) {
        self.content.clear();
        self.faces.clear();
        self.prints = vec![None; photos.len()];
        self.unset.clear();
        self.crowd.set_photos(photos.len());
        if self.helper.is_some() {
            self.send(&Request::Stop);
        }
        let missing =
            |known: &dyn Fn(usize) -> bool| (0..photos.len()).rev().filter(|i| !known(*i)).collect();
        if content && self.is_ready(Package::Keywords) {
            if let Some(Ok(found)) = self.store.as_ref().map(|s| s.load(photos)) {
                self.prints = found;
            }
            self.content.waiting = missing(&|i| self.prints[i].is_some());
            self.unset = (0..photos.len()).filter(|i| self.prints[*i].is_some()).collect();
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

    /// Keywords for a photo, none without a fingerprint.
    fn fitting(&self, photo: usize, language: &str) -> Vec<&'static str> {
        let Some(words) = &self.words else { return Vec::new() };
        #[cfg(test)]
        if let Some(names) = self.pretended.get(&photo) {
            return names.iter().map(|n| words.name(words.place(n).unwrap(), language)).collect();
        }
        let Some(Some(print)) = self.prints.get(photo) else { return Vec::new() };
        words.recognize(print).into_iter().map(|(word, _)| words.name(word, language)).collect()
    }
}

impl App {
    fn ai_on(&self) -> bool {
        self.settings.ai && self.ai.is_ready(Package::Keywords)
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
        self.set_found_keywords();
        self.ai.crowd.refresh(self.ai.faces.left() > 0);
        if !self.ai.is_busy() && !self.smart.is_busy() && self.ai.used.is_some_and(|t| t.elapsed() > IDLE) {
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
                ai.states.insert(package, Model::Ready);
                ai.error = None;
                self.ai_photos();
            }
            Event::Device { gpu, .. } => ai.device = Some(gpu),
            Event::Photo { photo, fingerprint } => {
                if let Some(i) = ai.content.answered(&photo, true) {
                    ai.prints[i] = rd_ai::from_text(&fingerprint);
                    ai.unset.push(i);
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
            Event::Mask { id, mask } => self.mask_found(id, &mask),
            Event::MaskFailed { error, .. } => self.smart_failed(&error),
            Event::Failed { error } => {
                ai.fail(error);
                self.smart.cancel();
            }
            Event::Ended => {
                if ai.helper.is_some() {
                    ai.fail(tr("The AI program has ended unexpectedly").into());
                    self.smart.cancel();
                }
            }
        }
    }

    /// Adds the keywords for what is in the photos, once per photo.
    fn set_found_keywords(&mut self) {
        if !self.ai_on() || (self.ai.unset.is_empty() && !self.ai.outdated) {
            return;
        }
        let language = self.settings.language.clone();
        let mut later = Vec::new();
        let mut left = PER_FRAME;
        while left > 0
            && self.saver.waiting() < UNSAVED
            && let Some(photo) = self.ai.unset.pop()
        {
            match self.records.get(photo) {
                // Its sidecar is still being read.
                Some(Saved::Pending) => later.push(photo),
                Some(Saved::Known(record)) if !record.recognized => {
                    left -= 1;
                    let words = self.ai.fitting(photo, &language);
                    // Nothing is written next to photos nothing is known about.
                    if !words.is_empty() {
                        self.change_and_save(photo, &|record| {
                            words.iter().for_each(|w| record.add_keyword(w));
                            record.recognized = true;
                        });
                        self.ai.outdated = true;
                    }
                }
                _ => {}
            }
        }
        if left == 0
            && let Some(ctx) = &self.ai.wake
        {
            ctx.request_repaint();
        }
        self.ai.unset.append(&mut later);
        let ended = self.ai.unset.is_empty() && self.ai.content.left() == 0;
        if self.ai.outdated && (ended || self.ai.refreshed.is_none_or(|t| t.elapsed() > REFRESH)) {
            self.ai.outdated = false;
            self.ai.refreshed = Some(Instant::now());
            self.filter_changed = true;
        }
    }

    /// Names of people in the selected photos, a click adds one of them as keyword.
    pub fn keyword_suggestions(&mut self, ui: &mut Ui, targets: &[usize]) {
        if !self.people_on() {
            return;
        }
        let found = self.ai.crowd.names(targets, &self.records);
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

    /// Parts of the settings window.
    pub fn ai_settings(&mut self, ui: &mut Ui) {
        if self.ai.program.is_none() {
            return dialog::group(ui, tr("Artificial intelligence"), |ui| {
                dialog::hint(ui, tr("This version does not contain the AI program."));
            });
        }
        dialog::group(ui, tr("Artificial intelligence"), |ui| {
            dialog::hint(
                ui,
                tr(
                    "Everything is computed on this computer, photos never leave it. Models are downloaded once from huggingface.co. The only time the program uses the internet.",
                ),
            );
            if let Some(error) = &self.ai.error {
                ui.colored_label(crate::theme::ERROR, error);
            }
        });
        let before = (self.settings.ai, self.settings.people);
        dialog::group(ui, tr("Keywords"), |ui| {
            dialog::hint(
                ui,
                tr(
                    "Recognizes what is in the photos and adds keywords, so that you can search for it. They are stored with the photos like your own. Keywords you remove do not come back.",
                ),
            );
            if self.package_settings(ui, Package::Keywords) {
                ui.checkbox(&mut self.settings.ai, tr("Add keywords automatically"));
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
        if (self.settings.ai, self.settings.people) != before {
            self.ai_photos();
        }
    }

    fn analyzed(&mut self, ui: &mut Ui) {
        let analyzed = self.ai.prints.iter().flatten().count();
        let mut text = tr!("{} of {} photos analyzed", analyzed, self.ai.prints.len());
        match self.ai.device {
            Some(true) => text += &format!(", {}", tr("on the graphics card")),
            Some(false) => text += &format!(", {}", tr("on the processor")),
            None => {}
        }
        dialog::hint(ui, &text);
        if self.ai.content.failed > 0 {
            dialog::hint(ui, &tr!("{n} photos could not be read", self.ai.content.failed));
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
                ui.add(ProgressBar::new(done as f32 / total as f32).text(text).desired_width(320.0));
                if ui.button(tr("Cancel download")).clicked() {
                    // Continues where it stopped next time.
                    self.ai.helper = None;
                    self.ai.states.insert(package, Model::Missing);
                    self.ai_photos();
                }
            }
            Model::Ready => {
                if ui.button(tr("Remove model")).on_hover_text(tr("Keywords stay as they are")).clicked() {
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
    /// For each photo the keywords that fit.
    pub fn pretend(&mut self, photos: Vec<Option<&'static [&'static str]>>) {
        self.states = Package::ALL.map(|p| (p, Model::Ready)).into();
        self.crowd.set_photos(photos.len());
        let words = Words::load().unwrap();
        self.pretended = photos.iter().enumerate().filter_map(|(i, p)| Some((i, (*p)?))).collect();
        self.unset = self.pretended.keys().copied().collect();
        self.prints = vec![None; photos.len()];
        self.words = Some(words);
    }
}

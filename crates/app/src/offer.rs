//! Settings of other programs that lie next to photos or inside of them: a mark on the photo, and an
//! offer to take them over.

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

use eframe::egui::{self, Align, Button, CornerRadius, Layout, Rect, Sense, Ui, vec2};
use rd_core::EditState;
use rd_i18n::tr;
use rd_library::PhotoEntry;
use rd_sidecar::Store;

use crate::app::{App, View};
use crate::theme;
use crate::widgets::paint_sliders;

/// Number of photos that were looked at, and the settings that were found.
type Found = (usize, HashMap<PathBuf, EditState>);

/// Few, so that the pictures on a slow drive do not have to wait.
const THREADS: usize = 3;

#[derive(Default)]
pub struct Offer {
    /// Photos with settings and the program they come from.
    available: HashMap<PathBuf, &'static str>,
    /// Photos that have been looked at since the folder was opened.
    looked: HashSet<PathBuf>,
    search: Option<Receiver<(PathBuf, &'static str)>>,
    stop: Arc<AtomicBool>,
    /// The user does not want them now.
    later: bool,
    taking: Option<Receiver<Found>>,
}

impl Drop for Offer {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

impl Offer {
    /// `same`: the folder was only read again.
    pub fn look(&mut self, store: &Store, photos: &[PhotoEntry], same: bool) {
        if !same {
            self.looked.clear();
            self.available.clear();
        }
        let new: Vec<PathBuf> =
            photos.iter().filter(|p| !self.looked.contains(&p.path)).map(|p| p.path.clone()).collect();
        if new.is_empty() {
            return;
        }
        if !same {
            self.stop.store(true, Ordering::Relaxed);
            self.stop = Arc::default();
            self.search = None;
        } else if self.search.is_some() {
            // The rest is looked at the next time.
            return;
        }
        self.looked.extend(new.iter().cloned());
        let (sender, receiver) = channel();
        self.search = Some(receiver);
        let (next, photos) = (Arc::new(AtomicUsize::new(0)), Arc::new(new));
        for _ in 0..THREADS {
            let (next, photos, stop) = (next.clone(), photos.clone(), self.stop.clone());
            let (store, sender) = (store.clone(), sender.clone());
            std::thread::spawn(move || {
                while let Some(photo) = photos.get(next.fetch_add(1, Ordering::Relaxed)) {
                    if stop.load(Ordering::Relaxed) {
                        return;
                    }
                    if let Some(found) = store.foreign_settings(photo) {
                        let _ = sender.send((photo.clone(), found.program()));
                    }
                }
            });
        }
    }

    /// Looks at all photos again the next time.
    pub fn forget(&mut self) {
        self.looked.clear();
    }

    pub fn has(&self, photo: &PhotoEntry) -> bool {
        self.available.contains_key(&photo.path)
    }

    fn receive(&mut self, ctx: &egui::Context) {
        let Some(search) = &self.search else { return };
        loop {
            match search.try_recv() {
                Ok((photo, program)) => _ = self.available.insert(photo, program),
                Err(TryRecvError::Empty) => return ctx.request_repaint_after(Duration::from_millis(100)),
                Err(TryRecvError::Disconnected) => break,
            }
        }
        self.search = None;
    }
}

impl App {
    /// Once per frame.
    pub fn receive_offer(&mut self, ctx: &egui::Context) {
        self.offer.receive(ctx);
        let Some(taking) = &self.offer.taking else { return };
        let Ok((asked, found)) = taking.try_recv() else {
            return ctx.request_repaint_after(Duration::from_millis(100));
        };
        self.offer.taking = None;
        self.notice = None;
        // Another folder may have been opened in the meantime.
        let targets: Vec<usize> =
            (0..self.photos().len()).filter(|i| found.contains_key(&self.photos()[*i].path)).collect();
        self.change_each(&targets, Some(tr("Settings of another program")), &|path, old| {
            let Some(new) = found.get(path) else { return old.clone() };
            // Those have no counterpart over there.
            EditState { masks: old.masks.clone(), spots: old.spots.clone(), ..new.clone() }
        });
        if self.notice.is_none() {
            let text = match (targets.len(), asked) {
                (0, _) => tr("No settings of other programs found").to_owned(),
                (1, 1) => tr("Settings taken over, Ctrl + Z undoes it").to_owned(),
                (count, asked) => {
                    tr!("Settings taken over for {count} of {asked} photos", count, asked)
                }
            };
            self.notice = Some((text, false));
        }
    }

    /// Reads the settings in the background, [`Self::receive_offer`] applies them.
    pub fn take_over_settings(&mut self, targets: &[usize]) {
        let photos: Vec<PathBuf> = targets.iter().map(|i| self.photos()[*i].path.clone()).collect();
        let (sender, receiver) = channel();
        let store = self.store.clone();
        self.offer.taking = Some(receiver);
        self.notice = Some((tr("Taking over settings …").into(), false));
        std::thread::spawn(move || {
            let next = AtomicUsize::new(0);
            let read = || {
                let mut found = Vec::new();
                while let Some(photo) = photos.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let Some(settings) = store.foreign_settings(photo) else { continue };
                    let details = rd_raw::load_details(photo).unwrap_or_default();
                    let edit = settings.edit(details.size, details.orientation);
                    if edit != EditState::default() {
                        found.push((photo.clone(), edit));
                    }
                }
                found
            };
            let found = std::thread::scope(|scope| {
                let threads: Vec<_> = (0..THREADS).map(|_| scope.spawn(read)).collect();
                threads.into_iter().flat_map(|t| t.join().unwrap_or_default()).collect()
            });
            let _ = sender.send((photos.len(), found));
        });
    }

    /// Photos in view whose settings are still waiting.
    fn offered(&self) -> Vec<usize> {
        let waiting = |i: &usize| self.offer.has(&self.photos()[*i]) && !self.is_edited(*i);
        match self.view {
            View::Grid => self.shown.iter().copied().filter(waiting).collect(),
            View::Photo => {
                [self.selected].into_iter().filter(|i| *i < self.photos().len()).filter(waiting).collect()
            }
        }
    }

    /// Bar above the pictures, as long as there is something to take over.
    pub fn offer_bar(&mut self, ui: &mut Ui) {
        if self.offer.later || !self.settings.offer_settings || self.offer.taking.is_some() {
            return;
        }
        let targets = self.offered();
        if targets.is_empty() {
            return;
        }
        let mut programs = targets.iter().filter_map(|i| self.offer.available.get(&self.photos()[*i].path));
        let first = programs.next().copied().unwrap_or_default();
        let program = if programs.all(|p| *p == first) { first } else { tr("other programs") };
        let text = match targets.len() {
            1 => tr!("1 photo has develop settings from {program}.", program),
            n => tr!("{n} photos have develop settings from {program}.", n, program),
        };
        let hint = tr(
            "speedRaw already uses stars, flags and keywords of other programs. It computes develop settings differently, so the result is only similar. Ctrl + Z undoes it.",
        );
        let frame = egui::Frame::new().fill(theme::BAR).inner_margin(egui::Margin::symmetric(12, 0));
        egui::Panel::top("offer").exact_size(40.0).frame(frame).show(ui, |ui| {
            ui.horizontal_centered(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(20.0, 18.0), Sense::hover());
                paint_mark(ui, rect);
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    if ui.button(tr("Later")).on_hover_text(tr("Ask again after the next start")).clicked() {
                        self.offer.later = true;
                    }
                    let take = Button::new(tr("Take over")).fill(theme::ACCENT.gamma_multiply(0.35));
                    if ui.add(take).on_hover_text(hint).clicked() {
                        self.take_over_settings(&targets);
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                        ui.add(egui::Label::new(text).truncate()).on_hover_text(hint);
                    });
                });
            });
        });
    }
}

/// Settings of another program are waiting.
pub fn paint_mark(ui: &Ui, rect: Rect) {
    ui.painter().rect_filled(rect, CornerRadius::same(4), theme::ACCENT);
    paint_sliders(ui.painter(), rect.center(), theme::CANVAS);
}

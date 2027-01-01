//! Presets, named snapshots of a photo and transferring settings.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use eframe::egui::{self, Key, ScrollArea, Ui};
use rd_core::{EditState, MAX_STRENGTH, Parts};
use rd_i18n::{tr, tr_name};
use rd_presets::{Collection, Group, Preset, groups};
use rd_sidecar::Snapshot;

use crate::app::{App, Saved};
use crate::develop::{Changes, positive};
use crate::dialog;
use crate::manage::name_field;
use crate::panel::{group, section};
use crate::sidebar::list;
use crate::theme;
use crate::widgets::Slider;

/// What groups of settings are being chosen for.
enum Purpose {
    Copy,
    Save { name: String },
}

/// The preset clicked last, its strength can still be changed.
struct Applied {
    path: PathBuf,
    preset: Preset,
    /// The edit without it.
    before: EditState,
    /// Every strength in percent that was tried and what came of it, so that undoing finds it again.
    tried: Vec<(f32, EditState)>,
}

/// Number of photos that were looked at, and the settings that were found.
type AdobeFound = (usize, HashMap<PathBuf, EditState>);

pub struct Looks {
    pub collection: Collection,
    own: Vec<Preset>,
    built_in: Vec<Group>,
    /// Copied settings.
    pub copied: Option<(EditState, Parts)>,
    /// Most recently chosen groups, also apply next time.
    parts: Parts,
    choosing: Option<Purpose>,
    /// Settings that are only shown while the pointer rests on an entry.
    pub preview: Option<EditState>,
    applied: Option<Applied>,
    /// What the pointer hits during this pass.
    hovered: Option<EditState>,
    adobe: Option<Receiver<AdobeFound>>,
}

impl Looks {
    /// Whether the window for choosing settings is open.
    pub fn is_asking(&self) -> bool {
        self.choosing.is_some()
    }

    pub fn new(collection: Collection) -> Self {
        Self {
            own: collection.load(),
            collection,
            built_in: groups(),
            copied: None,
            parts: Parts::default(),
            choosing: None,
            preview: None,
            applied: None,
            hovered: None,
            adobe: None,
        }
    }

    /// Titles of the groups with the names of their presets, in the order of [`Self::all`].
    pub fn names(&self) -> Names {
        let own = self.own.iter().map(|p| p.name.clone()).collect();
        let others = self
            .built_in
            .iter()
            .map(|g| (tr_name(g.name), g.presets.iter().map(|p| tr_name(&p.name)).collect()));
        let all = std::iter::once((tr("Your presets").to_owned(), own)).chain(others);
        all.filter(|(_, names): &(String, Vec<String>)| !names.is_empty()).collect()
    }

    /// Own ones first.
    pub fn all(&self) -> impl Iterator<Item = &Preset> {
        self.own.iter().chain(self.built_in.iter().flat_map(|g| &g.presets))
    }
}

pub type Names = Vec<(String, Vec<String>)>;

/// Menu with a submenu for every group. Returns the position in [`Looks::all`] of the chosen preset.
pub fn preset_menu(ui: &mut Ui, groups: &[(String, Vec<String>)]) -> Option<usize> {
    let (mut chosen, mut first) = (None, 0);
    for (title, names) in groups {
        ui.menu_button(title, |ui| {
            ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                for (i, name) in names.iter().enumerate() {
                    if ui.button(name).clicked() {
                        chosen = Some(first + i);
                        ui.close();
                    }
                }
            });
        });
        first += names.len();
    }
    chosen
}

fn part_boxes(ui: &mut Ui, parts: &mut Parts) {
    for (label, value) in [
        (tr("White balance"), &mut parts.white_balance),
        (tr("Light"), &mut parts.light),
        (tr("Tone curve"), &mut parts.curve),
        (tr("Color, color mixer and color grading"), &mut parts.color),
        (tr("Effects"), &mut parts.effects),
        (tr("Sharpening and noise"), &mut parts.detail),
        (tr("Optics"), &mut parts.lens),
        (tr("Crop and rotation"), &mut parts.crop),
        (tr("Masks"), &mut parts.masks),
        (tr("Repairs"), &mut parts.spots),
    ] {
        ui.checkbox(value, label);
    }
}

impl App {
    /// Changes the edits of several photos and saves immediately.
    /// `name` is for the history, otherwise it says what changed.
    pub fn change_edits(
        &mut self,
        targets: &[usize],
        name: Option<&str>,
        change: &dyn Fn(&EditState) -> EditState,
    ) {
        self.change_each(targets, name, &|_, edit| change(edit));
    }

    /// Like [`Self::change_edits`], if the change is not the same for every photo.
    fn change_each(
        &mut self,
        targets: &[usize],
        name: Option<&str>,
        change: &dyn Fn(&PathBuf, &EditState) -> EditState,
    ) {
        self.finish_editing();
        let mut before = Vec::new();
        for &index in targets {
            self.ensure_known(index);
            if let (Some(photo), Some(Saved::Known(record))) =
                (self.photos().get(index), self.records.get(index))
            {
                before.push((photo.path.clone(), record.edit.clone()));
            }
        }
        self.replace_edits(targets, name, change);
        // The new state is kept as well, to recognize photos that were edited further since.
        let replaced = before.into_iter().map(|(path, old)| {
            let new = change(&path, &old);
            (path, [old, new])
        });
        self.replaced = replaced.collect();
    }

    /// Takes back the last change to several photos. `false` if there is none.
    pub fn undo_change(&mut self) -> bool {
        self.finish_editing();
        let before: HashMap<PathBuf, [EditState; 2]> =
            std::mem::take(&mut self.replaced).into_iter().collect();
        let unchanged = |i: &usize| match (before.get(&self.photos()[*i].path), self.records.get(*i)) {
            (Some([_, new]), Some(Saved::Known(record))) => record.edit == *new,
            _ => false,
        };
        let targets: Vec<usize> = (0..self.photos().len()).filter(unchanged).collect();
        if targets.is_empty() {
            return false;
        }
        self.replace_edits(&targets, None, &|path, edit| before.get(path).map_or(edit, |b| &b[0]).clone());
        let text = match targets.len() {
            1 => tr("Undone for 1 photo").to_owned(),
            count => tr!("Undone for {count} photos", count),
        };
        self.notice = Some((text, false));
        true
    }

    fn replace_edits(
        &mut self,
        targets: &[usize],
        name: Option<&str>,
        change: &dyn Fn(&PathBuf, &EditState) -> EditState,
    ) {
        for &index in targets {
            let Some(path) = self.photos().get(index).map(|p| p.path.clone()) else { continue };
            self.change_and_save(index, &|record| record.edit = change(&path, &record.edit));
            let Some(Saved::Known(record)) = self.records.get(index) else { continue };
            let edit = record.edit.clone();
            if let Some(history) = self.histories.get_mut(&path) {
                history.push(&edit, name.map(str::to_owned));
            }
            let open = self.photo.as_ref().is_some_and(|p| p.path == path);
            if !open || edit == EditState::default() {
                self.thumbs.invalidate(index);
            }
            if open {
                // Even while the grid is visible: otherwise the old state would come back later.
                self.edit = edit;
                self.leave_before();
                self.looks.preview = None;
                self.render(false);
            }
        }
        self.filter_changed = true;
    }

    pub fn choose_copy(&mut self) {
        if !self.targets().is_empty() {
            self.finish_editing();
            self.ensure_known(self.selected);
            self.looks.choosing = Some(Purpose::Copy);
        }
    }

    pub fn paste_edit(&mut self) {
        let targets = self.targets();
        let Some((from, parts)) = self.looks.copied.clone() else {
            self.notice = Some((tr("Copy settings first (Ctrl + Shift + C)").into(), false));
            return;
        };
        self.notice = None;
        self.change_edits(&targets, Some(tr("Settings pasted")), &|edit| edit.with(&from, parts));
        self.report(tr("Settings"), targets.len());
    }

    /// Looks for settings of Adobe programs in the background, [`Self::receive_adobe`] applies them.
    pub fn take_over_adobe(&mut self) {
        let photos: Vec<PathBuf> = self.targets().iter().map(|i| self.photos()[*i].path.clone()).collect();
        let (sender, receiver) = channel();
        let store = self.store.clone();
        self.looks.adobe = Some(receiver);
        self.notice = Some((tr("Looking for Adobe settings …").into(), false));
        std::thread::spawn(move || {
            let next = AtomicUsize::new(0);
            let read = || {
                let mut found = Vec::new();
                while let Some(photo) = photos.get(next.fetch_add(1, Ordering::Relaxed)) {
                    let Some(adobe) = store.adobe(photo) else { continue };
                    let details = rd_raw::load_details(photo).unwrap_or_default();
                    let edit = adobe.edit(details.size, details.orientation);
                    if edit != EditState::default() {
                        found.push((photo.clone(), edit));
                    }
                }
                found
            };
            let found = std::thread::scope(|scope| {
                let threads: Vec<_> = (0..4).map(|_| scope.spawn(read)).collect();
                threads.into_iter().flat_map(|t| t.join().unwrap_or_default()).collect()
            });
            let _ = sender.send((photos.len(), found));
        });
    }

    /// Once per frame.
    pub fn receive_adobe(&mut self, ctx: &egui::Context) {
        let Some(receiver) = &self.looks.adobe else { return };
        let Ok((asked, found)) = receiver.try_recv() else {
            ctx.request_repaint_after(Duration::from_millis(100));
            return;
        };
        self.looks.adobe = None;
        self.notice = None;
        // Another folder may have been opened in the meantime.
        let targets: Vec<usize> =
            (0..self.photos().len()).filter(|i| found.contains_key(&self.photos()[*i].path)).collect();
        self.change_each(&targets, Some(tr("Adobe settings")), &|path, old| {
            let Some(new) = found.get(path) else { return old.clone() };
            // Those have no counterpart over there.
            EditState { masks: old.masks.clone(), spots: old.spots.clone(), ..new.clone() }
        });
        if self.notice.is_none() {
            let text = match (targets.len(), asked) {
                (0, _) => tr("No Adobe settings found").to_owned(),
                (1, 1) => tr("Adobe settings taken over, the result is only similar").to_owned(),
                (count, asked) => {
                    tr!("Adobe settings taken over for {count} of {asked} photos", count, asked)
                }
            };
            self.notice = Some((text, false));
        }
    }

    pub fn apply_preset(&mut self, preset: &Preset) {
        let targets = self.targets();
        self.notice = None;
        let name = tr!("Preset “{name}”", tr_name(&preset.name));
        let open = self.photo.as_ref().map(|p| p.path.clone()).filter(|_| targets == [self.selected]);
        // A second click brings back the full strength, not the preset on top of itself.
        let again = self.applied_strength().is_some_and(|(p, _)| p == preset);
        let before = match self.looks.applied.take() {
            Some(applied) if again => applied.before,
            _ => self.edit.clone(),
        };
        self.change_edits(&targets, Some(&name), &|edit| preset.apply(edit));
        self.looks.applied = open.map(|path| Applied {
            path,
            preset: preset.clone(),
            before,
            tried: vec![(100.0, self.edit.clone())],
        });
        self.report(&tr!("“{}”", tr_name(&preset.name)), targets.len());
    }

    /// The preset the photo shows right now and its strength in percent. `None` as soon as anything else
    /// has been changed.
    fn applied_strength(&self) -> Option<(&Preset, f32)> {
        let applied = self.looks.applied.as_ref()?;
        let open = self.photo.as_ref().is_some_and(|p| p.path == applied.path);
        let (strength, _) = applied.tried.iter().rfind(|(_, edit)| open && *edit == self.edit)?;
        Some((&applied.preset, *strength))
    }

    /// Below the preset clicked last.
    fn strength_slider(&mut self, ui: &mut Ui, mut strength: f32) {
        let slider = Slider { range: 0.0..=MAX_STRENGTH * 100.0, default: 100.0, ..positive(tr("Strength")) };
        let mut changes = Changes::default();
        changes.slider(ui, &slider, &mut strength);
        let Some(applied) = self.looks.applied.as_mut().filter(|_| changes.changed || changes.finished)
        else {
            return;
        };
        self.edit = applied.preset.apply_with(&applied.before, strength / 100.0);
        applied.tried.retain(|(s, _)| *s != strength);
        applied.tried.push((strength, self.edit.clone()));
        let name = tr!("Preset “{name}”", tr_name(&applied.preset.name));
        self.edited_as(!changes.dragging, Some(format!("{name} {strength:.0} %")));
    }

    fn report(&mut self, what: &str, count: usize) {
        // An error, such as a locked photo, is more important.
        if self.notice.is_none() && count > 1 {
            self.notice = Some((tr!("{what} applied to {count} photos", what, count), false));
        }
    }

    /// Left side while developing.
    pub fn develop_side(&mut self, ui: &mut Ui) {
        ScrollArea::vertical().id_salt("presets").auto_shrink(false).show(ui, |ui| {
            theme::leave_room_for_scroll_bar(ui, theme::SIDE_MARGIN);
            self.looks_panel(ui);
        });
    }

    fn looks_panel(&mut self, ui: &mut Ui) {
        let ready = self.locked().is_none()
            && self.photo.as_ref().is_some_and(|p| p.opened.is_some() && p.error.is_none())
            && self.crop.is_none();
        ui.add_enabled_ui(ready, |ui| {
            self.preset_section(ui);
            self.snapshot_section(ui);
            section(ui, tr("Transfer"), |ui| {
                if ui.button(tr("Copy settings …")).on_hover_text(tr("Ctrl + Shift + C")).clicked() {
                    self.choose_copy();
                }
                let paste = egui::Button::new(tr("Paste settings"));
                let hint = tr("Ctrl + Shift + V, in the library for all selected photos");
                if ui.add_enabled(self.looks.copied.is_some(), paste).on_hover_text(hint).clicked() {
                    self.paste_edit();
                }
            });
            self.history_section(ui);
            ui.add_space(16.0);
        });
    }

    /// Every step since the photo was opened, the latest at the top.
    fn history_section(&mut self, ui: &mut Ui) {
        let Some(path) = self.photo.as_ref().map(|p| p.path.clone()) else { return };
        // Out of the way, so that the entries can use everything else.
        let Some(history) = self.histories.remove(&path) else { return };
        let mut chosen = None;
        section(ui, tr("History"), |ui| {
            list(ui, |ui| {
                for (i, (name, edit)) in history.steps().enumerate().rev() {
                    let current = i == history.at();
                    let response = ui.push_id(i, |ui| self.entry(ui, name, current, || edit.clone())).inner;
                    if response.clicked() && !current {
                        chosen = Some(i);
                    }
                }
            });
        });
        self.histories.insert(path, history);
        if let Some(i) = chosen {
            self.travel(|history| history.go_to(i).cloned());
        }
    }

    /// Entry across the full width. Shows `edit` in the photo while hovered.
    fn entry(
        &mut self,
        ui: &mut Ui,
        name: &str,
        current: bool,
        edit: impl FnOnce() -> EditState,
    ) -> egui::Response {
        let size = egui::vec2(ui.available_width(), 26.0);
        let button = egui::Button::selectable(current, name).truncate().min_size(size);
        let response = ui.add(button);
        if response.hovered() {
            self.looks.hovered = Some(edit());
        }
        response
    }

    fn preset_section(&mut self, ui: &mut Ui) {
        let (mut apply, mut delete) = (None, None);
        let own = (true, "Your presets", self.looks.own.clone());
        let others = self.looks.built_in.iter().map(|g| (false, g.name, g.presets.clone()));
        let all: Vec<_> = std::iter::once(own).chain(others).collect();
        for (i, (own, title, presets)) in all.into_iter().enumerate() {
            // Only the first ones are open at the beginning, the lists would be too long otherwise.
            group(ui, title, &tr_name(title), i < 2, |ui| {
                if own && presets.is_empty() {
                    ui.weak(tr("None yet. “Save as preset” creates one from the current sliders."));
                }
                list(ui, |ui| {
                    for preset in presets {
                        let now = self.edit.clone();
                        let name = if own { preset.name.clone() } else { tr_name(&preset.name) };
                        let strength = self.applied_strength().filter(|(p, _)| **p == preset).map(|s| s.1);
                        let current =
                            strength.is_some() || now != EditState::default() && preset.apply(&now) == now;
                        let response = self.entry(ui, &name, current, || preset.apply(&now));
                        if own {
                            response.context_menu(|ui| {
                                if ui.button(tr("Delete preset")).clicked() {
                                    delete = Some(preset.name.clone());
                                }
                            });
                        }
                        if response.clicked() {
                            apply = Some(preset);
                        }
                        if let Some(strength) = strength {
                            self.strength_slider(ui, strength);
                        }
                    }
                });
                if own {
                    ui.add_space(4.0);
                    let save = egui::Button::new(tr("Save as preset …"));
                    if ui.add_enabled(self.edit != EditState::default(), save).clicked() {
                        self.looks.choosing = Some(Purpose::Save { name: String::new() });
                    }
                }
            });
        }
        if let Some(preset) = apply {
            self.apply_preset(&preset);
        }
        if let Some(name) = delete {
            if let Err(e) = self.looks.collection.delete(&name) {
                self.notice = Some((tr!("Preset not deleted: {e}", e), true));
            }
            self.looks.own = self.looks.collection.load();
        }
    }

    fn snapshot_section(&mut self, ui: &mut Ui) {
        let snapshots = match self.records.get(self.selected) {
            Some(Saved::Known(record)) => record.snapshots.clone(),
            _ => Vec::new(),
        };
        let (mut restore, mut delete) = (None, None);
        section(ui, tr("Snapshots of this photo"), |ui| {
            if snapshots.is_empty() {
                ui.weak(tr("Keeps the current state so that you can return to it later."));
            }
            if !snapshots.is_empty() {
                list(ui, |ui| {
                    for (i, snapshot) in snapshots.iter().enumerate() {
                        let current = snapshot.edit == self.edit;
                        let response = self.entry(ui, &snapshot.name, current, || snapshot.edit.clone());
                        if response.clicked() {
                            restore = Some(snapshot.clone());
                        }
                        response.context_menu(|ui| {
                            if ui.button(tr("Delete snapshot")).clicked() {
                                delete = Some(i);
                            }
                        });
                    }
                });
            }
            ui.add_space(4.0);
            if ui.button(tr("Take snapshot")).clicked() {
                let used = |n: &usize| snapshots.iter().any(|s| s.name == tr!("Snapshot {n}", n));
                let number = (1..).find(|n| !used(n)).unwrap_or(1);
                let snapshot = Snapshot { name: tr!("Snapshot {number}", number), edit: self.edit.clone() };
                self.change_record(|r| r.snapshots.push(snapshot));
            }
        });
        if let Some(snapshot) = restore {
            self.edit = snapshot.edit;
            self.edited_as(true, Some(snapshot.name));
        }
        if let Some(i) = delete {
            self.change_record(|r| {
                r.snapshots.remove(i);
            });
        }
    }

    /// After drawing: adapt the preview to the entry under the pointer.
    pub fn update_preview(&mut self) {
        let hovered = self.looks.hovered.take();
        if hovered != self.looks.preview {
            self.looks.preview = hovered;
            if self.crop.is_none() {
                self.render(false);
            }
        }
    }

    pub fn looks_dialog(&mut self, ctx: &egui::Context) {
        let Some(purpose) = &mut self.looks.choosing else { return };
        let (title, action) = match purpose {
            Purpose::Copy => (tr("Copy settings"), tr("Copy")),
            Purpose::Save { .. } => (tr("Save preset"), tr("Save")),
        };
        let (mut open, mut done) = (true, false);
        let parts = &mut self.looks.parts;
        let mut canceled = false;
        dialog::show(ctx, title, &mut open, 400.0, |ui| {
            let mut named = true;
            let mut enter = false;
            if let Purpose::Save { name } = purpose {
                let field = ui.add(name_field(name));
                if name.is_empty() && !field.has_focus() && !field.lost_focus() {
                    field.request_focus();
                }
                enter = field.lost_focus();
                named = !name.trim().is_empty();
            }
            dialog::group(ui, tr("What is included?"), |ui| part_boxes(ui, parts));
            let ready = named && *parts != Parts::NONE;
            let mut clicked = false;
            dialog::buttons(ui, |ui| {
                clicked = ui.add_enabled(ready, dialog::primary(action)).clicked();
                canceled = dialog::cancel(ui);
            });
            enter |= matches!(purpose, Purpose::Copy);
            done = ready && (clicked || enter && ui.input(|i| i.key_pressed(Key::Enter)));
        });
        self.manage.typing = true;
        let parts = *parts;
        if done {
            match self.looks.choosing.take() {
                Some(Purpose::Copy) => {
                    if let Some(Saved::Known(record)) = self.records.get(self.selected) {
                        self.looks.copied = Some((record.edit.clone(), parts));
                        self.notice = Some((tr("Settings copied").into(), false));
                    }
                }
                Some(Purpose::Save { name }) => {
                    let preset = Preset { name: name.trim().to_owned(), parts, edit: self.edit.clone() };
                    self.notice = match self.looks.collection.save(&preset) {
                        Ok(()) => Some((tr!("Preset “{}” saved", preset.name), false)),
                        Err(e) => Some((tr!("Preset not saved: {e}", e), true)),
                    };
                    self.looks.own = self.looks.collection.load();
                }
                None => {}
            }
        } else if !open || canceled || ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.looks.choosing = None;
        }
    }
}

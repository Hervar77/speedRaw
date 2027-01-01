//! Management: catalog, albums, import, filter, multiple selection and keywords.

use rd_i18n::tr;
use std::collections::BTreeSet;
use std::path::PathBuf;

use eframe::egui::{
    self, CursorIcon, DragAndDrop, FontId, Id, Key, LayerId, Order, Rect, Response, ScrollArea, Stroke,
    StrokeKind, TextEdit, Ui, ViewportCommand, vec2,
};
use rd_catalog::import::{CopyTo, Job, Progress};
use rd_catalog::{FolderInfo, Rule, Scope};
use rd_core::EditState;
use rd_library::folder_name;
use rd_sidecar::{Flag, Record};

use crate::app::{App, Saved, TITLE, View};
use crate::browser::{Action, Pick};
use crate::dialog;
use crate::filter::Counts;
use crate::folder::Origin;
use crate::history::History;
use crate::library::{Answer, Ask, Overview};
use crate::lightroom::Takeover;
use crate::panel::{section, section_as};
use crate::saver::Task;
use crate::settings::MonitorProfile;
use crate::theme;
use crate::widgets::label_name;

/// What a folder or file is being picked for.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Purpose {
    /// Color profile of the monitor.
    MonitorProfile,
    /// Profile of a printer, for the soft proof.
    ProofProfile,
    /// Picture that is laid on exported photos.
    Watermark,
    Open,
    ImportSource,
    ImportTarget,
    /// New location of a catalog folder.
    Relocate(PathBuf),
    LightroomCatalog,
    /// Where the photos of a root in that catalog are now.
    LightroomFolder(i64),
}

/// Window with a name field.
pub enum Naming {
    New {
        photos: Vec<i64>,
    },
    /// An album that fills itself. The folder is where the filter was used.
    Filling {
        rule: Rule,
        folder: Option<(i64, String)>,
    },
    Rename(i64),
}

#[derive(Default)]
pub struct ImportDialog {
    pub open: bool,
    pub source: Option<PathBuf>,
    recursive: bool,
    copy: bool,
    pub target: Option<PathBuf>,
    by_date: bool,
    to_dng: bool,
    /// Set while an import is running.
    pub progress: Option<Progress>,
    /// Result of the last import.
    pub failed: Vec<(PathBuf, String)>,
}

impl ImportDialog {
    pub fn start(&mut self, source: Option<PathBuf>) {
        if self.progress.is_none() {
            *self = Self {
                source,
                recursive: true,
                by_date: true,
                to_dng: false,
                target: self.target.take(),
                copy: self.copy,
                ..Self::default()
            };
        }
        self.open = true;
    }
}

/// State of the management, belongs to [`App`].
#[derive(Default)]
pub struct Manage {
    pub overview: Overview,
    pub import: ImportDialog,
    pub lightroom: Takeover,
    pub naming: Option<(Naming, String)>,
    /// Album whose conditions are being changed with the filter.
    pub adjusting: Option<(i64, String)>,
    /// For the filter, as soon as the photos are there.
    pub wanted_rule: Option<Rule>,
    removing: Option<Vec<i64>>,
    pub deleting: Option<(i64, String)>,
    /// Folder to remove from the catalog, `true` for its missing photos only.
    pub dropping: Option<(FolderInfo, bool)>,
    keyword: String,
    /// Photos with keywords the overview does not know yet are being saved.
    new_keywords: bool,
    versions: Option<(i64, Vec<rd_catalog::Version>)>,
    /// A text field is active, letters are not commands then.
    pub typing: bool,
    /// Show the catalog after startup once it is known to contain photos.
    pub show_at_start: bool,
    /// Switch to the catalog after the import.
    pub import_shows_catalog: bool,
    /// The search field should get the focus.
    pub focus_search: bool,
}

impl Manage {
    /// `catalog`: start with the catalog instead of a folder.
    pub fn new(catalog: bool) -> Self {
        Self { show_at_start: catalog, ..Self::default() }
    }

    /// Whether a question is open that Esc answers with no.
    pub fn is_asking(&self) -> bool {
        self.naming.is_some() || self.removing.is_some() || self.deleting.is_some() || self.dropping.is_some()
    }
}

/// What an album that fills itself contains, except for its folder.
pub fn conditions(rule: &Rule) -> String {
    let mut all = Vec::new();
    match rule.stars {
        0 => {}
        1 => all.push(tr("at least 1 star").to_owned()),
        n => all.push(tr!("at least {n} stars", n)),
    }
    match rule.flag {
        Some(Flag::Pick) => all.push(tr("Picked").to_owned()),
        Some(Flag::Reject) => all.push(tr("Rejected").to_owned()),
        _ => {}
    }
    if let Some(label) = rule.label {
        all.push(label_name(label).to_owned());
    }
    if rule.edited {
        all.push(tr("Edited").to_owned());
    }
    if let Some(keyword) = &rule.keyword {
        all.push(tr!("Keyword “{keyword}”", keyword));
    }
    if !rule.text.is_empty() {
        all.push(tr!("Text “{}”", rule.text));
    }
    all.join(", ")
}

/// Field for the name in a dialog.
pub fn name_field(name: &mut String) -> TextEdit<'_> {
    TextEdit::singleline(name).hint_text(tr("Name")).desired_width(f32::INFINITY).margin(vec2(12.0, 9.0))
}

/// Photos on their way to an album.
struct DraggedPhotos(Vec<i64>);

/// Number of photos next to the mouse.
pub fn paint_drag(ctx: &egui::Context) {
    let Some(photos) = DragAndDrop::payload::<DraggedPhotos>(ctx) else { return };
    let Some(pointer) = ctx.pointer_interact_pos() else { return };
    let painter = ctx.layer_painter(LayerId::new(Order::Tooltip, Id::unique("dragged photos")));
    let text = match photos.0.len() {
        1 => tr("1 photo").to_owned(),
        n => tr!("{count} photos", n),
    };
    let text = painter.layout_no_wrap(text, FontId::proportional(12.0), theme::CANVAS);
    let rect = Rect::from_min_size(pointer + vec2(14.0, 10.0), text.size() + vec2(16.0, 8.0));
    painter.rect_filled(rect, 6, theme::ACCENT);
    painter.galley(rect.min + vec2(8.0, 4.0), text, theme::CANVAS);
    // An album below the mouse shows a different one.
    if ctx.output(|o| o.cursor_icon) != CursorIcon::Copy {
        ctx.set_cursor_icon(CursorIcon::Grabbing);
    }
}

/// Highlights the target below the mouse. Returns the photos once they are dropped there.
pub fn accept_photos(ui: &Ui, target: &Response) -> Option<Vec<i64>> {
    if target.dnd_hover_payload::<DraggedPhotos>().is_some() {
        ui.painter().rect_stroke(target.rect, 5, Stroke::new(2.0, theme::ACCENT), StrokeKind::Inside);
        ui.ctx().set_cursor_icon(CursorIcon::Copy);
    }
    target.dnd_release_payload::<DraggedPhotos>().map(|photos| photos.0.clone())
}

impl App {
    pub fn ask(&self, ask: Ask) {
        if let Ok(library) = &self.library {
            library.ask(ask);
        }
    }

    pub fn scope(&self) -> Option<Scope> {
        match self.folder.as_ref()?.origin {
            Origin::Catalog(scope) => Some(scope),
            Origin::Folder => None,
        }
    }

    pub fn load_scope(&mut self, scope: Scope) {
        self.finish_editing();
        self.loading = true;
        self.wanted_scope = Some(scope);
        self.reopening = None;
        self.last_folder = None;
        (self.manage.adjusting, self.manage.wanted_rule) = (None, None);
        self.ask(Ask::Load(scope));
    }

    /// Nothing else is open. The last folder stays remembered, its drive may be back next time.
    pub fn show_catalog_at_start(&mut self) {
        if self.manage.show_at_start && self.manage.overview.total > 0 {
            self.manage.show_at_start = false;
            let last = self.last_folder.take();
            self.load_scope(Scope::All);
            self.last_folder = last;
        }
    }

    pub fn receive_library(&mut self, ctx: &egui::Context) {
        while let Some(answer) = self.library.as_ref().ok().and_then(|l| l.poll()) {
            match answer {
                Answer::Overview(overview) => {
                    self.manage.overview = overview;
                    self.show_catalog_at_start();
                    self.manage.show_at_start = false;
                }
                Answer::Loaded { scope, folder, records } => {
                    // Something else has been opened in the meantime.
                    if self.wanted_scope != Some(scope) {
                        continue;
                    }
                    self.receive_photos(ctx, Ok(*folder), Some(records));
                }
                Answer::Stored { photo, record } => {
                    if self.recent.get(&photo) == Some(&record) {
                        self.recent.remove(&photo);
                    }
                    let overview = &self.manage.overview;
                    self.manage.new_keywords |=
                        record.keywords.iter().any(|k| !overview.keywords.contains(k));
                    // Other photos may belong to the albums that fill themselves now.
                    let filling = overview.albums.iter().any(|a| a.rule.is_some());
                    if self.recent.is_empty() && (filling || self.manage.new_keywords) {
                        self.manage.new_keywords = false;
                        self.ask(Ask::Overview);
                    }
                }
                Answer::Changed => {
                    self.ask(Ask::Overview);
                    if let Some(scope) = self.scope().filter(|_| !self.loading) {
                        self.wanted_scope = Some(scope);
                        self.ask(Ask::Load(scope));
                    }
                }
                Answer::Records(records) => {
                    self.ask(Ask::Overview);
                    self.take_over(records);
                    let filling = self.folder.as_ref().is_some_and(|f| f.rule.is_some());
                    if let Some(scope) = self.scope().filter(|_| filling && !self.loading) {
                        self.wanted_scope = Some(scope);
                        self.ask(Ask::Load(scope));
                    }
                }
                Answer::Synced { conflicts } => {
                    if conflicts > 0 {
                        let text = match conflicts {
                            1 => tr(
                                "1 photo was changed in two places. The earlier state is available under “Information”.",
                            )
                            .to_owned(),
                            _ => tr!(
                                "{conflicts} photos were changed in two places. The earlier state is available under “Information”.",
                                conflicts
                            ),
                        };
                        self.notice = Some((text, false));
                    }
                }
                Answer::Importing(progress) => self.manage.import.progress = Some(progress),
                Answer::Imported(result) => {
                    self.manage.import.progress = None;
                    self.notice = Some(match result {
                        Ok(p) => {
                            let added = p.done - p.duplicates - p.failed.len();
                            let mut text = match added {
                                1 => tr("1 photo imported").to_owned(),
                                _ => tr!("{added} photos imported", added),
                            };
                            if p.duplicates > 0 {
                                text.push_str(&tr!(", {} already present", p.duplicates));
                            }
                            if p.done < p.total {
                                text.push_str(tr(", canceled"));
                            }
                            if !p.failed.is_empty() {
                                text.push_str(&tr!(", {} failed", p.failed.len()));
                                self.manage.import.open = true;
                            }
                            let error = !p.failed.is_empty();
                            // Settings may lie next to photos now that had none before.
                            self.offer.forget();
                            self.manage.import.failed = p.failed;
                            if self.folder.is_none() || self.manage.import_shows_catalog {
                                self.manage.import_shows_catalog = false;
                                self.load_scope(Scope::All);
                            }
                            (text, error)
                        }
                        Err(e) => (tr!("Import failed: {e}", e), true),
                    });
                }
                Answer::Versions { photo, versions } => self.manage.versions = Some((photo, versions)),
                Answer::Failed(e) => {
                    self.loading = false;
                    self.notice = Some((e, true));
                }
            }
        }
    }

    /// States that changed outside this window.
    fn take_over(&mut self, records: Vec<(i64, Record)>) {
        let Some(folder) = &self.folder else { return };
        let places: std::collections::HashMap<i64, usize> =
            folder.ids.iter().enumerate().map(|(i, id)| (*id, i)).collect();
        for (id, record) in records {
            let Some(&index) = places.get(&id) else { continue };
            let path = self.photos()[index].path.clone();
            // What is being edited or saved here is newer.
            if self.recent.contains_key(&path) || (index == self.selected && self.unsaved.is_some()) {
                continue;
            }
            if matches!(&self.records[index], Saved::Known(old) if **old == record) {
                continue;
            }
            self.thumbs.invalidate(index);
            let edit = record.edit.clone();
            self.records[index] = Saved::Known(Box::new(record));
            if self.photo.as_ref().is_some_and(|p| p.path == path) && self.crop.is_none() && edit != self.edit
            {
                self.edit = edit;
                self.histories.insert(path, History::new(self.edit.clone()));
                self.render(false);
            }
        }
        self.filter_changed = true;
    }

    // --- Selection

    /// Photos a command applies to.
    pub fn targets(&self) -> Vec<usize> {
        if self.view == View::Grid && self.marked.len() > 1 && self.marked.contains(&self.selected) {
            // In display order.
            self.shown.iter().copied().filter(|i| self.marked.contains(i)).collect()
        } else if self.selected < self.photos().len() && self.place.is_some() {
            vec![self.selected]
        } else {
            Vec::new()
        }
    }

    pub fn start_drag(&mut self, ctx: &egui::Context) {
        let photos = self.target_ids();
        if !photos.is_empty() {
            // The albums have to be visible.
            self.folders_open = true;
            DragAndDrop::set_payload(ctx, DraggedPhotos(photos));
        }
    }

    pub fn target_ids(&self) -> Vec<i64> {
        let Some(folder) = &self.folder else { return Vec::new() };
        self.targets().into_iter().filter_map(|i| folder.ids.get(i).copied()).collect()
    }

    pub fn mark(&mut self, index: usize, pick: Pick) {
        match pick {
            Pick::Single => self.marked = BTreeSet::from([index]),
            Pick::Toggle => {
                self.marked.insert(self.selected);
                if !self.marked.remove(&index) {
                    self.marked.insert(index);
                } else if index == self.selected {
                    // Deselecting the selected photo: another marked one takes over.
                    let next = self.marked.first().copied().unwrap_or(index);
                    self.marked.insert(next);
                    self.set_selected(next);
                    return;
                } else {
                    return;
                }
            }
            Pick::Range => {
                let place = |i: usize| self.shown.iter().position(|s| *s == i);
                if let (Some(a), Some(b)) = (place(self.selected), place(index)) {
                    let range = a.min(b)..=a.max(b);
                    self.marked = self.shown[range].iter().copied().collect();
                }
                // The photo selected first stays the starting point.
                return;
            }
        }
        self.set_selected(index);
    }

    /// Changes rating, flag or keywords of all selected photos.
    pub fn change_targets(&mut self, change: impl Fn(&mut Record)) {
        let targets = self.targets();
        if let [_] = targets.as_slice() {
            self.change_record(change);
        } else {
            self.save();
            for index in targets {
                self.change_and_save(index, &change);
            }
        }
        self.filter_changed = true;
    }

    /// Applies filter and order again. The selected photo stays as long as it matches.
    pub fn refresh_shown(&mut self) {
        self.filter_changed = false;
        let Some(folder) = &self.folder else { return };
        self.counts = Counts::new(self.records.iter().filter_map(|saved| match saved {
            Saved::Known(record) => Some(&**record),
            _ => None,
        }));
        let old = self.place;
        self.shown = self.filter.apply(folder, |i| match &self.records[i] {
            Saved::Known(record) => Some(record),
            _ => None,
        });
        let visible: BTreeSet<usize> = self.shown.iter().copied().collect();
        self.marked.retain(|i| visible.contains(i));
        self.place = self.shown.iter().position(|i| *i == self.selected);
        if self.place.is_none() && !self.shown.is_empty() {
            // The photo no longer matches: continue with the one that moved up.
            let place = old.unwrap_or(0).min(self.shown.len() - 1);
            let next = self.shown[place];
            self.set_selected(next);
            if self.view == View::Photo {
                self.show_photo();
            }
        }
        if self.marked.is_empty() {
            self.marked.insert(self.selected);
        }
        self.grid.reveal = true;
    }

    pub fn act(&mut self, action: Action) {
        match action {
            Action::Export => self.export.open = true,
            Action::Survey => self.start_survey(),
            Action::Merge(kind) => {
                self.save();
                // In the order in which they are shown.
                let photos = self.targets().into_iter().map(|i| self.photos()[i].path.clone()).collect();
                self.saver.send(Task::Merge(photos, kind));
                self.merging += 1;
                self.notice = None;
            }
            Action::CopyEdit => self.choose_copy(),
            Action::PasteEdit => self.paste_edit(),
            Action::TakeOverSettings => {
                let targets = self.targets();
                self.take_over_settings(&targets);
            }
            Action::Preset(i) => {
                let preset = self.looks.all().nth(i).cloned();
                if let Some(preset) = preset {
                    self.apply_preset(&preset);
                }
            }
            Action::Rotate(clockwise) => {
                let targets = self.targets();
                self.change_edits(&targets, None, &|edit| {
                    let mut edit = edit.clone();
                    edit.crop.rotate(clockwise);
                    edit
                });
            }
            Action::ResetEdit => {
                let targets = self.targets();
                self.change_edits(&targets, None, &|_| EditState::default());
                let text = match targets.len() {
                    1 => tr("Reset 1 photo, Ctrl + Z undoes it").to_owned(),
                    count => tr!("Reset {count} photos, Ctrl + Z undoes it", count),
                };
                self.notice = Some((text, false));
            }
            Action::AddToCatalog => {
                let source = self.folder.as_ref().map(|f| f.path.clone());
                self.manage.import.start(source);
            }
            Action::NewAlbum => {
                self.manage.naming = Some((Naming::New { photos: self.target_ids() }, String::new()));
            }
            Action::AddToAlbum(album) => self.ask(Ask::AddToAlbum { album, photos: self.target_ids() }),
            Action::RemoveFromAlbum(album) => {
                self.ask(Ask::RemoveFromAlbum { album, photos: self.target_ids() });
            }
            Action::RemoveFromCatalog => self.manage.removing = Some(self.target_ids()),
        }
    }

    // --- Left panel

    // --- Filter bar

    // --- Keywords and earlier states

    pub fn keyword_section(&mut self, ui: &mut Ui) {
        let targets = self.targets();
        if targets.is_empty() {
            return;
        }
        let title = match targets.len() {
            1 => tr("Keywords").to_owned(),
            n => tr!("Keywords for {n} photos", n),
        };
        section_as(ui, "Keywords of the photo", &title, |ui| self.keyword_editor(ui, &targets));
        self.version_section(ui);
    }

    fn keyword_editor(&mut self, ui: &mut Ui, targets: &[usize]) {
        let mut all: BTreeSet<&String> = BTreeSet::new();
        for index in targets {
            if let Saved::Known(record) = &self.records[*index] {
                all.extend(&record.keywords);
            }
        }
        let mut remove = None;
        if !all.is_empty() {
            ui.horizontal_wrapped(|ui| {
                for keyword in all {
                    if ui.button(format!("{keyword}  ×")).on_hover_text(tr("Remove")).clicked() {
                        remove = Some(keyword.clone());
                    }
                }
            });
        }
        let field = TextEdit::singleline(&mut self.manage.keyword)
            .hint_text(tr("New keyword, Enter adds it"))
            .desired_width(f32::INFINITY);
        let response = ui.add(field);
        self.manage.typing |= response.has_focus();
        let mut add = None;
        if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            add = Some(std::mem::take(&mut self.manage.keyword));
            // Allow entering the next one right away.
            response.request_focus();
            self.manage.typing = true;
        }
        let typed = self.manage.keyword.trim().to_lowercase();
        if !typed.is_empty() {
            let known = &self.manage.overview.keywords;
            let matching: Vec<String> =
                known.iter().filter(|k| k.to_lowercase().contains(&typed)).take(6).cloned().collect();
            ui.horizontal_wrapped(|ui| {
                for keyword in matching {
                    if ui.small_button(&keyword).clicked() {
                        add = Some(keyword);
                        self.manage.keyword.clear();
                    }
                }
            });
        }
        if let Some(keyword) = add.filter(|k| !k.trim().is_empty()) {
            // Commas separate several keywords.
            let words: Vec<&str> = keyword.split(',').collect();
            self.change_targets(|r| {
                words.iter().filter(|w| !w.trim().is_empty()).for_each(|w| r.add_keyword(w))
            });
        }
        if let Some(keyword) = remove {
            self.change_targets(|r| r.remove_keyword(&keyword));
        }
        self.keyword_suggestions(ui, targets);
        if let [photo] = targets {
            self.faces_in_photo(ui, *photo);
        }
    }

    fn version_section(&mut self, ui: &mut Ui) {
        let Some(id) = self.folder.as_ref().and_then(|f| f.ids.get(self.selected)).copied() else { return };
        if self.manage.versions.as_ref().is_none_or(|(photo, _)| *photo != id) {
            self.manage.versions = Some((id, Vec::new()));
            self.ask(Ask::Versions(id));
        }
        let Some((_, versions)) = &self.manage.versions else { return };
        if versions.is_empty() {
            return;
        }
        let mut restore = None;
        section(ui, tr("Earlier states"), |ui| {
            for version in versions {
                let age = version.created.elapsed().unwrap_or_default().as_secs();
                let age = match age {
                    60..120 => tr("1 minute ago").to_owned(),
                    0..3600 => tr!("{} minutes ago", age / 60),
                    3600..7200 => tr("1 hour ago").to_owned(),
                    7200..172_800 => tr!("{} hours ago", age / 3600),
                    _ => tr!("{} days ago", age / 86_400),
                };
                ui.horizontal(|ui| {
                    ui.weak(age);
                    if ui.small_button(tr("Restore")).clicked() {
                        restore = Some(version.record.clone());
                    }
                });
            }
        });
        if let Some(old) = restore {
            self.change_edits(&[self.selected], None, &|_| old.edit.clone());
            self.change_record(|r| (r.rating, r.flag, r.label) = (old.rating, old.flag, old.label));
        }
    }

    // --- Windows

    pub fn dialogs(&mut self, ctx: &egui::Context) {
        self.import_dialog(ctx);
        self.lightroom_dialog(ctx);
        self.naming_dialog(ctx);
        self.removing_dialog(ctx);
        self.dropping_dialog(ctx);
        self.looks_dialog(ctx);
    }

    fn import_dialog(&mut self, ctx: &egui::Context) {
        let mut open = self.manage.import.open;
        if !open {
            return;
        }
        let mut pick = None;
        let mut start = false;
        let mut cancel = false;
        let import = &mut self.manage.import;
        let mut close = false;
        dialog::show(ctx, tr("Import photos into the catalog"), &mut open, 520.0, |ui| {
            if let Some(progress) = &import.progress {
                let share = progress.done as f32 / progress.total.max(1) as f32;
                ui.label(match progress.total {
                    1 => tr!("{} of 1 photo", progress.done),
                    total => tr!("{} of {} photos", progress.done, total),
                });
                ui.add(egui::ProgressBar::new(share).fill(theme::ACCENT));
                dialog::hint(ui, tr("You can close this window, the import keeps running."));
                dialog::buttons(ui, |ui| cancel = ui.button(tr("Cancel import")).clicked());
                return;
            }
            if !import.failed.is_empty() {
                let text = match import.failed.len() {
                    1 => tr("1 file failed:").to_owned(),
                    count => tr!("{} files failed:", count),
                };
                ui.colored_label(theme::ERROR, text);
                ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                    theme::leave_room_for_scroll_bar(ui, 12.0);
                    for (path, error) in &import.failed {
                        ui.label(format!("{}: {error}", path.display()));
                    }
                });
                dialog::buttons(ui, |ui| {
                    if ui.add(dialog::primary(tr("Got it"))).clicked() {
                        import.failed.clear();
                        close = true;
                    }
                });
                return;
            }
            dialog::group(ui, tr("From which folder or card?"), |ui| {
                if dialog::folder(ui, import.source.as_deref(), tr("Choose folder")) {
                    pick = Some(Purpose::ImportSource);
                }
                ui.checkbox(&mut import.recursive, tr("Include all subfolders"));
            });
            dialog::group(ui, tr("What happens to the files?"), |ui| {
                ui.radio_value(&mut import.copy, false, tr("Photos stay where they are"));
                ui.radio_value(&mut import.copy, true, tr("Copy photos, for example from a card"));
            });
            if import.copy {
                dialog::group(ui, tr("Copy to"), |ui| {
                    if dialog::folder(ui, import.target.as_deref(), tr("Choose target folder")) {
                        pick = Some(Purpose::ImportTarget);
                    }
                    ui.checkbox(&mut import.by_date, tr("Into folders by capture date: 2024/2024-03-09"));
                    ui.checkbox(&mut import.to_dng, tr("Convert raw photos to DNG"))
                        .on_hover_text(tr("Lossless. Every DNG is compared with the original."));
                    dialog::hint(
                        ui,
                        tr(
                            "Every copy is verified. Photos you already have are skipped, nothing is deleted from the card.",
                        ),
                    );
                });
            }
            dialog::buttons(ui, |ui| {
                let ready = import.source.is_some() && (!import.copy || import.target.is_some());
                start = ui.add_enabled(ready, dialog::primary(tr("Import"))).clicked();
                close |= dialog::cancel(ui);
            });
        });
        open &= !close;
        self.manage.import.open &= open;
        if let Some(purpose) = pick {
            self.pick(ctx, purpose, true);
        }
        if cancel && let Ok(library) = &self.library {
            library.cancel_import();
        }
        if start {
            let import = &mut self.manage.import;
            let copy = import.copy.then(|| import.target.clone()).flatten();
            let copy = copy.map(|folder| CopyTo { folder, by_date: import.by_date, to_dng: import.to_dng });
            if let Some(source) = import.source.clone() {
                let job = Job { source, recursive: import.recursive, copy };
                import.progress = Some(Progress::default());
                self.manage.import_shows_catalog = self.scope().is_none();
                self.finish_editing();
                self.ask(Ask::Import(job));
            }
        }
    }

    fn naming_dialog(&mut self, ctx: &egui::Context) {
        let Some((naming, name)) = &mut self.manage.naming else { return };
        let title = match naming {
            Naming::New { .. } => tr("New album"),
            Naming::Filling { .. } => tr("Album that fills itself"),
            Naming::Rename(_) => tr("Rename album"),
        };
        let mut open = true;
        let mut done = false;
        let mut canceled = false;
        dialog::show(ctx, title, &mut open, 380.0, |ui| {
            let field = ui.add(name_field(name));
            if !field.has_focus() && !field.lost_focus() {
                field.request_focus();
            }
            let enter = field.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
            if let Naming::Filling { rule, folder } = naming {
                dialog::hint(ui, tr("Always contains all photos with:"));
                ui.label(conditions(rule));
                if let Some((id, name)) = folder {
                    let mut only = rule.folder.is_some();
                    ui.checkbox(&mut only, tr!("Only from the folder “{name}”", name));
                    rule.folder = only.then_some(*id);
                }
            }
            dialog::buttons(ui, |ui| {
                let named = !name.trim().is_empty();
                let button = ui.add_enabled(named, dialog::primary(tr("Save")));
                done = (enter || button.clicked()) && named;
                canceled = dialog::cancel(ui);
            });
        });
        self.manage.typing = true;
        if done && let Some((naming, name)) = self.manage.naming.take() {
            self.ask(match naming {
                Naming::New { photos } => Ask::CreateAlbum { name, photos },
                Naming::Filling { rule, .. } => Ask::CreateFilling { name, rule },
                Naming::Rename(album) => Ask::RenameAlbum { album, name },
            });
        } else if !open || canceled || ctx.input(|i| i.key_pressed(Key::Escape)) {
            self.manage.naming = None;
        }
    }

    fn dropping_dialog(&mut self, ctx: &egui::Context) {
        let Some((folder, only_missing)) = &self.manage.dropping else { return };
        let name = folder_name(&folder.path);
        let (title, text) = match only_missing {
            true => (
                tr("Remove missing photos"),
                match folder.missing {
                    1 => tr!(
                        "Remove 1 photo from the catalog whose file is gone from “{name}”?\nIts rating, keywords and edits in the catalog are forgotten.",
                        name
                    ),
                    count => tr!(
                        "Remove {} photos from the catalog whose files are gone from “{name}”?\nTheir ratings, keywords and edits in the catalog are forgotten.",
                        count,
                        name
                    ),
                },
            ),
            false => (
                tr("Remove folder from catalog"),
                match folder.photos {
                    1 => tr!(
                        "Remove the folder “{name}” with 1 photo from the catalog?\nThe file and its edits stay on disk. Its albums are forgotten.",
                        name
                    ),
                    count => tr!(
                        "Remove the folder “{name}” with {} photos from the catalog?\nThe files and their edits stay on disk. Their albums are forgotten.",
                        name,
                        count
                    ),
                },
            ),
        };
        let (mut open, mut confirmed, mut canceled) = (true, false, false);
        dialog::show(ctx, title, &mut open, 440.0, |ui| {
            ui.label(text);
            if folder.pending > 0 && !only_missing {
                ui.add_space(6.0);
                let warning = match folder.pending {
                    1 => tr(
                        "The edits of 1 photo are only in the catalog so far, because its drive could not be written to. They will be lost.",
                    )
                    .to_owned(),
                    count => tr!(
                        "The edits of {} photos are only in the catalog so far, because their drive could not be written to. They will be lost.",
                        count
                    ),
                };
                ui.colored_label(theme::ERROR, warning);
            }
            dialog::buttons(ui, |ui| {
                confirmed = ui.add(dialog::danger(tr("Remove"))).clicked();
                canceled = dialog::cancel(ui);
            });
        });
        canceled |= !open || ctx.input(|i| i.key_pressed(Key::Escape));
        if confirmed {
            let Some((folder, only_missing)) = self.manage.dropping.take() else { return };
            // An edit that has just been made belongs into the sidecar first.
            self.finish_editing();
            if only_missing {
                self.ask(Ask::RemoveMissing(folder.id));
            } else {
                self.ask(Ask::RemoveFolder(folder.id));
            }
            // The folder may be gone afterwards.
            if self.scope() == Some(Scope::Folder(folder.id)) {
                self.load_scope(Scope::All);
            }
        } else if canceled {
            self.manage.dropping = None;
        }
    }

    fn removing_dialog(&mut self, ctx: &egui::Context) {
        let (title, text, button) = match (&self.manage.removing, &self.manage.deleting) {
            (Some(photos), _) => (
                tr("Remove from catalog"),
                match photos.len() {
                    1 => tr(
                        "Remove 1 photo from the catalog?\nThe file and its edits stay on disk. Its albums are forgotten.",
                    )
                    .to_owned(),
                    count => tr!(
                        "Remove {} photos from the catalog?\nThe files and their edits stay on disk. Their albums are forgotten.",
                        count
                    ),
                },
                tr("Remove"),
            ),
            (None, Some((_, name))) => (
                tr("Delete album"),
                tr!("Delete the album “{name}”?\nThe photos in it are kept.", name),
                tr("Delete"),
            ),
            _ => return,
        };
        let (mut open, mut confirmed, mut canceled) = (true, false, false);
        dialog::show(ctx, title, &mut open, 440.0, |ui| {
            ui.label(text);
            dialog::buttons(ui, |ui| {
                confirmed = ui.add(dialog::danger(button)).clicked();
                canceled = dialog::cancel(ui);
            });
        });
        canceled |= !open || ctx.input(|i| i.key_pressed(Key::Escape));
        if confirmed {
            if let Some(photos) = self.manage.removing.take() {
                self.ask(Ask::Remove(photos));
            } else if let Some((album, _)) = self.manage.deleting.take() {
                if self.scope() == Some(Scope::Album(album)) {
                    self.load_scope(Scope::All);
                }
                self.ask(Ask::DeleteAlbum(album));
            }
        } else if canceled {
            (self.manage.removing, self.manage.deleting) = (None, None);
        }
    }

    pub fn picked_path(&mut self, ctx: &egui::Context, purpose: Purpose, path: PathBuf) {
        match purpose {
            Purpose::Open => self.open_path(ctx, path),
            Purpose::MonitorProfile => {
                self.settings.monitor = MonitorProfile::File(path);
                self.apply_settings();
            }
            Purpose::ProofProfile => self.proof_with(path),
            Purpose::Watermark => {
                self.settings.watermark.file = Some(path);
                self.save_settings();
            }
            Purpose::ImportSource => self.manage.import.source = Some(path),
            Purpose::ImportTarget => self.manage.import.target = Some(path),
            Purpose::LightroomCatalog => self.manage.lightroom.open(path),
            Purpose::LightroomFolder(root) => self.manage.lightroom.set_folder(root, path),
            Purpose::Relocate(from) => {
                self.finish_editing();
                self.ask(Ask::Relocate { from, to: path });
                self.ask(Ask::Sync);
            }
        }
    }

    pub fn set_title(&self, ctx: &egui::Context, title: &str) {
        ctx.send_viewport_cmd(ViewportCommand::Title(format!("{title} – {TITLE}")));
    }

    /// Data changed in this session but not yet in the catalog takes precedence over the database.
    pub fn newest(&self, path: &PathBuf, stored: Record) -> Record {
        self.recent.get(path).map_or(stored, |record| (**record).clone())
    }
}

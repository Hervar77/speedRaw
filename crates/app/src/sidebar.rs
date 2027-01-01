//! Left side of the library: catalog, folders, albums, filter and keywords below each other.

use std::path::PathBuf;

use eframe::egui::{
    Align, Button, ComboBox, Key, Layout, Response, RichText, ScrollArea, TextEdit, TextWrapMode, Ui,
};
use rd_catalog::{Album, Rule, Scope};
use rd_i18n::tr;
use rd_library::folder_name;
use rd_sidecar::{Flag, Label};

use crate::app::App;
use crate::browser::Action;
use crate::develop::name_list;
use crate::filter::Sort;
use crate::folder::Origin;
use crate::library::Ask;
use crate::manage::{Naming, Purpose, accept_photos, conditions};
use crate::panel::section;
use crate::theme;
use crate::widgets::{Icon, icon_button, label_name, labels, rating};

/// Entry of a list with a number on the right.
pub fn row(ui: &mut Ui, selected: bool, text: &str, count: usize) -> Response {
    let count = RichText::new(count.to_string()).color(theme::TEXT_DIM);
    ui.add(Button::selectable(selected, text).right_text(count))
}

/// Entries use the whole width, long names are shortened.
pub fn list<R>(ui: &mut Ui, content: impl FnOnce(&mut Ui) -> R) -> R {
    ui.scope(|ui| {
        ui.style_mut().wrap_mode = Some(TextWrapMode::Truncate);
        ui.spacing_mut().item_spacing.y = 2.0;
        ui.with_layout(Layout::top_down_justified(Align::Min), content).inner
    })
    .inner
}

impl App {
    pub fn library_panel(&mut self, ui: &mut Ui) {
        ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
            theme::leave_room_for_scroll_bar(ui, theme::SIDE_MARGIN);
            section(ui, tr("Catalog"), |ui| self.catalog_section(ui));
            section(ui, tr("Folders"), |ui| self.folder_section(ui));
            if self.library.is_ok() {
                section(ui, tr("Albums"), |ui| self.album_section(ui));
            }
            if self.people_on() {
                section(ui, tr("People"), |ui| self.people_section(ui));
            }
            section(ui, tr("Filter"), |ui| self.filter_section(ui));
            section(ui, tr("Keywords"), |ui| self.keyword_filter(ui));
            ui.add_space(16.0);
        });
    }

    fn open_scope(&mut self, scope: Scope) {
        self.load_scope(scope);
        self.show_grid();
    }

    fn catalog_section(&mut self, ui: &mut Ui) {
        if let Err(error) = &self.library {
            ui.colored_label(theme::ERROR, error);
            return;
        }
        let total = self.manage.overview.total;
        let current = self.scope() == Some(Scope::All);
        if list(ui, |ui| row(ui, current, tr("All photos"), total)).clicked() {
            self.open_scope(Scope::All);
        }
        if ui.button(tr("Import photos …")).clicked() {
            self.manage.import.start(None);
        }
    }

    fn folder_section(&mut self, ui: &mut Ui) {
        let current = self.scope();
        let (mut open, mut relocate, mut dropping) = (None, None, None);
        if !self.manage.overview.folders.is_empty() {
            list(ui, |ui| {
                for (folder, reachable) in &self.manage.overview.folders {
                    let name = folder_name(&folder.path);
                    let name = if *reachable { name } else { tr!("{name}  (not reachable)", name) };
                    let response = row(ui, current == Some(Scope::Folder(folder.id)), &name, folder.photos);
                    if response.clicked() {
                        open = Some(Scope::Folder(folder.id));
                    }
                    response.clone().on_hover_text(folder.path.display().to_string());
                    response.context_menu(|ui| {
                        if ui.button(tr("Folder was moved …")).clicked() {
                            relocate = Some(folder.path.clone());
                            ui.close();
                        }
                        ui.separator();
                        let hint = match reachable {
                            true => tr("No photo is missing"),
                            false => tr("The folder is not reachable right now"),
                        };
                        let button = Button::new(tr("Remove missing photos …"));
                        let possible = *reachable && folder.missing > 0;
                        if ui.add_enabled(possible, button).on_disabled_hover_text(hint).clicked() {
                            dropping = Some((folder.clone(), true));
                            ui.close();
                        }
                        if ui.button(tr("Remove from catalog …")).clicked() {
                            dropping = Some((folder.clone(), false));
                            ui.close();
                        }
                    });
                }
            });
        }
        if let Some(scope) = open {
            self.open_scope(scope);
        }
        if let Some(path) = relocate {
            self.pick(ui.ctx(), Purpose::Relocate(path), true);
        }
        if dropping.is_some() {
            self.manage.dropping = dropping;
        }

        let target = self.surroundings(ui);
        ui.horizontal_wrapped(|ui| {
            if ui.button(tr("Open folder …")).on_hover_text(tr("Ctrl + O")).clicked() {
                self.pick(ui.ctx(), Purpose::Open, true);
            }
            let outside = self.folder.as_ref().is_some_and(|f| f.origin == Origin::Folder);
            if outside && self.library.is_ok() && ui.button(tr("Add to catalog …")).clicked() {
                self.act(Action::AddToCatalog);
            }
        });
        if let Some(path) = target {
            self.open_path(ui.ctx(), path);
        }
    }

    /// Folders next to the one that is open without the catalog.
    fn surroundings(&self, ui: &mut Ui) -> Option<PathBuf> {
        let folder = self.folder.as_ref().filter(|f| f.origin == Origin::Folder)?;
        if !self.manage.overview.folders.is_empty() {
            ui.add_space(4.0);
            ui.weak(tr("Open without the catalog"));
        }
        let mut target = None;
        list(ui, |ui| {
            let mut row = |ui: &mut Ui, path: &PathBuf, text: String, current: bool| {
                let button = Button::selectable(current, text);
                if ui.add(button).on_hover_text(path.display().to_string()).clicked() && !current {
                    target = Some(path.clone());
                }
            };
            if let Some(parent) = &folder.around.parent {
                row(ui, parent, format!("‹  {}", folder_name(parent)), false);
            }
            // The current folder is missing from the list if its parent is not readable.
            let mut siblings = folder.around.siblings.clone();
            if !siblings.contains(&folder.path) {
                siblings = vec![folder.path.clone()];
            }
            for path in &siblings {
                let current = *path == folder.path;
                row(ui, path, folder_name(path), current);
                if current {
                    for child in &folder.around.children {
                        row(ui, child, format!("      {}", folder_name(child)), false);
                    }
                }
            }
        });
        target
    }

    fn album_section(&mut self, ui: &mut Ui) {
        let current = self.scope();
        let (mut open, mut rename, mut delete, mut dropped) = (None, None, None, None);
        let mut adjust = None;
        let (filling, albums): (Vec<&Album>, Vec<&Album>) =
            self.manage.overview.albums.iter().partition(|a| a.rule.is_some());
        for (albums, filling) in [(albums, false), (filling, true)] {
            if albums.is_empty() {
                continue;
            }
            if filling {
                ui.add_space(4.0);
                ui.weak(tr("Fill themselves"));
            }
            list(ui, |ui| {
                for album in albums {
                    let selected = current == Some(Scope::Album(album.id));
                    let mut response = row(ui, selected, &album.name, album.photos);
                    if response.clicked() {
                        open = Some(Scope::Album(album.id));
                    }
                    if let Some(rule) = &album.rule {
                        response = response.on_hover_text(self.conditions_with_folder(rule));
                    } else if let Some(photos) = accept_photos(ui, &response) {
                        dropped = Some((album.id, album.name.clone(), photos));
                    }
                    response.context_menu(|ui| {
                        if let Some(rule) = &album.rule
                            && ui.button(tr("Change conditions …")).clicked()
                        {
                            adjust = Some((album.id, album.name.clone(), rule.clone()));
                            ui.close();
                        }
                        if ui.button(tr("Rename …")).clicked() {
                            rename = Some((album.id, album.name.clone()));
                            ui.close();
                        }
                        if ui.button(tr("Delete album …")).clicked() {
                            delete = Some((album.id, album.name.clone()));
                            ui.close();
                        }
                    });
                }
            });
        }
        let button = ui.button(tr("New album …"));
        let photos = accept_photos(ui, &button);
        if button.on_hover_text(tr("Create an empty album, or drop photos here")).clicked()
            || photos.is_some()
        {
            let photos = photos.unwrap_or_default();
            self.manage.naming = Some((Naming::New { photos }, String::new()));
        }

        if let Some(scope) = open {
            self.open_scope(scope);
        }
        if let Some((album, name, rule)) = adjust {
            self.adjust_album(album, name, &rule);
        }
        if let Some((id, name)) = rename {
            self.manage.naming = Some((Naming::Rename(id), name));
        }
        if delete.is_some() {
            self.manage.deleting = delete;
        }
        if let Some((album, name, photos)) = dropped {
            let text = match photos.len() {
                1 => tr!("1 photo added to “{name}”", name),
                n => tr!("{n} photos added to “{name}”", n, name),
            };
            self.notice = Some((text, false));
            self.ask(Ask::AddToAlbum { album, photos });
        }
    }

    fn conditions_with_folder(&self, rule: &Rule) -> String {
        let text = conditions(rule);
        let Some(id) = rule.folder else { return text };
        let folder = self.manage.overview.folders.iter().find(|(f, _)| f.id == id);
        match folder {
            Some((folder, _)) => {
                format!("{text}\n{}", tr!("Only from the folder “{name}”", folder_name(&folder.path)))
            }
            None => format!("{text}\n{}", tr("Its folder is no longer in the catalog")),
        }
    }

    /// The filter shows the conditions, saving it changes the album.
    pub fn adjust_album(&mut self, album: i64, name: String, rule: &Rule) {
        self.open_scope(rule.folder.map_or(Scope::All, Scope::Folder));
        self.manage.adjusting = Some((album, name));
        self.manage.wanted_rule = Some(rule.clone());
    }

    /// Below the filter: keep it as an album that fills itself.
    fn keep_filter(&mut self, ui: &mut Ui) {
        // People and picture content are found by models and cannot be looked up in the catalog.
        if !self.filter.is_active() || self.filter.found.is_some() || !self.filter.content.is_empty() {
            return;
        }
        let folder = match self.scope() {
            Some(Scope::All) => None,
            Some(Scope::Folder(id)) => {
                Some((id, self.folder.as_ref().map_or_else(String::new, |f| f.title.clone())))
            }
            _ => return,
        };
        let rule = self.filter.rule(folder.as_ref().map(|f| f.0));
        if let Some((album, name)) = self.manage.adjusting.clone() {
            if ui.button(tr!("Save for “{name}”", name)).clicked() {
                self.ask(Ask::SetRule { album, rule });
                self.filter.clear();
                self.open_scope(Scope::Album(album));
            }
            return;
        }
        let button = ui.button(tr("Save as album …"));
        if button
            .on_hover_text(tr("The album fills itself: it always contains all photos that fit"))
            .clicked()
        {
            self.manage.naming = Some((Naming::Filling { rule, folder }, String::new()));
        }
    }

    fn filter_section(&mut self, ui: &mut Ui) {
        let before = self.filter.clone();
        let hint = match self.ai_on() {
            true => tr("Name, keyword, picture content"),
            false => tr("Name, keyword, camera, date"),
        };
        let filter = &mut self.filter;
        let field = TextEdit::singleline(&mut filter.text).hint_text(hint).desired_width(f32::INFINITY);
        let response = ui.add(field).on_hover_text(tr("Ctrl + F"));
        if std::mem::take(&mut self.manage.focus_search) {
            response.request_focus();
        }
        self.manage.typing |= response.has_focus();
        if response.has_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
            filter.text.clear();
            response.surrender_focus();
        }
        if self.filter.text != before.text {
            self.end_content_search();
        }
        if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            self.search_content();
        }
        self.content_search(ui);
        let filter = &mut self.filter;

        ui.add_space(4.0);
        list(ui, |ui| {
            for (flag, text, count) in [
                (Flag::Pick, tr("Picked"), self.counts.picked),
                (Flag::Reject, tr("Rejected"), self.counts.rejected),
            ] {
                if row(ui, filter.flag == Some(flag), text, count).clicked() {
                    filter.flag = (filter.flag != Some(flag)).then_some(flag);
                }
            }
            if row(ui, filter.edited, tr("Edited"), self.counts.edited).clicked() {
                filter.edited = !filter.edited;
            }
            if row(ui, filter.stars > 0, tr("Rated"), self.counts.rated).clicked() {
                filter.stars = u8::from(filter.stars == 0);
            }
        });
        ui.horizontal(|ui| {
            ui.add_space(12.0);
            ui.weak(tr("at least"));
            if let Some(stars) = ui.scope(|ui| rating(ui, filter.stars)).inner {
                filter.stars = stars;
            }
        });
        ui.horizontal(|ui| {
            ui.add_space(10.0);
            let counts = self.counts.labels;
            let hint = |l: Label| format!("{} ({})", label_name(l), counts[usize::from(l.number()) - 1]);
            if let Some(label) = labels(ui, filter.label.unwrap_or_default(), &hint) {
                filter.label = (filter.label != Some(label)).then_some(label);
            }
        });

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            let name = |sort| match sort {
                Sort::Date => tr("Date"),
                Sort::Name => tr("Name"),
                Sort::Rating => tr("Rating"),
            };
            let list = ComboBox::from_id_salt("sort")
                .selected_text(name(filter.sort))
                .width((ui.available_width() - 44.0).max(60.0))
                .show_ui(ui, |ui| {
                    for sort in [Sort::Date, Sort::Name, Sort::Rating] {
                        ui.selectable_value(&mut filter.sort, sort, name(sort));
                    }
                });
            name_list(&list.response, tr("Sort by"));
            let (icon, hint) = match filter.descending {
                true => (Icon::Descending, tr("Descending, click to reverse")),
                false => (Icon::Ascending, tr("Ascending, click to reverse")),
            };
            if icon_button(ui, icon, hint, false).clicked() {
                filter.descending = !filter.descending;
            }
        });
        if filter.is_active() && ui.button(tr("Clear filter")).clicked() {
            filter.clear();
            self.end_content_search();
        }
        self.keep_filter(ui);
        if self.filter != before {
            self.filter_changed = true;
        }
    }

    /// All keywords of the photos that are open, a click shows only the photos with one of them.
    fn keyword_filter(&mut self, ui: &mut Ui) {
        if self.counts.keywords.is_empty() {
            ui.weak(tr("No keywords yet"));
            return;
        }
        let mut clicked = None;
        list(ui, |ui| {
            for (keyword, count) in &self.counts.keywords {
                let selected = self.filter.keyword.as_ref() == Some(keyword);
                if row(ui, selected, keyword, *count).clicked() {
                    clicked = Some((!selected).then(|| keyword.clone()));
                }
            }
        });
        if let Some(keyword) = clicked {
            self.filter.keyword = keyword;
            self.filter_changed = true;
        }
    }
}

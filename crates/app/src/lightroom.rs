//! Window for taking over a catalog of Lightroom Classic.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::time::Duration;

use eframe::egui::{self, RichText, ScrollArea, Ui};
use rd_catalog::import::Progress;
use rd_catalog::lightroom::{Lightroom, Plan, Summary};
use rd_i18n::tr;

use crate::app::App;
use crate::dialog;
use crate::library::Ask;
use crate::manage::Purpose;
use crate::theme;

enum News {
    Read(Result<Summary, String>),
    /// Photos of a root in the folder chosen for it.
    Counted(i64, PathBuf, Result<usize, String>),
}

/// State of the window. Reading happens in threads of its own, catalogs can be large and drives slow.
#[derive(Default)]
pub struct Takeover {
    catalog: Option<PathBuf>,
    summary: Option<Summary>,
    error: Option<String>,
    folders: HashMap<i64, PathBuf>,
    /// `None` while the photos are still being looked for.
    counts: HashMap<i64, Option<usize>>,
    news: Vec<Receiver<News>>,
}

impl Takeover {
    fn run(&mut self, work: impl FnOnce() -> News + Send + 'static) {
        let (sender, receiver) = channel();
        self.news.push(receiver);
        std::thread::spawn(move || {
            let _ = sender.send(work());
        });
    }

    pub fn open(&mut self, catalog: PathBuf) {
        *self = Self { catalog: Some(catalog.clone()), ..Self::default() };
        self.run(move || {
            let summary = Lightroom::open(&catalog).and_then(|c| c.summary());
            News::Read(summary.map_err(|e| e.to_string()))
        });
    }

    pub fn set_folder(&mut self, root: i64, folder: PathBuf) {
        let Some(catalog) = self.catalog.clone() else { return };
        self.folders.insert(root, folder.clone());
        self.counts.insert(root, None);
        self.run(move || {
            let plan = Plan { catalog, folders: vec![(root, folder.clone())] };
            let count = Lightroom::open(&plan.catalog).and_then(|c| c.count(&plan));
            let count = count.map(|c| c.first().map_or(0, |c| c.1)).map_err(|e| e.to_string());
            News::Counted(root, folder, count)
        });
    }

    /// Whether everything is shown. `None` if the window is closed.
    pub fn settled(&self) -> Option<bool> {
        self.catalog.is_some().then_some(self.news.is_empty())
    }

    fn receive(&mut self, ctx: &egui::Context) {
        let mut news = Vec::new();
        self.news.retain(|receiver| match receiver.try_recv() {
            Ok(found) => {
                news.push(found);
                false
            }
            Err(e) => e == std::sync::mpsc::TryRecvError::Empty,
        });
        for news in news {
            match news {
                News::Read(Ok(summary)) => {
                    // On the same computer everything is still where it was.
                    let here = summary.roots.iter().map(|r| (r.id, PathBuf::from(&r.path)));
                    let here: Vec<(i64, PathBuf)> = here.filter(|(_, path)| path.is_dir()).collect();
                    self.summary = Some(summary);
                    here.into_iter().for_each(|(root, path)| self.set_folder(root, path));
                }
                News::Counted(root, folder, count) if self.folders.get(&root) == Some(&folder) => match count
                {
                    Ok(count) => _ = self.counts.insert(root, Some(count)),
                    Err(e) => self.error = Some(e),
                },
                News::Counted(..) => {}
                News::Read(Err(e)) => self.error = Some(e),
            }
        }
        if !self.news.is_empty() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }

    fn plan(&self) -> Option<(Plan, usize)> {
        let found: usize = self.counts.values().flatten().sum();
        if found == 0 || self.counts.values().any(Option::is_none) {
            return None;
        }
        let mut folders: Vec<(i64, PathBuf)> =
            self.folders.iter().map(|(id, path)| (*id, path.clone())).collect();
        folders.sort_unstable();
        Some((Plan { catalog: self.catalog.clone()?, folders }, found))
    }
}

fn numbers(ui: &mut Ui, summary: &Summary) {
    let rows = [
        (tr("Photos"), summary.photos),
        (tr("With stars"), summary.rated),
        (tr("With flag or color"), summary.marked),
        (tr("Developed"), summary.edited),
        (tr("Collections"), summary.albums.len()),
    ];
    egui::Grid::new("lightroom numbers").num_columns(2).spacing([24.0, 6.0]).show(ui, |ui| {
        for (name, number) in rows {
            ui.label(RichText::new(name).color(theme::TEXT_DIM));
            ui.label(number.to_string());
            ui.end_row();
        }
    });
}

impl App {
    pub fn lightroom_dialog(&mut self, ctx: &egui::Context) {
        let window = &mut self.manage.lightroom;
        window.receive(ctx);
        if window.catalog.is_none() {
            return;
        }
        let (mut open, mut choose, mut start) = (true, None, None);
        dialog::show(ctx, tr("Take over Lightroom catalog"), &mut open, 560.0, |ui| {
            if let Some(error) = &window.error {
                ui.colored_label(theme::ERROR, error);
                return;
            }
            let Some(summary) = &window.summary else {
                ui.horizontal(|ui| {
                    ui.spinner();
                    ui.label(tr("Reading the catalog …"));
                });
                return;
            };
            numbers(ui, summary);
            ui.add_space(10.0);
            dialog::group(ui, tr("Where are the photos now?"), |ui| {
                ScrollArea::vertical().max_height(300.0).show(ui, |ui| {
                    theme::leave_room_for_scroll_bar(ui, 12.0);
                    for root in &summary.roots {
                        ui.add(egui::Label::new(format!("{} ({})", root.path, root.photos)).truncate());
                        if dialog::folder(
                            ui,
                            window.folders.get(&root.id).map(PathBuf::as_path),
                            tr("Choose"),
                        ) {
                            choose = Some(root.id);
                        }
                        let text = match window.counts.get(&root.id) {
                            None => tr("Without a folder, these photos are left out.").to_owned(),
                            Some(None) => tr("Looking for the photos …").to_owned(),
                            Some(Some(0)) => tr("None of the photos are there.").to_owned(),
                            Some(Some(n)) => tr!("{n} of {} photos found", n, root.photos),
                        };
                        dialog::hint(ui, &text);
                        ui.add_space(6.0);
                    }
                });
            });
            dialog::hint(
                ui,
                tr(
                    "The catalog of Lightroom and your photos stay unchanged. Stars, flags, colors and keywords are only filled in where you have not set any here. Collections become albums. Develop settings are offered afterwards.",
                ),
            );
            let plan = window.plan();
            dialog::buttons(ui, |ui| {
                let text = match &plan {
                    Some((_, n)) => format!("{} ({n})", tr("Take over")),
                    None => tr("Take over").to_owned(),
                };
                if ui.add_enabled(plan.is_some(), dialog::primary(&text)).clicked() {
                    start = plan.map(|p| p.0);
                }
                if dialog::cancel(ui) {
                    window.catalog = None;
                }
            });
        });
        if !open {
            window.catalog = None;
        }
        if let Some(root) = choose {
            self.pick(ctx, Purpose::LightroomFolder(root), true);
        }
        if let Some(plan) = start {
            self.manage.lightroom = Takeover::default();
            // The usual window shows the progress.
            self.manage.import.start(None);
            self.manage.import.progress = Some(Progress::default());
            self.manage.import_shows_catalog = true;
            self.finish_editing();
            self.ask(Ask::ImportLightroom(plan));
        }
    }
}

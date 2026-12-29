//! Window for exporting photos.

use crate::dialog;
use crate::widgets::Slider;
use rd_i18n::tr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};

use eframe::egui::{self, Ui, vec2};
use rd_export::{Format, Options};

/// Export in progress.
struct Batch {
    total: usize,
    done: usize,
    written: usize,
    failed: usize,
    error: Option<String>,
    last: Option<PathBuf>,
    cancel: Arc<AtomicBool>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Jpeg,
    Png,
    Tiff,
    Dng,
}

pub struct ExportDialog {
    pub open: bool,
    batch: Option<Batch>,
    kind: Kind,
    quality: u8,
    cut_out: bool,
    limit: bool,
    max_edge: u32,
    /// `None`: subfolder "Export" next to the photo.
    folder: Option<PathBuf>,
    picked: (Sender<PathBuf>, Receiver<PathBuf>),
}

impl Default for ExportDialog {
    fn default() -> Self {
        Self {
            open: false,
            batch: None,
            kind: Kind::Jpeg,
            quality: 90,
            cut_out: false,
            limit: false,
            max_edge: 2048,
            folder: None,
            picked: channel(),
        }
    }
}

fn title(count: usize) -> String {
    if count == 1 { tr("Export photo").to_owned() } else { tr!("Export {count} photos", count) }
}

impl ExportDialog {
    /// Registers new jobs. If they join a running export, it keeps counting.
    pub fn begin(&mut self, count: usize) -> Arc<AtomicBool> {
        let batch = self.batch.get_or_insert_with(|| Batch {
            total: 0,
            done: 0,
            written: 0,
            failed: 0,
            error: None,
            last: None,
            cancel: Arc::default(),
        });
        batch.total += count;
        batch.cancel.clone()
    }

    pub fn progress(&self) -> Option<(usize, usize)> {
        self.batch.as_ref().map(|b| (b.done, b.total))
    }

    pub fn cancel(&self) {
        if let Some(batch) = &self.batch {
            batch.cancel.store(true, Ordering::Relaxed);
        }
    }

    /// A photo is done. After the last one there is a summary, `true` if there were errors.
    pub fn finished(&mut self, result: Result<Option<PathBuf>, String>) -> Option<(String, bool)> {
        let batch = self.batch.as_mut()?;
        batch.done += 1;
        match result {
            Ok(Some(path)) => {
                batch.written += 1;
                batch.last = Some(path);
            }
            Ok(None) => {}
            Err(e) => {
                batch.failed += 1;
                batch.error.get_or_insert(e);
            }
        }
        if batch.done < batch.total {
            return None;
        }
        let batch = self.batch.take()?;
        let mut text = match (batch.written, &batch.last) {
            (1, Some(path)) => tr!("Exported: {}", path.display()),
            (n, Some(path)) => {
                tr!("{n} photos exported to {}", n, path.parent().unwrap_or(path).display())
            }
            _ => tr("Nothing exported").to_owned(),
        };
        if batch.cancel.load(Ordering::Relaxed) {
            text.push_str(tr(", canceled"));
        }
        if let Some(error) = &batch.error {
            text.push_str(&tr!(", {} failed, first {error}", batch.failed, error));
        }
        Some((text, batch.failed > 0))
    }

    /// Returns the job once the user confirms.
    pub fn show(&mut self, ctx: &egui::Context, photo: &Path, count: usize) -> Option<(Options, PathBuf)> {
        let (mut open, mut confirmed, mut canceled) = (self.open, false, false);
        dialog::show(ctx, &title(count), &mut open, 480.0, |ui| {
            self.options(ui, photo);
            dialog::buttons(ui, |ui| {
                confirmed = ui.add(dialog::primary(tr("Export"))).clicked();
                canceled = dialog::cancel(ui);
            });
        });
        self.open = open && !confirmed && !canceled;
        confirmed.then(|| self.job(photo))
    }

    /// The same within a panel.
    pub fn panel(&mut self, ui: &mut Ui, photo: &Path, count: usize) -> Option<(Options, PathBuf)> {
        self.options(ui, photo);
        ui.add_space(8.0);
        let title = title(count);
        let button = dialog::primary(&title).min_size(vec2(ui.available_width(), 32.0));
        ui.add(button).clicked().then(|| self.job(photo))
    }

    fn target(&self, photo: &Path) -> PathBuf {
        let default = || photo.parent().unwrap_or(Path::new(".")).join("Export");
        self.folder.clone().unwrap_or_else(default)
    }

    fn job(&self, photo: &Path) -> (Options, PathBuf) {
        let format = match self.kind {
            Kind::Jpeg => Format::Jpeg { quality: self.quality },
            Kind::Png => Format::Png { cut_out: self.cut_out },
            Kind::Tiff => Format::Tiff,
            Kind::Dng => Format::Dng,
        };
        (Options { format, max_edge: self.limit.then_some(self.max_edge) }, self.target(photo))
    }

    fn options(&mut self, ui: &mut Ui, photo: &Path) {
        if let Ok(folder) = self.picked.1.try_recv() {
            self.folder = Some(folder);
        }
        let folder = self.target(photo);
        dialog::group(ui, tr("Format"), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(&mut self.kind, Kind::Jpeg, "JPEG");
                ui.selectable_value(&mut self.kind, Kind::Png, "PNG");
                ui.selectable_value(&mut self.kind, Kind::Tiff, tr("TIFF, 16 bit"));
                ui.selectable_value(&mut self.kind, Kind::Dng, "DNG");
            });
            if self.kind == Kind::Png {
                ui.checkbox(&mut self.cut_out, tr("Cut out the subject"));
                if self.cut_out {
                    dialog::hint(
                        ui,
                        tr(
                            "Only what the mask “Subject” or “Object” shows remains, the rest is transparent.",
                        ),
                    );
                }
            }
            if self.kind == Kind::Dng {
                dialog::hint(
                    ui,
                    tr(
                        "DNG keeps the original raw data without loss. Your edits are stored next to it as an .xmp file. Only for raw photos.",
                    ),
                );
            }
        });
        if self.kind == Kind::Jpeg {
            dialog::group(ui, tr("Quality"), |ui| {
                ui.horizontal(|ui| {
                    // Slider and number separately, so that both have a name for screen readers.
                    let info = |role| egui::WidgetInfo::labeled(role, true, tr("Quality"));
                    let width = (ui.available_width() - 62.0).min(360.0);
                    let slider = Slider {
                        range: 50.0..=100.0,
                        default: 90.0,
                        ..Slider::new(tr("Quality"), 100.0, 1.0)
                    };
                    let mut quality = f32::from(self.quality);
                    slider.show_bare(ui, width, &mut quality);
                    self.quality = quality as u8;
                    let number = ui.add(egui::DragValue::new(&mut self.quality).range(50..=100));
                    number.widget_info(|| info(egui::Role::SpinButton));
                });
            });
        }
        if self.kind != Kind::Dng {
            dialog::group(ui, tr("Size"), |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.limit, false, tr("Full"));
                    ui.selectable_value(&mut self.limit, true, tr("Long edge"));
                    let edge = egui::DragValue::new(&mut self.max_edge).range(100..=20000).suffix(" px");
                    ui.add_enabled(self.limit, edge);
                });
            });
        }
        dialog::group(ui, tr("Target folder"), |ui| {
            if dialog::folder(ui, Some(&folder), tr("Change")) {
                self.pick_folder(ui.ctx(), &folder);
            }
            dialog::hint(ui, tr("Existing files are never overwritten."));
        });
    }

    fn pick_folder(&self, ctx: &egui::Context, current: &Path) {
        let start = current.ancestors().find(|p| p.is_dir()).unwrap_or(current);
        let choice = rfd::AsyncFileDialog::new()
            .set_title(tr("Choose target folder"))
            .set_directory(start)
            .pick_folder();
        let (sender, ctx) = (self.picked.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            if let Some(folder) = pollster::block_on(choice) {
                let _ = sender.send(folder.path().to_owned());
                ctx.request_repaint();
            }
        });
    }
}

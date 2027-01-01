//! Window for exporting photos.

use crate::dialog;
use crate::proof::name;
use crate::theme;
use crate::widgets::Slider;
use rd_i18n::tr;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui::{self, ComboBox, Ui, vec2};
use serde::{Deserialize, Serialize};

use rd_export::{Color, Format, Intent, Options, OwnProfile};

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

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Kind {
    #[default]
    Jpeg,
    Png,
    Tiff,
    Dng,
}

/// The choices of the last export, for the next time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ExportSettings {
    pub kind: Kind,
    pub quality: u8,
    pub cut_out: bool,
    pub limit: bool,
    pub max_edge: u32,
    /// Name of a color space, or nothing for an own profile.
    pub color: String,
    pub profile: Option<PathBuf>,
    pub perceptual: bool,
    /// Always export into `folder`, otherwise next to each photo.
    pub fixed: bool,
    pub folder: Option<PathBuf>,
}

impl Default for ExportSettings {
    fn default() -> Self {
        Self {
            kind: Kind::Jpeg,
            quality: 90,
            cut_out: false,
            limit: false,
            max_edge: 2048,
            color: "srgb".into(),
            profile: None,
            perceptual: false,
            fixed: false,
            folder: None,
        }
    }
}

/// How often to look for the fixed folder.
const CHECK_INTERVAL: Duration = Duration::from_secs(2);

struct Check {
    folder: PathBuf,
    since: Instant,
    missing: Arc<AtomicBool>,
    running: Arc<AtomicBool>,
}

/// Names for the settings.
const COLORS: [(&str, Color); 4] = [
    ("srgb", Color::Srgb),
    ("display-p3", Color::DisplayP3),
    ("adobe-rgb", Color::AdobeRgb),
    ("prophoto", Color::ProPhoto),
];

pub struct ExportDialog {
    pub open: bool,
    batch: Option<Batch>,
    kind: Kind,
    quality: u8,
    cut_out: bool,
    color: Color,
    /// Why the chosen profile cannot be used.
    color_error: Option<String>,
    /// Whether to add the watermark, `None` if there is none yet.
    pub watermark: Option<bool>,
    /// The settings for it were asked for.
    pub set_up: bool,
    limit: bool,
    max_edge: u32,
    /// Always the same folder, otherwise the subfolder "Export" next to the photo.
    fixed: bool,
    folder: Option<PathBuf>,
    check: Option<Check>,
    picked: (Sender<Picked>, Receiver<Picked>),
}

/// Answer of a file dialog.
enum Picked {
    Folder(PathBuf),
    Profile(Result<OwnProfile, String>),
}

impl Default for ExportDialog {
    fn default() -> Self {
        Self {
            open: false,
            batch: None,
            kind: Kind::Jpeg,
            quality: 90,
            cut_out: false,
            color: Color::Srgb,
            color_error: None,
            watermark: None,
            set_up: false,
            limit: false,
            max_edge: 2048,
            fixed: false,
            folder: None,
            check: None,
            picked: channel(),
        }
    }
}

fn title(count: usize) -> String {
    if count == 1 { tr("Export photo").to_owned() } else { tr!("Export {count} photos", count) }
}

impl ExportDialog {
    pub fn restore(&mut self, saved: &ExportSettings) {
        (self.kind, self.quality, self.cut_out) = (saved.kind, saved.quality.clamp(50, 100), saved.cut_out);
        (self.limit, self.max_edge) = (saved.limit, saved.max_edge.clamp(100, 20000));
        (self.fixed, self.folder) = (saved.fixed && saved.folder.is_some(), saved.folder.clone());
        let known = COLORS.into_iter().find(|c| c.0 == saved.color).map(|c| c.1);
        let intent = if saved.perceptual { Intent::Perceptual } else { Intent::Relative };
        let own = || {
            let profile = OwnProfile::for_export(saved.profile.as_deref()?).ok()?;
            Some(Color::Own(profile.into(), intent))
        };
        self.color = known.or_else(own).unwrap_or_default();
    }

    pub fn settings(&self) -> ExportSettings {
        let (profile, perceptual) = match &self.color {
            Color::Own(profile, intent) => (Some(profile.path.clone()), *intent == Intent::Perceptual),
            _ => (None, false),
        };
        let color = COLORS.iter().find(|c| c.1 == self.color).map(|c| c.0.to_owned()).unwrap_or_default();
        ExportSettings {
            kind: self.kind,
            quality: self.quality,
            cut_out: self.cut_out,
            limit: self.limit,
            max_edge: self.max_edge,
            color,
            profile,
            perceptual,
            fixed: self.fixed,
            folder: self.folder.clone(),
        }
    }

    /// The fixed folder may be on a drive that is not connected.
    pub fn is_missing(&self) -> bool {
        self.fixed && self.check.as_ref().is_some_and(|c| c.missing.load(Ordering::Relaxed))
    }

    /// Looks for the fixed folder now and then, in the background: a network drive that does not answer
    /// would hold up everything else.
    fn check_folder(&mut self, ctx: &egui::Context) {
        let Some(folder) = self.folder.as_ref().filter(|_| self.fixed) else {
            self.check = None;
            return;
        };
        let old = self.check.as_ref().filter(|c| c.folder == *folder);
        if old.is_some_and(|c| c.running.load(Ordering::Relaxed) || c.since.elapsed() < CHECK_INTERVAL) {
            return;
        }
        let missing = old.map(|c| c.missing.clone()).unwrap_or_default();
        let running = Arc::new(AtomicBool::new(true));
        let check = Check { folder: folder.clone(), since: Instant::now(), missing, running };
        let (folder, missing, running) = (folder.clone(), check.missing.clone(), check.running.clone());
        self.check = Some(check);
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            let now = !folder.is_dir();
            running.store(false, Ordering::Relaxed);
            if missing.swap(now, Ordering::Relaxed) != now {
                ctx.request_repaint();
            }
        });
    }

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
                confirmed = ui.add_enabled(!self.is_missing(), dialog::primary(tr("Export"))).clicked();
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
        ui.add_enabled(!self.is_missing(), button).clicked().then(|| self.job(photo))
    }

    fn target(&self, photo: &Path) -> PathBuf {
        match &self.folder {
            Some(folder) if self.fixed => folder.clone(),
            _ => photo.parent().unwrap_or(Path::new(".")).join("Export"),
        }
    }

    fn job(&self, photo: &Path) -> (Options, PathBuf) {
        let format = match self.kind {
            Kind::Jpeg => Format::Jpeg { quality: self.quality },
            Kind::Png => Format::Png { cut_out: self.cut_out },
            Kind::Tiff => Format::Tiff,
            Kind::Dng => Format::Dng,
        };
        let max_edge = self.limit.then_some(self.max_edge);
        (Options { color: self.color.clone(), max_edge, ..Options::new(format) }, self.target(photo))
    }

    fn options(&mut self, ui: &mut Ui, photo: &Path) {
        match self.picked.1.try_recv() {
            Ok(Picked::Folder(folder)) => (self.fixed, self.folder) = (true, Some(folder)),
            Ok(Picked::Profile(Ok(profile))) => {
                (self.color, self.color_error) = (Color::Own(profile.into(), Intent::Relative), None);
            }
            Ok(Picked::Profile(Err(e))) => self.color_error = Some(e),
            Err(_) => {}
        }
        self.check_folder(ui.ctx());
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
            self.colors(ui);
            dialog::group(ui, tr("Size"), |ui| {
                ui.horizontal(|ui| {
                    ui.selectable_value(&mut self.limit, false, tr("Full"));
                    ui.selectable_value(&mut self.limit, true, tr("Long edge"));
                    let edge = egui::DragValue::new(&mut self.max_edge).range(100..=20000).suffix(" px");
                    ui.add_enabled(self.limit, edge);
                });
            });
        }
        if self.kind != Kind::Dng {
            dialog::group(ui, tr("Watermark"), |ui| {
                ui.horizontal(|ui| {
                    let mut on = self.watermark.unwrap_or(false);
                    ui.add_enabled(
                        self.watermark.is_some(),
                        egui::Checkbox::new(&mut on, tr("Add watermark")),
                    )
                    .on_disabled_hover_text(tr("Set it up first"));
                    self.watermark = self.watermark.map(|_| on);
                    self.set_up = ui.button(tr("Set up …")).clicked();
                });
            });
        }
        dialog::group(ui, tr("Target folder"), |ui| {
            let mut pick = false;
            ui.radio_value(&mut self.fixed, false, tr("Subfolder “Export” next to the photo"));
            if ui.radio(self.fixed, tr("Always the same folder")).clicked() {
                self.fixed = self.folder.is_some();
                pick = self.folder.is_none();
            }
            if self.fixed {
                pick |= dialog::folder(ui, Some(&folder), tr("Change"));
                if self.is_missing() {
                    ui.colored_label(theme::ERROR, tr("This folder cannot be reached right now."));
                }
            }
            if pick {
                self.pick_folder(ui.ctx(), &folder);
            }
            dialog::hint(ui, tr("Existing files are never overwritten."));
        });
    }

    fn colors(&mut self, ui: &mut Ui) {
        // 8 bits are not enough for it.
        if self.kind == Kind::Jpeg && self.color.needs_16_bits() {
            self.color = Color::Srgb;
        }
        dialog::group(ui, tr("Color space"), |ui| {
            let old = self.color.clone();
            let mut choose = false;
            // The side panel is narrower than the window.
            let width = ui.available_width().min(300.0);
            let list =
                ComboBox::from_id_salt("color space").selected_text(name(&old)).width(width).truncate();
            let list = list.show_ui(ui, |ui| {
                for color in [Color::Srgb, Color::DisplayP3, Color::AdobeRgb, Color::ProPhoto] {
                    if !(color.needs_16_bits() && self.kind == Kind::Jpeg) {
                        let text = name(&color);
                        ui.selectable_value(&mut self.color, color, text);
                    }
                }
                if matches!(old, Color::Own(..)) {
                    let _ = ui.selectable_label(true, name(&old));
                }
                ui.separator();
                choose = ui.selectable_label(false, tr("Own profile …")).clicked();
            });
            crate::develop::name_list(&list.response, tr("Color space"));
            if choose {
                self.pick_profile(ui.ctx());
            }
            if self.color != old {
                self.color_error = None;
            }
            dialog::hint(
                ui,
                match self.color {
                    Color::Srgb => tr("Looks right everywhere: internet, phones and most photo labs."),
                    Color::DisplayP3 => tr(
                        "Stronger colors on newer phones, Apple devices and good monitors. Programs that ignore the profile show them too pale.",
                    ),
                    Color::AdobeRgb => tr(
                        "More green and blue, for printing. Only if the lab or program asks for it, otherwise the photo looks pale.",
                    ),
                    Color::ProPhoto => tr(
                        "Every color the program can compute, saved with 16 bits. For going on working in other programs.",
                    ),
                    Color::Own(..) => tr("Colors the profile does not have become the closest ones it has."),
                },
            );
            if let Color::Own(profile, intent) = &mut self.color
                && profile.has_intents
            {
                let mut keep = *intent == Intent::Perceptual;
                ui.checkbox(&mut keep, tr("Keep gradations")).on_hover_text(tr(
                    "All colors move closer together, so that gradations remain in strong colors. Otherwise only the colors that cannot be printed are replaced (perceptual instead of relative colorimetric).",
                ));
                *intent = if keep { Intent::Perceptual } else { Intent::Relative };
            }
            if let Some(error) = &self.color_error {
                ui.colored_label(theme::ERROR, error);
            }
        });
    }

    /// Opens the window with this color space.
    pub fn use_color(&mut self, color: Color) {
        if self.kind == Kind::Dng {
            self.kind = Kind::Jpeg;
        }
        (self.open, self.color, self.color_error) = (true, color, None);
    }

    fn pick_profile(&self, ctx: &egui::Context) {
        let choice = rfd::AsyncFileDialog::new()
            .set_title(tr("Choose color profile"))
            .add_filter("ICC", &["icc", "icm"])
            .pick_file();
        let (sender, ctx) = (self.picked.0.clone(), ctx.clone());
        std::thread::spawn(move || {
            if let Some(file) = pollster::block_on(choice) {
                let _ = sender.send(Picked::Profile(OwnProfile::for_export(file.path())));
                ctx.request_repaint();
            }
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
                let _ = sender.send(Picked::Folder(folder.path().to_owned()));
                ctx.request_repaint();
            }
        });
    }
}

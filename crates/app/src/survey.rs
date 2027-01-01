//! Several selected photos next to each other, to find the best one. All of them show the same part.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;

use eframe::egui::{
    self, Align, Color32, CornerRadius, Key, Layout, Modifiers, Rect, RichText, Sense, Stroke, StrokeKind,
    TextureHandle, TextureOptions, Ui, UiBuilder, Vec2, WidgetInfo, pos2, vec2,
};
use rd_ai::Denoiser;
use rd_core::{EditState, Lut};
use rd_i18n::tr;
use rd_pipeline::Engine;
use rd_sidecar::Flag;

use crate::app::{App, View};
use crate::browser::{self, Pick};
use crate::theme;
use crate::thumbs::Thumb;
use crate::widgets::{Icon, flag_button, icon_button, label_color, rating};
use crate::zoom::{Zoom, contains, region_rect, unit_uv, visible_region};

pub const MAX_PHOTOS: usize = 8;
const GAP: f32 = 6.0;
const FOOTER: f32 = 30.0;
/// Most screen pixels per picture pixel.
const MAX_ZOOM: f32 = 8.0;

struct Job {
    epoch: u64,
    path: PathBuf,
    edit: EditState,
    engine: Engine,
    monitor: Option<Arc<Lut>>,
}

/// The developed photo in one size.
struct Level {
    size: [usize; 2],
    pixels: Vec<[u8; 3]>,
}

impl Level {
    fn half(&self) -> Self {
        let [w, h] = self.size;
        let size = [(w / 2).max(1), (h / 2).max(1)];
        let mut pixels = Vec::with_capacity(size[0] * size[1]);
        for y in 0..size[1] {
            let rows = [y * 2, (y * 2 + 1).min(h - 1)];
            for x in 0..size[0] {
                let columns = [x * 2, (x * 2 + 1).min(w - 1)];
                let four = rows.map(|r| columns.map(|c| self.pixels[r * w + c]));
                let sum = |c: usize| four.iter().flatten().map(|p| u16::from(p[c])).sum::<u16>();
                pixels.push(std::array::from_fn(|c| ((sum(c) + 2) / 4) as u8));
            }
        }
        Self { size, pixels }
    }

    fn part(&self, region: rd_core::Rect) -> egui::ColorImage {
        let rows = region.y..region.y + region.height;
        let line = |y: usize| &self.pixels[y * self.size[0] + region.x..][..region.width];
        let pixels = rows.flat_map(|y| line(y).iter().map(|p| Color32::from_rgb(p[0], p[1], p[2]))).collect();
        egui::ColorImage::new([region.width, region.height], pixels)
    }
}

/// Largest size first.
type Levels = Vec<Level>;

fn develop(job: &Job, denoiser: &Denoiser) -> Result<Levels, String> {
    let mut image = rd_raw::load(&job.path).map_err(|e| e.to_string())?;
    denoiser.apply(&mut image, &job.path, job.edit.noise.ai)?;
    let geometry = rd_lens::geometry(&image, &job.edit);
    let prepared = job.engine.prepare(&image, &geometry, &job.edit.spots, None);
    let picture = prepared.and_then(|p| p.render(&job.edit)).map_err(|e| e.to_string())?;
    let size = [picture.width as usize, picture.height as usize];
    let mut pixels: Vec<[u8; 3]> =
        picture.data.as_chunks::<4>().0.iter().map(|p| [p[0], p[1], p[2]]).collect();
    if let Some(monitor) = &job.monitor {
        let threads = std::thread::available_parallelism().map_or(1, usize::from);
        let part = pixels.len().div_ceil(threads).max(1);
        std::thread::scope(|scope| {
            for part in pixels.chunks_mut(part) {
                scope.spawn(move || {
                    for p in part {
                        *p = monitor.apply(p.map(|v| f32::from(v) / 255.0)).map(|v| (v * 255.0 + 0.5) as u8);
                    }
                });
            }
        });
    }
    let mut levels = vec![Level { size, pixels }];
    while let Some(last) = levels.last().filter(|l| l.size[0].max(l.size[1]) > 400) {
        let half = last.half();
        levels.push(half);
    }
    Ok(levels)
}

struct Pane {
    path: PathBuf,
    /// Position in the list of all photos.
    index: usize,
    /// What was asked for last.
    asked: Option<(EditState, Option<Arc<Lut>>)>,
    levels: Levels,
    error: Option<String>,
    /// How far this photo was moved on its own, in parts of the picture.
    offset: Vec2,
    /// What is on the graphics card: level and part of it.
    tile: Option<(usize, rd_core::Rect, TextureHandle)>,
}

type Done = (u64, PathBuf, EditState, Result<Levels, String>);

pub struct Survey {
    panes: Vec<Pane>,
    zoom: Zoom,
    columns: usize,
    /// Counts up with every start and end, older jobs are dropped.
    epoch: Arc<AtomicU64>,
    /// `None` only during `drop`.
    jobs: Option<Sender<Job>>,
    done: Receiver<Done>,
    thread: Option<JoinHandle<()>>,
}

impl Survey {
    pub fn start(denoiser: Arc<Denoiser>, wake: impl Fn() + Send + 'static) -> Self {
        let (jobs, todo) = channel::<Job>();
        let (sender, done) = channel();
        let epoch = Arc::new(AtomicU64::new(0));
        let current = epoch.clone();
        let work = move || {
            for job in todo {
                if job.epoch != current.load(Ordering::Relaxed) {
                    continue;
                }
                let work = std::panic::AssertUnwindSafe(|| develop(&job, &denoiser));
                let result = std::panic::catch_unwind(work)
                    .unwrap_or_else(|_| Err(tr("Internal error, a report has been saved").into()));
                let _ = sender.send((job.epoch, job.path, job.edit, result));
                wake();
            }
        };
        let thread = std::thread::Builder::new().name("survey".into()).spawn(work).expect("start thread");
        Self {
            panes: Vec::new(),
            zoom: Zoom::default(),
            columns: 1,
            epoch,
            jobs: Some(jobs),
            done,
            thread: Some(thread),
        }
    }

    pub fn is_open(&self) -> bool {
        !self.panes.is_empty()
    }

    fn clear(&mut self) {
        self.panes.clear();
        self.epoch.fetch_add(1, Ordering::Relaxed);
    }

    /// Middle of what is seen of a photo.
    #[cfg(test)]
    pub fn place(&self, i: usize) -> Vec2 {
        self.zoom_of(i).distance(&Zoom::default())
    }

    /// Everything is shown as it should be.
    pub fn settled(&self) -> bool {
        self.panes.iter().all(|p| p.error.is_some() || p.tile.is_some())
    }

    /// What is seen of one of the photos.
    fn zoom_of(&self, i: usize) -> Zoom {
        self.zoom.moved_by(self.panes[i].offset)
    }

    fn receive(&mut self) {
        while let Ok((epoch, path, edit, result)) = self.done.try_recv() {
            if epoch != self.epoch.load(Ordering::Relaxed) {
                continue;
            }
            let wanted = |p: &&mut Pane| p.path == path && p.asked.as_ref().is_some_and(|a| a.0 == edit);
            if let Some(pane) = self.panes.iter_mut().find(wanted) {
                pane.tile = None;
                match result {
                    Ok(levels) => (pane.levels, pane.error) = (levels, None),
                    Err(e) => pane.error = Some(e),
                }
            }
        }
    }
}

impl Drop for Survey {
    /// The graphics card must not be released while the program is already ending.
    fn drop(&mut self) {
        self.clear();
        self.jobs = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Number of columns that shows most of the pictures. `shapes` are width by height.
fn columns(area: Vec2, shapes: &[f32]) -> usize {
    let shown = |columns: usize| {
        let cell = cell_size(area, shapes.len(), columns) - vec2(0.0, FOOTER);
        let size = |shape: &f32| {
            let width = cell.x.min(cell.y * shape).max(0.0);
            width * width / shape
        };
        shapes.iter().map(size).sum::<f32>()
    };
    (1..=shapes.len()).max_by(|a, b| shown(*a).total_cmp(&shown(*b))).unwrap_or(1)
}

fn cell_size(area: Vec2, count: usize, columns: usize) -> Vec2 {
    let split = |length: f32, n: usize| (length - GAP * (n + 1) as f32) / n as f32;
    vec2(split(area.x, columns), split(area.y, count.div_ceil(columns)))
}

/// Lies in the upper right corner of a picture, away from the cross for rejecting.
fn close_button(ui: &mut Ui, picture: Rect, index: usize, hint: &str) -> bool {
    let rect = Rect::from_min_size(picture.right_top() + vec2(-30.0, 8.0), vec2(22.0, 22.0));
    let response = ui.interact(rect, ui.scope_id().with(("close", index)), Sense::click());
    ui.painter().rect_filled(rect, CornerRadius::same(4), Color32::from_black_alpha(170));
    let color = if response.hovered() { theme::TEXT } else { theme::TEXT_DIM };
    for side in [-1.0, 1.0] {
        let end = vec2(4.0 * side, 4.0);
        ui.painter().line_segment([rect.center() - end, rect.center() + end], Stroke::new(1.5, color));
    }
    response.widget_info(|| WidgetInfo::labeled(egui::Role::Button, true, hint));
    response.on_hover_text(hint).clicked()
}

/// What was clicked below a photo.
enum Change {
    Stars(u8),
    Flag(Flag),
    Remove,
}

impl App {
    /// Whether the library shows photos next to each other instead of the grid.
    pub fn in_survey(&self) -> bool {
        self.view == View::Grid && self.survey.is_open()
    }

    pub fn can_survey(&self) -> bool {
        (2..=MAX_PHOTOS).contains(&self.targets().len())
    }

    pub fn start_survey(&mut self) {
        if !self.can_survey() {
            self.notice = Some((tr!("Select 2 to {n} photos to compare them", MAX_PHOTOS), false));
            return;
        }
        self.survey.clear();
        self.survey.zoom.reset();
        let pane = |index: usize| Pane {
            path: self.photos()[index].path.clone(),
            index,
            asked: None,
            levels: Vec::new(),
            error: None,
            offset: Vec2::ZERO,
            tile: None,
        };
        self.survey.panes = self.targets().into_iter().map(pane).collect();
        // From now on, ratings are only for the one that was clicked.
        self.mark(self.selected, Pick::Single);
    }

    /// Back to the grid, where the remaining photos are selected.
    pub fn end_survey(&mut self) {
        let left = self.survey.panes.iter().map(|p| p.index).filter(|i| *i < self.photos().len()).collect();
        self.survey.clear();
        self.marked = left;
        self.marked.insert(self.selected);
        self.grid.reveal = true;
    }

    /// Another photo of the comparison after an arrow key.
    pub fn step_survey(&mut self, ui: &Ui) {
        let places: Vec<usize> = self.survey.panes.iter().map(|p| p.index).collect();
        let place = places.iter().position(|i| *i == self.selected).unwrap_or(0);
        let down = self.survey.columns as isize;
        let steps =
            [(Key::ArrowLeft, -1), (Key::ArrowRight, 1), (Key::ArrowUp, -down), (Key::ArrowDown, down)];
        if let Some(next) = browser::navigate(ui, &steps, place, places.len()) {
            self.mark(places[next], Pick::Single);
        }
    }

    /// Takes over what has changed in the list of photos, and asks for missing pictures.
    fn update_survey(&mut self) {
        self.survey.receive();
        let mut panes = std::mem::take(&mut self.survey.panes);
        panes.retain_mut(|pane| {
            if self.photos().get(pane.index).is_none_or(|p| p.path != pane.path) {
                match self.photos().iter().position(|p| p.path == pane.path) {
                    Some(index) => pane.index = index,
                    None => return false,
                }
            }
            // The filter may hide what has just been rejected.
            self.shown.contains(&pane.index)
        });
        let engine = self.gpu.clone().filter(|_| self.use_gpu).unwrap_or_else(Engine::cpu);
        for pane in &mut panes {
            self.ensure_known(pane.index);
            let edit = self.settings.resolve(crate::app::saved_edit(&self.records[pane.index]));
            let monitor = self.screen.table.clone();
            let same = pane.asked.as_ref().is_some_and(|(e, m)| {
                *e == edit && m.as_ref().map(Arc::as_ptr) == monitor.as_ref().map(Arc::as_ptr)
            });
            if !same {
                pane.asked = Some((edit.clone(), monitor.clone()));
                let epoch = self.survey.epoch.load(Ordering::Relaxed);
                let job = Job { epoch, path: pane.path.clone(), edit, engine: engine.clone(), monitor };
                if let Some(jobs) = &self.survey.jobs {
                    let _ = jobs.send(job);
                }
            }
        }
        self.survey.panes = panes;
        if self.survey.panes.len() < 2 {
            return self.end_survey();
        }
        if !self.survey.panes.iter().any(|p| p.index == self.selected) {
            self.mark(self.survey.panes[0].index, Pick::Single);
        }
    }

    pub fn survey_bar(&mut self, ui: &mut Ui) {
        ui.horizontal_centered(|ui| {
            if ui.button(tr("Back to the grid")).on_hover_text(tr("N, G or Esc")).clicked() {
                return self.end_survey();
            }
            ui.separator();
            let pixel = 1.0 / ui.ctx().pixels_per_point();
            let button = egui::Button::selectable(self.survey.zoom.is_full(pixel), tr("100 %"));
            let hint = tr("Switch between fit and 100 % (Space or Z). The mouse wheel zooms smoothly.");
            self.survey.zoom.switch |= ui.add(button).on_hover_text(hint).clicked();
            for (icon, hint, clockwise) in [
                (Icon::RotateLeft, tr("Rotate left (Shift + R)"), false),
                (Icon::RotateRight, tr("Rotate right (R)"), true),
            ] {
                if icon_button(ui, icon, hint, false).clicked() {
                    self.act(browser::Action::Rotate(clockwise));
                }
            }
            ui.separator();
            let text = tr("Click selects, double click shows 100 %, Ctrl + dragging moves one photo alone");
            ui.add(egui::Label::new(RichText::new(text).color(theme::TEXT_DIM)).truncate());
        });
    }

    pub fn survey_view(&mut self, ui: &mut Ui) {
        self.update_survey();
        if !self.survey.is_open() {
            return;
        }
        let indices: Vec<usize> = self.survey.panes.iter().map(|p| p.index).collect();
        self.request_thumbs(indices.iter().copied());
        let pixel = 1.0 / ui.ctx().pixels_per_point();
        let area = ui.max_rect();

        // Until a photo is developed, its thumbnail fills in at roughly the right size.
        let thumbs: Vec<Option<(egui::TextureId, Vec2)>> = indices
            .iter()
            .map(|i| match self.thumbs.get(*i) {
                Thumb::Ready(texture) => Some((texture.id(), texture.resolution_vec2())),
                _ => None,
            })
            .collect();
        let sizes: Vec<Vec2> = self
            .survey
            .panes
            .iter()
            .zip(&thumbs)
            .map(|(pane, thumb)| match (pane.levels.first(), thumb) {
                (Some(level), _) => vec2(level.size[0] as f32, level.size[1] as f32),
                (None, Some((_, size))) => *size * 12.0,
                _ => vec2(6000.0, 4000.0),
            })
            .collect();
        let shapes: Vec<f32> = sizes.iter().map(|s| s.x / s.y.max(1.0)).collect();
        let columns = columns(area.size(), &shapes);
        self.survey.columns = columns;
        let cell = cell_size(area.size(), indices.len(), columns);
        let cells: Vec<Rect> = (0..indices.len())
            .map(|i| {
                let (x, y) = ((i % columns) as f32, (i / columns) as f32);
                let min = area.min + vec2(GAP + x * (cell.x + GAP), GAP + y * (cell.y + GAP));
                Rect::from_min_size(min, cell)
            })
            .collect();
        let space = |cell: Rect| Rect::from_min_max(cell.min, pos2(cell.right(), cell.bottom() - FOOTER));

        self.survey_mouse(ui, &cells.iter().map(|c| space(*c)).collect::<Vec<_>>(), &sizes, &indices, pixel);

        let mut change = None;
        for (i, cell) in cells.iter().enumerate() {
            let (index, view) = (indices[i], space(*cell));
            let selected = index == self.selected;
            let fill = if selected { theme::RAISED } else { theme::PANEL };
            ui.painter().rect_filled(*cell, CornerRadius::same(6), fill);
            self.paint_pane(ui, i, view, sizes[i], thumbs[i], pixel);
            let record = match &self.records[index] {
                crate::app::Saved::Known(record) => (record.rating, record.flag, record.label),
                _ => Default::default(),
            };
            if record.1 == Flag::Reject {
                ui.painter().rect_filled(view, CornerRadius::ZERO, Color32::from_black_alpha(130));
            }
            if selected {
                let stroke = Stroke::new(2.0, theme::ACCENT);
                ui.painter().rect_stroke(*cell, CornerRadius::same(6), stroke, StrokeKind::Inside);
            }
            let picture = self.survey.zoom_of(i).image_rect(view, sizes[i], pixel).intersect(view);
            if close_button(ui, picture, index, tr("Remove from the comparison")) {
                change = Some((index, Change::Remove));
            }
            let footer =
                Rect::from_min_max(pos2(cell.left(), view.bottom()), cell.max).shrink2(vec2(10.0, 4.0));
            let layout = Layout::right_to_left(Align::Center);
            let builder = UiBuilder::new().max_rect(footer).layout(layout).id_salt(("survey", index));
            ui.scope_builder(builder, |ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                for (flag, hint) in [(Flag::Reject, tr("Reject (X)")), (Flag::Pick, tr("Pick (P)"))] {
                    if flag_button(ui, flag, record.1, hint) {
                        let flag = if record.1 == flag { Flag::None } else { flag };
                        change = Some((index, Change::Flag(flag)));
                    }
                }
                let stars = ui.allocate_ui_with_layout(
                    vec2(85.0, 20.0),
                    Layout::left_to_right(Align::Center),
                    |ui| rating(ui, record.0),
                );
                if let Some(stars) = stars.inner {
                    change = Some((index, Change::Stars(stars)));
                }
                if let Some(color) = label_color(record.2) {
                    let (rect, _) = ui.allocate_exact_size(vec2(12.0, 20.0), Sense::hover());
                    ui.painter().circle_filled(rect.center(), 5.0, color);
                }
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let color = if selected { theme::TEXT } else { theme::TEXT_DIM };
                    let name = RichText::new(&self.photos()[index].name).size(12.0).color(color);
                    ui.add(egui::Label::new(name).truncate().selectable(false));
                });
            });
        }
        if let Some((index, change)) = change {
            match change {
                Change::Remove => self.survey.panes.retain(|p| p.index != index),
                Change::Stars(stars) => {
                    self.mark(index, Pick::Single);
                    self.change_targets(|r| r.rating = stars);
                }
                Change::Flag(flag) => {
                    self.mark(index, Pick::Single);
                    self.change_targets(|r| r.flag = flag);
                }
            }
            ui.ctx().request_repaint();
        }
    }

    /// Clicks, and zooming and moving for all photos at once.
    fn survey_mouse(&mut self, ui: &mut Ui, views: &[Rect], sizes: &[Vec2], indices: &[usize], pixel: f32) {
        let active = indices.iter().position(|i| *i == self.selected).unwrap_or(0);
        let mut at = active;
        let mut anchor = None;
        let (mut dragged, mut toggle) = (Vec2::ZERO, false);
        // With Ctrl, only the photo under the mouse moves.
        let alone = ui.input(|i| i.modifiers.command);
        for (i, view) in views.iter().enumerate() {
            let response =
                ui.interact(*view, ui.scope_id().with(("pane", indices[i])), Sense::click_and_drag());
            let name = self.photos()[indices[i]].name.clone();
            response.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, i == active, &name));
            if response.hovered() || response.dragged() {
                (at, anchor) = (i, response.hover_pos());
            }
            if response.clicked() {
                if let Some(focus) = ui.memory(|m| m.focused()) {
                    ui.memory_mut(|m| m.surrender_focus(focus));
                }
                self.mark(indices[i], Pick::Single);
            }
            if !alone {
                toggle |= response.double_clicked();
                dragged += response.drag_delta();
            } else if response.double_clicked() {
                self.survey.panes[i].offset = Vec2::ZERO;
            } else if response.dragged() {
                let mut own = self.survey.zoom_of(i);
                own.pan(*view, sizes[i], response.drag_delta());
                self.survey.panes[i].offset = own.distance(&self.survey.zoom);
            }
        }
        let (view, image) = (views[at], sizes[at]);
        // The photo under the mouse decides, the others keep their distance to it.
        let offset = self.survey.panes[at].offset;
        let mut zoom = self.survey.zoom_of(at);
        toggle |= std::mem::take(&mut zoom.switch);
        toggle |= ui.memory(|m| m.focused().is_none())
            && ui.input_mut(|i| {
                i.consume_key(Modifiers::NONE, Key::Space) | i.consume_key(Modifiers::NONE, Key::Z)
            });
        let point = anchor.unwrap_or(view.center());
        if toggle {
            if zoom.is_fit() {
                zoom.set_scale(view, image, pixel, pixel, point);
            } else {
                zoom.reset();
            }
        }
        let (factor, scroll) = zoom.wheel_input(ui, anchor.is_some());
        if factor != 1.0 {
            let scale = zoom.scale(view, image, pixel) * factor;
            if scale <= Zoom::fit_scale(view, image, pixel) {
                zoom.reset();
            } else {
                zoom.set_scale(view, image, pixel, scale.min(MAX_ZOOM * pixel), point);
            }
        }
        zoom.pan(view, image, dragged + scroll);
        self.survey.zoom = zoom.moved_by(-offset);
    }

    fn paint_pane(
        &mut self,
        ui: &mut Ui,
        i: usize,
        view: Rect,
        image: Vec2,
        thumb: Option<(egui::TextureId, Vec2)>,
        pixel: f32,
    ) {
        let zoom = self.survey.zoom_of(i);
        let pane = &mut self.survey.panes[i];
        let rect = zoom.image_rect(view, image, pixel);
        let painter = ui.painter_at(view);
        if let Some(error) = &pane.error {
            let mut inner = ui.new_child(UiBuilder::new().max_rect(view.shrink(12.0)));
            inner.colored_label(theme::ERROR, error);
            return;
        }
        if pane.levels.is_empty() {
            if let Some((texture, _)) = thumb {
                painter.image(texture, rect, unit_uv(), Color32::WHITE);
            }
            egui::Spinner::new().paint_at(ui, Rect::from_center_size(view.center(), Vec2::splat(24.0)));
            return;
        }
        // The smallest size that still has a pixel for every one of the screen.
        let shrunk = pixel / zoom.scale(view, image, pixel);
        let level = (shrunk.max(1.0).log2() as usize).min(pane.levels.len() - 1);
        let size = pane.levels[level].size;
        let Some(needed) = visible_region(view, rect, size, 0.0) else { return };
        let fits = |tile: &(usize, rd_core::Rect, _)| tile.0 == level && contains(tile.1, needed);
        if !pane.tile.as_ref().is_some_and(fits) {
            let margin = if zoom.is_fit() { 0.0 } else { 0.4 };
            let region = visible_region(view, rect, size, margin).unwrap_or(needed);
            let part = pane.levels[level].part(region);
            let texture = match pane.tile.take() {
                Some((_, _, mut texture)) => {
                    texture.set(part, TextureOptions::LINEAR);
                    texture
                }
                None => ui.ctx().load_texture("survey", part, TextureOptions::LINEAR),
            };
            pane.tile = Some((level, region, texture));
        }
        if let Some((_, region, texture)) = &pane.tile {
            painter.image(texture.id(), region_rect(*region, rect, size), unit_uv(), Color32::WHITE);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_space_is_used_well() {
        let wide = vec2(1600.0, 900.0);
        assert_eq!(columns(wide, &[1.5; 2]), 2);
        assert_eq!(columns(wide, &[1.5; 4]), 2);
        assert_eq!(columns(wide, &[0.67; 4]), 4);
        assert_eq!(columns(wide, &[1.5; 6]), 3);
        assert_eq!(columns(vec2(600.0, 1200.0), &[1.5; 2]), 1);
    }

    #[test]
    fn smaller_sizes_keep_the_color() {
        let level = Level { size: [5, 3], pixels: vec![[10, 200, 77]; 15] };
        let half = level.half();
        assert_eq!((half.size, half.pixels.len()), ([2, 1], 2));
        assert!(half.pixels.iter().all(|p| *p == [10, 200, 77]));
        let part = level.part(rd_core::Rect { x: 1, y: 1, width: 3, height: 2 });
        assert_eq!(part.resolution(), [3, 2]);
    }
}

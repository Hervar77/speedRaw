//! Grid and filmstrip. Only what is visible gets drawn.

use rd_i18n::tr;
use std::collections::BTreeSet;
use std::ops::Range;

use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Key, Modifiers, Rect, Response, ScrollArea, Sense,
    Stroke, StrokeKind, Ui, WidgetInfo, pos2, vec2,
};
use rd_catalog::Album;
use rd_export::panorama::Projection;
use rd_export::{focus, hdr, panorama};
use rd_library::PhotoEntry;
use rd_sidecar::{Flag, Label};

use crate::looks::preset_menu;
use crate::offer::paint_mark;
use crate::saver::Merge;
use crate::survey;
use crate::theme;
use crate::thumbs::{Thumb, Thumbs};
use crate::widgets::{label_color, paint_flag, paint_sliders, paint_star};
use crate::zoom::unit_uv;

const GAP: f32 = 8.0;
const NAME_HEIGHT: f32 = 22.0;
pub const CELL_SIZES: std::ops::RangeInclusive<f32> = 120.0..=420.0;
pub const FILMSTRIP_HEIGHT: f32 = 92.0;

/// What is marked on a thumbnail.
#[derive(Clone, Copy, Default)]
pub struct Badge {
    pub rating: u8,
    pub flag: Flag,
    pub label: Label,
    pub edited: bool,
    /// Settings of another program could be taken over.
    pub waiting: bool,
    /// File not found.
    pub missing: bool,
}

/// How a click changes the selection.
#[derive(Clone, Copy, PartialEq, Eq, Default, Debug)]
pub enum Pick {
    #[default]
    Single,
    /// Ctrl: add or remove one.
    Toggle,
    /// Shift: everything in between.
    Range,
}

/// Command from the context menu.
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Action {
    CopyEdit,
    PasteEdit,
    /// Settings that another program has stored with the photos.
    TakeOverSettings,
    /// Position in the list of all presets.
    Preset(usize),
    ResetEdit,
    /// A quarter turn, `true` for clockwise.
    Rotate(bool),
    Export,
    /// Shows the photos next to each other.
    Survey,
    /// Several photos become one.
    Merge(Merge),
    AddToCatalog,
    NewAlbum,
    AddToAlbum(i64),
    RemoveFromAlbum(i64),
    RemoveFromCatalog,
}

/// Everything needed for drawing. `shown` holds indices into `photos` in display order.
pub struct Items<'a> {
    /// Names for the context menu.
    /// Groups with their names.
    pub presets: &'a [(String, Vec<String>)],
    pub can_paste: bool,
    pub photos: &'a [PhotoEntry],
    pub shown: &'a [usize],
    pub badges: &'a dyn Fn(usize) -> Badge,
    /// Whether another program has stored settings with the photo.
    pub has_settings: &'a dyn Fn(usize) -> bool,
    pub marked: &'a BTreeSet<usize>,
    /// Index of the selected photo and its position in `shown`.
    pub selected: usize,
    pub place: Option<usize>,
    /// `None` outside the catalog.
    pub albums: Option<&'a [Album]>,
    pub album: Option<i64>,
}

#[derive(Default)]
pub struct Output {
    /// Index of the clicked photo.
    pub select: Option<(usize, Pick)>,
    pub open: bool,
    /// Dragging the selected photos begins.
    pub drag: bool,
    /// Visible positions in `shown`.
    pub visible: Range<usize>,
    pub action: Option<Action>,
}

pub struct Grid {
    pub cell: f32,
    pub columns: usize,
    rows_per_page: usize,
    /// Scroll to the selection once.
    pub reveal: bool,
    /// Only for performance measurements.
    pub forced_offset: Option<f32>,
}

impl Default for Grid {
    fn default() -> Self {
        Self { cell: 220.0, columns: 1, rows_per_page: 1, reveal: true, forced_offset: None }
    }
}

impl Grid {
    pub fn show(&mut self, ui: &mut Ui, items: &Items, thumbs: &mut Thumbs) -> Output {
        let width = ui.available_width() - 14.0;
        self.columns = (((width - GAP) / (self.cell + GAP)) as usize).max(1);
        // Distribute the remaining width over the columns.
        let cell_w = (width - GAP) / self.columns as f32 - GAP;
        let row_h = cell_w * 0.75 + NAME_HEIGHT + GAP;
        let count = items.shown.len();
        let rows = count.div_ceil(self.columns);
        self.rows_per_page = ((ui.available_height() / row_h) as usize).max(1);

        let mut output = Output::default();
        let mut area = ScrollArea::vertical().id_salt("raster").auto_shrink(false);
        if let Some(offset) = self.forced_offset {
            area = area.vertical_scroll_offset(offset);
        }
        area.show_viewport(ui, |ui, viewport| {
            let origin = ui.max_rect().min;
            ui.set_height(rows as f32 * row_h + GAP);
            let cell_rect = |i: usize| {
                let (row, column) = (i / self.columns, i % self.columns);
                let x = GAP + column as f32 * (cell_w + GAP);
                let y = GAP + row as f32 * row_h;
                Rect::from_min_size(origin + vec2(x, y), vec2(cell_w, row_h - GAP))
            };
            let first = ((viewport.min.y / row_h) as usize).min(rows);
            let last = ((viewport.max.y / row_h).ceil() as usize).min(rows);
            output.visible = first * self.columns..(last * self.columns).min(count);

            for place in output.visible.clone() {
                let index = items.shown[place];
                let response = cell(ui, cell_rect(place), items, index, true, thumbs);
                if response.clicked() || response.double_clicked() {
                    let modifiers = ui.input(|i| i.modifiers);
                    let pick = match (modifiers.command, modifiers.shift) {
                        (true, _) => Pick::Toggle,
                        (_, true) => Pick::Range,
                        _ => Pick::Single,
                    };
                    output.select = Some((index, pick));
                    output.open = response.double_clicked() && pick == Pick::Single;
                }
                if response.drag_started_by(egui::PointerButton::Primary) {
                    output.drag = true;
                    if !items.marked.contains(&index) {
                        output.select = Some((index, Pick::Single));
                    }
                }
                // A right click outside the selection selects the photo under it first.
                if response.secondary_clicked() && !items.marked.contains(&index) {
                    output.select = Some((index, Pick::Single));
                }
                response.context_menu(|ui| output.action = menu(ui, items).or(output.action.take()));
            }
            if let Some(place) = items.place.filter(|_| self.reveal) {
                ui.scroll_to_rect(cell_rect(place).expand(GAP), None);
            }
        });
        self.reveal = false;
        output
    }

    /// New selection after a key press, `None` without one.
    pub fn navigate(&self, ui: &Ui, selected: usize, count: usize) -> Option<usize> {
        let page = self.columns * self.rows_per_page;
        let steps = [
            (Key::ArrowLeft, -1),
            (Key::ArrowRight, 1),
            (Key::ArrowUp, -(self.columns as isize)),
            (Key::ArrowDown, self.columns as isize),
            (Key::PageUp, -(page as isize)),
            (Key::PageDown, page as isize),
            (Key::Home, isize::MIN),
            (Key::End, isize::MAX),
        ];
        navigate(ui, &steps, selected, count)
    }
}

pub fn filmstrip(ui: &mut Ui, items: &Items, reveal: bool, thumbs: &mut Thumbs) -> Output {
    let height = ui.available_height() - 10.0;
    let step = height * 1.4 + 6.0;
    let mut output = Output::default();
    ScrollArea::horizontal().id_salt("filmstrip").auto_shrink(false).show_viewport(ui, |ui, viewport| {
        let origin = ui.max_rect().min;
        ui.set_width(items.shown.len() as f32 * step);
        let cell_rect =
            |i: usize| Rect::from_min_size(origin + vec2(i as f32 * step, 2.0), vec2(step - 6.0, height));
        let first = (viewport.min.x / step).max(0.0) as usize;
        let last = ((viewport.max.x / step).ceil() as usize).min(items.shown.len());
        output.visible = first.min(last)..last;
        for place in output.visible.clone() {
            let index = items.shown[place];
            if cell(ui, cell_rect(place), items, index, false, thumbs).clicked() {
                output.select = Some((index, Pick::Single));
            }
        }
        if let Some(place) = items.place.filter(|_| reveal) {
            ui.scroll_to_rect(cell_rect(place), Some(Align::Center));
        }
        // The normal mouse wheel should move the strip as well.
        if ui.rect_contains_pointer(ui.clip_rect()) {
            let wheel = ui.input(|i| i.smooth_scroll_delta().y);
            if wheel != 0.0 {
                ui.scroll_with_delta(vec2(wheel, 0.0));
            }
        }
    });
    output
}

pub fn navigate_filmstrip(ui: &Ui, selected: usize, count: usize) -> Option<usize> {
    let steps = [
        (Key::ArrowLeft, -1),
        (Key::ArrowRight, 1),
        (Key::ArrowUp, -1),
        (Key::ArrowDown, 1),
        (Key::PageUp, -10),
        (Key::PageDown, 10),
        (Key::Home, isize::MIN),
        (Key::End, isize::MAX),
    ];
    navigate(ui, &steps, selected, count)
}

pub fn navigate(ui: &Ui, steps: &[(Key, isize)], selected: usize, count: usize) -> Option<usize> {
    let mut target = selected;
    let mut pressed = false;
    ui.input_mut(|input| {
        for (key, step) in steps {
            for _ in 0..input.count_and_consume_key(Modifiers::NONE, *key) {
                target = moved(target, *step, count);
                pressed = true;
            }
        }
    });
    (pressed && count > 0).then_some(target)
}

/// Stops at the beginning and the end.
fn moved(from: usize, step: isize, count: usize) -> usize {
    let target = from.saturating_add_signed(step);
    target.min(count.saturating_sub(1))
}

/// Visible ones first, then alternating behind and in front.
pub fn priority(visible: Range<usize>, count: usize) -> impl Iterator<Item = usize> {
    // In a large window with small pictures so many are visible that fewer in reserve are enough.
    let reach = (visible.len() * 2).clamp(16, 120);
    let around = (0..reach).flat_map({
        let visible = visible.clone();
        move |d| [Some(visible.end + d), visible.start.checked_sub(d + 1)]
    });
    visible.chain(around.flatten()).filter(move |i| *i < count)
}

/// Kinds of panoramas with name and explanation.
pub fn projections() -> [(Projection, &'static str, &'static str); 4] {
    [
        (Projection::Automatic, tr("Automatic"), tr("Chooses what fits the width of the view")),
        (
            Projection::Perspective,
            tr("Perspective"),
            tr("Straight lines stay straight, only for narrow views"),
        ),
        (Projection::Cylinder, tr("Cylinder"), tr("For wide landscapes, vertical lines stay straight")),
        (Projection::Sphere, tr("Sphere"), tr("For views that are wide and high")),
    ]
}

/// Whether so many photos can become one. Whether they fit together only shows later.
pub fn can_merge<'a>(photos: impl Iterator<Item = &'a PhotoEntry> + Clone, most: usize) -> bool {
    (2..=most).contains(&photos.clone().count()) && photos.clone().all(|p| rd_raw::is_raw(&p.path))
}

fn menu(ui: &mut Ui, items: &Items) -> Option<Action> {
    let mut preset = None;
    let action = commands(ui, items, &mut preset);
    preset.map(Action::Preset).or(action)
}

fn commands(ui: &mut Ui, items: &Items, preset: &mut Option<usize>) -> Option<Action> {
    let mut action = None;
    let mut entry = |ui: &mut Ui, text: &str, chosen: Action| {
        if ui.button(text).clicked() {
            action = Some(chosen);
            ui.close();
        }
    };
    let count = items.marked.len().max(1);
    ui.weak(if count == 1 { tr("1 photo").to_owned() } else { tr!("{count} photos", count) });
    entry(ui, tr("Export …"), Action::Export);
    if (2..=survey::MAX_PHOTOS).contains(&items.marked.len()) {
        entry(ui, tr("Compare side by side"), Action::Survey);
    }
    let marked = || items.marked.iter().map(|i| &items.photos[*i]);
    if can_merge(marked(), panorama::MAX_PHOTOS) {
        ui.menu_button(tr("Join to panorama"), |ui| {
            for (projection, name, _) in projections() {
                entry(ui, name, Action::Merge(Merge::Panorama(projection)));
            }
        });
    }
    if can_merge(marked(), hdr::MAX_PHOTOS) {
        entry(ui, tr("Merge exposures to HDR"), Action::Merge(Merge::Hdr));
    }
    if can_merge(marked(), focus::MAX_PHOTOS) {
        entry(ui, tr("Join focus series"), Action::Merge(Merge::Focus));
    }
    ui.separator();
    entry(ui, tr("Copy settings …"), Action::CopyEdit);
    if items.can_paste {
        entry(ui, tr("Paste settings"), Action::PasteEdit);
    }
    ui.menu_button(tr("Apply preset"), |ui| {
        if let Some(i) = preset_menu(ui, items.presets) {
            *preset = Some(i);
        }
    });
    if items.marked.iter().any(|i| (items.has_settings)(*i)) {
        entry(ui, tr("Take over settings of other programs"), Action::TakeOverSettings);
    }
    entry(ui, tr("Reset edits"), Action::ResetEdit);
    ui.separator();
    let Some(albums) = items.albums else {
        entry(ui, tr("Add this folder to the catalog"), Action::AddToCatalog);
        return action;
    };
    ui.menu_button(tr("Add to album"), |ui| {
        // The others fill themselves.
        for album in albums.iter().filter(|a| a.rule.is_none()) {
            entry(ui, &album.name, Action::AddToAlbum(album.id));
        }
        if albums.iter().any(|a| a.rule.is_none()) {
            ui.separator();
        }
        entry(ui, tr("New album …"), Action::NewAlbum);
    });
    if let Some(album) = items.album {
        entry(ui, tr("Remove from this album"), Action::RemoveFromAlbum(album));
    }
    entry(ui, tr("Remove from catalog …"), Action::RemoveFromCatalog);
    action
}

fn cell(ui: &Ui, rect: Rect, items: &Items, index: usize, named: bool, thumbs: &mut Thumbs) -> Response {
    let (photo, badge) = (&items.photos[index], (items.badges)(index));
    let selected = index == items.selected;
    let marked = items.marked.len() > 1 && items.marked.contains(&index);
    // Only photos in the catalog can be dragged into albums.
    let sense = if named && items.albums.is_some() { Sense::click_and_drag() } else { Sense::click() };
    let response = ui.interact(rect, ui.scope_id().with(index), sense);
    let painter = ui.painter();
    let radius = CornerRadius::same(6);
    let fill = match (selected || marked, response.hovered()) {
        (true, _) => theme::RAISED,
        (_, true) => theme::PANEL,
        _ => Color32::TRANSPARENT,
    };
    painter.rect_filled(rect, radius, fill);

    let mut space = rect.shrink(if named { 8.0 } else { 4.0 });
    if named {
        space.max.y = rect.bottom() - NAME_HEIGHT;
        let color = if selected { theme::TEXT } else { theme::TEXT_DIM };
        let clipped = painter.with_clip_rect(rect.shrink2(vec2(6.0, 0.0)).intersect(ui.clip_rect()));
        let position = pos2(rect.center().x, rect.bottom() - NAME_HEIGHT / 2.0);
        clipped.text(position, Align2::CENTER_CENTER, &photo.name, FontId::proportional(11.0), color);
    }
    // Marks belong onto the picture, for portrait format too.
    let mut picture = space;
    match thumbs.get(index) {
        Thumb::Ready(texture) => {
            let size = texture.resolution_vec2();
            let scale = (space.width() / size.x).min(space.height() / size.y);
            let image = Rect::from_center_size(space.center(), size * scale);
            picture = image;
            painter.image(texture.id(), image, unit_uv(), Color32::WHITE);
        }
        Thumb::Loading => {
            painter.rect_filled(space, CornerRadius::same(4), theme::PANEL);
        }
        Thumb::Failed(_) => {
            painter.rect_filled(space, CornerRadius::same(4), theme::PANEL);
            let font = FontId::proportional(11.0);
            painter.text(space.center(), Align2::CENTER_CENTER, tr("Unreadable"), font, theme::ERROR);
        }
    }
    paint_badge(ui, picture, badge);
    if marked && !selected {
        let stroke = Stroke::new(1.5, theme::ACCENT.gamma_multiply(0.55));
        painter.rect_stroke(rect, radius, stroke, StrokeKind::Inside);
    }
    if selected {
        painter.rect_stroke(rect, radius, Stroke::new(2.0, theme::ACCENT), StrokeKind::Inside);
    }
    response.widget_info(|| WidgetInfo::selected(egui::Role::Button, true, selected, &photo.name));
    if let Thumb::Failed(e) = thumbs.get(index) {
        return response.on_hover_text(e);
    }
    response
}

fn paint_badge(ui: &Ui, space: Rect, badge: Badge) {
    let painter = ui.painter();
    let shade = Color32::from_black_alpha(170);
    if badge.rating > 0 {
        let width = f32::from(badge.rating) * 12.0 + 8.0;
        let back = Rect::from_min_size(space.left_bottom() - vec2(0.0, 18.0), vec2(width, 18.0));
        painter.rect_filled(back, 4, shade);
        for i in 0..badge.rating {
            let center = back.left_center() + vec2(10.0 + f32::from(i) * 12.0, 0.0);
            paint_star(painter, center, 5.5, theme::ACCENT);
        }
    }
    if badge.flag != Flag::None {
        let back = Rect::from_min_size(space.min, vec2(20.0, 20.0));
        painter.rect_filled(back, 4, shade);
        let color = if badge.flag == Flag::Reject { theme::ERROR } else { theme::TEXT };
        paint_flag(painter, back.center(), badge.flag, color);
    }
    if let Some(color) = label_color(badge.label).filter(|_| !badge.missing) {
        let center = space.right_top() + vec2(-11.0, 11.0);
        painter.circle_filled(center, 8.0, shade);
        painter.circle_filled(center, 5.5, color);
    }
    if badge.missing {
        let font = FontId::proportional(11.0);
        let text = painter.layout_no_wrap(tr("File missing").into(), font, theme::ERROR);
        let size = text.size() + vec2(10.0, 6.0);
        let back = Rect::from_min_size(space.right_top() - vec2(size.x, 0.0), size);
        painter.rect_filled(back, 4, shade);
        painter.galley(back.min + vec2(5.0, 3.0), text, theme::ERROR);
    }
    if badge.edited {
        let back = Rect::from_min_size(space.right_bottom() - vec2(20.0, 18.0), vec2(20.0, 18.0));
        painter.rect_filled(back, 4, shade);
        paint_sliders(painter, back.center(), theme::TEXT);
    } else if badge.waiting {
        paint_mark(ui, Rect::from_min_size(space.right_bottom() - vec2(20.0, 18.0), vec2(20.0, 18.0)));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_stays_in_range() {
        assert_eq!(moved(0, -1, 10), 0);
        assert_eq!(moved(3, 5, 10), 8);
        assert_eq!(moved(8, 5, 10), 9);
        assert_eq!(moved(4, isize::MIN, 10), 0);
        assert_eq!(moved(4, isize::MAX, 10), 9);
        assert_eq!(moved(0, 1, 0), 0);
    }

    #[test]
    fn visible_photos_come_first() {
        let order: Vec<usize> = priority(4..8, 12).collect();
        assert_eq!(order, [4, 5, 6, 7, 8, 3, 9, 2, 10, 1, 11, 0]);
    }
}

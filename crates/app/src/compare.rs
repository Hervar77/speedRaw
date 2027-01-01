//! Comparing the edited photo with its state before, and the bar above the photo.

use eframe::egui::{
    self, Align, Align2, Color32, CursorIcon, FontId, Layout, Pos2, Rect, Sense, Stroke, Ui, pos2, vec2,
};
use rd_i18n::tr;

use crate::app::App;
use crate::theme;
use crate::widgets::{Icon, icon_button};

/// What is shown of the photo.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Compare {
    /// Only the edited photo.
    #[default]
    Off,
    /// Only the photo before.
    Before,
    SideBySide,
    Stacked,
    /// Both in the same place, a divider can be moved.
    Slider,
}

/// Space between two pictures.
const GAP: f32 = 2.0;
/// How far from the divider the mouse can grab it.
const GRAB: f32 = 10.0;

impl Compare {
    /// Whether two pictures are visible.
    pub fn is_double(self) -> bool {
        matches!(self, Self::SideBySide | Self::Stacked | Self::Slider)
    }

    /// Places for the edited photo and the one before. Both have the same size.
    pub fn places(self, area: Rect) -> (Rect, Option<Rect>) {
        let c = area.center();
        match self {
            Self::Off | Self::Before => (area, None),
            Self::Slider => (area, Some(area)),
            Self::SideBySide => (
                Rect::from_min_max(pos2(c.x + GAP / 2.0, area.top()), area.max),
                Some(Rect::from_min_max(area.min, pos2(c.x - GAP / 2.0, area.bottom()))),
            ),
            Self::Stacked => (
                Rect::from_min_max(pos2(area.left(), c.y + GAP / 2.0), area.max),
                Some(Rect::from_min_max(area.min, pos2(area.right(), c.y - GAP / 2.0))),
            ),
        }
    }
}

/// Position in the edited photo that shows the same as `p` in the other one.
pub fn same_place(p: Pos2, after: Rect, before: Option<Rect>) -> Pos2 {
    match before {
        Some(before) if before.contains(p) && !after.contains(p) => p + (after.min - before.min),
        _ => p,
    }
}

/// Lets the user move the divider. `visible` is the visible part of the picture, `position` goes
/// from 0 to 1 across it.
pub fn divider(ui: &mut Ui, visible: Rect, position: &mut f32) -> f32 {
    let x = visible.left() + visible.width() * *position;
    let grab = Rect::from_x_y_ranges(x - GRAB..=x + GRAB, visible.y_range());
    let response = ui.interact(grab, ui.scope_id().with("divider"), Sense::drag());
    if let Some(p) = response.interact_pointer_pos().filter(|_| response.dragged()) {
        *position = ((p.x - visible.left()) / visible.width().max(1.0)).clamp(0.0, 1.0);
    }
    if response.hovered() || response.dragged() {
        ui.set_cursor_icon(CursorIcon::ResizeHorizontal);
    }
    visible.left() + visible.width() * *position
}

pub fn paint_divider(painter: &egui::Painter, visible: Rect, x: f32) {
    painter.vline(x, visible.y_range(), Stroke::new(3.0, Color32::from_black_alpha(90)));
    painter.vline(x, visible.y_range(), Stroke::new(1.5, Color32::WHITE));
    let c = pos2(x, visible.center().y);
    painter.circle(c, 13.0, Color32::from_black_alpha(170), Stroke::new(1.5, Color32::WHITE));
    for side in [-1.0, 1.0] {
        let tip = c + vec2(side * 7.5, 0.0);
        for y in [-3.5, 3.5] {
            painter.line_segment([tip, tip + vec2(-side * 3.5, y)], Stroke::new(1.5, Color32::WHITE));
        }
    }
}

/// Name of a picture in one of its upper corners.
pub fn paint_label(painter: &egui::Painter, area: Rect, right: bool, text: &str) {
    let text = painter.layout_no_wrap(text.to_owned(), FontId::proportional(12.0), theme::TEXT);
    let size = text.size() + vec2(18.0, 10.0);
    let x = if right { area.right() - 14.0 - size.x } else { area.left() + 14.0 };
    let rect = Rect::from_min_size(pos2(x, area.top() + 14.0), size);
    painter.rect_filled(rect, 6, Color32::from_black_alpha(170));
    painter.galley(Align2::CENTER_CENTER.anchor_size(rect.center(), text.size()).min, text, theme::TEXT);
}

impl App {
    /// Commands for the open photo, above it.
    pub fn edit_bar(&mut self, ui: &mut Ui) {
        ui.horizontal_centered(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            // While cropping, the frame has its own way back.
            let free = self.crop.is_none();
            if icon_button(ui, Icon::Presets, tr("Presets and history (Shift + P)"), self.presets_open)
                .clicked()
            {
                self.presets_open = !self.presets_open;
            }
            ui.separator();
            let (undo, redo) = self.history().map_or((false, false), |h| (h.can_undo(), h.can_redo()));
            ui.add_enabled_ui(undo && free, |ui| {
                if icon_button(ui, Icon::Undo, tr("Undo (Ctrl + Z)"), false).clicked() {
                    self.step_history(true);
                }
            });
            ui.add_enabled_ui(redo && free, |ui| {
                if icon_button(ui, Icon::Redo, tr("Redo (Ctrl + Shift + Z)"), false).clicked() {
                    self.step_history(false);
                }
            });
            ui.separator();
            ui.add_enabled_ui(free, |ui| {
                for (mode, icon, label) in [
                    (Compare::Before, Icon::Before, tr("Show the photo before (V)")),
                    (Compare::SideBySide, Icon::SideBySide, tr("Before and after side by side")),
                    (Compare::Stacked, Icon::Stacked, tr("Before above after")),
                    (Compare::Slider, Icon::Divider, tr("Before and after with a slider")),
                ] {
                    let on = self.compare == mode;
                    if icon_button(ui, icon, label, on).clicked() {
                        self.set_compare(if on { Compare::Off } else { mode });
                    }
                }
            });
            ui.separator();
            ui.add_enabled_ui(free, |ui| {
                // Also while a tool needs the clicks into the photo.
                let button = egui::Button::selectable(
                    self.zoom.is_full(1.0 / ui.ctx().pixels_per_point()),
                    tr("100 %"),
                );
                let hint = tr("Switch between fit and 100 % (Space or Z). The mouse wheel zooms smoothly.");
                self.zoom.switch |= ui.add(button).on_hover_text(hint).clicked();
                let button = egui::Button::selectable(self.proofing.on, tr("Soft proof"));
                let hint = tr("Shows how the photo will look in another color space or printed (S)");
                if ui.add(button).on_hover_text(hint).clicked() {
                    self.toggle_proof();
                }
            });
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if icon_button(ui, Icon::PanelRight, tr("Right panel on/off"), self.panel_open).clicked() {
                    self.panel_open = !self.panel_open;
                }
                // Between both sides there may be little room. Ctrl + E always works.
                let button = egui::Button::new(tr("Export …"));
                if ui.available_width() > 100.0
                    && ui.add_enabled(free, button).on_hover_text(tr("Ctrl + E")).clicked()
                {
                    self.open_export();
                }
            });
        });
    }

    pub fn set_compare(&mut self, mode: Compare) {
        if mode != Compare::Off {
            self.last_compare = mode;
        }
        if mode != self.compare {
            self.compare = mode;
            self.picking = false;
            // The places have another size now, what is visible is requested again.
            if let Some(photo) = &mut self.photo {
                photo.region = None;
            }
            self.detail.shown = None;
            self.before_detail.shown = None;
            self.render(false);
        }
    }

    /// Off, or the comparison used last.
    pub fn toggle_compare(&mut self) {
        self.set_compare(if self.compare == Compare::Off { self.last_compare } else { Compare::Off });
    }

    /// Back to the edited photo if only the one before is visible. Changes would remain invisible.
    pub fn leave_before(&mut self) {
        if self.compare == Compare::Before {
            self.compare = Compare::Off;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn both_pictures_have_the_same_size() {
        let area = Rect::from_min_size(pos2(10.0, 20.0), vec2(800.0, 600.0));
        for mode in [Compare::SideBySide, Compare::Stacked, Compare::Slider] {
            let (after, before) = mode.places(area);
            let before = before.unwrap();
            assert_eq!(after.size(), before.size(), "{mode:?}");
            assert!(area.contains_rect(after) && area.contains_rect(before));
            // The same point in both.
            let p = before.min + vec2(30.0, 40.0);
            assert_eq!(same_place(p, after, Some(before)), after.min + vec2(30.0, 40.0));
            let p = after.max - vec2(5.0, 5.0);
            assert_eq!(same_place(p, after, Some(before)), p);
        }
        assert_eq!(Compare::Before.places(area), (area, None));
    }
}

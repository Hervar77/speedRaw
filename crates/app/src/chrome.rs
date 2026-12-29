//! Our own window frame for GNOME. There the program has to draw it itself, and the usual
//! replacement neither looks like GNOME nor keeps its color. Other systems use their own frame.

use eframe::egui::{
    self, Color32, CornerRadius, CursorIcon, Id, LayerId, Order, Pos2, Rect, ResizeDirection, Role, Sense,
    Stroke, StrokeKind, Ui, ViewportCommand, WidgetInfo, pos2, vec2,
};
use lrc_display::WindowButton;
use lrc_i18n::tr;

/// Corner radius of windows in GNOME.
const RADIUS: u8 = 14;
/// How far from the edge the window can be resized.
const EDGE: f32 = 5.0;

pub struct Chrome {
    left: Vec<WindowButton>,
    right: Vec<WindowButton>,
}

/// Whether this desktop needs our own frame.
pub fn is_needed() -> bool {
    let desktop = std::env::var("XDG_CURRENT_DESKTOP").unwrap_or_default().to_lowercase();
    cfg!(target_os = "linux") && !cfg!(test) && desktop.split(':').any(|d| d == "gnome")
}

impl Chrome {
    pub fn new() -> Self {
        let (left, right) = lrc_display::window_buttons();
        Self { left, right }
    }

    fn radius(ctx: &egui::Context) -> u8 {
        let filled = ctx.input(|i| {
            let viewport = i.viewport();
            viewport.maximized == Some(true) || viewport.fullscreen == Some(true)
        });
        if filled { 0 } else { RADIUS }
    }

    pub fn top(ctx: &egui::Context) -> CornerRadius {
        let r = Self::radius(ctx);
        CornerRadius { nw: r, ne: r, sw: 0, se: 0 }
    }

    pub fn bottom(ctx: &egui::Context) -> CornerRadius {
        let r = Self::radius(ctx);
        CornerRadius { nw: 0, ne: 0, sw: r, se: r }
    }

    /// Moving and maximizing with the top bar. Call before its contents are added, so that buttons
    /// keep their clicks.
    pub fn handle_bar(ui: &Ui) {
        let bar = ui.interact(ui.max_rect().expand(8.0), Id::unique("window bar"), Sense::click_and_drag());
        if bar.double_clicked() {
            toggle_maximized(ui.ctx());
        } else if bar.drag_started_by(egui::PointerButton::Primary) {
            ui.ctx().send_viewport_cmd(ViewportCommand::StartDrag);
        }
    }

    pub fn has_left(&self) -> bool {
        !self.left.is_empty()
    }

    pub fn left_buttons(&self, ui: &mut Ui) {
        self.left.iter().for_each(|b| button(ui, *b));
    }

    /// For a layout from right to left.
    pub fn right_buttons(&self, ui: &mut Ui) {
        self.right.iter().rev().for_each(|b| button(ui, *b));
    }

    /// Outline and invisible edges for resizing. Call last, so that they lie on top.
    pub fn frame(ctx: &egui::Context) {
        let rect = ctx.content_rect();
        let radius = Self::radius(ctx);
        if radius == 0 {
            return;
        }
        let layer = LayerId::new(Order::Foreground, Id::unique("window frame"));
        ctx.layer_painter(layer).rect_stroke(
            rect,
            CornerRadius::same(radius),
            Stroke::new(1.0, Color32::from_white_alpha(28)),
            StrokeKind::Inside,
        );
        let Some(pointer) = ctx.input(|i| i.pointer.latest_pos()) else { return };
        let Some((direction, cursor)) = edge(rect, pointer) else { return };
        ctx.set_cursor_icon(cursor);
        if ctx.input(|i| i.pointer.primary_pressed()) {
            ctx.send_viewport_cmd(ViewportCommand::BeginResize(direction));
        }
    }
}

fn toggle_maximized(ctx: &egui::Context) {
    let maximized = ctx.input(|i| i.viewport().maximized.unwrap_or(false));
    ctx.send_viewport_cmd(ViewportCommand::Maximized(!maximized));
}

/// What dragging at this position resizes.
fn edge(rect: Rect, p: Pos2) -> Option<(ResizeDirection, CursorIcon)> {
    if !rect.contains(p) {
        return None;
    }
    // Corners are easier to hit with a larger area.
    let near = |distance: f32| if distance < EDGE { 2 } else { u8::from(distance < EDGE * 3.0) };
    let [left, right] = [p.x - rect.left(), rect.right() - p.x].map(near);
    let [top, bottom] = [p.y - rect.top(), rect.bottom() - p.y].map(near);
    let corner = |a: u8, b: u8| a + b >= 3;
    Some(if corner(left, top) {
        (ResizeDirection::NorthWest, CursorIcon::ResizeNorthWest)
    } else if corner(right, top) {
        (ResizeDirection::NorthEast, CursorIcon::ResizeNorthEast)
    } else if corner(left, bottom) {
        (ResizeDirection::SouthWest, CursorIcon::ResizeSouthWest)
    } else if corner(right, bottom) {
        (ResizeDirection::SouthEast, CursorIcon::ResizeSouthEast)
    } else if left == 2 {
        (ResizeDirection::West, CursorIcon::ResizeWest)
    } else if right == 2 {
        (ResizeDirection::East, CursorIcon::ResizeEast)
    } else if top == 2 {
        (ResizeDirection::North, CursorIcon::ResizeNorth)
    } else if bottom == 2 {
        (ResizeDirection::South, CursorIcon::ResizeSouth)
    } else {
        return None;
    })
}

/// A round button as in GNOME's header bars.
fn button(ui: &mut Ui, button: WindowButton) {
    let (rect, response) = ui.allocate_exact_size(vec2(34.0, 34.0), Sense::click());
    let maximized = ui.input(|i| i.viewport().maximized.unwrap_or(false));
    let label = match button {
        WindowButton::Close => tr("Close"),
        WindowButton::Maximize if maximized => tr("Restore window"),
        WindowButton::Maximize => tr("Maximize"),
        WindowButton::Minimize => tr("Minimize"),
    };
    let alpha = match (response.is_pointer_button_down_on(), response.hovered()) {
        (true, _) => 70,
        (_, true) => 42,
        _ => 26,
    };
    let c = rect.center();
    let painter = ui.painter();
    painter.circle_filled(c, 12.0, Color32::from_white_alpha(alpha));
    let stroke = Stroke::new(1.5, Color32::WHITE);
    match button {
        WindowButton::Close => {
            for side in [-1.0, 1.0] {
                painter.line_segment([c + vec2(-3.7, -3.7 * side), c + vec2(3.7, 3.7 * side)], stroke);
            }
        }
        WindowButton::Maximize => {
            let half = if maximized { 3.0 } else { 3.8 };
            let square = Rect::from_center_size(c, vec2(half, half) * 2.0);
            painter.rect_stroke(square, 1, stroke, StrokeKind::Middle);
        }
        WindowButton::Minimize => {
            painter.line_segment([pos2(c.x - 4.0, c.y + 3.5), pos2(c.x + 4.0, c.y + 3.5)], stroke);
        }
    }
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, label));
    if response.on_hover_text(label).clicked() {
        match button {
            WindowButton::Close => ui.ctx().send_viewport_cmd(ViewportCommand::Close),
            WindowButton::Maximize => toggle_maximized(ui.ctx()),
            WindowButton::Minimize => ui.ctx().send_viewport_cmd(ViewportCommand::Minimized(true)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_and_corners_resize() {
        let rect = Rect::from_min_size(Pos2::ZERO, vec2(800.0, 600.0));
        let at = |x, y| edge(rect, pos2(x, y)).map(|e| e.0);
        assert_eq!(at(400.0, 300.0), None);
        assert_eq!(at(2.0, 300.0), Some(ResizeDirection::West));
        assert_eq!(at(400.0, 598.0), Some(ResizeDirection::South));
        assert_eq!(at(2.0, 12.0), Some(ResizeDirection::NorthWest));
        assert_eq!(at(790.0, 598.0), Some(ResizeDirection::SouthEast));
        // Close to a corner, but not at an edge: buttons live there.
        assert_eq!(at(790.0, 12.0), None);
    }
}

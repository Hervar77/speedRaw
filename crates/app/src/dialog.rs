//! Common look of all windows of the program: margins, groups and the row of buttons at the bottom.

use std::path::Path;

use eframe::egui::{
    self, Align, Align2, Button, Color32, CornerRadius, Frame, Id, Layout, Margin, RichText, ScrollArea, Ui,
    Vec2, vec2,
};
use rd_i18n::tr;

use crate::theme;

const MARGIN: Margin = Margin { left: 24, right: 24, top: 20, bottom: 20 };
/// Space between groups.
const GROUP: f32 = 20.0;

/// Shows a window in the middle. `open` becomes `false` with the cross at the top.
pub fn show(ctx: &egui::Context, title: &str, open: &mut bool, width: f32, content: impl FnOnce(&mut Ui)) {
    egui::Window::new(title)
        // The title may contain a number that changes.
        .id(Id::unique("dialog").with(title.split(|c: char| c.is_ascii_digit()).next()))
        .open(open)
        .resizable(false)
        .collapsible(false)
        .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
        .show(ctx, |ui| {
            Frame::new().inner_margin(MARGIN).show(ui, |ui| {
                // Very small windows still show everything.
                ui.set_width(width.min(ctx.content_rect().width() - 80.0));
                ui.spacing_mut().item_spacing = vec2(10.0, 9.0);
                content(ui);
            });
        });
}

/// Heading with its content, set apart from what comes before.
pub fn group<R>(ui: &mut Ui, title: &str, content: impl FnOnce(&mut Ui) -> R) -> R {
    if ui.min_rect().height() > 1.0 {
        ui.add_space(GROUP - ui.spacing().item_spacing.y);
    }
    ui.label(RichText::new(title).strong().size(13.0));
    ui.add_space(1.0);
    content(ui)
}

/// Explanation below an option.
pub fn hint(ui: &mut Ui, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).color(theme::TEXT_DIM).size(11.5)).wrap());
}

/// Row at the bottom right. The first button added is the outermost one, that is the main action.
pub fn buttons(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    ui.add_space(GROUP);
    let size = vec2(ui.available_width(), 32.0);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().button_padding = vec2(18.0, 8.0);
        content(ui);
    });
}

/// Button for the main action.
pub fn primary(text: &str) -> Button<'_> {
    colored(text, theme::ACCENT)
}

/// Main action that takes something away.
pub fn danger(text: &str) -> Button<'_> {
    colored(text, theme::ERROR)
}

fn colored(text: &str, fill: Color32) -> Button<'_> {
    Button::new(RichText::new(text).color(theme::CANVAS).strong()).fill(fill)
}

pub fn cancel(ui: &mut Ui) -> bool {
    ui.button(tr("Cancel")).clicked()
}

/// Path in a field with a button for changing it.
pub fn folder(ui: &mut Ui, path: Option<&Path>, button: &str) -> bool {
    let frame = Frame::new().fill(theme::CANVAS).corner_radius(CornerRadius::same(7)).inner_margin(Margin {
        left: 12,
        right: 6,
        top: 6,
        bottom: 6,
    });
    frame
        .show(ui, |ui| {
            let size = vec2(ui.available_width(), 28.0);
            ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
                let clicked = ui.button(button).clicked();
                ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                    let text = match path {
                        Some(path) => RichText::new(path.display().to_string()),
                        None => RichText::new(tr("Not chosen yet")).color(theme::TEXT_DIM),
                    };
                    ui.add(egui::Label::new(text).truncate());
                });
                clicked
            })
            .inner
        })
        .inner
}

/// One of several pages. The height is always the same, so that the window stays where it is.
pub fn page(ui: &mut Ui, height: f32, content: impl FnOnce(&mut Ui)) {
    // The title and the buttons for changing the page need room as well.
    let height = height.min(ui.ctx().content_rect().height() - 190.0).max(120.0);
    let area = ScrollArea::vertical().max_height(height).min_scrolled_height(height);
    area.auto_shrink(false).show(ui, |ui| {
        theme::leave_room_for_scroll_bar(ui, 12.0);
        content(ui);
    });
}

/// Long content that scrolls if the window of the program is too small for it.
pub fn scrolling(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    let height = (ui.ctx().content_rect().height() - 190.0).max(120.0);
    // Otherwise the window would stay at its small default height.
    let area = ScrollArea::vertical().max_height(height).min_scrolled_height(height);
    area.auto_shrink([false, true]).show(ui, |ui| {
        theme::leave_room_for_scroll_bar(ui, 12.0);
        content(ui);
    });
}

//! Groups in the side panels: a title bar from edge to edge, the content below it.

use eframe::egui::collapsing_header::CollapsingState;
use eframe::egui::{
    self, Align2, CornerRadius, FontId, Id, Rect, Response, Role, Sense, Shape, Stroke, Ui, WidgetInfo, lerp,
    pos2, vec2,
};

use crate::session::{remember_open, was_open};
use crate::theme;

const BAR_HEIGHT: f32 = 28.0;
/// Between the content of a group and the next title bar.
const GAP: f32 = 10.0;

/// Where the last group of this panel ended, `None` if there was none yet in this pass.
fn last_end(ui: &Ui) -> (Id, u64, Option<f32>) {
    let id = Id::unique(("end of group", ui.clip_rect().left().round() as i32));
    let pass = ui.ctx().cumulative_pass_nr();
    let end = ui.data(|d| d.get_temp::<(u64, f32)>(id)).filter(|(p, _)| *p == pass).map(|(_, y)| y);
    (id, pass, end)
}

/// Line from edge to edge below the last group, for content that belongs to none.
pub fn divider(ui: &mut Ui) {
    if let (_, _, Some(end)) = last_end(ui) {
        ui.add_space(end - ui.cursor().top());
    }
    let margin = theme::SIDE_MARGIN;
    let (left, right, y) = (ui.max_rect().left(), ui.max_rect().right(), ui.cursor().top() + 0.5);
    let clip = Rect::from_x_y_ranges(left - margin..=right + margin, ui.clip_rect().y_range());
    let painter = ui.painter().with_clip_rect(clip);
    painter.hline(clip.x_range(), y, Stroke::new(1.0, theme::CANVAS));
    ui.add_space(6.0);
}

/// Title bar. Follows the previous group without a gap, and keeps its distance from other content.
fn bar(ui: &mut Ui, title: &str, openness: Option<f32>) -> Response {
    let (_, _, end) = last_end(ui);
    if let Some(end) = end {
        let gap = ui.cursor().top() - end;
        ui.add_space(if gap.abs() < BAR_HEIGHT / 2.0 { -gap } else { GAP });
    }
    let sense = if openness.is_some() { Sense::click() } else { Sense::hover() };
    let (inner, response) = ui.allocate_exact_size(vec2(ui.available_width(), BAR_HEIGHT), sense);
    let rect = inner.expand2(vec2(theme::SIDE_MARGIN, 0.0));
    // The margin at the left is outside of the scrolling part.
    let clip = Rect::from_x_y_ranges(rect.x_range(), ui.clip_rect().y_range());
    let painter = ui.painter().with_clip_rect(clip);
    let fill = if response.hovered() && openness.is_some() { theme::RAISED } else { theme::BAR };
    painter.rect_filled(rect, CornerRadius::ZERO, fill);
    for y in [rect.top() + 0.5, rect.bottom() - 0.5] {
        painter.hline(rect.x_range(), y, Stroke::new(1.0, theme::CANVAS));
    }
    let mut left = inner.left();
    if let Some(openness) = openness {
        // Points right when closed and down when open.
        let center = pos2(left + 3.0, inner.center().y);
        let turn = egui::emath::Rot2::from_angle(lerp(0.0..=std::f32::consts::FRAC_PI_2, openness));
        let points = [vec2(-2.5, -4.0), vec2(3.5, 0.0), vec2(-2.5, 4.0)].map(|p| center + turn * p);
        painter.add(Shape::convex_polygon(points.to_vec(), theme::TEXT_DIM, Stroke::NONE));
        left += 14.0;
    }
    let font = FontId::proportional(theme::TITLE_SIZE);
    painter.text(pos2(left, inner.center().y), Align2::LEFT_CENTER, title, font, theme::TEXT);
    let role = if openness.is_some() { Role::Button } else { Role::Label };
    response.widget_info(|| WidgetInfo::labeled(role, true, title));
    response
}

/// The next group follows right here.
pub fn end_here(ui: &Ui) {
    set_end(ui, ui.cursor().top());
}

/// The next group is the first one, for parts that scroll on their own.
pub fn start(ui: &Ui) {
    let (id, ..) = last_end(ui);
    ui.data_mut(|d| d.remove::<(u64, f32)>(id));
}

fn set_end(ui: &Ui, y: f32) {
    let (id, pass, _) = last_end(ui);
    ui.data_mut(|d| d.insert_temp(id, (pass, y)));
}

/// Title that cannot be collapsed, for the tools.
pub fn heading(ui: &mut Ui, title: &str) {
    let rect = bar(ui, title, None).rect;
    set_end(ui, rect.bottom());
    ui.add_space(4.0);
}

/// Group that is expanded until the user collapses it.
pub fn section(ui: &mut Ui, title: &str, content: impl FnOnce(&mut Ui)) {
    section_as(ui, title, title, content);
}

/// `key` identifies the group if its title changes or appears twice.
pub fn section_as(ui: &mut Ui, key: &str, title: &str, content: impl FnOnce(&mut Ui)) {
    group(ui, key, title, true, content);
}

/// Group that is only expanded at first if wanted.
pub fn group(ui: &mut Ui, key: &str, title: &str, open_at_first: bool, content: impl FnOnce(&mut Ui)) {
    let id = ui.make_persistent_id(("group", key));
    let open = was_open(ui, key).unwrap_or(open_at_first);
    let mut state = CollapsingState::load_with_default_open(ui.ctx(), id, open);
    let response = bar(ui, title, Some(state.openness(ui.ctx())));
    if response.clicked() {
        state.toggle(ui);
    }
    let open = state.is_open();
    ui.ctx().accesskit_node_builder(response.id, |node| node.set_expanded(open));
    state.show_body_unindented(ui, |ui| {
        ui.add_space(4.0);
        content(ui);
    });
    let openness = state.openness(ui.ctx());
    set_end(ui, ui.cursor().top() - ui.spacing().item_spacing.y + GAP * openness);
    remember_open(ui, key, openness);
}

#[cfg(test)]
mod tests {
    use egui_kittest::Harness;
    use egui_kittest::kittest::Queryable;

    use super::*;

    /// Also if the content is in a part of its own, like the sliders that can be locked.
    #[test]
    fn collapsed_groups_touch_each_other() {
        let mut harness = Harness::new_ui(|ui| {
            section(ui, "One", |ui| _ = ui.label("content"));
            ui.add_enabled_ui(true, |ui| {
                section(ui, "Two", |ui| _ = ui.label("content"));
                section(ui, "Three", |ui| _ = ui.label("content"));
            });
        });
        let tops = |h: &Harness<'_>| ["One", "Two", "Three"].map(|t| h.get_by_label(t).rect().top());
        harness.run();
        let [one, two, three] = tops(&harness);
        assert!(two - one > BAR_HEIGHT + GAP && (two - one - (three - two)).abs() < 0.5);
        for title in ["One", "Two", "Three"] {
            harness.get_by_label(title).click();
            harness.run();
        }
        let [one, two, three] = tops(&harness);
        assert!((two - one - BAR_HEIGHT).abs() < 0.5 && (three - two - BAR_HEIGHT).abs() < 0.5);
    }
}

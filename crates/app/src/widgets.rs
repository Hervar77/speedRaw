use std::ops::RangeInclusive;

use eframe::egui::{
    self, Align2, Color32, CornerRadius, CursorIcon, FontId, Key, Mesh, Pos2, Rect, Response, Role, Sense,
    Shape, Stroke, StrokeKind, Ui, WidgetInfo, lerp, pos2, vec2,
};
use rd_core::{CurvePoints, curve};
use rd_i18n::tr;
use rd_pipeline::Histogram;
use rd_sidecar::{Flag, Label};

use crate::theme;

/// Replaces the decimal point as usual in the selected language.
pub fn decimal(number: String) -> String {
    number.replace('.', tr("."))
}

/// Description of a slider.
pub struct Slider {
    pub label: &'static str,
    pub range: RangeInclusive<f32>,
    /// Value after a double click, the bar is filled from here.
    pub default: f32,
    pub step: f32,
    /// Gradient that shows the effect of the slider.
    pub gradient: Option<(Color32, Color32)>,
    /// Equal distances mean equal ratios, for color temperature.
    pub logarithmic: bool,
    pub unit: &'static str,
}

impl Slider {
    /// Common slider centered around zero.
    pub fn new(label: &'static str, limit: f32, step: f32) -> Self {
        Self {
            label,
            range: -limit..=limit,
            default: 0.0,
            step,
            gradient: None,
            logarithmic: false,
            unit: "",
        }
    }

    fn position(&self, value: f32) -> f32 {
        let (low, high) = (*self.range.start(), *self.range.end());
        if self.logarithmic { (value / low).ln() / (high / low).ln() } else { (value - low) / (high - low) }
    }

    fn value(&self, position: f32) -> f32 {
        let (low, high) = (*self.range.start(), *self.range.end());
        let t = position.clamp(0.0, 1.0);
        if self.logarithmic { low * (high / low).powf(t) } else { low + (high - low) * t }
    }

    fn text(&self, value: f32) -> String {
        let decimals = if self.step >= 1.0 { 0 } else { 2 - usize::from(self.step >= 0.1) };
        let number = if self.default != 0.0 || *self.range.start() >= 0.0 {
            format!("{value:.decimals$}")
        } else if value == 0.0 {
            "0".to_owned()
        } else {
            format!("{value:+.decimals$}")
        };
        format!("{}{}", decimal(number), self.unit)
    }

    /// A double click resets, arrow keys change in small steps.
    pub fn show(&self, ui: &mut Ui, value: &mut f32) -> Response {
        self.draw(ui, vec2(ui.available_width(), 36.0), true, value)
    }

    /// Only the line and the knob.
    pub fn show_bare(&self, ui: &mut Ui, width: f32, value: &mut f32) -> Response {
        self.draw(ui, vec2(width, 20.0), false, value)
    }

    fn draw(&self, ui: &mut Ui, size: egui::Vec2, texts: bool, value: &mut f32) -> Response {
        let (rect, mut response) = ui.allocate_exact_size(size, Sense::click_and_drag());
        let radius = 6.0;
        let line = Rect::from_min_max(
            pos2(rect.left() + radius, rect.bottom() - 11.0),
            pos2(rect.right() - radius, rect.bottom() - 8.0),
        );

        let before = *value;
        let mut wanted = None;
        if response.double_clicked() {
            wanted = Some(self.default);
        } else if response.dragged()
            && let Some(pointer) = response.interact_pointer_pos()
            && response.drag_delta().x != 0.0
        {
            wanted = Some(self.value((pointer.x - line.left()) / line.width()));
        }
        if response.drag_started() || response.clicked() {
            response.request_focus();
        }
        if response.has_focus() {
            // Arrow keys belong to the slider, not to changing the focus.
            let filter = egui::EventFilter { horizontal_arrows: true, ..Default::default() };
            ui.memory_mut(|m| m.set_focus_lock_filter(response.id, filter));
            let steps =
                ui.input(|i| i.num_presses(Key::ArrowRight) as f32 - i.num_presses(Key::ArrowLeft) as f32);
            if steps != 0.0 {
                let factor = if self.step < 1.0 { 5.0 } else { 1.0 };
                wanted = Some(*value + steps * self.step * factor);
            }
        }
        // Round only when operated, otherwise showing a value would change it.
        if let Some(wanted) = wanted {
            *value = ((wanted / self.step).round() * self.step).clamp(*self.range.start(), *self.range.end());
        }
        if *value != before {
            response.mark_changed();
        }

        let active = response.hovered() || response.dragged() || response.has_focus();
        let glow = ui.ctx().animate_bool(response.id, active);
        let painter = ui.painter();
        let text_y = rect.top() + 9.0;
        let font = FontId::proportional(12.0);
        if texts {
            let left = pos2(rect.left(), text_y);
            painter.text(left, Align2::LEFT_CENTER, self.label, font.clone(), theme::TEXT);
        }
        let changed = (*value - self.default).abs() > self.step / 2.0;
        let color = if changed { theme::TEXT } else { theme::TEXT_DIM };
        if texts {
            painter.text(pos2(rect.right(), text_y), Align2::RIGHT_CENTER, self.text(*value), font, color);
        }

        let x = lerp(line.x_range(), self.position(*value).clamp(0.0, 1.0));
        let zero = lerp(line.x_range(), self.position(self.default).clamp(0.0, 1.0));
        match &self.gradient {
            None => {
                painter.rect_filled(line, CornerRadius::same(2), theme::TRACK);
                let filled = Rect::from_x_y_ranges(x.min(zero)..=x.max(zero), line.y_range());
                if texts {
                    painter.rect_filled(filled, CornerRadius::same(2), theme::ACCENT);
                }
            }
            Some((from, to)) => {
                let mut mesh = Mesh::default();
                for (corner, color) in [
                    (line.left_top(), from),
                    (line.right_top(), to),
                    (line.left_bottom(), from),
                    (line.right_bottom(), to),
                ] {
                    mesh.colored_vertex(corner, *color);
                }
                mesh.add_triangle(0, 1, 2);
                mesh.add_triangle(1, 2, 3);
                painter.add(Shape::mesh(mesh));
            }
        }
        let center = pos2(x, line.center().y);
        if response.has_focus() {
            painter.circle_stroke(center, radius + 3.0, Stroke::new(1.5, theme::ACCENT));
        }
        let knob = Color32::from_gray(lerp(205.0..=255.0, glow) as u8);
        painter.circle(center, lerp(5.0..=radius, glow), knob, Stroke::new(2.0, theme::PANEL));

        let shown = f64::from(*value);
        response.widget_info(|| {
            let mut info = WidgetInfo::labeled(Role::Slider, true, self.label);
            info.value = Some(shown);
            info
        });
        response.on_hover_cursor(CursorIcon::ResizeHorizontal)
    }
}

#[derive(Clone, Copy)]
pub enum Icon {
    Sliders,
    Curve,
    Info,
    /// Window with a panel at the right.
    PanelRight,
    Folder,
    Crop,
    Undo,
    Redo,
    Before,
    SideBySide,
    Stacked,
    Divider,
    Pipette,
    Presets,
    Mask,
    Heal,
    Eye,
    /// Crossed-out eye.
    EyeOff,
    Trash,
    Menu,
    RotateLeft,
    RotateRight,
    Ascending,
    Descending,
    Moon,
    Sun,
}

pub fn icon_button(ui: &mut Ui, icon: Icon, label: &str, selected: bool) -> Response {
    let (rect, response) = ui.allocate_exact_size(vec2(36.0, 36.0), Sense::click());
    let on = ui.ctx().animate_bool(response.id, selected);
    let painter = ui.painter();
    let fill = if response.hovered() { theme::HOVER } else { theme::RAISED.gamma_multiply(on) };
    painter.rect_filled(rect, CornerRadius::same(8), fill);
    if response.has_focus() {
        painter.rect_stroke(
            rect,
            CornerRadius::same(8),
            Stroke::new(1.5, theme::ACCENT),
            egui::StrokeKind::Inside,
        );
    }
    let color = match (ui.is_enabled(), selected) {
        (false, _) => theme::TEXT_DIM,
        (_, true) => theme::ACCENT,
        _ => theme::TEXT,
    };
    let stroke = Stroke::new(1.6, color);
    let c = rect.center();
    match icon {
        Icon::Sliders => {
            for (dy, knob) in [(-6.0, 3.5), (0.0, -3.5), (6.0, 1.5)] {
                painter.line_segment([c + vec2(-8.5, dy), c + vec2(8.5, dy)], stroke);
                painter.circle_filled(c + vec2(knob, dy), 2.9, color);
            }
        }
        Icon::Folder => {
            let points = [(-8.5, -6.0), (-2.5, -6.0), (-0.5, -3.5), (8.5, -3.5), (8.5, 6.5), (-8.5, 6.5)];
            painter.add(Shape::closed_line(points.map(|(x, y)| c + vec2(x, y)).to_vec(), stroke));
        }
        Icon::Crop => {
            for (x, y) in [(-1.0, 1.0), (1.0, -1.0)] {
                let corner = c + vec2(x, y) * 5.0;
                painter.line_segment([corner, corner - vec2(0.0, y * 13.0)], stroke);
                painter.line_segment([corner + vec2(x * 3.5, 0.0), corner - vec2(x * 10.0, 0.0)], stroke);
            }
        }
        Icon::Undo | Icon::Redo => {
            let side = if matches!(icon, Icon::Undo) { 1.0 } else { -1.0 };
            let point = |x: f32, y: f32| c + vec2(x * side, y);
            let arc = (0..=12).map(|i| {
                let angle = std::f32::consts::PI * (i as f32 / 12.0 - 0.5);
                point(2.0 + 5.0 * angle.cos(), 0.5 + 5.0 * angle.sin())
            });
            let mut line = vec![point(-7.0, -4.5)];
            line.extend(arc);
            line.push(point(-3.0, 5.5));
            painter.add(Shape::line(line, stroke));
            painter.line_segment([point(-7.0, -4.5), point(-3.5, -8.0)], stroke);
            painter.line_segment([point(-7.0, -4.5), point(-3.5, -1.0)], stroke);
        }
        Icon::RotateLeft | Icon::RotateRight => {
            // Three quarters of a circle, from the side over the bottom to the top. The filled arrow
            // there points into the gap.
            let side = if matches!(icon, Icon::RotateRight) { 1.0 } else { -1.0 };
            let point = |x: f32, y: f32| c + vec2(side * x, 1.0 + y);
            let arc = (0..=32).map(|i| {
                let angle = std::f32::consts::PI * 1.5 * i as f32 / 32.0;
                point(6.8 * angle.cos(), 6.8 * angle.sin())
            });
            painter.add(Shape::line(arc.collect(), stroke));
            let arrow = vec![point(-0.4, -10.8), point(5.4, -6.8), point(-0.4, -2.8)];
            painter.add(Shape::convex_polygon(arrow, color, Stroke::NONE));
        }
        Icon::Ascending | Icon::Descending => {
            let up = if matches!(icon, Icon::Ascending) { 1.0 } else { -1.0 };
            painter.line_segment([c + vec2(-5.0, -7.0), c + vec2(-5.0, 7.0)], stroke);
            for x in [-3.0, 3.0] {
                painter.line_segment([c + vec2(-5.0, -7.0 * up), c + vec2(-5.0 + x, -3.5 * up)], stroke);
            }
            for (i, width) in [3.0, 6.0, 9.0].into_iter().enumerate() {
                let y = (i as f32 - 1.0) * 5.0 * up;
                painter.line_segment([c + vec2(1.0, y), c + vec2(1.0 + width, y)], stroke);
            }
        }
        Icon::SideBySide | Icon::Stacked => {
            // Two pictures, the one before is filled.
            let (size, offset) = match icon {
                Icon::SideBySide => (vec2(8.0, 14.0), vec2(5.0, 0.0)),
                _ => (vec2(16.0, 6.5), vec2(0.0, 4.6)),
            };
            let place = |sign: f32| Rect::from_center_size(c + offset * sign, size);
            painter.rect_filled(place(-1.0), 1.5, color);
            painter.rect_stroke(place(1.0), 1.5, stroke, StrokeKind::Inside);
        }
        Icon::Divider => {
            let frame = Rect::from_center_size(c, vec2(17.0, 13.0));
            painter.rect_stroke(frame, 2.0, stroke, StrokeKind::Inside);
            painter.vline(c.x, c.y - 9.0..=c.y + 9.0, stroke);
            painter.circle_filled(c, 3.0, color);
        }
        Icon::Curve => {
            // Tone curve in the shape of an S within its axes.
            let axes = [vec2(-8.0, -8.0), vec2(-8.0, 8.0), vec2(8.0, 8.0)].map(|v| c + v);
            painter.add(Shape::line(axes.to_vec(), stroke));
            let curve = (0..=20).map(|i| {
                let x = i as f32 / 20.0;
                let y = x * x * (3.0 - 2.0 * x);
                c + vec2(-6.5 + 14.0 * x, 5.5 - 12.5 * y)
            });
            painter.add(Shape::line(curve.collect(), stroke));
        }
        Icon::PanelRight => {
            let frame = Rect::from_center_size(c, vec2(18.0, 14.0));
            painter.rect_stroke(frame, 2, stroke, egui::StrokeKind::Middle);
            painter.rect_filled(Rect::from_min_max(pos2(c.x + 3.0, frame.min.y), frame.max), 2, color);
        }
        Icon::Before => {
            let frame = Rect::from_center_size(c, vec2(17.0, 13.0));
            painter.rect_stroke(frame, 2, stroke, egui::StrokeKind::Middle);
            painter.rect_filled(Rect::from_min_max(frame.min, pos2(c.x, frame.max.y)), 2, color);
        }
        Icon::Pipette => {
            painter.line_segment([c + vec2(-7.0, 7.0), c + vec2(2.5, -2.5)], Stroke::new(2.4, color));
            painter.line_segment([c + vec2(-0.5, -4.5), c + vec2(4.5, 0.5)], stroke);
            painter.circle_filled(c + vec2(5.0, -5.0), 3.2, color);
        }
        Icon::Eye | Icon::EyeOff => {
            let lid = |side: f32| -> Vec<Pos2> {
                (0..=12)
                    .map(|i| {
                        let t = i as f32 / 6.0 - 1.0;
                        c + vec2(t * 8.0, side * 5.0 * (1.0 - t * t))
                    })
                    .collect()
            };
            painter.add(Shape::line(lid(1.0), stroke));
            painter.add(Shape::line(lid(-1.0), stroke));
            painter.circle_filled(c, 2.4, color);
            if matches!(icon, Icon::EyeOff) {
                painter.line_segment([c + vec2(-6.5, 6.5), c + vec2(6.5, -6.5)], stroke);
            }
        }
        Icon::Moon => {
            // Two circles that meet in the tips. Drawn one by one, because a closed line would get
            // long spikes there.
            let arc = |x: f32, radius: f32, tip: f32| {
                let points = (0..=24).map(|i| {
                    let angle = (tip + (360.0 - 2.0 * tip) * i as f32 / 24.0).to_radians();
                    c + vec2(x + radius * angle.cos(), radius * angle.sin())
                });
                Shape::line(points.collect(), stroke)
            };
            painter.add(arc(1.5, 7.0, 58.8));
            painter.add(arc(5.5, 6.0, 93.6));
        }
        Icon::Sun => {
            painter.circle_filled(c, 3.8, color);
            for i in 0..8 {
                let direction = egui::Vec2::angled(i as f32 * std::f32::consts::FRAC_PI_4);
                painter.line_segment([c + direction * 6.0, c + direction * 8.8], stroke);
            }
        }
        Icon::Menu => {
            for y in [-5.0, 0.0, 5.0] {
                painter.line_segment([c + vec2(-7.0, y), c + vec2(7.0, y)], stroke);
            }
        }
        Icon::Trash => {
            painter.line_segment([c + vec2(-7.0, -5.0), c + vec2(7.0, -5.0)], stroke);
            painter.line_segment([c + vec2(-2.5, -7.5), c + vec2(2.5, -7.5)], stroke);
            let can = [(-5.0, -5.0), (-4.0, 7.5), (4.0, 7.5), (5.0, -5.0)];
            painter.add(Shape::line(can.map(|(x, y)| c + vec2(x, y)).to_vec(), stroke));
            for x in [-1.7, 1.7] {
                painter.line_segment([c + vec2(x, -2.0), c + vec2(x, 4.5)], stroke);
            }
        }
        Icon::Mask => {
            painter.circle_stroke(c, 8.0, stroke);
            painter.circle_filled(c, 3.6, color);
        }
        Icon::Heal => {
            // A band-aid, slanted.
            let (along, across) = (vec2(5.0, -5.0), vec2(3.2, 3.2));
            let corners = [along + across, along - across, -along - across, -along + across];
            painter.add(Shape::closed_line(corners.map(|v| c + v).to_vec(), stroke));
            for t in [-0.45, 0.0, 0.45] {
                painter.circle_filled(c + across * t + along * t * 0.4, 1.0, color);
            }
        }
        Icon::Presets => {
            for (x, y) in [(0.0, -4.0), (-4.2, 3.2), (4.2, 3.2)] {
                painter.circle_stroke(c + vec2(x, y), 4.8, stroke);
            }
        }
        Icon::Info => {
            painter.circle_stroke(c, 8.0, stroke);
            painter.circle_filled(c + vec2(0.0, -3.6), 1.2, color);
            painter.line_segment([c + vec2(0.0, -0.8), c + vec2(0.0, 4.2)], stroke);
        }
    }
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, label));
    response.on_hover_text(label)
}

/// Two small sliders, marks photos with settings.
pub fn paint_sliders(painter: &egui::Painter, center: Pos2, color: Color32) {
    for (dy, knob) in [(-3.0, 2.0), (3.0, -2.0)] {
        let c = center + vec2(0.0, dy);
        painter.line_segment([c - vec2(6.0, 0.0), c + vec2(6.0, 0.0)], Stroke::new(1.2, color));
        painter.circle_filled(c + vec2(knob, 0.0), 2.0, color);
    }
}

/// Filled star with smooth edges. egui only smooths convex shapes by itself.
pub fn paint_star(painter: &egui::Painter, center: Pos2, radius: f32, color: Color32) {
    const POINTS: usize = 10;
    let corner = |i: usize| {
        let r = if i.is_multiple_of(2) { radius } else { radius * 0.45 };
        let angle = std::f32::consts::PI * (i as f32 / 5.0 - 0.5);
        vec2(angle.cos(), angle.sin()) * r
    };
    // The color fades out over one pixel of the screen across the edge.
    let half = 0.5 / painter.pixels_per_point();
    let mut mesh = Mesh::default();
    mesh.colored_vertex(center, color);
    for i in 0..POINTS {
        let [before, here, after] = [i + POINTS - 1, i, i + 1].map(|i| corner(i % POINTS));
        // Outward normals of both edges. Their sum points along the corner.
        let [a, b] = [here - before, after - here].map(|edge| vec2(edge.y, -edge.x).normalized());
        let along = (a + b).normalized();
        // Sharp tips would otherwise reach far beyond the star.
        let offset = along * (half / along.dot(a).max(0.5));
        mesh.colored_vertex(center + here - offset, color);
        mesh.colored_vertex(center + here + offset, Color32::TRANSPARENT);
    }
    for i in 0..POINTS as u32 {
        let [inside, next] = [i, (i + 1) % POINTS as u32].map(|i| 1 + 2 * i);
        mesh.add_triangle(0, inside, next);
        mesh.add_triangle(inside, inside + 1, next);
        mesh.add_triangle(next, inside + 1, next + 1);
    }
    painter.add(Shape::mesh(mesh));
}

/// Flag for "picked", cross for "rejected".
pub fn paint_flag(painter: &egui::Painter, center: Pos2, flag: Flag, color: Color32) {
    match flag {
        Flag::None => {}
        Flag::Pick => {
            let pole = Stroke::new(1.5, color);
            painter.line_segment([center + vec2(-4.0, -6.0), center + vec2(-4.0, 6.0)], pole);
            let cloth = [vec2(-4.0, -6.0), vec2(5.0, -2.5), vec2(-4.0, 1.0)].map(|v| center + v);
            painter.add(Shape::convex_polygon(cloth.to_vec(), color, Stroke::NONE));
        }
        Flag::Reject => {
            let stroke = Stroke::new(2.0, color);
            painter.line_segment([center + vec2(-4.5, -4.5), center + vec2(4.5, 4.5)], stroke);
            painter.line_segment([center + vec2(-4.5, 4.5), center + vec2(4.5, -4.5)], stroke);
        }
    }
}

/// Five clickable stars. A click on the last filled star clears the rating.
pub fn rating(ui: &mut Ui, stars: u8) -> Option<u8> {
    let mut chosen = None;
    ui.spacing_mut().item_spacing.x = 0.0;
    for i in 1..=5u8 {
        let (rect, response) = ui.allocate_exact_size(vec2(17.0, 20.0), Sense::click());
        let color = match (i <= stars, response.hovered()) {
            (true, _) => theme::ACCENT,
            (_, true) => theme::TEXT_DIM,
            _ => theme::TRACK,
        };
        paint_star(ui.painter(), rect.center(), 7.0, color);
        let label = tr!("{i} of 5 stars", i);
        response.widget_info(|| WidgetInfo::selected(Role::Button, true, i <= stars, &label));
        if response.on_hover_text(tr!("Key {i}", i)).clicked() {
            chosen = Some(if i == stars { 0 } else { i });
        }
    }
    chosen
}

pub fn flag_button(ui: &mut Ui, flag: Flag, current: Flag, hint: &str) -> bool {
    let (rect, response) = ui.allocate_exact_size(vec2(22.0, 20.0), Sense::click());
    let color = match (flag == current, flag, response.hovered()) {
        (true, Flag::Reject, _) => theme::ERROR,
        (true, ..) => theme::ACCENT,
        (_, _, true) => theme::TEXT,
        _ => theme::TEXT_DIM,
    };
    paint_flag(ui.painter(), rect.center(), flag, color);
    response.widget_info(|| WidgetInfo::selected(Role::Button, true, flag == current, hint));
    response.on_hover_text(hint).clicked()
}

pub fn label_color(label: Label) -> Option<Color32> {
    Some(match label {
        Label::None => return None,
        Label::Red => Color32::from_rgb(226, 88, 80),
        Label::Yellow => Color32::from_rgb(232, 200, 76),
        Label::Green => Color32::from_rgb(104, 182, 96),
        Label::Blue => Color32::from_rgb(88, 144, 222),
        Label::Purple => Color32::from_rgb(166, 112, 208),
    })
}

/// A row of colors. Returns the one that was clicked. `count` is shown in the hint.
pub fn labels(ui: &mut Ui, current: Label, hint: &dyn Fn(Label) -> String) -> Option<Label> {
    let mut clicked = None;
    ui.spacing_mut().item_spacing.x = 2.0;
    for label in Label::COLORS {
        let (rect, response) = ui.allocate_exact_size(vec2(20.0, 20.0), Sense::click());
        let color = label_color(label).unwrap_or(theme::TEXT);
        let on = label == current;
        let fill = if on || response.hovered() { color } else { color.gamma_multiply(0.55) };
        ui.painter().circle_filled(rect.center(), 6.0, fill);
        if on {
            ui.painter().circle_stroke(rect.center(), 8.5, Stroke::new(1.5, theme::TEXT));
        }
        let hint = hint(label);
        response.widget_info(|| WidgetInfo::selected(Role::Button, true, on, &hint));
        if response.on_hover_text(hint).clicked() {
            clicked = Some(label);
        }
    }
    clicked
}

pub fn label_name(label: Label) -> &'static str {
    match label {
        Label::None => tr("No color"),
        Label::Red => tr("Red"),
        Label::Yellow => tr("Yellow"),
        Label::Green => tr("Green"),
        Label::Blue => tr("Blue"),
        Label::Purple => tr("Purple"),
    }
}

/// Brightness distribution. `channel`: 0 shows red, green and blue on top of each other, 1 to 4 a
/// single one or the luminance.
pub fn histogram(ui: &mut Ui, data: Option<&Histogram>, channel: usize) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 104.0), Sense::hover());
    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(5), theme::CANVAS);
    let inner = rect.shrink(4.0);
    for i in 1..4 {
        painter.vline(
            inner.left() + inner.width() * i as f32 / 4.0,
            inner.y_range(),
            Stroke::new(1.0, theme::LINE),
        );
    }
    let Some(data) = data else { return };
    let used = if channel == 0 { &data[..3] } else { std::slice::from_ref(&data[channel - 1]) };
    // Single spikes (pure black or white) must not flatten the rest.
    let mut heights: Vec<u32> = used.iter().flat_map(|c| c[2..254].iter().copied()).collect();
    heights.sort_unstable();
    let top = heights[heights.len() * 995 / 1000].max(1) as f32 * 1.15;
    let level = |channel: usize, i: usize| (data[channel][i] as f32 / top).min(1.0);
    let x = |i: usize| inner.left() + inner.width() * i as f32 / 255.0;
    let area = |mesh: &mut Mesh, height: &dyn Fn(usize) -> f32, color: Color32| {
        let start = mesh.vertices.len() as u32;
        for i in 0..256 {
            mesh.colored_vertex(pos2(x(i), inner.bottom()), color);
            mesh.colored_vertex(pos2(x(i), inner.bottom() - inner.height() * height(i)), color);
        }
        for i in 0..255 {
            let v = start + i * 2;
            mesh.add_triangle(v, v + 1, v + 2);
            mesh.add_triangle(v + 1, v + 2, v + 3);
        }
    };
    const COLORS: [Color32; 4] = [
        Color32::from_rgb(210, 70, 70),
        Color32::from_rgb(80, 180, 90),
        Color32::from_rgb(75, 110, 225),
        Color32::from_gray(170),
    ];
    let mut mesh = Mesh::default();
    if channel > 0 {
        area(&mut mesh, &|i| level(channel - 1, i), COLORS[channel - 1]);
    } else {
        for (channel, color) in COLORS.iter().enumerate().take(3) {
            area(&mut mesh, &|i| level(channel, i), color.gamma_multiply(0.7));
        }
        // What two channels have in common gets their mixed color, what all have in common is gray.
        for (a, b, color) in [
            (0, 1, Color32::from_rgb(200, 185, 80)),
            (1, 2, Color32::from_rgb(80, 175, 190)),
            (0, 2, Color32::from_rgb(185, 90, 185)),
        ] {
            area(&mut mesh, &|i| level(a, i).min(level(b, i)), color);
        }
        area(&mut mesh, &|i| level(0, i).min(level(1, i)).min(level(2, i)), Color32::from_gray(185));
    }
    painter.add(Shape::mesh(mesh));
}

/// Curve with draggable points. A click adds one, a double click or dragging it out removes it.
/// Returns whether something is being dragged and whether a change is complete.
pub fn curve_editor(ui: &mut Ui, points: &mut CurvePoints, color: Color32) -> (bool, bool) {
    let side = ui.available_width().min(260.0);
    let (rect, response) = ui.allocate_exact_size(vec2(side, side * 0.8), Sense::click_and_drag());
    let inner = rect.shrink(6.0);
    let to_screen =
        |p: [f32; 2]| pos2(inner.left() + inner.width() * p[0], inner.bottom() - inner.height() * p[1]);
    let from_screen =
        |p: Pos2| [(p.x - inner.left()) / inner.width(), (inner.bottom() - p.y) / inner.height()];
    let ends = || vec![[0.0, 0.0], [1.0, 1.0]];
    let mut shown = if points.is_empty() { ends() } else { points.clone() };
    let nearest = |points: &CurvePoints, p: Pos2| {
        let distance = |i: &usize| to_screen(points[*i]).distance(p);
        (0..points.len()).min_by(|a, b| distance(a).total_cmp(&distance(b))).filter(|i| distance(i) < 12.0)
    };

    let id = response.id.with("point");
    let mut finished = false;
    if response.double_clicked()
        && let Some(i) = response.interact_pointer_pos().and_then(|p| nearest(&shown, p))
    {
        if i > 0 && i + 1 < shown.len() {
            shown.remove(i);
        } else {
            shown[i] = if i == 0 { [0.0, 0.0] } else { [1.0, 1.0] };
        }
        finished = true;
    } else if (response.drag_started() || response.clicked())
        && let Some(p) = ui.input(|i| i.pointer.press_origin()).or(response.interact_pointer_pos())
    {
        let index = nearest(&shown, p).unwrap_or_else(|| {
            let new = from_screen(p).map(|v| v.clamp(0.0, 1.0));
            let index = shown.partition_point(|q| q[0] < new[0]).clamp(1, shown.len() - 1);
            shown.insert(index, new);
            index
        });
        ui.data_mut(|d| d.insert_temp(id, index));
        finished = response.clicked();
    }
    if response.dragged()
        && let Some(p) = response.interact_pointer_pos()
        && let Some(i) = ui.data(|d| d.get_temp::<usize>(id)).filter(|i| *i < shown.len())
    {
        let last = shown.len() - 1;
        if i > 0 && i < last && !rect.expand(30.0).contains(p) {
            shown.remove(i);
            ui.data_mut(|d| d.remove::<usize>(id));
        } else {
            let new = from_screen(p).map(|v| v.clamp(0.0, 1.0));
            // Points must not overtake each other.
            let low = if i == 0 { 0.0 } else { shown[i - 1][0] + 0.01 };
            let high = if i == last { 1.0 } else { shown[i + 1][0] - 0.01 };
            shown[i] = [new[0].clamp(low.min(high), high), new[1]];
        }
    }
    let dragging = response.dragged();
    finished |= response.drag_stopped();
    *points = if shown == ends() { Vec::new() } else { shown };

    let painter = ui.painter_at(rect);
    painter.rect_filled(rect, CornerRadius::same(5), theme::CANVAS);
    let grid = Stroke::new(1.0, theme::LINE);
    for i in 1..4 {
        let t = i as f32 / 4.0;
        painter.vline(inner.left() + inner.width() * t, inner.y_range(), grid);
        painter.hline(inner.x_range(), inner.top() + inner.height() * t, grid);
    }
    painter.line_segment([to_screen([0.0, 0.0]), to_screen([1.0, 1.0])], grid);
    let table: [f32; 65] = curve::sample(points);
    let line = table.iter().enumerate().map(|(i, y)| to_screen([i as f32 / 64.0, *y])).collect();
    painter.add(Shape::line(line, Stroke::new(1.8, color)));
    for p in if points.is_empty() { &[[0.0, 0.0], [1.0, 1.0]][..] } else { points } {
        painter.circle(to_screen(*p), 4.0, theme::PANEL, Stroke::new(1.8, color));
    }
    response.on_hover_cursor(CursorIcon::Crosshair);
    (dragging, finished)
}

/// Hue in Oklab at the given lightness, `strength` from 0 (gray) to 1.
pub fn hue_color(degrees: f32, strength: f32, lightness: f32) -> Color32 {
    let (sin, cos) = degrees.to_radians().sin_cos();
    let chroma = 0.14 * strength;
    let linear = rd_core::oklab::to_linear([lightness, chroma * cos, chroma * sin]);
    let [r, g, b] = linear.map(|v| {
        let v = v.clamp(0.0, 1.0);
        let encoded = if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
        (encoded * 255.0 + 0.5) as u8
    });
    Color32::from_rgb(r, g, b)
}

/// Round color patches to choose from. Returns the position of the clicked one.
pub fn color_dots(ui: &mut Ui, colors: &[(&str, Color32)], selected: usize) -> Option<usize> {
    let mut chosen = None;
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let width = ui.available_width() / colors.len() as f32;
        for (i, (name, color)) in colors.iter().enumerate() {
            let (rect, response) = ui.allocate_exact_size(vec2(width, 30.0), Sense::click());
            let on = i == selected;
            let painter = ui.painter();
            painter.circle_filled(rect.center(), if response.hovered() { 9.5 } else { 8.5 }, *color);
            if on || response.has_focus() {
                let ring = if on { theme::TEXT } else { theme::ACCENT };
                painter.circle_stroke(rect.center(), 12.0, Stroke::new(1.8, ring));
            }
            response.widget_info(|| WidgetInfo::selected(Role::RadioButton, true, on, *name));
            if response.on_hover_text(*name).clicked() {
                chosen = Some(i);
            }
        }
    });
    chosen
}

/// Color wheel: the angle is the hue, the distance from the center the saturation (0 to 100). A
/// double click removes the tint.
pub fn color_wheel(ui: &mut Ui, label: &str, hue: &mut f32, saturation: &mut f32) -> Response {
    let side = 176.0;
    let (rect, mut response) =
        ui.allocate_exact_size(vec2(ui.available_width(), side), Sense::click_and_drag());
    let center = rect.center();
    let radius = side / 2.0 - 8.0;
    let before = (*hue, *saturation);
    if response.double_clicked() {
        (*hue, *saturation) = (0.0, 0.0);
    } else if (response.dragged() || response.clicked())
        && let Some(p) = response.interact_pointer_pos()
    {
        let d = p - center;
        // Up on the screen means smaller y.
        *hue = (-d.y).atan2(d.x).to_degrees().rem_euclid(360.0).round();
        *saturation = (d.length() / radius * 100.0).round().min(100.0);
    }
    if (*hue, *saturation) != before {
        response.mark_changed();
    }

    const STEPS: u32 = 72;
    let mut mesh = Mesh::default();
    mesh.colored_vertex(center, hue_color(0.0, 0.0, 0.55));
    for i in 0..=STEPS {
        let degrees = i as f32 * 360.0 / STEPS as f32;
        let (sin, cos) = degrees.to_radians().sin_cos();
        mesh.colored_vertex(center + vec2(cos, -sin) * radius, hue_color(degrees, 1.0, 0.68));
        if i > 0 {
            mesh.add_triangle(0, i, i + 1);
        }
    }
    let painter = ui.painter();
    painter.add(Shape::mesh(mesh));
    // Covers the jagged edge.
    painter.circle_stroke(center, radius, Stroke::new(3.0, theme::PANEL));
    let (sin, cos) = hue.to_radians().sin_cos();
    let knob = center + vec2(cos, -sin) * radius * (*saturation / 100.0);
    painter.circle(knob, 6.5, hue_color(*hue, *saturation / 100.0, 0.68), Stroke::new(2.0, Color32::WHITE));
    painter.circle_stroke(knob, 7.8, Stroke::new(1.0, Color32::from_black_alpha(140)));

    response.widget_info(|| WidgetInfo::labeled(Role::Slider, true, label));
    response.on_hover_cursor(CursorIcon::Crosshair)
}

#[cfg(test)]
mod tests {
    use egui_kittest::{Harness, kittest::Queryable};

    use super::*;

    fn harness<'a>() -> Harness<'a, f32> {
        Harness::builder().with_size(vec2(300.0, 60.0)).build_ui_state(
            |ui, value| {
                Slider::new("Contrast", 100.0, 1.0).show(ui, value);
            },
            0.0,
        )
    }

    fn pointer(harness: &mut Harness<'_, f32>, x: f32, pressed: Option<bool>) {
        let rect = harness.get_by_label("Contrast").rect();
        let pos = pos2(rect.left() + rect.width() * x, rect.bottom() - 9.0);
        harness.event(egui::Event::PointerMoved(pos));
        if let Some(pressed) = pressed {
            let button = egui::PointerButton::Primary;
            harness.event(egui::Event::PointerButton { pos, button, pressed, modifiers: Default::default() });
        }
        harness.run();
    }

    #[test]
    fn dragging_changes_value_and_stays_in_range() {
        let mut harness = harness();
        pointer(&mut harness, 0.5, Some(true));
        pointer(&mut harness, 0.75, None);
        assert!((45.0..=57.0).contains(harness.state()), "{}", harness.state());
        pointer(&mut harness, 3.0, Some(false));
        assert_eq!(*harness.state(), 100.0);
    }

    #[test]
    fn arrow_keys_change_focused_slider() {
        let mut harness = harness();
        harness.get_by_label("Contrast").focus();
        harness.run();
        for _ in 0..3 {
            harness.key_press(Key::ArrowRight);
            harness.run();
        }
        harness.key_press(Key::ArrowLeft);
        harness.run();
        assert_eq!(*harness.state(), 2.0);
    }

    #[test]
    fn temperature_scale_is_logarithmic_and_exact() {
        let slider = Slider {
            range: 2000.0..=15000.0,
            default: 5500.0,
            step: 10.0,
            logarithmic: true,
            unit: " K",
            ..Slider::new("Temperature", 1.0, 1.0)
        };
        for value in [2000.0, 3300.0, 5500.0, 15000.0] {
            assert!((slider.value(slider.position(value)) - value).abs() < 0.5);
        }
        assert!(slider.position(5500.0) > 0.45);
        assert_eq!(slider.text(5500.0), "5500 K");
    }

    #[test]
    fn curve_points_can_be_added_moved_and_removed() {
        let mut harness =
            Harness::builder().with_step_dt(1.0 / 60.0).with_size(vec2(260.0, 240.0)).build_ui_state(
                |ui, points: &mut CurvePoints| {
                    curve_editor(ui, points, Color32::WHITE);
                },
                Vec::new(),
            );
        harness.run();
        let send = |harness: &mut Harness<'_, CurvePoints>, x: f32, y: f32, pressed: Option<bool>| {
            let pos = pos2(x, y);
            harness.event(egui::Event::PointerMoved(pos));
            if let Some(pressed) = pressed {
                let button = egui::PointerButton::Primary;
                harness.event(egui::Event::PointerButton {
                    pos,
                    button,
                    pressed,
                    modifiers: Default::default(),
                });
            }
            harness.step();
        };
        send(&mut harness, 130.0, 100.0, Some(true));
        send(&mut harness, 130.0, 80.0, None);
        send(&mut harness, 130.0, 60.0, None);
        send(&mut harness, 130.0, 60.0, Some(false));
        let points = harness.state().clone();
        assert_eq!(points.len(), 3, "{points:?}");
        assert!(points[1][1] > points[1][0] + 0.1, "{points:?}");
        // Dragging it far out removes the point again.
        send(&mut harness, 130.0, 60.0, Some(true));
        send(&mut harness, 130.0, 100.0, None);
        send(&mut harness, 130.0, 900.0, None);
        send(&mut harness, 130.0, 900.0, Some(false));
        assert!(harness.state().is_empty(), "{:?}", harness.state());
    }
}

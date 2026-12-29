//! Cropping: math and interaction of the frame.
//!
//! Three coordinate systems: the plane (rectified picture in pixels), the frame (upright, from its
//! center, in screen points) and the screen.

use eframe::egui::{self, Color32, CursorIcon, Mesh, Pos2, Rect, Sense, Shape, Stroke, Ui, Vec2, pos2, vec2};
use lrc_core::{CropEdit, CropRect, Plane, best_crop, crop_fits, fit_crop};
use lrc_i18n::mark;
use lrc_upright::Alignment;

use crate::theme;

/// Smallest crop as a fraction of the short edge.
const MIN_SIZE: f32 = 0.03;
/// How far around edges and corners resizing can be grabbed.
const HANDLE: f32 = 13.0;
/// Distance of the rotation grips from the corners.
const TURN_DISTANCE: f32 = 20.0;
const MAX_ANGLE: f32 = 45.0;

pub const ASPECTS: &[(&str, Option<f32>)] = &[
    (mark("Free"), None),
    // The aspect ratio of the picture itself, see `Session::set_aspect`.
    (mark("Original"), Some(0.0)),
    ("1 : 1", Some(1.0)),
    ("5 : 4", Some(1.25)),
    ("4 : 3", Some(4.0 / 3.0)),
    ("3 : 2", Some(1.5)),
    ("16 : 9", Some(16.0 / 9.0)),
];

/// What moves on the screen while rotating. The result is the same.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
pub enum Turning {
    /// The frame is upright, the photo rotates behind it.
    #[default]
    Photo,
    /// The photo stands still, the frame with its grid rotates.
    Grid,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Grip {
    /// -1, 0 or 1 per axis, (0, 0) moves the frame.
    Resize(Vec2),
    Turn,
}

struct Drag {
    grip: Grip,
    /// The view is frozen while rotating, otherwise the picture would drift away under the mouse.
    view: View,
    /// Mouse movement has been processed up to here.
    last: Pos2,
}

pub struct Session {
    /// What is currently set. `rect` is always present here.
    pub crop: CropEdit,
    /// Frame before rotation and perspective shrank it. `None`: as large as possible.
    wanted: Option<CropRect>,
    pub aspect: usize,
    /// Width by height in pixels if a fixed ratio applies.
    ratio: Option<f32>,
    drag: Option<Drag>,
    /// The automatic alignment is being computed.
    pub aligning: bool,
    /// The frame has been fitted to rotation and perspective. This needs the picture size.
    fitted: bool,
}

/// How the plane lies on the screen.
#[derive(Clone, Copy)]
struct View {
    /// Point of the plane in the middle of the view.
    focus: Vec2,
    middle: Pos2,
    scale: f32,
    /// Rotation of the plane in degrees.
    turn: f32,
}

fn turned(v: Vec2, degrees: f32) -> Vec2 {
    let (sin, cos) = degrees.to_radians().sin_cos();
    vec2(v.x * cos - v.y * sin, v.x * sin + v.y * cos)
}

impl View {
    fn fit(area: Rect, image: Vec2, turn: f32) -> Self {
        let (sin, cos) = turn.to_radians().sin_cos();
        let bounds =
            vec2(image.x * cos.abs() + image.y * sin.abs(), image.x * sin.abs() + image.y * cos.abs());
        let scale = (area.width() / bounds.x).min(area.height() / bounds.y);
        Self { focus: image / 2.0, middle: area.center(), scale, turn }
    }

    fn to_screen(self, p: Vec2) -> Pos2 {
        self.middle + turned(p - self.focus, self.turn) * self.scale
    }
}

/// The frame on the screen.
struct Frame {
    center: Pos2,
    /// Rotation relative to the screen in degrees.
    tilt: f32,
    half: Vec2,
}

impl Frame {
    fn new(view: View, rect: CropRect, angle: f32, image: Vec2) -> Self {
        Self {
            center: view.to_screen(vec2(rect.cx, rect.cy) * image),
            tilt: view.turn - angle,
            half: vec2(rect.width, rect.height) * image * view.scale / 2.0,
        }
    }

    fn at(&self, x: f32, y: f32) -> Pos2 {
        self.center + turned(vec2(x, y) * self.half, self.tilt)
    }

    fn local(&self, p: Pos2) -> Vec2 {
        turned(p - self.center, -self.tilt)
    }

    fn grip(&self, p: Pos2) -> Grip {
        let v = self.local(p);
        if v.x.abs() > self.half.x + HANDLE || v.y.abs() > self.half.y + HANDLE {
            return Grip::Turn;
        }
        let axis = |v: f32, half: f32| {
            // Small frames keep some space in the middle for moving.
            let reach = HANDLE.min(half * 2.0 / 3.0);
            if v.abs() > half - reach { v.signum() } else { 0.0 }
        };
        Grip::Resize(vec2(axis(v.x, self.half.x), axis(v.y, self.half.y)))
    }
}

impl Session {
    pub fn new(crop: CropEdit) -> Self {
        let wanted = crop.rect;
        let crop = CropEdit { rect: Some(wanted.unwrap_or(CropRect::FULL)), ..crop };
        Self { crop, wanted, aspect: 0, ratio: None, drag: None, aligning: false, fitted: false }
    }

    /// The whole picture with quarter turns and perspective, the frame lies on top.
    pub fn backdrop(&self) -> CropEdit {
        CropEdit { angle: 0.0, rect: None, ..self.crop }
    }

    /// Result for the edit.
    pub fn result(&self, image: Vec2) -> CropEdit {
        let plane = self.plane(image);
        let rect = self.wanted.map(|r| fit_crop(r, self.crop.angle, &plane));
        // An untouched full frame keeps following automatically.
        CropEdit { rect: rect.filter(|r| *r != CropRect::FULL), ..self.crop }
    }

    fn plane(&self, image: Vec2) -> Plane {
        Plane::new(image.into(), &self.crop)
    }

    /// Fits the frame again after rotation or perspective.
    pub fn refit(&mut self, image: Vec2) {
        self.fitted = true;
        let plane = self.plane(image);
        self.crop.rect = Some(match self.wanted {
            // Starting from the wanted frame, so that it grows again when rotating back.
            Some(rect) => fit_crop(rect, self.crop.angle, &plane),
            None => best_crop(self.crop.angle, &plane),
        });
    }

    fn rect(&self) -> CropRect {
        self.crop.rect.unwrap_or(CropRect::FULL)
    }

    pub fn reset(&mut self) {
        *self = Self::new(CropEdit::default());
    }

    pub fn rotate(&mut self, clockwise: bool) {
        self.crop.rotate(clockwise);
        self.wanted = self.wanted.and(self.crop.rect);
        self.ratio = self.ratio.map(|r| 1.0 / r);
    }

    pub fn mirror(&mut self) {
        self.crop.mirror();
        self.wanted = self.wanted.and(self.crop.rect);
    }

    pub fn set_angle(&mut self, angle: f32, image: Vec2) {
        self.crop.angle = angle.clamp(-MAX_ANGLE, MAX_ANGLE);
        self.refit(image);
    }

    pub fn apply(&mut self, found: Alignment, image: Vec2) {
        self.crop.angle = found.angle;
        self.crop.vertical = found.vertical;
        self.crop.horizontal = found.horizontal;
        self.refit(image);
    }

    pub fn set_aspect(&mut self, aspect: usize, image: Vec2) {
        self.aspect = aspect;
        let rect = self.rect();
        let size = vec2(rect.width, rect.height) * image;
        self.ratio = ASPECTS[aspect].1.map(|ratio| {
            let ratio = if ratio == 0.0 { image.x / image.y } else { ratio };
            // Portrait stays portrait, except for the ratio of the picture itself.
            let portrait = size.x < size.y && ASPECTS[aspect].1 != Some(0.0);
            if portrait { 1.0 / ratio } else { ratio }
        });
        if let Some(ratio) = self.ratio {
            let width = size.x.min(size.y * ratio);
            let new = CropRect { width: width / image.x, height: width / ratio / image.y, ..rect };
            self.set(fit_crop(new, self.crop.angle, &self.plane(image)));
        }
    }

    fn set(&mut self, rect: CropRect) {
        self.wanted = Some(rect);
        self.crop.rect = Some(rect);
    }

    /// New frame after a movement by `delta` (measured in the frame).
    fn resized(&self, frame: &Frame, view: View, grip: Vec2, delta: Vec2, image: Vec2) -> CropRect {
        let old = Rect::from_center_size(Pos2::ZERO, frame.half * 2.0);
        let mut new = old;
        if grip == Vec2::ZERO {
            new = old.translate(delta);
        } else {
            let min = MIN_SIZE * image.min_elem() * view.scale;
            if grip.x < 0.0 {
                new.min.x = (old.min.x + delta.x).min(old.max.x - min);
            } else if grip.x > 0.0 {
                new.max.x = (old.max.x + delta.x).max(old.min.x + min);
            }
            if grip.y < 0.0 {
                new.min.y = (old.min.y + delta.y).min(old.max.y - min);
            } else if grip.y > 0.0 {
                new.max.y = (old.max.y + delta.y).max(old.min.y + min);
            }
            if let Some(ratio) = self.ratio {
                // At the top or bottom edge the height leads, otherwise the width.
                let width = if grip.x == 0.0 { new.height() * ratio } else { new.width() };
                let size = vec2(width, width / ratio);
                // The opposite corner or edge center stays fixed.
                let anchor = old.center() - grip * old.size() / 2.0;
                new = Rect::from_center_size(anchor + grip * size / 2.0, size);
            }
        }
        let rect = self.rect();
        let moved = turned(new.center().to_vec2(), -self.crop.angle) / view.scale / image;
        let size = new.size() / view.scale / image;
        CropRect { cx: rect.cx + moved.x, cy: rect.cy + moved.y, width: size.x, height: size.y }
    }

    /// As far towards `new` as the picture allows.
    fn move_towards(&mut self, new: CropRect, image: Vec2) {
        let (old, plane) = (self.rect(), self.plane(image));
        let mix = |t: f32| CropRect {
            cx: old.cx + (new.cx - old.cx) * t,
            cy: old.cy + (new.cy - old.cy) * t,
            width: old.width + (new.width - old.width) * t,
            height: old.height + (new.height - old.height) * t,
        };
        let fits = |t: f32| crop_fits(mix(t), self.crop.angle, &plane);
        let mut t = 1.0;
        if !fits(1.0) {
            let (mut low, mut high) = (0.0, 1.0);
            for _ in 0..14 {
                let middle = (low + high) / 2.0;
                if fits(middle) { low = middle } else { high = middle }
            }
            t = low;
        }
        self.set(mix(t));
    }

    /// Rotates around the frame center with the mouse.
    fn turn(&mut self, drag: &mut Drag, frame: &Frame, from: Pos2, to: Pos2, mode: Turning, image: Vec2) {
        let (a, b) = (from - frame.center, to - frame.center);
        if a.length() < 1.0 || b.length() < 1.0 {
            return;
        }
        let mut degrees = (b.angle() - a.angle()).to_degrees();
        degrees = (degrees + 180.0).rem_euclid(360.0) - 180.0;
        // Turning the frame to the right tilts the photo inside it to the left.
        let change = if mode == Turning::Photo { degrees } else { -degrees };
        let rect = self.rect();
        self.set_angle(self.crop.angle + change, image);
        if mode == Turning::Photo {
            // The frame center stays in place on the screen.
            let new = self.rect();
            let center = vec2(rect.cx, rect.cy) * image;
            let offset = turned(center - drag.view.focus, drag.view.turn);
            drag.view.turn = self.crop.angle;
            drag.view.focus = vec2(new.cx, new.cy) * image - turned(offset, -self.crop.angle);
        }
    }

    /// Draws picture and frame and handles the mouse. `image` is the size in pixels.
    pub fn show(
        &mut self,
        ui: &mut Ui,
        area: Rect,
        texture: Option<egui::TextureId>,
        image: Vec2,
        mode: Turning,
    ) {
        if !self.fitted {
            self.refit(image);
        }
        let fitted = |angle: f32| {
            let turn = if mode == Turning::Photo { angle } else { 0.0 };
            View::fit(area.shrink(44.0), image, turn)
        };
        let response = ui.interact(area, ui.scope_id().with("crop"), Sense::click_and_drag());
        let view = self.drag.as_ref().map_or_else(|| fitted(self.crop.angle), |d| d.view);
        let frame = Frame::new(view, self.rect(), self.crop.angle, image);
        if response.drag_started()
            && let Some(origin) = ui.input(|i| i.pointer.press_origin())
        {
            self.drag = Some(Drag { grip: frame.grip(origin), view, last: origin });
        }
        if response.drag_stopped() || !response.dragged() {
            self.drag = None;
        }
        if let (Some(mut drag), Some(to)) = (self.drag.take(), response.interact_pointer_pos()) {
            let (from, delta) = (drag.last, to - drag.last);
            drag.last = to;
            if delta != Vec2::ZERO {
                match drag.grip {
                    Grip::Resize(grip) => {
                        let new = self.resized(&frame, view, grip, turned(delta, -frame.tilt), image);
                        self.move_towards(new, image);
                    }
                    Grip::Turn => self.turn(&mut drag, &frame, from, to, mode, image),
                }
            }
            self.drag = Some(drag);
        }

        let view = self.drag.as_ref().map_or_else(|| fitted(self.crop.angle), |d| d.view);
        let frame = Frame::new(view, self.rect(), self.crop.angle, image);
        let hovered = self.drag.as_ref().map(|d| d.grip).or(response.hover_pos().map(|p| frame.grip(p)));
        response.on_hover_cursor(cursor(hovered, frame.tilt));
        paint(ui, area, texture, image, view, &frame, hovered == Some(Grip::Turn), self.drag.is_some());
    }
}

#[expect(clippy::too_many_arguments, reason = "pure drawing function")]
fn paint(
    ui: &Ui,
    area: Rect,
    texture: Option<egui::TextureId>,
    image: Vec2,
    view: View,
    frame: &Frame,
    turning: bool,
    dragging: bool,
) {
    let painter = ui.painter_at(area);
    if let Some(texture) = texture {
        let mut mesh = Mesh::with_texture(texture);
        for (x, y) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (1.0, 1.0)] {
            let (pos, uv) = (view.to_screen(vec2(x, y) * image), pos2(x, y));
            mesh.vertices.push(egui::epaint::Vertex { pos, uv, color: Color32::WHITE });
        }
        mesh.add_triangle(0, 1, 2);
        mesh.add_triangle(1, 2, 3);
        painter.add(Shape::mesh(mesh));
    }

    // Darken everything outside the frame: a ring of eight triangles.
    let signs = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)];
    let corners = signs.map(|(x, y)| frame.at(x, y));
    let far = (area.size().length() + frame.half.length()) * 2.0;
    let mut mesh = Mesh::default();
    for (i, (x, y)) in signs.into_iter().enumerate() {
        mesh.colored_vertex(corners[i], Color32::from_black_alpha(150));
        let outside = corners[i] + turned(vec2(x, y) * far, frame.tilt);
        mesh.colored_vertex(outside, Color32::from_black_alpha(150));
    }
    for i in 0..4u32 {
        let next = (i + 1) % 4;
        mesh.add_triangle(2 * i, 2 * i + 1, 2 * next);
        mesh.add_triangle(2 * i + 1, 2 * next, 2 * next + 1);
    }
    painter.add(Shape::mesh(mesh));

    // While rotating, a finer grid helps to hit straight lines.
    let parts = if turning && dragging { 9 } else { 3 };
    let thin = Stroke::new(1.0, Color32::from_white_alpha(75));
    for i in 1..parts {
        let t = 2.0 * i as f32 / parts as f32 - 1.0;
        painter.line_segment([frame.at(t, -1.0), frame.at(t, 1.0)], thin);
        painter.line_segment([frame.at(-1.0, t), frame.at(1.0, t)], thin);
    }
    painter.add(Shape::closed_line(corners.to_vec(), Stroke::new(1.0, Color32::WHITE)));
    let thick = Stroke::new(3.0, theme::ACCENT);
    let color = if turning { theme::ACCENT } else { Color32::from_gray(215) };
    for (x, y) in signs {
        let corner = frame.at(x, y);
        let inward = |v: Vec2| corner - turned(v, frame.tilt);
        painter.line_segment([corner, inward(vec2(x * 18.0, 0.0))], thick);
        painter.line_segment([corner, inward(vec2(0.0, y * 18.0))], thick);
        turn_handle(&painter, corner, vec2(x, y), frame.tilt, color);
    }
}

/// Curved double arrow outside a corner.
fn turn_handle(painter: &egui::Painter, corner: Pos2, outward: Vec2, tilt: f32, color: Color32) {
    let middle = turned(outward, tilt).angle();
    let point = |radius: f32, angle: f32| corner + Vec2::angled(middle + angle) * radius;
    let reach = 0.55;
    let arc: Vec<Pos2> = (0..=12).map(|i| point(TURN_DISTANCE, reach * (i as f32 / 6.0 - 1.0))).collect();
    // Dark outline, so that the grip stays visible on bright pictures.
    for (width, color) in [(3.6, Color32::from_black_alpha(120)), (1.6, color)] {
        let stroke = Stroke::new(width, color);
        painter.add(Shape::line(arc.clone(), stroke));
        for side in [-1.0, 1.0] {
            let tip = point(TURN_DISTANCE, side * (reach + 0.1));
            let back = side * (reach - 0.1);
            painter.line_segment([tip, point(TURN_DISTANCE - 3.5, back)], stroke);
            painter.line_segment([tip, point(TURN_DISTANCE + 3.5, back)], stroke);
        }
    }
}

fn cursor(grip: Option<Grip>, tilt: f32) -> CursorIcon {
    let grip = match grip {
        None => return CursorIcon::Default,
        Some(Grip::Turn) => return CursorIcon::Alias,
        Some(Grip::Resize(grip)) if grip == Vec2::ZERO => return CursorIcon::Move,
        Some(Grip::Resize(grip)) => grip,
    };
    // For a tilted frame the closest of the four arrows fits.
    let eighth = (turned(grip, tilt).angle().to_degrees() / 45.0).round() as i32;
    match eighth.rem_euclid(4) {
        0 => CursorIcon::ResizeHorizontal,
        1 => CursorIcon::ResizeNwSe,
        2 => CursorIcon::ResizeVertical,
        _ => CursorIcon::ResizeNeSw,
    }
}

#[cfg(test)]
mod tests {
    use egui_kittest::Harness;

    use super::*;

    const IMAGE: Vec2 = vec2(6000.0, 4000.0);

    fn area() -> Rect {
        Rect::from_min_size(pos2(50.0, 20.0), vec2(1200.0, 700.0))
    }

    fn drag(session: &mut Session, turn: f32, grip: Vec2, delta: Vec2) {
        let view = View::fit(area(), IMAGE, turn);
        let frame = Frame::new(view, session.rect(), session.crop.angle, IMAGE);
        let new = session.resized(&frame, view, grip, delta, IMAGE);
        session.move_towards(new, IMAGE);
    }

    #[test]
    fn dragging_never_leaves_the_image() {
        for (angle, vertical) in [(0.0, 0.0), (8.0, 0.0), (-20.0, 0.0), (3.0, -50.0)] {
            let mut session = Session::new(CropEdit { vertical, ..Default::default() });
            session.set_angle(angle, IMAGE);
            for (x, y, delta) in [
                (1.0, 1.0, vec2(-300.0, -100.0)),
                (0.0, 0.0, vec2(900.0, 400.0)),
                (-1.0, 0.0, vec2(-2000.0, 0.0)),
                (0.0, -1.0, vec2(0.0, 5000.0)),
                (1.0, -1.0, vec2(-5000.0, 5000.0)),
            ] {
                drag(&mut session, angle, vec2(x, y), delta);
                let rect = session.rect();
                assert!(crop_fits(rect, angle, &session.plane(IMAGE)), "{rect:?} at {angle}");
                assert!(rect.width > 0.0 && rect.height > 0.0);
            }
        }
    }

    #[test]
    fn moving_is_the_same_in_both_modes() {
        let start = CropEdit {
            angle: 10.0,
            rect: Some(CropRect { cx: 0.5, cy: 0.5, width: 0.3, height: 0.3 }),
            ..Default::default()
        };
        let moved = |turn: f32| {
            let mut session = Session::new(start);
            let view = View::fit(area(), IMAGE, turn);
            let old = Frame::new(view, session.rect(), 10.0, IMAGE);
            // 60 points to the right on the screen.
            let delta = turned(vec2(60.0, 0.0), -old.tilt);
            let new = session.resized(&old, view, Vec2::ZERO, delta, IMAGE);
            session.move_towards(new, IMAGE);
            Frame::new(view, session.rect(), 10.0, IMAGE).center - old.center
        };
        for turn in [10.0, 0.0] {
            assert!((moved(turn) - vec2(60.0, 0.0)).length() < 0.1, "{:?}", moved(turn));
        }
    }

    #[test]
    fn fixed_aspect_is_kept() {
        let mut session = Session::new(CropEdit::default());
        session.set_aspect(2, IMAGE);
        let ratio = |s: &Session| s.rect().width * IMAGE.x / (s.rect().height * IMAGE.y);
        assert!((ratio(&session) - 1.0).abs() < 1e-3);
        drag(&mut session, 0.0, vec2(1.0, 1.0), vec2(-200.0, -20.0));
        assert!((ratio(&session) - 1.0).abs() < 1e-3);
        assert!(session.rect().width < 0.6);
    }

    #[test]
    fn frame_follows_until_the_user_changes_it() {
        let mut session = Session::new(CropEdit::default());
        session.set_angle(15.0, IMAGE);
        assert!(session.rect().width < 0.9);
        // Fitted automatically: no fixed frame stored.
        assert_eq!(session.result(IMAGE), CropEdit { angle: 15.0, ..Default::default() });
        session.set_angle(0.0, IMAGE);
        assert_eq!(session.result(IMAGE), CropEdit::default());
        drag(&mut session, 0.0, vec2(1.0, 0.0), vec2(-200.0, 0.0));
        assert!(session.result(IMAGE).rect.is_some());
    }

    /// When reopened, the automatic frame immediately fits rotation and perspective.
    #[test]
    fn reopened_frame_is_fitted_at_once() {
        let crop = CropEdit { angle: 1.25, vertical: -36.0, ..Default::default() };
        let mut harness = Harness::builder().with_size(vec2(900.0, 600.0)).build_ui_state(
            |ui, session: &mut Session| {
                let area = ui.max_rect();
                session.show(ui, area, None, IMAGE, Turning::Photo);
            },
            Session::new(crop),
        );
        harness.step();
        let session = harness.state();
        assert!(crop_fits(session.rect(), 1.25, &session.plane(IMAGE)));
        assert_eq!(session.result(IMAGE), crop);
    }

    #[test]
    fn grips_are_where_they_look() {
        let rect = CropRect { cx: 0.5, cy: 0.5, width: 0.5, height: 0.5 };
        for (turn, angle) in [(0.0, 0.0), (0.0, 20.0), (20.0, 20.0)] {
            let frame = Frame::new(View::fit(area(), IMAGE, turn), rect, angle, IMAGE);
            assert_eq!(frame.grip(frame.at(0.0, 0.0)), Grip::Resize(Vec2::ZERO));
            for (x, y) in [(1.0, 1.0), (-1.0, 0.0), (0.0, -1.0)] {
                assert_eq!(frame.grip(frame.at(x, y)), Grip::Resize(vec2(x, y)));
            }
            let outside =
                frame.at(1.0, 1.0) + turned(vec2(1.0, 1.0), frame.tilt).normalized() * TURN_DISTANCE;
            assert_eq!(frame.grip(outside), Grip::Turn);
        }
    }

    /// Dragging the corner grip rotates the photo or the frame, depending on the setting.
    #[test]
    fn corner_handles_rotate() {
        for mode in [Turning::Photo, Turning::Grid] {
            let rect = Some(CropRect { cx: 0.6, cy: 0.5, width: 0.4, height: 0.4 });
            let session = Session::new(CropEdit { rect, ..Default::default() });
            let mut harness =
                Harness::builder().with_step_dt(1.0 / 60.0).with_size(vec2(1000.0, 700.0)).build_ui_state(
                    |ui, session: &mut Session| {
                        let area = ui.max_rect();
                        session.show(ui, area, None, IMAGE, mode);
                    },
                    session,
                );
            harness.step();
            let place = |s: &Session, view: View| Frame::new(view, s.rect(), s.crop.angle, IMAGE);
            let area = Rect::from_min_size(Pos2::ZERO, vec2(1000.0, 700.0));
            let frame = place(harness.state(), View::fit(area.shrink(44.0), IMAGE, 0.0));
            let start = frame.at(1.0, -1.0) + vec2(20.0, -20.0);
            // Clockwise around the frame center.
            let on_circle = |degrees: f32| frame.center + turned(start - frame.center, degrees);
            let mut send = |p: Pos2, pressed: Option<bool>| {
                harness.event(egui::Event::PointerMoved(p));
                if let Some(pressed) = pressed {
                    let button = egui::PointerButton::Primary;
                    let modifiers = Default::default();
                    harness.event(egui::Event::PointerButton { pos: p, button, pressed, modifiers });
                }
                harness.step();
            };
            send(start, Some(true));
            for i in 1..=10 {
                send(on_circle(i as f32), None);
            }
            let session = harness.state();
            let angle = session.crop.angle;
            let wanted = if mode == Turning::Photo { 10.0 } else { -10.0 };
            assert!((angle - wanted).abs() < 0.1, "{angle} instead of {wanted}");
            let now = place(session, session.drag.as_ref().unwrap().view);
            assert!((now.center - frame.center).length() < 2.0, "frame center stays in place");
            let tilt = if mode == Turning::Photo { 0.0 } else { 10.0 };
            assert!((now.tilt - tilt).abs() < 1.0, "{}", now.tilt);
        }
    }
}

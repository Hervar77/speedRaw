//! Tools in the photo: paint and drag masks, repair spots.

use rd_i18n::{mark, tr};
use std::sync::Arc;

use eframe::egui::{
    self, Color32, CursorIcon, Painter, PointerButton, Pos2, Rect, Response, Shape as Drawn, Stroke as Line,
    TextEdit, Ui, Vec2, vec2,
};
use rd_ai::Package;
use rd_core::{
    Combine, Geometry, LocalAdjust, MAX_MASKS, Mask, MaskPart, Motif, Point, Shape, Spot, SpotMode, Stroke,
    distance_to_path,
};

use rd_pipeline::Rgba8Image;

use crate::ai::Model;
use crate::app::{App, Tab, View};
use crate::compare::Compare;
use crate::develop::{Changes, positive};
use crate::panel::{heading, section};
use crate::theme;
use crate::widgets::{Icon, Slider, color_wheel, hue_color, icon_button};
use crate::worker::Command;

/// How close the pointer must be to a handle, in screen points.
const REACH: f32 = 12.0;
/// Distance of the rotation handle from the ellipse.
const TURN: f32 = 26.0;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    Brush,
    Linear,
    Radial,
    Luminance,
    Color,
    Subject,
    Background,
    Sky,
    Object,
}

const KINDS: [(Kind, &str, &str); 5] = [
    (Kind::Brush, mark("Brush"), mark("Paint in the photo")),
    (
        Kind::Linear,
        mark("Linear gradient"),
        mark("Drag in the photo: full effect at the start, none at the end"),
    ),
    (Kind::Radial, mark("Radial gradient"), mark("Drag in the photo from the center outward")),
    (Kind::Luminance, mark("Luminance range"), mark("Selects bright or dark areas")),
    (Kind::Color, mark("Color range"), mark("Then click the color in the photo")),
];

/// Found by models, see `smart.rs`.
const SMART: [(Kind, &str, &str); 4] = [
    (Kind::Subject, mark("Subject"), mark("Finds what stands out, such as people, animals or vehicles")),
    (Kind::Background, mark("Background"), mark("Everything except the subject")),
    (Kind::Sky, mark("Sky"), mark("Finds the sky")),
    (Kind::Object, mark("Object"), mark("Then click an object in the photo")),
];

fn kind(shape: &Shape) -> Kind {
    match shape {
        Shape::Brush { .. } => Kind::Brush,
        Shape::Linear { .. } => Kind::Linear,
        Shape::Radial { .. } => Kind::Radial,
        Shape::Luminance { .. } => Kind::Luminance,
        Shape::Color { .. } => Kind::Color,
        Shape::Picture { of: Motif::Subject, .. } => Kind::Subject,
        Shape::Picture { of: Motif::Sky, .. } => Kind::Sky,
        Shape::Picture { of: Motif::Object, .. } => Kind::Object,
    }
}

fn kind_name(kind: Kind) -> &'static str {
    KINDS.iter().chain(&SMART).find(|k| k.0 == kind).map_or("", |k| tr(k.1))
}

/// Shape that is about to be created in the photo.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Placing {
    pub kind: Kind,
    /// `None`: a new mask, otherwise another part of the selected one.
    pub combine: Option<Combine>,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Grab {
    Paint,
    /// Drags out a new shape starting at this point.
    Create(Point),
    From,
    To,
    Whole(Point),
    Axis(usize),
    Turn,
    DrawSpot,
    SpotPlace(Point),
    SpotSource(Point),
}

pub struct Tools {
    pub mask: Option<usize>,
    pub part: usize,
    /// Show the selected mask in red.
    pub overlay: bool,
    pub placing: Option<Placing>,
    grab: Option<Grab>,
    /// Size of the next stroke, as a fraction of the long edge.
    pub radius: f32,
    feather: f32,
    flow: f32,
    erase: bool,
    pub spot: Option<usize>,
    /// Settings for the next repair.
    pub heal: Spot,
    drawing: Vec<Point>,
    /// The size of a repair is being changed.
    resized: bool,
    /// Overlay computed last.
    last_shown: Option<usize>,
    /// Picture of every mask for the list.
    pub previews: Vec<egui::TextureHandle>,
}

impl Default for Tools {
    fn default() -> Self {
        Self {
            mask: None,
            part: 0,
            overlay: true,
            placing: None,
            grab: None,
            radius: 0.04,
            feather: 60.0,
            flow: 100.0,
            erase: false,
            spot: None,
            heal: Spot {
                mode: SpotMode::Heal,
                points: Vec::new(),
                radius: 0.012,
                feather: 40.0,
                opacity: 100.0,
                offset: [0.0; 2],
                fill: None,
            },
            drawing: Vec::new(),
            resized: false,
            last_shown: None,
            previews: Vec::new(),
        }
    }
}

impl Tools {
    /// For another photo: forget the selection, keep the brush sizes.
    pub fn forget_photo(&mut self) {
        (self.mask, self.part, self.spot) = (None, 0, None);
        (self.placing, self.grab) = (None, None);
        self.drawing.clear();
        self.previews.clear();
    }

    pub fn set_previews(&mut self, ctx: &egui::Context, images: &[Rgba8Image]) {
        self.previews.truncate(images.len());
        for (i, image) in images.iter().enumerate() {
            let size = [image.width as usize, image.height as usize];
            let image = egui::ColorImage::from_rgba_unmultiplied(size, &image.data);
            match self.previews.get_mut(i) {
                Some(texture) => texture.set(image, egui::TextureOptions::LINEAR),
                None => self.previews.push(ctx.load_texture("mask", image, egui::TextureOptions::LINEAR)),
            }
        }
    }

    pub fn cursor(&self) -> CursorIcon {
        if self.placing.is_some() { CursorIcon::Crosshair } else { CursorIcon::Default }
    }
}

/// Translates between screen and photo.
struct Map {
    geometry: Arc<Geometry>,
    rect: Rect,
    /// Repairs refer to the photo before lens correction.
    sensor: bool,
}

impl Map {
    fn photo(&self, p: Pos2) -> Point {
        let uv = ((p - self.rect.min) / self.rect.size()).into();
        if self.sensor { self.geometry.to_sensor(uv) } else { self.geometry.to_photo(uv) }
    }

    fn screen(&self, p: Point) -> Option<Pos2> {
        let uv = if self.sensor { self.geometry.from_sensor(p) } else { self.geometry.from_photo(p) }?;
        Some(self.rect.min + Vec2::from(uv) * self.rect.size())
    }

    fn near(&self, p: Point, pointer: Pos2) -> bool {
        self.screen(p).is_some_and(|q| q.distance(pointer) < REACH)
    }

    /// Outline of an ellipse on the screen, follows the perspective too.
    fn ellipse(&self, center: Point, radius: [f32; 2], angle: f32) -> Vec<Pos2> {
        (0..48)
            .filter_map(|i| {
                let (sin, cos) = (i as f32 / 48.0 * std::f32::consts::TAU).sin_cos();
                self.screen(on_ellipse(center, radius, angle, [cos, sin]))
            })
            .collect()
    }

    /// Rotation handle next to the first axis of an ellipse.
    fn turn_handle(&self, center: Point, radius: [f32; 2], angle: f32) -> Option<Pos2> {
        let (middle, end) =
            (self.screen(center)?, self.screen(on_ellipse(center, radius, angle, [1.0, 0.0]))?);
        Some(end + (end - middle).normalized() * TURN)
    }
}

fn on_ellipse(center: Point, radius: [f32; 2], angle: f32, at: Point) -> Point {
    let (sin, cos) = angle.to_radians().sin_cos();
    let (x, y) = (at[0] * radius[0], at[1] * radius[1]);
    [center[0] + x * cos - y * sin, center[1] + x * sin + y * cos]
}

fn plus(a: Point, b: Point) -> Point {
    [a[0] + b[0], a[1] + b[1]]
}

fn minus(a: Point, b: Point) -> Point {
    [a[0] - b[0], a[1] - b[1]]
}

fn length(a: Point) -> f32 {
    a[0].hypot(a[1])
}

/// Five digits are enough for a tenth of a pixel and keep the sidecars small.
fn rounded(p: Point) -> Point {
    p.map(|v| (v * 1e5).round() / 1e5)
}

/// Starts a stroke or extends it once the pointer has moved far enough.
fn extend(points: &mut Vec<Point>, p: Point, radius: f32) -> bool {
    if points.last().is_some_and(|last| length(minus(*last, p)) < radius * 0.12) {
        return false;
    }
    points.push(rounded(p));
    true
}

/// Visible anchor of a mask for clicking.
fn anchor(mask: &Mask) -> Option<Point> {
    mask.parts.iter().find_map(|part| match &part.shape {
        Shape::Brush { strokes } => strokes.first()?.points.first().copied(),
        Shape::Linear { from, to } => Some([0, 1].map(|i| (from[i] + to[i]) / 2.0)),
        Shape::Radial { center, .. } => Some(*center),
        _ => None,
    })
}

impl App {
    /// Mask that should be visible in color.
    pub fn shown_mask(&self) -> Option<usize> {
        let visible = self.view == View::Photo && self.panel_open && self.tab == Tab::Masks;
        self.tools.mask.filter(|i| visible && self.tools.overlay && *i < self.edit.masks.len())
    }

    /// Computes again when the overlay appears or disappears.
    pub fn update_overlay(&mut self) {
        let shown = self.shown_mask();
        if shown != self.tools.last_shown {
            self.tools.last_shown = shown;
            if self.crop.is_none() {
                self.render(false);
            }
        }
    }

    fn current_shape(&mut self) -> Option<&mut Shape> {
        let mask = self.edit.masks.get_mut(self.tools.mask?)?;
        Some(&mut mask.parts.get_mut(self.tools.part)?.shape)
    }

    fn is_brush(&self) -> bool {
        let mask = self.tools.mask.and_then(|i| self.edit.masks.get(i));
        let part = mask.and_then(|m| m.parts.get(self.tools.part));
        self.tools.placing.is_none() && part.is_some_and(|p| matches!(p.shape, Shape::Brush { .. }))
    }

    /// Starts a new mask or another part.
    pub fn place(&mut self, placing: Placing) {
        let shape = match placing.kind {
            Kind::Brush => Shape::Brush { strokes: Vec::new() },
            Kind::Luminance => Shape::Luminance { low: 60.0, high: 100.0, feather: 20.0 },
            // These shapes are created with the mouse.
            Kind::Linear | Kind::Radial | Kind::Color => {
                self.tools.placing = Some(placing);
                return;
            }
            Kind::Subject | Kind::Background | Kind::Sky | Kind::Object => return self.start_smart(placing),
        };
        self.add_shape(shape, placing.combine);
        self.edited(true);
    }

    fn add_shape(&mut self, shape: Shape, combine: Option<Combine>) {
        let kind = kind(&shape);
        self.add_named_shape(shape, kind, combine);
    }

    /// The background is the subject the other way round.
    pub fn add_named_shape(&mut self, shape: Shape, kind: Kind, combine: Option<Combine>) {
        self.tools.placing = None;
        self.tools.erase = false;
        let name = kind_name(kind);
        let inverted = kind == Kind::Background;
        let part = MaskPart { combine: combine.unwrap_or_default(), inverted, shape };
        let existing = self.tools.mask.filter(|_| combine.is_some());
        if let Some(mask) = existing.and_then(|i| self.edit.masks.get_mut(i)) {
            mask.parts.push(part);
            self.tools.part = mask.parts.len() - 1;
        } else if self.edit.masks.len() < MAX_MASKS {
            let used = |n: &usize| self.edit.masks.iter().any(|m| m.name == format!("{name} {n}"));
            let number = (1..).find(|n| !used(n)).unwrap_or(1);
            let mask = Mask { name: format!("{name} {number}"), parts: vec![part], ..Default::default() };
            self.edit.masks.push(mask);
            (self.tools.mask, self.tools.part) = (Some(self.edit.masks.len() - 1), 0);
            self.tools.overlay = true;
        }
    }

    /// Answer to a click with the color range.
    pub fn picked_color(&mut self, sample: [f32; 2]) {
        if let Some(placing) = self.tools.placing.filter(|p| p.kind == Kind::Color) {
            self.add_shape(Shape::Color { sample, range: 35.0 }, placing.combine);
            self.edited(true);
        }
    }

    /// A repair with the source that was found.
    pub fn placed_spot(&mut self, spot: Spot) {
        self.edit.spots.push(spot);
        self.tools.spot = Some(self.edit.spots.len() - 1);
        self.edited(true);
    }

    fn remove_mask(&mut self, index: usize) {
        self.edit.masks.remove(index);
        if index < self.tools.previews.len() {
            drop(self.tools.previews.remove(index));
        }
        // The selection stays with its mask even if one before it disappears.
        self.tools.mask = match self.tools.mask {
            Some(m) if m == index => None,
            Some(m) if m > index => Some(m - 1),
            other => other,
        };
        if self.tools.mask.is_none() {
            self.tools.part = 0;
        }
    }

    /// Delete key.
    pub fn delete_selected(&mut self) {
        match self.tab {
            Tab::Masks => {
                if let Some(i) = self.tools.mask.filter(|i| *i < self.edit.masks.len()) {
                    self.remove_mask(i);
                    self.edited(true);
                }
            }
            Tab::Heal => {
                if let Some(i) = self.tools.spot.take().filter(|i| *i < self.edit.spots.len()) {
                    self.edit.spots.remove(i);
                    self.edited(true);
                }
            }
            _ => {}
        }
    }

    /// Esc: first whatever was started, then the selection. `false` if there was nothing to cancel.
    pub fn cancel_tool(&mut self) -> bool {
        let tools = &mut self.tools;
        match self.tab {
            _ if !self.panel_open => false,
            Tab::Masks => tools.placing.take().is_some() || tools.mask.take().is_some(),
            Tab::Heal => tools.spot.take().is_some(),
            _ => false,
        }
    }

    fn map(&self, rect: Rect) -> Option<Map> {
        let ready = self.panel_open && self.locked().is_none() && self.compare == Compare::Off;
        let geometry = self.photo.as_ref()?.geometry.clone().filter(|_| ready)?;
        match self.tab {
            Tab::Masks => Some(Map { geometry, rect, sensor: false }),
            Tab::Heal => Some(Map { geometry, rect, sensor: true }),
            _ => None,
        }
    }

    /// Handles the mouse in the photo. `true` if clicks and drags belong to the tool.
    pub fn tool_input(&mut self, ui: &Ui, response: &Response, rect: Rect) -> bool {
        let Some(map) = self.map(rect) else {
            self.tools.grab = None;
            return false;
        };
        let (pressed, down, erase, resize) = ui.input(|i| {
            let wheel = i.smooth_scroll_delta();
            let resize = if i.modifiers.shift { wheel.x + wheel.y } else { 0.0 };
            (
                i.pointer.button_pressed(PointerButton::Primary),
                i.pointer.primary_down(),
                i.modifiers.alt,
                resize,
            )
        });
        let over = response.contains_pointer();
        if resize != 0.0 && over {
            let factor = (resize / 250.0).exp();
            if map.sensor && self.tools.grab.is_none() {
                // This is for the next spot. The selected one keeps its size, and would impose it here.
                self.tools.spot = None;
            }
            let size = if map.sensor { &mut self.tools.heal.radius } else { &mut self.tools.radius };
            *size = (*size * factor).clamp(0.002, 0.3);
        }
        let pointer = ui.input(|i| i.pointer.interact_pos().or(i.pointer.latest_pos()));
        let Some(pointer) = pointer else { return self.tools.grab.is_some() };
        let p = map.photo(pointer);

        if pressed && over && response.is_pointer_button_down_on() && self.tools.grab.is_none() {
            self.begin(&map, pointer, p, erase);
            if self.tools.grab.is_some() {
                return true;
            }
        }
        if let Some(grab) = self.tools.grab {
            let changed = self.drag(&map, grab, pointer, p);
            if !down {
                self.tools.grab = None;
                self.finish(grab, p);
            } else if changed {
                self.edited(false);
            }
            return true;
        }
        let free = self.tab == Tab::Heal
            || self.tools.placing.is_some()
            || self.is_brush()
            || self.extends_object()
            // Releasing the button after the click must not zoom.
            || self.smart.seeks_object();
        free && (over || down)
    }

    fn begin(&mut self, map: &Map, pointer: Pos2, p: Point, erase: bool) {
        if map.sensor {
            return self.begin_spot(map, pointer, p);
        }
        if let Some(placing) = self.tools.placing {
            if placing.kind == Kind::Object {
                return self.object_click(p, true, placing.combine);
            }
            if placing.kind == Kind::Color {
                let [x, y] = ((pointer - map.rect.min) / map.rect.size()).into();
                if (0.0..1.0).contains(&x) && (0.0..1.0).contains(&y) {
                    self.worker.send(Command::PickColor { x, y });
                }
                return;
            }
            let shape = match placing.kind {
                Kind::Linear => Shape::Linear { from: rounded(p), to: rounded(p) },
                _ => Shape::Radial { center: rounded(p), radius: [1e-4; 2], angle: 0.0, feather: 50.0 },
            };
            self.add_shape(shape, placing.combine);
            self.tools.grab = Some(Grab::Create(p));
            return;
        }
        if self.extends_object() {
            return self.object_click(p, !erase, None);
        }
        if self.smart.seeks_object() {
            return;
        }
        let tools = &self.tools;
        let (radius, feather, flow) = (tools.radius, tools.feather, tools.flow);
        let erase = erase != tools.erase;
        let grab = match self.current_shape() {
            Some(Shape::Brush { strokes }) => {
                strokes.push(Stroke { erase, radius, feather, flow, points: vec![rounded(p)] });
                Some(Grab::Paint)
            }
            Some(Shape::Linear { from, to }) => {
                let middle = [0, 1].map(|i| (from[i] + to[i]) / 2.0);
                [(*from, Grab::From), (*to, Grab::To), (middle, Grab::Whole(p))]
                    .into_iter()
                    .find(|(at, _)| map.near(*at, pointer))
                    .map(|g| g.1)
            }
            Some(Shape::Radial { center, radius, angle, .. }) => {
                let (center, radius, angle) = (*center, *radius, *angle);
                let axis = |x, y| on_ellipse(center, radius, angle, [x, y]);
                let turn = map.turn_handle(center, radius, angle);
                if turn.is_some_and(|t| t.distance(pointer) < REACH) {
                    Some(Grab::Turn)
                } else {
                    [
                        (axis(1.0, 0.0), Grab::Axis(0)),
                        (axis(-1.0, 0.0), Grab::Axis(0)),
                        (axis(0.0, 1.0), Grab::Axis(1)),
                        (axis(0.0, -1.0), Grab::Axis(1)),
                        (center, Grab::Whole(p)),
                    ]
                    .into_iter()
                    .find(|(at, _)| map.near(*at, pointer))
                    .map(|g| g.1)
                }
            }
            _ => None,
        };
        self.tools.grab = grab;
        if grab == Some(Grab::Paint) {
            self.edited(false);
        } else if grab.is_none() {
            // A click on the pin of another mask selects it.
            let hit = |m: &Mask| anchor(m).is_some_and(|a| map.near(a, pointer));
            if let Some(i) = self.edit.masks.iter().position(hit) {
                (self.tools.mask, self.tools.part) = (Some(i), 0);
            }
        }
    }

    fn begin_spot(&mut self, map: &Map, pointer: Pos2, p: Point) {
        let chosen = self.tools.spot.and_then(|i| self.edit.spots.get(i));
        // What was imagined has no source.
        if let Some(spot) = chosen.filter(|s| s.mode != SpotMode::Remove) {
            let source: Vec<Point> = spot.points.iter().map(|q| plus(*q, spot.offset)).collect();
            let reach = |path: &[Point]| distance_to_path(path, p) < spot.radius;
            let close = |path: &[Point]| path.iter().any(|q| map.near(*q, pointer));
            if reach(&source) || close(&source) {
                self.tools.grab = Some(Grab::SpotSource(p));
                return;
            }
        }
        // Removing leaves repairs alone and the other way round, one may lie on top of the other.
        let removes = self.tools.heal.mode == SpotMode::Remove;
        let hit = |s: &Spot| {
            (s.mode == SpotMode::Remove) == removes
                && (distance_to_path(&s.points, p) < s.radius
                    || s.points.iter().any(|q| map.near(*q, pointer)))
        };
        if let Some(i) = self.edit.spots.iter().rposition(hit) {
            self.tools.spot = Some(i);
            self.tools.grab = Some(Grab::SpotPlace(p));
        } else {
            self.tools.spot = None;
            self.tools.drawing = vec![rounded(p)];
            self.tools.grab = Some(Grab::DrawSpot);
        }
    }

    /// Movement with the button held. `true` if the edit changed.
    fn drag(&mut self, map: &Map, grab: Grab, pointer: Pos2, p: Point) -> bool {
        if grab == Grab::DrawSpot {
            let radius = self.tools.heal.radius;
            extend(&mut self.tools.drawing, p, radius);
            return false;
        }
        if let Grab::SpotPlace(last) | Grab::SpotSource(last) = grab {
            let step = minus(p, last);
            let Some(spot) = self.tools.spot.and_then(|i| self.edit.spots.get_mut(i)) else { return false };
            if length(step) == 0.0 {
                return false;
            }
            if matches!(grab, Grab::SpotSource(_)) {
                spot.offset = plus(spot.offset, step);
                self.tools.grab = Some(Grab::SpotSource(p));
            } else {
                spot.points.iter_mut().for_each(|q| *q = plus(*q, step));
                self.tools.grab = Some(Grab::SpotPlace(p));
            }
            return true;
        }
        let Some(shape) = self.current_shape() else { return false };
        let before = shape.clone();
        match (shape, grab) {
            (Shape::Brush { strokes }, Grab::Paint) => {
                return strokes.last_mut().is_some_and(|s| extend(&mut s.points, p, s.radius));
            }
            (Shape::Linear { to, .. }, Grab::Create(_) | Grab::To) => *to = rounded(p),
            (Shape::Linear { from, .. }, Grab::From) => *from = rounded(p),
            (Shape::Linear { from, to }, Grab::Whole(last)) => {
                let step = minus(p, last);
                (*from, *to) = (plus(*from, step), plus(*to, step));
                self.tools.grab = Some(Grab::Whole(p));
                return length(step) > 0.0;
            }
            (Shape::Radial { center, radius, .. }, Grab::Create(_)) => {
                *radius = minus(p, *center).map(|v| v.abs().max(0.005));
            }
            (Shape::Radial { center, .. }, Grab::Whole(last)) => {
                *center = plus(*center, minus(p, last));
                self.tools.grab = Some(Grab::Whole(p));
                return p != last;
            }
            (Shape::Radial { center, radius, angle, .. }, Grab::Axis(axis)) => {
                let (sin, cos) = angle.to_radians().sin_cos();
                let d = minus(p, *center);
                let along = if axis == 0 { d[0] * cos + d[1] * sin } else { d[1] * cos - d[0] * sin };
                radius[axis] = along.abs().max(0.005);
            }
            (Shape::Radial { center, angle, .. }, Grab::Turn) => {
                let d = minus(p, *center);
                if map.screen(*center).is_some_and(|c| c.distance(pointer) > 4.0) {
                    *angle = d[1].atan2(d[0]).to_degrees().round();
                }
            }
            _ => {}
        }
        self.current_shape().is_some_and(|s| *s != before)
    }

    /// Mouse button released.
    fn finish(&mut self, grab: Grab, p: Point) {
        match grab {
            Grab::DrawSpot => {
                let points = std::mem::take(&mut self.tools.drawing);
                let spot = Spot { points, ..self.tools.heal.clone() };
                match spot.mode {
                    SpotMode::Remove => self.remove_spot(spot, None),
                    _ => self.worker.send(Command::PlaceSpot(spot)),
                }
                return;
            }
            Grab::Create(start) if length(minus(p, start)) < 0.01 => {
                // Only clicked: choose a useful size.
                match self.current_shape() {
                    Some(Shape::Linear { to, .. }) => to[1] += 0.2,
                    Some(Shape::Radial { radius, .. }) => *radius = [0.15, 0.15],
                    _ => {}
                }
            }
            Grab::SpotPlace(_) | Grab::SpotSource(_) => {
                if let Some(spot) = self.tools.spot.and_then(|i| self.edit.spots.get_mut(i)) {
                    spot.offset = rounded(spot.offset);
                    spot.points.iter_mut().for_each(|p| *p = rounded(*p));
                    self.edited(true);
                    self.renew_spot();
                    return;
                }
            }
            _ => {}
        }
        self.edited(true);
    }

    /// Handles, outlines and brush on top of the photo.
    pub fn tool_paint(&self, painter: &Painter, response: &Response, rect: Rect) {
        let Some(map) = self.map(rect) else { return };
        let hover = response.hover_pos().filter(|_| self.tools.grab != Some(Grab::Turn));
        let thin = |color| Line::new(1.4, color);
        let outline = |points: Vec<Pos2>, color: Color32| {
            if points.len() > 2 {
                painter
                    .add(Drawn::closed_line(points.clone(), Line::new(3.0, Color32::from_black_alpha(110))));
                painter.add(Drawn::closed_line(points, thin(color)));
            }
        };
        let handle = |at: Option<Pos2>, filled: bool| {
            let Some(at) = at else { return };
            let fill = if filled { theme::ACCENT } else { Color32::WHITE };
            painter.circle(at, 5.0, fill, Line::new(1.5, Color32::from_black_alpha(190)));
        };
        if map.sensor {
            return self.paint_spots(painter, &map, hover, &outline);
        }

        for (i, mask) in self.edit.masks.iter().enumerate() {
            if self.tools.mask != Some(i)
                && let Some(at) = anchor(mask).and_then(|a| map.screen(a))
            {
                painter.circle(at, 5.5, Color32::from_gray(90), Line::new(1.8, Color32::WHITE));
            }
        }
        self.paint_object(painter, |p| map.screen(p));
        let mask = self.tools.mask.and_then(|i| self.edit.masks.get(i));
        match mask.and_then(|m| m.parts.get(self.tools.part)).map(|p| &p.shape) {
            Some(Shape::Linear { from, to }) => {
                let along = minus(*to, *from);
                let across = [-along[1], along[0]];
                let size = length(across).max(1e-6);
                for t in [0.0, 0.5, 1.0] {
                    let at = plus(*from, along.map(|v| v * t));
                    let end = |side: f32| map.screen(plus(at, across.map(|v| v / size * side)));
                    if let (Some(a), Some(b)) = (end(-1.5), end(1.5)) {
                        painter.line_segment([a, b], Line::new(3.0, Color32::from_black_alpha(90)));
                        painter.line_segment([a, b], thin(Color32::from_white_alpha(190)));
                    }
                    handle(map.screen(at), t == 0.5);
                }
            }
            Some(Shape::Radial { center, radius, angle, feather }) => {
                outline(map.ellipse(*center, *radius, *angle), Color32::WHITE);
                let inner = radius.map(|r| r * (1.0 - feather / 100.0));
                if *feather < 95.0 {
                    outline(map.ellipse(*center, inner, *angle), Color32::from_white_alpha(110));
                }
                for at in [[1.0, 0.0], [-1.0, 0.0], [0.0, 1.0], [0.0, -1.0]] {
                    handle(map.screen(on_ellipse(*center, *radius, *angle, at)), false);
                }
                handle(map.screen(*center), true);
                if let Some(turn) = map.turn_handle(*center, *radius, *angle) {
                    painter.circle(turn, 5.0, theme::PANEL, Line::new(1.8, theme::ACCENT));
                }
            }
            _ => {}
        }
        if let Some(pointer) = hover.filter(|_| self.is_brush()) {
            let (p, r) = (map.photo(pointer), self.tools.radius);
            outline(map.ellipse(p, [r; 2], 0.0), Color32::WHITE);
            let inner = r * (1.0 - self.tools.feather / 100.0);
            if inner > r * 0.05 {
                outline(map.ellipse(p, [inner; 2], 0.0), Color32::from_white_alpha(110));
            }
        }
    }

    fn paint_spots(
        &self,
        painter: &Painter,
        map: &Map,
        hover: Option<Pos2>,
        outline: &dyn Fn(Vec<Pos2>, Color32),
    ) {
        let path = |points: &[Point], offset: Point, radius: f32, color: Color32| {
            let screen: Vec<Pos2> = points.iter().filter_map(|p| map.screen(plus(*p, offset))).collect();
            if screen.len() > 1 {
                painter.add(Drawn::line(screen, Line::new(1.4, color)));
            }
            let ends = [points.first(), points.last().filter(|_| points.len() > 1)];
            for end in ends.into_iter().flatten() {
                outline(map.ellipse(plus(*end, offset), [radius; 2], 0.0), color);
            }
        };
        for (i, spot) in self.edit.spots.iter().enumerate() {
            let chosen = self.tools.spot == Some(i);
            let same = (spot.mode == SpotMode::Remove) == (self.tools.heal.mode == SpotMode::Remove);
            let color = match (chosen, same) {
                (true, _) => Color32::WHITE,
                (_, true) => Color32::from_white_alpha(130),
                _ => Color32::from_white_alpha(45),
            };
            path(&spot.points, [0.0; 2], spot.radius, color);
            if chosen && spot.mode != SpotMode::Remove {
                path(&spot.points, spot.offset, spot.radius, theme::ACCENT);
                let ends = spot.points.first().map(|p| [map.screen(plus(*p, spot.offset)), map.screen(*p)]);
                if let Some([Some(a), Some(b)]) = ends {
                    painter.add(Drawn::dashed_line(&[a, b], Line::new(1.2, theme::ACCENT), 5.0, 4.0));
                }
            }
        }
        if !self.tools.drawing.is_empty() {
            path(&self.tools.drawing, [0.0; 2], self.tools.heal.radius, Color32::WHITE);
        } else if let Some(pointer) = hover.filter(|_| self.tools.grab.is_none()) {
            outline(map.ellipse(map.photo(pointer), [self.tools.heal.radius; 2], 0.0), Color32::WHITE);
        }
    }

    // --- Panel

    fn tools_ready(&self) -> bool {
        self.locked().is_none()
            && self.photo.as_ref().is_some_and(|p| p.geometry.is_some() && p.error.is_none())
    }

    pub fn mask_panel(&mut self, ui: &mut Ui) {
        heading(ui, tr("New mask"));
        ui.add_enabled_ui(self.tools_ready(), |ui| {
            let room = self.edit.masks.len() < MAX_MASKS;
            ui.horizontal_wrapped(|ui| {
                for (kind, name, hint) in KINDS.map(|(k, n, h)| (k, tr(n), tr(h))) {
                    let placing = Placing { kind, combine: None };
                    let button = egui::Button::selectable(self.tools.placing == Some(placing), name);
                    let button = button.fill(theme::RAISED);
                    if ui.add_enabled(room, button).on_hover_text(hint).clicked() {
                        self.tools.mask = None;
                        self.place(placing);
                    }
                }
            });
            self.smart_buttons(ui, room);
            if let Some(placing) = self.tools.placing {
                let hint = KINDS.iter().chain(&SMART).find(|k| k.0 == placing.kind).map_or("", |k| tr(k.2));
                ui.add_space(4.0);
                ui.colored_label(theme::ACCENT, tr!("{hint}. Esc cancels.", hint));
            }
            let mut changes = Changes::default();
            self.mask_list(ui, &mut changes);
            let adjusted = self.mask_settings(ui, &mut changes);
            if changes.changed || changes.finished {
                if adjusted {
                    // Whoever moves the sliders wants to see the effect, not the mask.
                    self.tools.overlay = false;
                }
                self.edited(!changes.dragging);
            }
            ui.add_space(16.0);
        });
    }

    fn smart_buttons(&mut self, ui: &mut Ui, room: bool) {
        match self.smart_masks() {
            // Not part of this version.
            Model::Unavailable => return,
            Model::Ready => {}
            Model::Missing | Model::Loading(_) => {
                ui.add_space(6.0);
                ui.add(egui::Label::new(egui::RichText::new(tr("Subject, sky and objects can be found automatically. Everything is computed on this computer.")).color(theme::TEXT_DIM)).wrap());
                self.package_settings(ui, Package::Masks);
                return;
            }
        }
        ui.add_space(4.0);
        ui.weak(tr("Find automatically"));
        ui.horizontal_wrapped(|ui| {
            for (kind, name, hint) in SMART.map(|(k, n, h)| (k, tr(n), tr(h))) {
                let placing = Placing { kind, combine: None };
                let button = egui::Button::selectable(self.tools.placing == Some(placing), name);
                let button = button.fill(theme::RAISED);
                if ui.add_enabled(room && !self.smart.is_busy(), button).on_hover_text(hint).clicked() {
                    self.tools.mask = None;
                    self.place(placing);
                }
            }
        });
        self.smart_state(ui);
    }

    fn mask_list(&mut self, ui: &mut Ui, changes: &mut Changes) {
        if self.edit.masks.is_empty() {
            ui.add_space(6.0);
            ui.weak(tr("A mask limits sliders to a part of the photo."));
            return;
        }
        heading(ui, tr("Masks"));
        let (mut remove, mut copy, mut remove_part) = (None, None, None);
        for i in 0..self.edit.masks.len() {
            let selected = self.tools.mask == Some(i);
            let mask = &mut self.edit.masks[i];
            let row = layer_row(ui, i, mask, self.tools.previews.get(i), selected);
            if row.toggled {
                mask.enabled = !mask.enabled;
                changes.click(true);
            }
            if row.removed {
                remove = Some(i);
            }
            if row.body.clicked() {
                self.tools.mask = (!selected).then_some(i);
                (self.tools.part, self.tools.placing) = (0, None);
            }
            row.body.context_menu(|ui| {
                if ui.button(tr("Duplicate")).clicked() {
                    copy = Some(i);
                }
                if ui.button(tr("Delete")).clicked() {
                    remove = Some(i);
                }
            });
            if selected && mask.parts.len() > 1 {
                for (k, part) in mask.parts.iter().enumerate() {
                    let sign = match part.combine {
                        Combine::Subtract if k > 0 => "−",
                        Combine::Intersect if k > 0 => "&",
                        _ => "+",
                    };
                    let text = format!("{sign}  {}", kind_name(kind(&part.shape)));
                    ui.horizontal(|ui| {
                        ui.add_space(38.0);
                        let size = vec2(ui.available_width() - 44.0, 26.0);
                        let chosen = self.tools.part == k;
                        let button = egui::Button::selectable(chosen, text).min_size(size);
                        if ui.add(button).clicked() {
                            self.tools.part = k;
                        }
                        if ui.small_button("×").on_hover_text(tr("Remove part")).clicked() {
                            remove_part = Some((i, k));
                        }
                    });
                }
            }
        }
        if let Some((i, k)) = remove_part {
            self.edit.masks[i].parts.remove(k);
            self.tools.part = self.tools.part.min(self.edit.masks[i].parts.len() - 1);
            changes.click(true);
        }
        if let Some(i) = copy.filter(|_| self.edit.masks.len() < MAX_MASKS) {
            let mut mask = self.edit.masks[i].clone();
            mask.name = tr!("{} copy", mask.name);
            self.edit.masks.insert(i + 1, mask);
            (self.tools.mask, self.tools.part) = (Some(i + 1), 0);
            changes.click(true);
        }
        if let Some(i) = remove {
            self.remove_mask(i);
            changes.click(true);
        }
        ui.add_space(4.0);
        ui.checkbox(&mut self.tools.overlay, tr("Show mask in red (O)"));
    }

    /// Parts and sliders of the selected mask. `true` if a slider affecting the picture was moved.
    fn mask_settings(&mut self, ui: &mut Ui, changes: &mut Changes) -> bool {
        let smart = self.smart_masks() == Model::Ready && !self.smart.is_busy();
        let Some(mask) = self.tools.mask.and_then(|i| self.edit.masks.get_mut(i)) else { return false };
        ui.separator();
        ui.horizontal(|ui| {
            let field = ui.add(TextEdit::singleline(&mut mask.name).desired_width(140.0));
            self.manage.typing |= field.has_focus();
            changes.changed |= field.changed();
            changes.finished |= field.lost_focus();
            changes.click(ui.checkbox(&mut mask.inverted, tr("Invert")).changed());
        });

        let several = mask.parts.len() > 1;
        let mut wanted = None;
        ui.horizontal(|ui| {
            ui.spacing_mut().button_padding = vec2(8.0, 4.0);
            for (combine, name, hint) in [
                (Combine::Add, tr("Add"), tr("Add an area to the mask")),
                (Combine::Subtract, tr("Subtract"), tr("Take an area out of the mask")),
                (Combine::Intersect, tr("Intersect"), tr("Keep only what is in both")),
            ] {
                let menu = ui.menu_button(name, |ui| {
                    for (kind, name, _) in KINDS.iter().chain(SMART.iter().filter(|_| smart)) {
                        if ui.button(tr(name)).clicked() {
                            wanted = Some(Placing { kind: *kind, combine: Some(combine) });
                            ui.close();
                        }
                    }
                });
                menu.response.on_hover_text(hint);
            }
        });
        if let Some(placing) = wanted {
            self.tools.overlay = true;
            self.place(placing);
            return false;
        }

        let tools = &mut self.tools;
        let Some(mask) = tools.mask.and_then(|i| self.edit.masks.get_mut(i)) else { return false };
        if let Some(part) = mask.parts.get_mut(tools.part) {
            ui.add_space(4.0);
            changes.click(several && ui.checkbox(&mut part.inverted, tr("Invert this part")).changed());
            match &mut part.shape {
                Shape::Brush { .. } => {
                    ui.horizontal(|ui| {
                        ui.selectable_value(&mut tools.erase, false, tr("Paint"));
                        ui.selectable_value(&mut tools.erase, true, tr("Erase"))
                            .on_hover_text(tr("Or hold Alt"));
                    });
                    size_slider(ui, &mut tools.radius);
                    positive(tr("Feather")).show(ui, &mut tools.feather);
                    let flow = Slider { range: 5.0..=100.0, default: 100.0, ..positive(tr("Opacity")) };
                    flow.show(ui, &mut tools.flow);
                }
                Shape::Linear { .. } | Shape::Picture { .. } => {}
                Shape::Radial { angle, feather, .. } => {
                    let soft = Slider { default: 50.0, ..positive(tr("Feather")) };
                    changes.slider(ui, &soft, feather);
                    let turn = Slider { unit: "°", ..Slider::new(tr("Rotation"), 180.0, 1.0) };
                    changes.slider(ui, &turn, angle);
                }
                Shape::Luminance { low, high, feather } => {
                    changes.slider(ui, &Slider { default: 60.0, ..positive(tr("From")) }, low);
                    changes.slider(ui, &Slider { default: 100.0, ..positive(tr("To")) }, high);
                    if *low > *high {
                        *high = *low;
                    }
                    changes.slider(ui, &Slider { default: 20.0, ..positive(tr("Transition")) }, feather);
                }
                Shape::Color { range, .. } => {
                    changes.slider(ui, &Slider { default: 35.0, ..positive(tr("Tolerance")) }, range);
                }
            }
        }
        adjust_sliders(ui, mask, changes)
    }

    pub fn heal_panel(&mut self, ui: &mut Ui) {
        heading(ui, tr("Heal"));
        ui.add_enabled_ui(self.tools_ready(), |ui| {
            let mut changes = Changes::default();
            let removable = self.removing_model() != Model::Unavailable;
            let spot = self.tools.spot.and_then(|i| self.edit.spots.get_mut(i));
            let mut chosen = spot.is_some();
            let mut switched = None;
            // Without a selection the sliders apply to the next spot.
            let target = spot.unwrap_or(&mut self.tools.heal);
            ui.horizontal(|ui| {
                let before = target.mode;
                let mut mode = before;
                let hint = tr("Structure from elsewhere, color and brightness from here");
                ui.selectable_value(&mut mode, SpotMode::Heal, tr("Heal")).on_hover_text(hint);
                let hint = tr("Unchanged copy of another place");
                ui.selectable_value(&mut mode, SpotMode::Clone, tr("Clone")).on_hover_text(hint);
                if removable {
                    let hint = tr("A model imagines what is behind it");
                    let button = ui.selectable_value(&mut mode, SpotMode::Remove, tr("Remove (AI)"));
                    button.on_hover_text(hint);
                }
                if (mode == SpotMode::Remove) != (before == SpotMode::Remove) {
                    // What is there stays as it is, this is only for whatever comes next.
                    switched = Some(mode);
                } else {
                    target.mode = mode;
                    changes.click(mode != before);
                }
            });
            let radius = target.radius;
            changes.track(size_slider(ui, &mut target.radius));
            let resized = target.radius != radius;
            let removes = target.mode == SpotMode::Remove;
            if target.mode != SpotMode::Remove {
                changes.slider(ui, &Slider { default: 40.0, ..positive(tr("Feather")) }, &mut target.feather);
            }
            changes.slider(ui, &Slider { default: 100.0, ..positive(tr("Opacity")) }, &mut target.opacity);
            if chosen {
                let Spot { mode, radius, feather, opacity, .. } = *target;
                let heal = &mut self.tools.heal;
                (heal.mode, heal.radius, heal.feather, heal.opacity) = (mode, radius, feather, opacity);
            }
            ui.add_space(8.0);
            if removes {
                self.removing_state(ui);
            }
            ui.weak(if removes {
                tr("Paint generously over what is to disappear, its shadow included. Drag or resize the marked area to try again.")
            } else if chosen {
                tr("White marks the repaired spot, orange its source. Both can be dragged, Delete removes them.")
            } else {
                tr("Click on a spot or paint over it. A suitable source is found automatically.")
            });
            ui.add_space(4.0);
            ui.weak(tr("The mouse wheel zooms. Hold it down and drag to move the photo."));
            ui.add_space(8.0);
            let mut clear = false;
            ui.horizontal(|ui| {
                if ui.add_enabled(chosen, egui::Button::new(tr("Delete"))).clicked() {
                    self.delete_selected();
                }
                let any = !self.edit.spots.is_empty();
                clear = ui.add_enabled(any, egui::Button::new(tr("Delete all"))).clicked();
            });
            if let Some(mode) = switched {
                self.tools.heal.mode = mode;
                self.tools.spot = None;
                chosen = false;
                if mode == SpotMode::Remove {
                    self.prepare_removing();
                }
            }
            if clear {
                self.edit.spots.clear();
                self.tools.spot = None;
                self.edited(true);
            } else if chosen && (changes.changed || changes.finished) {
                self.edited(!changes.dragging);
                self.tools.resized |= resized;
                if self.tools.resized && !changes.dragging {
                    self.tools.resized = false;
                    self.renew_spot();
                }
            }
        });
    }

    /// After a change something else has to be imagined for the selected spot.
    fn renew_spot(&mut self) {
        let Some(index) = self.tools.spot else { return };
        let Some(spot) = self.edit.spots.get(index).cloned() else { return };
        if spot.mode == SpotMode::Remove {
            self.remove_spot(spot, Some(index));
        }
    }
}

struct LayerRow {
    body: Response,
    toggled: bool,
    removed: bool,
}

/// A mask as a layer: eye, preview, name, trash can.
fn layer_row(
    ui: &mut Ui,
    index: usize,
    mask: &Mask,
    preview: Option<&egui::TextureHandle>,
    selected: bool,
) -> LayerRow {
    const HEIGHT: f32 = 40.0;
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), HEIGHT), egui::Sense::hover());
    let side = |left: f32| Rect::from_min_size(egui::pos2(left, rect.top() + 2.0), vec2(36.0, 36.0));
    let middle = Rect::from_min_max(
        egui::pos2(rect.left() + 38.0, rect.top()),
        egui::pos2(rect.right() - 38.0, rect.bottom()),
    );
    let id = ui.scope_id().with(("layer", index));
    let body = ui.interact(middle, id, egui::Sense::click());
    let painter = ui.painter_at(rect);
    let fill = match (selected, body.hovered()) {
        (true, _) => theme::ACCENT.gamma_multiply(0.35),
        (_, true) => theme::HOVER,
        _ => theme::RAISED,
    };
    painter.rect_filled(middle, 6, fill);
    if body.has_focus() {
        painter.rect_stroke(middle, 6, Line::new(1.5, theme::ACCENT), egui::StrokeKind::Inside);
    }
    let frame = Rect::from_min_size(middle.min + vec2(4.0, 4.0), vec2(44.0, HEIGHT - 8.0));
    painter.rect_filled(frame, 3, Color32::BLACK);
    let dim = if mask.enabled { Color32::WHITE } else { Color32::from_gray(110) };
    if let Some(texture) = preview {
        let size = texture.resolution_vec2();
        let size = size * (frame.width() / size.x).min(frame.height() / size.y);
        painter.image(
            texture.id(),
            Rect::from_center_size(frame.center(), size),
            crate::zoom::unit_uv(),
            dim,
        );
    }
    let color = if mask.enabled { theme::TEXT } else { theme::TEXT_DIM };
    let font = egui::FontId::proportional(12.5);
    let text = painter.with_clip_rect(middle.shrink2(vec2(6.0, 0.0)));
    let start = egui::pos2(frame.right() + 9.0, middle.center().y);
    text.text(start, egui::Align2::LEFT_CENTER, &mask.name, font, color);
    body.widget_info(|| egui::WidgetInfo::selected(egui::Role::Button, true, selected, &mask.name));

    let mut button = |rect: Rect, icon: Icon, label: String| {
        ui.scope_builder(egui::UiBuilder::new().max_rect(rect), |ui| icon_button(ui, icon, &label, false))
            .inner
            .clicked()
    };
    let (icon, label) = if mask.enabled {
        (Icon::Eye, tr!("Hide {}", mask.name))
    } else {
        (Icon::EyeOff, tr!("Show {}", mask.name))
    };
    let toggled = button(side(rect.left()), icon, label);
    let removed = button(side(rect.right() - 36.0), Icon::Trash, tr!("Delete {}", mask.name));
    LayerRow { body, toggled, removed }
}

/// Diameter in percent of the long edge, with an even feel for small and large brushes.
fn size_slider(ui: &mut Ui, radius: &mut f32) -> Response {
    let slider = Slider {
        range: 0.4..=60.0,
        default: 5.0,
        logarithmic: true,
        unit: " %",
        ..Slider::new(tr("Size"), 60.0, 0.1)
    };
    let mut percent = *radius * 200.0;
    let response = slider.show(ui, &mut percent).on_hover_text(tr("Shift + mouse wheel in the photo"));
    if response.changed() {
        *radius = percent / 200.0;
    }
    response
}

fn adjust_sliders(ui: &mut Ui, mask: &mut Mask, changes: &mut Changes) -> bool {
    let before = (mask.adjust, mask.amount);
    let a = &mut mask.adjust;
    let cool = (Color32::from_rgb(70, 120, 200), Color32::from_rgb(225, 180, 70));
    let green = (Color32::from_rgb(80, 165, 90), Color32::from_rgb(190, 85, 175));
    let plain = |label| Slider::new(label, 100.0, 1.0);
    let colored = |label, gradient| Slider { gradient: Some(gradient), ..Slider::new(label, 100.0, 1.0) };
    ui.add_space(6.0);
    let amount = Slider { range: 0.0..=200.0, default: 100.0, unit: " %", ..plain(tr("Mask strength")) };
    changes.slider(ui, &amount, &mut mask.amount);
    section(ui, tr("Mask light"), |ui| {
        changes.slider(ui, &Slider::new(tr("Exposure"), 4.0, 0.01), &mut a.exposure);
        for (label, value) in [
            (tr("Contrast"), &mut a.contrast),
            (tr("Highlights"), &mut a.highlights),
            (tr("Shadows"), &mut a.shadows),
            (tr("Whites"), &mut a.whites),
            (tr("Blacks"), &mut a.blacks),
        ] {
            changes.slider(ui, &plain(label), value);
        }
    });
    section(ui, tr("Mask color"), |ui| {
        changes.slider(ui, &colored(tr("Temperature"), cool), &mut a.temperature);
        changes.slider(ui, &colored(tr("Tint"), green), &mut a.tint);
        changes.slider(ui, &plain(tr("Saturation")), &mut a.saturation);
    });
    section(ui, tr("Colorize"), |ui| {
        let wheel = color_wheel(ui, tr("Mask color wheel"), &mut a.color_hue, &mut a.color_strength);
        changes.track(wheel);
        let strength = Slider {
            gradient: Some((Color32::from_gray(125), hue_color(a.color_hue, 0.95, 0.66))),
            ..positive(tr("Tint strength"))
        };
        changes.slider(ui, &strength, &mut a.color_strength);
    });
    section(ui, tr("Mask effects and detail"), |ui| {
        for (label, value) in [
            (tr("Texture"), &mut a.texture),
            (tr("Clarity"), &mut a.clarity),
            (tr("Dehaze"), &mut a.dehaze),
            (tr("Sharpness"), &mut a.sharpness),
            (tr("Noise reduction"), &mut a.noise),
        ] {
            changes.slider(ui, &plain(label), value);
        }
    });
    if mask.adjust != LocalAdjust::default() && ui.button(tr("Reset mask sliders")).clicked() {
        mask.adjust = LocalAdjust::default();
        changes.click(true);
    }
    (mask.adjust, mask.amount) != before
}

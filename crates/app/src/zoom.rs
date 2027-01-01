//! Math for zooming and panning. `scale` is screen points per picture pixel.

use eframe::egui::{self, Key, Pos2, Rect, Ui, Vec2, pos2, vec2};

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Zoom {
    /// `None` fits the picture into the window.
    scale: Option<f32>,
    /// Picture position in the middle of the view, 0..1. Kept while browsing, even for other
    /// picture sizes.
    center: Vec2,
    /// The button for switching between fit and 100 % was clicked.
    pub switch: bool,
    /// The last scrolling came from a mouse wheel, which zooms. Touchpads move the photo.
    pub wheel: bool,
}

impl Default for Zoom {
    fn default() -> Self {
        Self { scale: None, center: vec2(0.5, 0.5), switch: false, wheel: false }
    }
}

impl Zoom {
    pub fn is_fit(&self) -> bool {
        self.scale.is_none()
    }

    /// Whether one pixel of the picture is one of the screen.
    pub fn is_full(&self, pixel: f32) -> bool {
        self.scale.is_some_and(|s| (s / pixel - 1.0).abs() < 0.005)
    }

    pub fn reset(&mut self) {
        *self = Self { wheel: self.wheel, ..Self::default() };
    }

    /// Does not enlarge small pictures beyond `max`.
    pub fn fit_scale(area: Rect, image: Vec2, max: f32) -> f32 {
        (area.width() / image.x).min(area.height() / image.y).min(max)
    }

    pub fn scale(&self, area: Rect, image: Vec2, max_fit: f32) -> f32 {
        self.scale.unwrap_or_else(|| Self::fit_scale(area, image, max_fit))
    }

    /// Position of the whole picture on the screen.
    pub fn image_rect(&self, area: Rect, image: Vec2, max_fit: f32) -> Rect {
        let size = image * self.scale(area, image, max_fit);
        let center = clamp_center(self.center, area.size(), size);
        Rect::from_min_size(area.center() - center * size, size)
    }

    /// Changes the scale so that the picture point under `anchor` stays in place.
    pub fn set_scale(&mut self, area: Rect, image: Vec2, max_fit: f32, scale: f32, anchor: Pos2) {
        let old = self.image_rect(area, image, max_fit);
        let point = ((anchor - old.min) / old.size()).clamp(Vec2::ZERO, Vec2::splat(1.0));
        let size = image * scale;
        self.scale = Some(scale);
        self.center = clamp_center(point - (anchor - area.center()) / size, area.size(), size);
    }

    /// How much the mouse wheel, gestures and keys want to zoom and move the picture. Without `over`
    /// the mouse is somewhere else.
    pub fn wheel_input(&mut self, ui: &Ui, over: bool) -> (f32, Vec2) {
        ui.input(|i| {
            for event in &i.events {
                if let egui::Event::MouseWheel { unit, source, .. } = event {
                    self.wheel = match source {
                        egui::MouseWheelSource::Wheel => true,
                        // Most systems do not say, but a wheel turns by whole lines there.
                        egui::MouseWheelSource::Unknown => *unit != egui::MouseWheelUnit::Point,
                        _ => false,
                    };
                }
            }
            let keys = i.num_presses(Key::Plus) as i32 + i.num_presses(Key::Equals) as i32
                - i.num_presses(Key::Minus) as i32;
            let mut factor = 1.25f32.powi(keys);
            if !over {
                return (factor, Vec2::ZERO);
            }
            factor *= i.zoom_delta();
            let scroll = i.smooth_scroll_delta();
            if self.wheel {
                return (factor * (scroll.y / 200.0).exp(), Vec2::ZERO);
            }
            (factor, scroll)
        })
    }

    /// The same view with its middle elsewhere, in parts of the picture.
    pub fn moved_by(&self, offset: Vec2) -> Self {
        Self { center: self.center + offset, ..*self }
    }

    /// How far its middle is from the one of `other`.
    pub fn distance(&self, other: &Self) -> Vec2 {
        self.center - other.center
    }

    pub fn pan(&mut self, area: Rect, image: Vec2, delta: Vec2) {
        if let Some(scale) = self.scale {
            let size = image * scale;
            self.center = clamp_center(self.center - delta / size, area.size(), size);
        }
    }
}

/// No empty border as long as the picture is larger than the view, otherwise centered.
fn clamp_center(center: Vec2, area: Vec2, size: Vec2) -> Vec2 {
    let axis = |c: f32, area: f32, size: f32| {
        let half = area / size / 2.0;
        if half >= 0.5 { 0.5 } else { c.clamp(half, 1.0 - half) }
    };
    vec2(axis(center.x, area.x, size.x), axis(center.y, area.y, size.y))
}

/// Visible region in whole picture pixels, extended by `margin` (fraction of the view).
pub fn visible_region(area: Rect, image_rect: Rect, image: [usize; 2], margin: f32) -> Option<rd_core::Rect> {
    let grown = area.expand2(area.size() * margin).intersect(image_rect);
    if !grown.is_positive() {
        return None;
    }
    let [w, h] = image;
    let to_pixel = |p: Pos2| (p - image_rect.min) / image_rect.size() * vec2(w as f32, h as f32);
    let (min, max) = (to_pixel(grown.min), to_pixel(grown.max));
    let x = (min.x.floor().max(0.0) as usize).min(w - 1);
    let y = (min.y.floor().max(0.0) as usize).min(h - 1);
    let right = (max.x.ceil() as usize).clamp(x + 1, w);
    let bottom = (max.y.ceil() as usize).clamp(y + 1, h);
    Some(rd_core::Rect { x, y, width: right - x, height: bottom - y })
}

pub fn contains(outer: rd_core::Rect, inner: rd_core::Rect) -> bool {
    outer.x <= inner.x
        && outer.y <= inner.y
        && outer.x + outer.width >= inner.x + inner.width
        && outer.y + outer.height >= inner.y + inner.height
}

/// Position of a picture region on the screen.
pub fn region_rect(region: rd_core::Rect, image_rect: Rect, image: [usize; 2]) -> Rect {
    let scale = image_rect.size() / vec2(image[0] as f32, image[1] as f32);
    let min = image_rect.min + vec2(region.x as f32, region.y as f32) * scale;
    Rect::from_min_size(min, vec2(region.width as f32, region.height as f32) * scale)
}

pub fn unit_uv() -> Rect {
    Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0))
}

#[cfg(test)]
mod tests {
    use super::*;

    const IMAGE: Vec2 = vec2(6000.0, 4000.0);

    fn area() -> Rect {
        Rect::from_min_size(pos2(100.0, 50.0), vec2(1200.0, 700.0))
    }

    #[test]
    fn fit_shows_whole_image_and_never_enlarges() {
        let zoom = Zoom::default();
        let rect = zoom.image_rect(area(), IMAGE, 1.0);
        assert!(area().expand(0.01).contains_rect(rect));
        assert!((rect.height() - 700.0).abs() < 0.01);
        assert_eq!(zoom.image_rect(area(), vec2(300.0, 200.0), 1.0).size(), vec2(300.0, 200.0));
    }

    #[test]
    fn point_under_cursor_stays_put() {
        let mut zoom = Zoom::default();
        let anchor = pos2(500.0, 300.0);
        let before = zoom.image_rect(area(), IMAGE, 1.0);
        let point = (anchor - before.min) / before.size();
        for scale in [1.0, 2.0, 0.5] {
            zoom.set_scale(area(), IMAGE, 1.0, scale, anchor);
            let after = zoom.image_rect(area(), IMAGE, 1.0);
            let now = (anchor - after.min) / after.size();
            assert!((now - point).length() < 1e-3, "{now:?} instead of {point:?}");
        }
    }

    #[test]
    fn panning_stops_at_the_edge() {
        let mut zoom = Zoom::default();
        zoom.set_scale(area(), IMAGE, 1.0, 1.0, area().center());
        zoom.pan(area(), IMAGE, vec2(1e6, 1e6));
        let rect = zoom.image_rect(area(), IMAGE, 1.0);
        assert!((rect.min - area().min).length() < 0.01);
    }

    #[test]
    fn region_matches_screen_position() {
        let mut zoom = Zoom::default();
        zoom.set_scale(area(), IMAGE, 1.0, 1.0, area().center());
        let rect = zoom.image_rect(area(), IMAGE, 1.0);
        let exact = visible_region(area(), rect, [6000, 4000], 0.0).unwrap();
        assert!(exact.width.abs_diff(1200) <= 1 && exact.height.abs_diff(700) <= 1);
        assert!(region_rect(exact, rect, [6000, 4000]).expand(0.01).contains_rect(area()));
        let grown = visible_region(area(), rect, [6000, 4000], 0.25).unwrap();
        assert!(contains(grown, exact) && !contains(exact, grown));

        zoom.pan(area(), IMAGE, vec2(-1e6, -1e6));
        let rect = zoom.image_rect(area(), IMAGE, 1.0);
        let corner = visible_region(area(), rect, [6000, 4000], 0.25).unwrap();
        assert_eq!((corner.x + corner.width, corner.y + corner.height), (6000, 4000));
    }
}

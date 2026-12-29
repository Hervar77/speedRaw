//! Masks found by models: subject, background, sky and single objects.
//!
//! The model sees the whole photo upright and without edits. Its answer is carried over to the photo
//! as it came from the sensor and stored there like painted strokes, so that it stays in place when
//! the photo is cropped or rotated.

use std::io::Cursor;
use std::path::PathBuf;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use eframe::egui::{Painter, Stroke, Ui};
use image::codecs::jpeg::JpegEncoder;
use image::{ExtendedColorType, GrayImage, ImageFormat, Luma};
use rd_ai::{Package, Request, Wanted};
use rd_core::{Combine, EditState, Geometry, LensEdit, MaskPicture, Motif, Point, Shape};
use rd_i18n::tr;

use crate::ai::Model;
use crate::app::App;
use crate::theme;
use crate::tools::{Kind, Placing};
use crate::worker::{Command, Upright};

/// Long edge of stored masks. More would not make the edges better, only the files larger.
const EDGE: f32 = 1536.0;
/// Further clicks do not make an object any clearer.
const MAX_POINTS: usize = 24;

/// The open photo as the model sees it.
struct View {
    path: PathBuf,
    lens: LensEdit,
    key: u64,
    /// JPEG in Base64
    picture: String,
    geometry: Geometry,
}

struct Job {
    id: u64,
    path: PathBuf,
    wanted: Wanted,
    kind: Kind,
    combine: Option<Combine>,
    /// Mask and part that gets the answer. `None`: a new one.
    replace: Option<(usize, usize)>,
    sent: bool,
}

/// Object that can still be changed with further clicks.
struct Object {
    path: PathBuf,
    place: (usize, usize),
    /// In the upright picture, and whether they belong to the object.
    points: Vec<([f32; 2], bool)>,
    /// Masks so far with the number of points they were made from, for undoing.
    found: Vec<(usize, MaskPicture)>,
}

#[derive(Default)]
pub struct Smart {
    view: Option<View>,
    job: Option<Job>,
    object: Option<Object>,
    /// Click that waits for the picture to be known: position in the photo, whether it belongs to the
    /// object.
    click: Option<(Point, bool, Option<Combine>)>,
    count: u64,
}

impl Smart {
    pub fn is_busy(&self) -> bool {
        self.job.is_some() || self.click.is_some()
    }

    /// Number of the job the helper is working on.
    #[cfg(test)]
    pub fn waits_for_answer(&self) -> Option<u64> {
        self.job.as_ref().filter(|j| j.sent).map(|j| j.id)
    }

    /// Whether an object was clicked whose mask is not there yet.
    pub fn seeks_object(&self) -> bool {
        self.click.is_some() || self.job.as_ref().is_some_and(|j| j.kind == Kind::Object)
    }

    /// Gives up what is running, after an error or for another photo.
    pub fn cancel(&mut self) {
        self.job = None;
        self.click = None;
    }
}

/// Mask of the upright picture to one of the photo in sensor orientation. `size` is the size of the
/// sensor region.
fn carry_over(mask: &GrayImage, geometry: &Geometry, size: [f32; 2]) -> GrayImage {
    let scale = EDGE / size[0].max(size[1]);
    let [w, h] = size.map(|v| ((v * scale).round() as u32).max(1));
    let at = |x: u32, y: u32| f32::from(mask.get_pixel(x.min(mask.width() - 1), y.min(mask.height() - 1))[0]);
    GrayImage::from_fn(w, h, |x, y| {
        let place = [x, y].map(|v| (v as f32 + 0.5) / EDGE);
        let Some([u, v]) = geometry.from_photo(place) else { return Luma([0]) };
        // The lens correction may move the edges a little out of the picture.
        let u = (u * mask.width() as f32 - 0.5).clamp(0.0, mask.width() as f32 - 1.0);
        let v = (v * mask.height() as f32 - 0.5).clamp(0.0, mask.height() as f32 - 1.0);
        let (x0, y0, fx, fy) = (u as u32, v as u32, u.fract(), v.fract());
        let top = at(x0, y0) * (1.0 - fx) + at(x0 + 1, y0) * fx;
        let bottom = at(x0, y0 + 1) * (1.0 - fx) + at(x0 + 1, y0 + 1) * fx;
        Luma([(top * (1.0 - fy) + bottom * fy + 0.5) as u8])
    })
}

impl App {
    /// Whether the helper program is there at all.
    pub fn smart_masks(&self) -> Model {
        self.ai.model(Package::Masks)
    }

    /// Starts looking for something, or waits for a click on an object.
    pub fn start_smart(&mut self, placing: Placing) {
        let wanted = match placing.kind {
            Kind::Subject | Kind::Background => Wanted::Subject,
            Kind::Sky => Wanted::Sky,
            _ => {
                self.tools.placing = Some(placing);
                return;
            }
        };
        self.tools.placing = None;
        self.smart.object = None;
        self.smart_job(wanted, placing.kind, placing.combine, None);
    }

    fn smart_job(
        &mut self,
        wanted: Wanted,
        kind: Kind,
        combine: Option<Combine>,
        replace: Option<(usize, usize)>,
    ) {
        let Some(path) = self.photo.as_ref().map(|p| p.path.clone()) else { return };
        self.smart.count += 1;
        let id = self.smart.count;
        self.smart.job = Some(Job { id, path, wanted, kind, combine, replace, sent: false });
        self.continue_smart();
    }

    /// Sends the job as soon as the picture for the model is there.
    fn continue_smart(&mut self) {
        let lens = self.settings.resolve(self.edit.clone()).lens;
        let Some(path) = self.photo.as_ref().map(|p| &p.path) else { return };
        if self.smart.view.as_ref().is_none_or(|v| v.path != *path || v.lens != lens) {
            self.smart.view = None;
            let edit = self.settings.resolve(EditState { lens, ..Default::default() });
            self.worker.send(Command::Upright(edit));
            return;
        }
        let Some(view) = &self.smart.view else { return };
        if let Some((point, inside, combine)) = self.smart.click.take() {
            if let Some(at) = view.geometry.from_photo(point) {
                self.object_point(at, inside, combine);
            }
            return;
        }
        if let Some(job) = self.smart.job.as_mut().filter(|j| !j.sent) {
            job.sent = true;
            let request = Request::Mask {
                id: job.id,
                key: view.key,
                picture: view.picture.clone(),
                wanted: job.wanted.clone(),
            };
            self.ai.send(&request);
        }
    }

    /// Answer of the worker.
    pub fn upright_ready(&mut self, upright: Upright) {
        let Some(path) = self.photo.as_ref().map(|p| p.path.clone()) else { return };
        let Upright { picture, geometry, lens } = upright;
        let rgb: Vec<u8> = picture.data.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
        let mut file = Vec::new();
        let encoder = &mut JpegEncoder::new_with_quality(&mut file, 93);
        if let Err(e) = encoder.encode(&rgb, picture.width, picture.height, ExtendedColorType::Rgb8) {
            self.smart_failed(&e.to_string());
            return;
        }
        self.smart.count += 1;
        let key = self.smart.count;
        self.smart.view = Some(View { path, lens, key, picture: STANDARD.encode(file), geometry });
        self.continue_smart();
    }

    /// Click on an object in the photo. `inside` is false for what does not belong to it.
    pub fn object_click(&mut self, point: Point, inside: bool, combine: Option<Combine>) {
        self.tools.placing = None;
        let known = self.smart.view.as_ref().and_then(|v| v.geometry.from_photo(point));
        match known {
            Some(at) => self.object_point(at, inside, combine),
            None => {
                self.smart.click = Some((point, inside, combine));
                self.continue_smart();
            }
        }
    }

    fn object_point(&mut self, at: [f32; 2], inside: bool, combine: Option<Combine>) {
        if !at.iter().all(|v| (0.0..=1.0).contains(v)) {
            return;
        }
        let valid = self.object_points();
        let (points, replace) = if self.extends_object() {
            let Some(object) = &mut self.smart.object else { return };
            object.points.truncate(valid);
            if object.points.len() >= MAX_POINTS {
                return;
            }
            object.points.push((at, inside));
            (object.points.clone(), Some(object.place))
        } else {
            let Some(path) = self.photo.as_ref().map(|p| p.path.clone()) else { return };
            // The place is only known once there is an answer.
            self.smart.object =
                Some(Object { path, place: (usize::MAX, 0), points: vec![(at, inside)], found: Vec::new() });
            (vec![(at, inside)], None)
        };
        self.smart_job(Wanted::Object { points }, Kind::Object, combine, replace);
    }

    /// How many of the clicks count: undoing takes them back too.
    pub fn object_points(&self) -> usize {
        let Some(object) = &self.smart.object else { return 0 };
        if self.smart.is_busy() {
            return object.points.len();
        }
        let part = self.edit.masks.get(object.place.0).and_then(|m| m.parts.get(object.place.1));
        let Some(Shape::Picture { mask: shown, .. }) = part.map(|p| &p.shape) else { return 0 };
        object.found.iter().rev().find(|(_, mask)| mask == shown).map_or(0, |f| f.0)
    }

    /// Whether clicks change the selected object.
    pub fn extends_object(&self) -> bool {
        let Some(object) = &self.smart.object else { return false };
        self.tools.placing.is_none()
            && self.tools.mask == Some(object.place.0)
            && self.tools.part == object.place.1
            && self.photo.as_ref().is_some_and(|p| p.path == object.path)
            && self.edit.masks.get(object.place.0).is_some_and(|m| {
                let part = m.parts.get(object.place.1);
                part.is_some_and(|p| matches!(p.shape, Shape::Picture { of: Motif::Object, .. }))
            })
    }

    /// Answer of the helper: gray PNG in Base64 with the size of the upright picture.
    pub fn mask_found(&mut self, id: u64, mask: &str) {
        let Some(job) = self.smart.job.take_if(|j| j.id == id) else { return };
        let open = self.photo.as_ref().is_some_and(|p| p.path == job.path);
        let Some(view) = self.smart.view.as_ref().filter(|v| open && v.path == job.path) else { return };
        let carried = (|| {
            let mask = image::load_from_memory(&STANDARD.decode(mask).ok()?).ok()?.into_luma8();
            let region = view.geometry.region;
            let mask = carry_over(&mask, &view.geometry, [region.width as f32, region.height as f32]);
            let mut file = Cursor::new(Vec::new());
            mask.write_to(&mut file, ImageFormat::Png).ok()?;
            Some(MaskPicture(STANDARD.encode(file.into_inner()).into()))
        })();
        let Some(mask) = carried else {
            self.smart_failed("PNG");
            return;
        };
        let of = match job.kind {
            Kind::Sky => Motif::Sky,
            Kind::Object => Motif::Object,
            _ => Motif::Subject,
        };
        if let (Wanted::Object { points }, Some(object)) = (&job.wanted, &mut self.smart.object) {
            object.found.retain(|(count, _)| *count < points.len());
            object.found.push((points.len(), mask.clone()));
        }
        let shape = Shape::Picture { of, mask };
        let existing = job.replace.and_then(|(m, p)| self.edit.masks.get_mut(m)?.parts.get_mut(p));
        match existing {
            Some(part) => part.shape = shape,
            None => {
                self.add_named_shape(shape, job.kind, job.combine);
                if let (Kind::Object, Some(object), Some(index)) =
                    (job.kind, &mut self.smart.object, self.tools.mask)
                {
                    object.place = (index, self.tools.part);
                }
            }
        }
        self.tools.overlay = true;
        self.edited(true);
    }

    pub fn smart_failed(&mut self, error: &str) {
        let kind = self.smart.job.as_ref().map(|j| j.kind);
        self.smart.cancel();
        // The reasons of the helper are in English.
        let text = match (error, kind) {
            ("no sky", _) | ("nothing found", Some(Kind::Sky)) => tr("There is no sky in this photo").into(),
            ("nothing found", _) => tr("Nothing suitable was found here").into(),
            _ => tr!("The mask could not be created: {error}", error),
        };
        self.notice = Some((text, true));
    }

    /// For another photo.
    pub fn forget_smart(&mut self) {
        self.smart.cancel();
        (self.smart.view, self.smart.object) = (None, None);
    }

    /// Below the buttons for masks.
    pub fn smart_state(&mut self, ui: &mut Ui) {
        if self.smart.is_busy() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.weak(tr("Looking at the photo …"));
            });
        } else if self.extends_object() {
            ui.add_space(4.0);
            ui.colored_label(
                theme::ACCENT,
                tr("Click on what is missing, or with Alt on what does not belong to it"),
            );
        }
    }

    /// The clicks that make up the selected object.
    pub fn paint_object(&self, painter: &Painter, screen: impl Fn(Point) -> Option<eframe::egui::Pos2>) {
        let (Some(object), Some(view)) = (&self.smart.object, &self.smart.view) else { return };
        if !self.extends_object() {
            return;
        }
        for (at, inside) in object.points.iter().take(self.object_points()) {
            if let Some(at) = screen(view.geometry.to_photo(*at)) {
                let color = if *inside { theme::ACCENT } else { theme::ERROR };
                painter.circle(at, 4.5, color, Stroke::new(1.5, eframe::egui::Color32::WHITE));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use rd_core::{CropEdit, SourceImage};

    use super::*;

    /// The mask lies on the same spot of the photo, however the camera was held.
    #[test]
    fn masks_follow_the_photo() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.png");
        image::RgbImage::new(300, 200).save(&path).unwrap();
        let mut source: SourceImage = rd_raw::load(&path).unwrap();
        for quarter in [false, true] {
            if quarter {
                source.info = Default::default();
                source.orientation = rd_core::Orientation::from_exif(6);
            }
            let geometry = Geometry::new(&source, &CropEdit::default(), None);
            let [w, h] = geometry.full_size();
            // White in the upper left quarter of the upright picture.
            let mask = GrayImage::from_fn(w, h, |x, y| Luma([if x < w / 2 && y < h / 2 { 255 } else { 0 }]));
            let region = geometry.region;
            let found = carry_over(&mask, &geometry, [region.width as f32, region.height as f32]);
            assert_eq!(found.width().max(found.height()), EDGE as u32);
            for (at, white) in
                [([0.25, 0.25], true), ([0.75, 0.25], false), ([0.25, 0.75], false), ([0.75, 0.75], false)]
            {
                let [x, y] = geometry.to_photo(at).map(|v| (v * EDGE) as u32);
                assert_eq!(found.get_pixel(x, y)[0] > 127, white, "{quarter} {at:?}");
            }
        }
    }
}

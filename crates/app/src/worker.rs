//! Loads and develops in the background. The interface never waits for a picture.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use rd_ai::denoise::{Clean, mix};
use rd_core::{
    AiNoise, ColorInfo, CropEdit, DenoiseModel, EditState, Geometry, LensEdit, PhotoInfo, Pixels, Rect,
    SourceImage, Spot, WhiteBalance,
};
use rd_i18n::tr;
use rd_pipeline::fill::Question;
use rd_pipeline::{
    Base, Engine, Histogram, Light, Overlay, Picture, PipelineError, Prepared, Rgba8Image, histogram,
};
use rd_upright::{Alignment, Mode};

/// Long edge of the fitted view.
pub const VIEW_EDGE: u32 = 2560;
/// Long edge of a mask preview.
const MASK_EDGE: usize = 96;
/// Long edge while a slider is moving on the CPU.
const DRAFT_EDGE: u32 = 900;

#[derive(Clone, Default)]
pub struct RenderRequest {
    pub edit: EditState,
    /// A slider is being dragged.
    pub draft: bool,
    /// Only for viewing (before, cropping), does not belong into the thumbnail.
    pub temporary: bool,
    /// Show the whole picture without frame and fine rotation, for cropping.
    pub backdrop: bool,
    /// Region in pixels of the full picture when zoomed in.
    pub region: Option<Rect>,
    pub overlay: Overlay,
    /// Edit of a second picture to compare with.
    pub compare: Option<EditState>,
}

/// What is to be adjusted automatically.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Automatic {
    Light,
    Exposure,
    WhiteBalance,
}

pub enum Found {
    Light(Light),
    Exposure(f32),
    /// `None` if nothing in the photo is gray.
    WhiteBalance(Option<WhiteBalance>),
}

pub enum Command {
    /// `id` comes back with all events about this photo.
    Open {
        id: u64,
        path: PathBuf,
        request: RenderRequest,
    },
    Render(RenderRequest),
    /// White balance that makes this position (0 to 1) neutral.
    PickNeutral {
        x: f32,
        y: f32,
    },
    Automatic {
        edit: EditState,
        kind: Automatic,
    },
    /// Color at this position for a color range.
    PickColor {
        x: f32,
        y: f32,
    },
    /// Whole photo upright and without edits, for models that look for something in it.
    Upright(EditState),
    /// Finds a suitable source for a new repair.
    PlaceSpot(Spot),
    /// Prepares a spot for the model that removes it. `before` are the repairs below it.
    Question {
        id: u64,
        spot: Spot,
        before: Vec<Spot>,
    },
    /// Finds lines in the photo and aligns it accordingly.
    Align {
        edit: EditState,
        mode: Mode,
    },
    UseEngine(Engine),
    /// Answer to [`Event::Noisy`] for the open photo.
    Denoised {
        model: DenoiseModel,
        clean: Clean,
    },
}

/// Properties of an open photo.
pub struct Opened {
    pub info: PhotoInfo,
    pub as_shot: WhiteBalance,
    /// Automatically detected lens profile.
    pub lens: Option<String>,
    /// Profiles that fit the camera.
    pub profiles: Vec<String>,
    /// Raw data, for which sharpening and color noise are set automatically.
    pub raw: bool,
    /// The sensor has the usual color pattern.
    pub bayer: bool,
}

/// Answer to [`Command::Upright`].
pub struct Upright {
    pub picture: Rgba8Image,
    /// For converting between picture and photo.
    pub geometry: Geometry,
    /// Lens correction it was made with.
    pub lens: LensEdit,
}

pub enum Event {
    Opened(Box<Opened>),
    Rendered {
        picture: Picture,
        region: Option<Rect>,
        /// Size of the full picture after cropping and rotating.
        size: [usize; 2],
        /// For converting between picture and photo.
        geometry: Arc<Geometry>,
        took: Duration,
        engine: String,
    },
    /// Picture to compare with, only sent when it changes.
    Compared {
        picture: Picture,
        region: Option<Rect>,
    },
    /// Small picture and histogram of the latest state.
    Summary {
        thumbnail: Option<Rgba8Image>,
        histogram: Box<Histogram>,
        /// Preview of every mask, `None` during a movement.
        masks: Option<Vec<Rgba8Image>>,
    },
    PickedNeutral(WhiteBalance),
    Automatic(Found),
    PickedColor([f32; 2]),
    Upright(Box<Upright>),
    Placed(Spot),
    /// Answer to [`Command::Question`], `None` if the spot lies outside of the photo.
    Question(u64, Option<Box<Question>>),
    /// The edit needs the photo without noise, computed by this model.
    Noisy(DenoiseModel),
    /// `None` if there are no clear lines.
    Aligned(Option<Alignment>),
    Failed(String),
}

pub struct Worker {
    /// `None` only during `drop`.
    commands: Option<Sender<Command>>,
    events: Receiver<(u64, Event)>,
    thread: Option<JoinHandle<()>>,
}

impl Drop for Worker {
    /// Waits for the thread. Otherwise it would release the graphics card while the program is
    /// already ending, and the driver would crash.
    fn drop(&mut self) {
        self.commands = None;
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

impl Worker {
    pub fn start(engine: Engine, wake: impl Fn() + Send + 'static) -> Self {
        let (commands, command_rx) = channel();
        let (event_tx, events) = channel();
        let thread = std::thread::Builder::new()
            .name("develop".into())
            .spawn(move || run(engine, &command_rx, &event_tx, &wake))
            .expect("start thread");
        Self { commands: Some(commands), events, thread: Some(thread) }
    }

    pub fn send(&self, command: Command) {
        // Only fails if the thread has ended.
        if let Some(commands) = &self.commands {
            let _ = commands.send(command);
        }
    }

    pub fn poll(&self) -> Option<(u64, Event)> {
        self.events.try_recv().ok()
    }
}

/// Long edge of the picture used for finding lines.
const ALIGN_EDGE: u32 = 1200;
/// Long edge of the picture for finding masks. The models see at most 1024 pixels, the rest is for
/// exact edges.
const UPRIGHT_EDGE: u32 = 1536;

/// Noise reduction by a model.
#[derive(Default)]
struct Noise {
    /// The photo as it comes from the camera, while something else is shown.
    original: Option<SourceImage>,
    applied: Option<AiNoise>,
    clean: Option<(DenoiseModel, Clean)>,
    /// Is being computed, or could not be.
    asked: Option<DenoiseModel>,
}

struct Loaded {
    noise: Noise,
    source: SourceImage,
    base: Base,
    /// Edit and kind of view that `geometry` and the pictures below belong to.
    aligned: (EditState, bool),
    geometry: Arc<Geometry>,
    /// Every picture is created only when needed.
    view: Option<Prepared>,
    /// Smaller version for fast slider movements, only on the CPU.
    draft: Option<Prepared>,
    full: Option<Prepared>,
    compared: Option<Compared>,
}

/// The picture to compare with that was sent last.
struct Compared {
    edit: EditState,
    region: Option<Rect>,
    overlay: Overlay,
    /// Only for photos with repairs, because the other picture does not have them. Otherwise both
    /// share the aligned picture.
    view: Option<Prepared>,
    full: Option<Prepared>,
}

impl Loaded {
    fn new(engine: &Engine, source: SourceImage, edit: &EditState) -> Result<Self, PipelineError> {
        let mut base = engine.load(&source)?;
        base.retouch(&source, &edit.spots)?;
        let geometry = Arc::new(rd_lens::geometry(&source, edit));
        Ok(Self {
            noise: Noise::default(),
            source,
            base,
            aligned: (edit.clone(), false),
            geometry,
            view: None,
            draft: None,
            full: None,
            compared: None,
        })
    }

    /// Starts again with other pixels or on another engine.
    fn renew(&mut self, engine: &Engine, source: SourceImage, edit: &EditState) -> Result<(), PipelineError> {
        let new = Self::new(engine, source, edit)?;
        let noise = std::mem::take(&mut self.noise);
        *self = Self { noise, ..new };
        Ok(())
    }

    /// Brings the pixels to what the edit wants. Without a result yet the photo stays as it is.
    fn denoise(
        &mut self,
        engine: &Engine,
        request: &RenderRequest,
        mut emit: impl FnMut(Event),
    ) -> Result<(), PipelineError> {
        let wanted = request.edit.noise.ai.filter(|_| self.source.needs_base_curve);
        if wanted == self.noise.applied {
            return Ok(());
        }
        let Some(ai) = wanted else {
            (self.noise.applied, self.noise.asked) = (None, None);
            return match self.noise.original.take() {
                Some(original) => self.renew(engine, original, &request.edit),
                None => Ok(()),
            };
        };
        let Some((_, clean)) = self.noise.clean.as_ref().filter(|c| c.0 == ai.model) else {
            if self.noise.asked != Some(ai.model) {
                self.noise.asked = Some(ai.model);
                emit(Event::Noisy(ai.model));
            }
            return Ok(());
        };
        if request.draft {
            // Too slow while a slider is moving.
            return Ok(());
        }
        let mixed = mix(self.noise.original.as_ref().unwrap_or(&self.source), clean, ai.strength);
        match mixed {
            Ok(mixed) => {
                let old = std::mem::replace(&mut self.source, mixed);
                self.noise.original.get_or_insert(old);
                let source = self.source.with_pixels(Pixels::Rgb(Vec::new()));
                let source = std::mem::replace(&mut self.source, source);
                self.renew(engine, source, &request.edit)?;
                self.noise.applied = Some(ai);
            }
            Err(e) => emit(Event::Failed(e)),
        }
        Ok(())
    }

    fn engine_name(&self, engine: &Engine) -> String {
        if self.base.is_gpu() { engine.name() } else { Engine::cpu().name() }
    }

    /// The region first, because that is what the user is looking at.
    fn render(
        &mut self,
        engine: &Engine,
        request: &RenderRequest,
        mut emit: impl FnMut(Event),
    ) -> Result<(), PipelineError> {
        let edit = &request.edit;
        if self.aligned.1 != request.backdrop || !edit.same_geometry(&self.aligned.0) {
            (self.view, self.draft, self.full) = (None, None, None);
            self.base.retouch(&self.source, &edit.spots)?;
            self.geometry = Arc::new(match request.backdrop {
                true => rd_lens::backdrop(&self.source, edit),
                false => rd_lens::geometry(&self.source, edit),
            });
            self.aligned = (edit.clone(), request.backdrop);
        }
        let size = self.geometry.full_size().map(|v| v as usize);
        let name = self.engine_name(engine);
        let geometry = self.geometry.clone();
        let mut show = |prepared: &Prepared, area: Rect, region, start: Instant| {
            let picture = prepared.picture(edit, area, &request.overlay)?;
            let (geometry, engine) = (geometry.clone(), name.clone());
            emit(Event::Rendered { picture, region, size, geometry, took: start.elapsed(), engine });
            Ok::<_, PipelineError>(())
        };
        let align = |max_edge| self.base.align(&self.source, &self.geometry, max_edge);

        // After a new crop the wanted region may lie outside.
        let region = request.region.and_then(|r| clip(r, size));
        if let Some(region) = region {
            let start = Instant::now();
            if self.full.is_none() {
                self.full = Some(align(None)?);
            }
            if let Some(full) = &self.full {
                show(full, region, Some(region), start)?;
            }
        }
        let start = Instant::now();
        // Below a region the fitted view is only the background.
        let small = !self.base.is_gpu() && (request.draft || region.is_some());
        let (slot, edge) = if small { (&mut self.draft, DRAFT_EDGE) } else { (&mut self.view, VIEW_EDGE) };
        if slot.is_none() {
            *slot = Some(align(Some(edge))?);
        }
        let Some(prepared) = slot else { return Ok(()) };
        show(prepared, prepared.full(), None, start)?;

        let thumbnail = prepared.thumbnail(edit);
        let histogram = Box::new(histogram(&thumbnail));
        let keep = !request.draft && !request.temporary;
        let masks = keep.then(|| prepared.mask_previews(edit, MASK_EDGE));
        emit(Event::Summary { thumbnail: keep.then_some(thumbnail), histogram, masks });
        Ok(())
    }

    /// Has to be called after [`Self::render`] with the same request.
    fn compare(
        &mut self,
        engine: &Engine,
        request: &RenderRequest,
        mut emit: impl FnMut(Event),
    ) -> Result<(), PipelineError> {
        let Some(edit) = request.compare.as_ref().filter(|_| !request.backdrop) else {
            self.compared = None;
            return Ok(());
        };
        let size = self.geometry.full_size().map(|v| v as usize);
        let region = request.region.and_then(|r| clip(r, size));
        let overlay = Overlay { mask: None, proof: None, ..request.overlay.clone() };
        let old = self.compared.take();
        if old.as_ref().is_some_and(|c| c.edit == *edit && c.region == region && c.overlay == overlay) {
            self.compared = old;
            return Ok(());
        }

        let (mut view, mut full) =
            old.filter(|c| c.edit.same_geometry(edit)).map_or((None, None), |c| (c.view, c.full));
        // The state before does not have the work of a model either.
        let noisy = self.noise.original.as_ref().filter(|_| edit.noise.ai != self.noise.applied);
        let own = noisy.is_some() || request.edit.spots != edit.spots;
        if let Some(original) = noisy {
            if view.is_none() || (region.is_some() && full.is_none()) {
                let base = engine.load(original)?;
                if view.is_none() {
                    view = Some(base.align(original, &self.geometry, Some(VIEW_EDGE))?);
                }
                if region.is_some() && full.is_none() {
                    full = Some(base.align(original, &self.geometry, None)?);
                }
            }
        } else if own {
            if view.is_none() || (region.is_some() && full.is_none()) {
                self.base.retouch(&self.source, &[])?;
                if view.is_none() {
                    view = Some(self.base.align(&self.source, &self.geometry, Some(VIEW_EDGE))?);
                }
                if region.is_some() && full.is_none() {
                    full = Some(self.base.align(&self.source, &self.geometry, None)?);
                }
                self.base.retouch(&self.source, &request.edit.spots)?;
            }
        } else {
            (view, full) = (None, None);
            if self.view.is_none() {
                self.view = Some(self.base.align(&self.source, &self.geometry, Some(VIEW_EDGE))?);
            }
        }
        let (small, large) = if own { (&view, &full) } else { (&self.view, &self.full) };
        if let (Some(region), Some(large)) = (region, large) {
            emit(Event::Compared { picture: large.picture(edit, region, &overlay)?, region: Some(region) });
        }
        if let Some(small) = small {
            emit(Event::Compared { picture: small.picture(edit, small.full(), &overlay)?, region: None });
        }
        self.compared = Some(Compared { edit: edit.clone(), region, overlay, view, full });
        Ok(())
    }

    fn upright(&self, edit: &EditState) -> Result<Upright, PipelineError> {
        let plain = EditState { lens: edit.lens.clone(), ..Default::default() };
        let geometry = rd_lens::geometry(&self.source, &plain);
        let picture = self.base.align(&self.source, &geometry, Some(UPRIGHT_EDGE))?.render(&plain)?;
        Ok(Upright { picture, geometry, lens: edit.lens.clone() })
    }

    fn align(&self, edit: &EditState, mode: Mode) -> Result<Option<Alignment>, PipelineError> {
        // Quarter turns and mirroring stay, so that the result matches the display.
        let crop = CropEdit { turns: edit.crop.turns, flip: edit.crop.flip, ..Default::default() };
        let straight = EditState { crop, lens: edit.lens.clone(), ..Default::default() };
        let geometry = rd_lens::geometry(&self.source, &straight);
        let image = self.base.align(&self.source, &geometry, Some(ALIGN_EDGE))?.render(&straight)?;
        let luma = |p: &[u8; 4]| 0.3 * f32::from(p[0]) + 0.6 * f32::from(p[1]) + 0.1 * f32::from(p[2]);
        let gray: Vec<f32> = image.data.as_chunks::<4>().0.iter().map(|p| luma(p) / 255.0).collect();
        Ok(rd_upright::align(&gray, image.width as usize, image.height as usize, mode))
    }
}

fn clip(region: Rect, size: [usize; 2]) -> Option<Rect> {
    let (x, y) = (region.x.min(size[0]), region.y.min(size[1]));
    let (width, height) = (region.width.min(size[0] - x), region.height.min(size[1] - y));
    (width > 0 && height > 0).then_some(Rect { x, y, width, height })
}

fn run(mut engine: Engine, commands: &Receiver<Command>, events: &Sender<(u64, Event)>, wake: &dyn Fn()) {
    let mut current = 0;
    loop {
        // A bug that shows up with one photo must not leave the window without its worker.
        let work = AssertUnwindSafe(|| serve(&mut engine, &mut current, commands, events, wake));
        if catch_unwind(work).is_ok() {
            return;
        }
        let _ = events.send((current, Event::Failed(tr("Internal error, a report has been saved").into())));
        wake();
    }
}

fn serve(
    engine: &mut Engine,
    current: &mut u64,
    commands: &Receiver<Command>,
    events: &Sender<(u64, Event)>,
    wake: &dyn Fn(),
) {
    let mut loaded: Option<Loaded> = None;
    let mut last = RenderRequest::default();
    let emit = |id: u64, event| {
        let _ = events.send((id, event));
        wake();
    };

    while let Ok(first) = commands.recv() {
        // Skip outdated slider values and photos, only the latest state counts.
        let (mut open, mut render, mut switch, mut pick, mut align) = (None, None, None, None, None);
        let (mut color, mut spots, mut automatic, mut upright) = (None, Vec::new(), None, None);
        let (mut clean, mut questions) = (None, Vec::new());
        for command in std::iter::once(first).chain(commands.try_iter()) {
            match command {
                Command::Open { id, path, request } => {
                    open = Some((id, path));
                    render = Some(request);
                    (pick, align, color, automatic, upright) = (None, None, None, None, None);
                    clean = None;
                    spots.clear();
                    questions.clear();
                }
                Command::Render(request) => render = Some(request),
                Command::UseEngine(engine) => switch = Some(engine),
                Command::Denoised { model, clean: found } => clean = Some((model, found)),
                Command::PickNeutral { x, y } => pick = Some((x, y)),
                Command::PickColor { x, y } => color = Some((x, y)),
                Command::Automatic { edit, kind } => automatic = Some((edit, kind)),
                Command::Upright(edit) => upright = Some(edit),
                Command::PlaceSpot(spot) => spots.push(spot),
                Command::Question { id, spot, before } => questions.push((id, spot, before)),
                Command::Align { edit, mode } => align = Some((edit, mode)),
            }
        }

        if let Some(new) = switch {
            *engine = new;
            if open.is_none()
                && let Some(photo) = &mut loaded
            {
                let source = photo.source.with_pixels(Pixels::Rgb(Vec::new()));
                let source = std::mem::replace(&mut photo.source, source);
                let edit = photo.aligned.0.clone();
                if let Err(e) = photo.renew(engine, source, &edit) {
                    emit(*current, Event::Failed(e.to_string()));
                    loaded = None;
                }
                render = render.or(Some(RenderRequest { draft: false, ..last.clone() }));
            }
        }

        if let Some((id, path)) = open {
            *current = id;
            // Release the memory of the old picture before the new one arrives.
            loaded = None;
            let edit = render.as_ref().map(|r| r.edit.clone()).unwrap_or_default();
            let result = rd_raw::load(&path)
                .map_err(|e| e.to_string())
                .and_then(|source| Loaded::new(engine, source, &edit).map_err(|e| e.to_string()));
            match result {
                Ok(new) => {
                    let info = new.source.info.clone();
                    let opened = Opened {
                        as_shot: ColorInfo::new(&new.source).as_shot(),
                        lens: rd_lens::detect(&info),
                        profiles: rd_lens::profiles(&info),
                        raw: new.source.needs_base_curve,
                        bayer: new.source.is_bayer(),
                        info,
                    };
                    emit(id, Event::Opened(Box::new(opened)));
                    loaded = Some(new);
                }
                Err(e) => emit(id, Event::Failed(e)),
            }
        }

        let Some(photo) = &mut loaded else { continue };
        if clean.is_some() {
            photo.noise.clean = clean;
            render = render.or(Some(RenderRequest { draft: false, ..last.clone() }));
        }
        if let Some((x, y)) = pick {
            // Picking happens in the view that is currently visible.
            if let Some(shown) = photo.view.as_ref().or(photo.draft.as_ref()) {
                let neutral = shown.color().from_neutral(shown.camera_color(x, y));
                emit(*current, Event::PickedNeutral(neutral));
            }
        }
        if let Some((x, y)) = color
            && let Some(shown) = photo.view.as_ref().or(photo.draft.as_ref())
        {
            emit(*current, Event::PickedColor(shown.color_sample(x, y)));
        }
        if let Some((edit, kind)) = automatic
            && let Some(shown) = photo.view.as_ref().or(photo.draft.as_ref())
        {
            let found = match kind {
                Automatic::Light => Found::Light(shown.auto_light(&edit)),
                Automatic::Exposure => Found::Exposure(shown.auto_exposure(&edit)),
                Automatic::WhiteBalance => Found::WhiteBalance(shown.auto_white_balance()),
            };
            emit(*current, Event::Automatic(found));
        }
        if let Some(edit) = upright {
            match photo.upright(&edit) {
                Ok(found) => emit(*current, Event::Upright(Box::new(found))),
                Err(e) => emit(*current, Event::Failed(e.to_string())),
            }
        }
        for mut spot in spots {
            match photo.base.find_source(&photo.source, &spot) {
                Ok(offset) => {
                    spot.offset = offset;
                    emit(*current, Event::Placed(spot));
                }
                Err(e) => emit(*current, Event::Failed(e.to_string())),
            }
        }
        for (id, spot, before) in questions {
            let shown = photo.aligned.0.spots.clone();
            let found = photo
                .base
                .retouch(&photo.source, &before)
                .and_then(|()| photo.base.question(&photo.source, &spot));
            // Whatever is shown has to stay as it is.
            let restored = photo.base.retouch(&photo.source, &shown);
            match found.and_then(|q| restored.map(|()| q)) {
                Ok(question) => emit(*current, Event::Question(id, question.map(Box::new))),
                Err(e) => emit(*current, Event::Failed(e.to_string())),
            }
        }
        if let Some((edit, mode)) = align {
            match photo.align(&edit, mode) {
                Ok(found) => emit(*current, Event::Aligned(found)),
                Err(e) => emit(*current, Event::Failed(e.to_string())),
            }
        }
        let Some(request) = render else { continue };
        last = request.clone();
        let mut result = photo
            .denoise(engine, &request, |e| emit(*current, e))
            .and_then(|()| photo.render(engine, &request, |e| emit(*current, e)))
            .and_then(|()| photo.compare(engine, &request, |e| emit(*current, e)));
        if result.is_err() && photo.base.is_gpu() {
            // The GPU failed: continue on the CPU permanently.
            *engine = Engine::cpu();
            let source = photo.source.clone();
            result = photo
                .renew(engine, source, &request.edit)
                .and_then(|()| photo.render(engine, &request, |e| emit(*current, e)))
                .and_then(|()| photo.compare(engine, &request, |e| emit(*current, e)));
        }
        if let Err(e) = result {
            emit(*current, Event::Failed(e.to_string()));
        }
    }
}

#[cfg(test)]
#[path = "../../raw/tests/support/mod.rs"]
pub mod support;

#[cfg(test)]
mod tests {
    use rd_core::CropRect;

    use super::*;

    fn next(worker: &Worker) -> (u64, Event) {
        worker.events.recv_timeout(Duration::from_secs(30)).expect("answer of the background thread")
    }

    fn picture(worker: &Worker) -> (Rgba8Image, Option<Rect>, [usize; 2]) {
        match next(worker).1 {
            Event::Rendered { picture: Picture::Cpu(image), region, size, .. } => (image, region, size),
            Event::Failed(e) => panic!("{e}"),
            _ => panic!("CPU picture expected"),
        }
    }

    fn thumbnail(worker: &Worker) -> Option<Rgba8Image> {
        let Event::Summary { thumbnail, histogram, .. } = next(worker).1 else { panic!("summary expected") };
        assert!(histogram[0].iter().sum::<u32>() > 1000);
        thumbnail
    }

    #[test]
    fn opens_renders_and_survives_errors() {
        let path = std::env::temp_dir().join(format!("rd-worker-{}.dng", std::process::id()));
        std::fs::write(&path, support::dng(1200, 800, 6, |_, _| [0.2, 0.15, 0.1])).unwrap();
        let worker = Worker::start(Engine::cpu(), || {});
        let plain = RenderRequest::default();
        let render = |request: &RenderRequest| worker.send(Command::Render(request.clone()));

        worker.send(Command::Open { id: 1, path: "does-not-exist.dng".into(), request: plain.clone() });
        assert!(matches!(next(&worker), (1, Event::Failed(_))));

        worker.send(Command::Open { id: 2, path: path.clone(), request: plain.clone() });
        assert!(
            matches!(next(&worker), (2, Event::Opened(o)) if o.lens.is_none() && o.as_shot.kelvin > 2000.0)
        );
        let (normal, _, size) = picture(&worker);
        assert_eq!((normal.width, normal.height, size), (800, 1200, [800, 1200]));
        assert_eq!(thumbnail(&worker).unwrap().height, 512);

        // Smaller and without thumbnail while dragging, then the full view again.
        let edit = EditState { exposure: 1.0, ..Default::default() };
        let mut request = RenderRequest { edit, draft: true, ..plain };
        render(&request);
        assert_eq!(picture(&worker).0.height, 900);
        assert!(thumbnail(&worker).is_none());
        request.draft = false;
        render(&request);
        let (bright, ..) = picture(&worker);
        assert_eq!(bright.width, 800);
        assert!(bright.data[0] > normal.data[0]);
        thumbnail(&worker);

        // When zoomed in, the region comes first, then the background.
        let region = Rect { x: 100, y: 200, width: 300, height: 250 };
        request.region = Some(region);
        render(&request);
        let (part, position, _) = picture(&worker);
        assert_eq!((part.width, part.height, position), (300, 250, Some(region)));
        assert_eq!(picture(&worker).1, None);
        thumbnail(&worker);

        // A second picture to compare with comes only when it changes.
        request.compare = Some(EditState::default());
        render(&request);
        assert_eq!(picture(&worker).1, Some(region));
        assert_eq!(picture(&worker).1, None);
        thumbnail(&worker);
        let compared = |worker: &Worker| match next(worker).1 {
            Event::Compared { picture: Picture::Cpu(image), region } => (image, region),
            _ => panic!("picture to compare with expected"),
        };
        let (dark, position) = compared(&worker);
        assert_eq!((dark.width, position), (300, Some(region)));
        assert!(dark.data[0] < part.data[0]);
        assert_eq!(compared(&worker).0, normal);
        request.edit.exposure = 1.0001;
        render(&request);
        assert_eq!((picture(&worker).1, picture(&worker).1), (Some(region), None));
        thumbnail(&worker);
        // With a repair both need their own aligned picture. The repair is missing in the second.
        let spot = Spot {
            mode: rd_core::SpotMode::Clone,
            points: vec![[0.5, 0.5]],
            radius: 0.02,
            feather: 40.0,
            opacity: 100.0,
            offset: [0.1, 0.0],
            fill: None,
        };
        let without = request.clone();
        request.edit.spots = vec![spot];
        request.compare = Some(EditState { exposure: -1.0, ..Default::default() });
        render(&request);
        assert_eq!((picture(&worker).1, picture(&worker).1), (Some(region), None));
        thumbnail(&worker);
        assert!(compared(&worker).0.data[0] < dark.data[0]);
        assert_eq!(compared(&worker).1, None);
        request = RenderRequest { compare: None, ..without };
        request.edit.exposure = 1.0;
        render(&request);
        assert_eq!((picture(&worker).1, picture(&worker).1), (Some(region), None));
        thumbnail(&worker);

        // Switching the backend keeps edit and region.
        worker.send(Command::UseEngine(Engine::cpu()));
        let again = picture(&worker);
        assert_eq!((again.0, again.1), (part, Some(region)));
        picture(&worker);
        thumbnail(&worker);

        // After cropping the picture is smaller, the old region gets clipped.
        let rect = CropRect { cx: 0.5, cy: 0.5, width: 0.25, height: 0.25 };
        request.edit.crop = CropEdit { rect: Some(rect), ..Default::default() };
        render(&request);
        let (part, position, size) = picture(&worker);
        assert_eq!(size, [200, 300]);
        assert_eq!(position, Some(Rect { x: 100, y: 200, width: 100, height: 100 }));
        assert_eq!((part.width, part.height), (100, 100));
        picture(&worker);
        thumbnail(&worker);

        worker.send(Command::PickNeutral { x: 0.5, y: 0.5 });
        assert!(matches!(next(&worker), (2, Event::PickedNeutral(_))));

        worker.send(Command::Automatic { edit: EditState::default(), kind: Automatic::Light });
        assert!(matches!(next(&worker), (2, Event::Automatic(Found::Light(l))) if l.exposure != 0.0));

        // A flat area has no lines, the answer comes anyway.
        worker.send(Command::Align { edit: EditState::default(), mode: Mode::Full });
        assert!(matches!(next(&worker), (2, Event::Aligned(None))));

        // While cropping the view shows the whole picture, whatever the frame looks like.
        request.backdrop = true;
        request.region = None;
        render(&request);
        assert_eq!(picture(&worker).2, [800, 1200]);
        thumbnail(&worker);
        std::fs::remove_file(path).unwrap();
    }

    /// The result of a model replaces the pixels, and everything can be switched back.
    #[test]
    fn noise_is_removed_and_comes_back() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.dng");
        std::fs::write(&path, support::dng(640, 480, 1, |_, _| [0.1; 3])).unwrap();
        let worker = Worker::start(Engine::cpu(), || ());
        let request = |strength: Option<f32>, compare: bool| {
            let mut edit = EditState::default();
            edit.noise.ai = strength.map(|strength| AiNoise { model: DenoiseModel::Rawnind, strength });
            let compare = compare.then(|| edit.before());
            RenderRequest { edit, compare, ..Default::default() }
        };
        // Brightness of the next picture, and whether a model was asked for before.
        let shown = |compared: bool| {
            let (mut asked, start) = (false, Instant::now());
            let mut main = None;
            loop {
                assert!(start.elapsed() < Duration::from_secs(20));
                let picture = match worker.poll() {
                    Some((_, Event::Noisy(DenoiseModel::Rawnind))) => {
                        asked = true;
                        continue;
                    }
                    Some((_, Event::Rendered { picture, .. })) => (false, picture),
                    Some((_, Event::Compared { picture, .. })) => (true, picture),
                    Some((_, Event::Failed(e))) => panic!("{e}"),
                    _ => {
                        std::thread::sleep(Duration::from_millis(2));
                        continue;
                    }
                };
                let (second, Picture::Cpu(image)) = picture else { panic!() };
                let middle = image.data[(image.height / 2 * image.width + image.width / 2) as usize * 4 + 1];
                match (compared, second) {
                    (true, false) => main = Some(middle),
                    (false, false) => return (middle, None, asked),
                    (_, true) => return (main.unwrap(), Some(middle), asked),
                }
            }
        };
        worker.send(Command::Open { id: 1, path, request: request(None, false) });
        let (noisy, _, asked) = shown(false);
        assert!(!asked);
        // Until the result is there the photo stays as it is, and it is asked for only once.
        worker.send(Command::Render(request(Some(100.0), false)));
        assert_eq!(shown(false), (noisy, None, true));
        worker.send(Command::Render(request(Some(100.0), false)));
        assert_eq!(shown(false), (noisy, None, false));
        let bright = [0.15f32, 0.3, 0.1875].map(half::f16::from_f32);
        worker.send(Command::Denoised { model: DenoiseModel::Rawnind, clean: vec![bright; 640 * 480] });
        let (clean, _, _) = shown(false);
        assert!(clean > noisy + 30, "{clean} {noisy}");
        worker.send(Command::Render(request(Some(50.0), false)));
        let (half, _, asked) = shown(false);
        assert!(half > noisy + 10 && half + 10 < clean && !asked);
        // The state before still has its noise.
        worker.send(Command::Render(request(Some(100.0), true)));
        assert_eq!(shown(true), (clean, Some(noisy), false));
        worker.send(Command::Render(request(None, false)));
        assert_eq!(shown(false), (noisy, None, false));
    }
}

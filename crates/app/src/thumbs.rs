//! Thumbnails as textures: only for what is visible and nearby, the rest is in the cache.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use eframe::egui::{ColorImage, Context, TextureHandle, TextureOptions};
use rd_core::{EditState, Lut};
use rd_library::PhotoEntry;
use rd_pipeline::{Clipping, Histogram, Rgba8Image, histogram};
use rd_previews::image::RgbImage;
use rd_previews::{Cache, Job, Previews};

/// About 200 MB of graphics memory. More are kept only if so many are visible and around that.
const MAX_TEXTURES: usize = 300;
/// Kept in addition to those, so that not every step throws something away.
const SPARE: usize = 60;
const MAX_WANTED: usize = 200;
/// Up to this many photos the cache is filled in advance.
const MAX_AHEAD: usize = 5000;
/// More uploads per frame would make scrolling stutter.
const UPLOADS_PER_FRAME: usize = 6;

enum State {
    Missing,
    Ready { texture: TextureHandle, used: u64, histogram: Box<Histogram> },
    Failed(String),
}

pub enum Thumb<'a> {
    Loading,
    Ready(&'a TextureHandle),
    Failed(&'a str),
}

pub struct Thumbs {
    previews: Previews<(ColorImage, Box<Histogram>)>,
    generation: u64,
    states: Vec<State>,
    /// Counts how often a thumbnail was invalidated. A result that was on its way at that time still
    /// shows the old edit and is dropped.
    revisions: Vec<u16>,
    ready: usize,
    frame: u64,
    wanted: Vec<usize>,
    /// Shared with the threads that prepare the pictures.
    look: Arc<Mutex<Look>>,
    /// Pictures sent to the graphics card so far, only for performance measurements.
    pub uploads: usize,
}

fn locked(look: &Mutex<Look>) -> MutexGuard<'_, Look> {
    look.lock().unwrap_or_else(PoisonError::into_inner)
}

/// How pictures are shown on the screen.
#[derive(Default, Clone)]
struct Look {
    /// Converts to the colors of the monitor.
    monitor: Option<Arc<Lut>>,
    clipping: Clipping,
}

impl Look {
    /// Picture for the screen from three or four bytes per pixel, and its histogram.
    fn image(&self, size: [usize; 2], data: &[u8]) -> (ColorImage, Box<Histogram>) {
        let channels = data.len() / (size[0] * size[1]).max(1);
        let rgba: Vec<u8> =
            data.chunks_exact(channels.max(3)).flat_map(|p| [p[0], p[1], p[2], 255]).collect();
        let mut image = Rgba8Image { width: size[0] as u32, height: size[1] as u32, data: rgba };
        let histogram = Box::new(histogram(&image));
        if self.clipping != Clipping::default() || self.monitor.is_some() {
            for p in image.data.as_chunks_mut::<4>().0 {
                let color = self.clipping.mark([p[0], p[1], p[2]].map(|v| f32::from(v) / 255.0));
                let color = self.monitor.as_ref().map_or(color, |m| m.apply(color));
                (0..3).for_each(|c| p[c] = (color[c] * 255.0 + 0.5) as u8);
            }
        }
        (ColorImage::from_rgba_unmultiplied(size, &image.data), histogram)
    }
}

impl Thumbs {
    pub fn new(ctx: &Context) -> Self {
        let ctx = ctx.clone();
        // Tests must not touch the user's cache.
        let cache = if cfg!(test) { None } else { Cache::in_user_dir() };
        let look: Arc<Mutex<Look>> = Arc::default();
        let prepare = {
            let look = look.clone();
            move |image: RgbImage| {
                let size = [image.width() as usize, image.height() as usize];
                let look = locked(&look).clone();
                look.image(size, image.as_raw())
            }
        };
        Self {
            previews: Previews::start(cache, prepare, move || ctx.request_repaint()),
            generation: 0,
            states: Vec::new(),
            revisions: Vec::new(),
            ready: 0,
            frame: 0,
            wanted: Vec::new(),
            look,
            uploads: 0,
        }
    }

    fn job(&self, index: usize, photos: &[PhotoEntry], edit: EditState) -> Job {
        Job { id: self.id(index), photo: photos[index].clone(), edit }
    }

    fn id(&self, index: usize) -> u64 {
        (self.generation << 48) | (u64::from(self.revisions[index]) << 32) | index as u64
    }

    pub fn set_monitor(&mut self, monitor: Option<Arc<Lut>>) {
        locked(&self.look).monitor = monitor;
        (0..self.states.len()).for_each(|i| self.invalidate(i));
    }

    /// Marks areas without detail in all thumbnails.
    pub fn set_clipping(&mut self, clipping: Clipping) {
        locked(&self.look).clipping = clipping;
        (0..self.states.len()).for_each(|i| self.invalidate(i));
    }

    pub fn histogram(&self, index: usize) -> Option<&Histogram> {
        match self.states.get(index)? {
            State::Ready { histogram, .. } => Some(histogram),
            _ => None,
        }
    }

    /// `old` are the previous photos. Pictures that are still needed are kept.
    pub fn set_photos(&mut self, photos: &[PhotoEntry], old: &[PhotoEntry]) {
        self.generation += 1;
        let mut kept: HashMap<&PhotoEntry, State> = old
            .iter()
            .zip(self.states.drain(..))
            .filter(|(_, state)| matches!(state, State::Ready { .. }))
            .collect();
        self.states = photos.iter().map(|p| kept.remove(p).unwrap_or(State::Missing)).collect();
        self.revisions = vec![0; self.states.len()];
        self.ready = self.states.iter().filter(|s| matches!(s, State::Ready { .. })).count();
        self.wanted.clear();
        self.previews.want(Vec::new());
        // Reading ahead a whole catalog would keep the network busy for hours.
        let ahead = if photos.len() <= MAX_AHEAD { photos.len() } else { 0 };
        self.previews.fill_cache((0..ahead).map(|i| self.job(i, photos, EditState::default())).collect());
    }

    pub fn receive(&mut self, ctx: &Context) {
        self.frame += 1;
        let mut left = UPLOADS_PER_FRAME;
        while left > 0 {
            let Some(done) = self.previews.poll() else { return };
            let index = (done.id & u64::from(u32::MAX)) as usize;
            if index >= self.states.len() || done.id != self.id(index) {
                continue;
            }
            if matches!(self.states[index], State::Ready { .. }) {
                continue;
            }
            left -= 1;
            self.states[index] = match done.result {
                Ok((image, histogram)) => {
                    let texture = ctx.load_texture("preview", image, TextureOptions::LINEAR);
                    self.ready += 1;
                    self.uploads += 1;
                    State::Ready { texture, used: self.frame, histogram }
                }
                Err(e) => State::Failed(e),
            };
        }
        // Maybe more is waiting.
        ctx.request_repaint();
    }

    pub fn get(&mut self, index: usize) -> Thumb<'_> {
        match &mut self.states[index] {
            State::Missing => Thumb::Loading,
            State::Ready { texture, used, .. } => {
                *used = self.frame;
                Thumb::Ready(texture)
            }
            State::Failed(e) => Thumb::Failed(e),
        }
    }

    /// The thumbnail no longer matches the edit and is requested again.
    pub fn invalidate(&mut self, index: usize) {
        if matches!(self.states[index], State::Ready { .. }) {
            self.ready -= 1;
        }
        self.states[index] = State::Missing;
        self.revisions[index] = self.revisions[index].wrapping_add(1);
        self.wanted.retain(|i| *i != index);
    }

    /// Freshly developed picture from the single view.
    pub fn set(&mut self, ctx: &Context, index: usize, image: &Rgba8Image) {
        let size = [image.width as usize, image.height as usize];
        let (image, new) = locked(&self.look).image(size, &image.data);
        match &mut self.states[index] {
            State::Ready { texture, used, histogram } => {
                texture.set(image, TextureOptions::LINEAR);
                (*used, *histogram) = (self.frame, new);
            }
            state => {
                let texture = ctx.load_texture("preview", image, TextureOptions::LINEAR);
                *state = State::Ready { texture, used: self.frame, histogram: new };
                self.ready += 1;
            }
        }
    }

    /// `order` starts with the most important. Call once per frame, after all `get`.
    pub fn request(
        &mut self,
        photos: &[PhotoEntry],
        order: impl Iterator<Item = usize>,
        edit: impl Fn(usize) -> EditState,
    ) {
        let mut near = 0;
        let mut wanted = Vec::new();
        for i in order {
            near += 1;
            match self.states.get_mut(i) {
                // Whatever is about to become visible must not be thrown away.
                Some(State::Ready { used, .. }) => *used = self.frame,
                Some(State::Missing) if wanted.len() < MAX_WANTED => wanted.push(i),
                _ => {}
            }
        }
        if wanted != self.wanted {
            self.previews.want(wanted.iter().map(|i| self.job(*i, photos, edit(*i))).collect());
            self.wanted = wanted;
        }
        self.evict(MAX_TEXTURES.max(near + SPARE));
    }

    /// Nothing visible is missing any more.
    pub fn idle(&self) -> bool {
        !self.states.is_empty() && self.wanted.is_empty()
    }

    fn evict(&mut self, max: usize) {
        if self.ready <= max {
            return;
        }
        let mut old: Vec<(u64, usize)> = self
            .states
            .iter()
            .enumerate()
            .filter_map(|(i, s)| match s {
                State::Ready { used, .. } if *used < self.frame => Some((*used, i)),
                _ => None,
            })
            .collect();
        old.sort_unstable();
        // With some reserve, so that cleaning up is not needed every frame.
        for (_, index) in old.into_iter().take(self.ready - max + SPARE / 2) {
            self.states[index] = State::Missing;
            self.ready -= 1;
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use rd_library::{FolderSource, PhotoSource};

    use super::*;

    /// The edit of a photo often arrives while its first thumbnail is still being made.
    #[test]
    fn outdated_results_are_dropped() {
        let dir = tempfile::tempdir().unwrap();
        image::RgbImage::new(3000, 2000).save(dir.path().join("a.jpg")).unwrap();
        let photos = FolderSource::new(dir.path()).photos().unwrap();
        let ctx = Context::default();
        let mut thumbs = Thumbs::new(&ctx);
        thumbs.set_photos(&photos, &[]);
        thumbs.request(&photos, 0..1, |_| EditState::default());
        // Let the job start before the edit arrives.
        std::thread::sleep(Duration::from_millis(5));
        thumbs.invalidate(0);
        let mut turned = EditState::default();
        turned.crop.rotate(true);
        let start = Instant::now();
        while !matches!(thumbs.get(0), Thumb::Ready(_)) {
            assert!(start.elapsed() < Duration::from_secs(20));
            thumbs.request(&photos, 0..1, |_| turned.clone());
            thumbs.receive(&ctx);
            std::thread::sleep(Duration::from_millis(1));
        }
        let Thumb::Ready(texture) = thumbs.get(0) else { unreachable!() };
        let [width, height] = texture.resolution();
        assert!(height > width, "{width} x {height}");
    }
}

//! Thumbnails: background jobs that prefer what is visible, and a cache on disk.

mod cache;

use rd_i18n::tr;
use std::collections::{HashSet, VecDeque};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};

use image::RgbImage;
use rd_core::EditState;
use rd_library::PhotoEntry;
use rd_pipeline::Engine;

pub use cache::Cache;
pub use image;

/// Long edge of the thumbnails.
pub const EDGE: u32 = 512;

pub struct Job {
    /// Assigned by the caller, comes back with the result.
    pub id: u64,
    pub photo: PhotoEntry,
    /// Unedited photos show the camera's JPEG, edited ones are developed.
    pub edit: EditState,
}

pub struct Finished<T> {
    pub id: u64,
    pub result: Result<T, String>,
}

#[derive(Default)]
struct Queue {
    /// Visible ones, in order of importance.
    wanted: VecDeque<Job>,
    /// Rest of the folder, only fills the cache.
    background: VecDeque<Job>,
    /// In work or finished, but not picked up yet. They must not be started a second time.
    active: HashSet<u64>,
    stopped: bool,
}

struct Shared {
    queue: Mutex<Queue>,
    changed: Condvar,
    cache: Option<Cache>,
}

impl Shared {
    fn lock(&self) -> MutexGuard<'_, Queue> {
        self.queue.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

pub struct Previews<T> {
    shared: Arc<Shared>,
    results: Receiver<Finished<T>>,
}

impl<T: Send + 'static> Previews<T> {
    /// `prepare` runs in the background for every picture, `wake` is called after every result.
    pub fn start(
        cache: Option<Cache>,
        prepare: impl Fn(RgbImage) -> T + Send + Sync + 'static,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let shared = Arc::new(Shared { queue: Mutex::default(), changed: Condvar::new(), cache });
        let (sender, results) = channel();
        let wake: Arc<dyn Fn() + Send + Sync> = Arc::new(wake);
        let prepare: Arc<dyn Fn(RgbImage) -> T + Send + Sync> = Arc::new(prepare);
        // Enough to bridge the latency of network drives without slowing down development.
        let threads = std::thread::available_parallelism().map_or(4, |n| n.get() / 2).clamp(2, 8);
        for i in 0..threads {
            let (shared, sender, wake) = (shared.clone(), sender.clone(), wake.clone());
            let prepare = prepare.clone();
            std::thread::Builder::new()
                .name(format!("preview-{i}"))
                .spawn(move || work(&shared, &sender, &*prepare, &*wake))
                .expect("start thread");
        }
        if let Some(cache) = shared.cache.clone() {
            std::thread::spawn(move || cache.prune());
        }
        Self { shared, results }
    }

    /// Replaces all waiting jobs. Whatever is no longer visible is dropped.
    pub fn want(&self, jobs: Vec<Job>) {
        let mut queue = self.shared.lock();
        queue.wanted = jobs.into_iter().filter(|j| !queue.active.contains(&j.id)).collect();
        drop(queue);
        self.shared.changed.notify_all();
    }

    /// Replaces the jobs that run when there is nothing else to do.
    pub fn fill_cache(&self, jobs: Vec<Job>) {
        if self.shared.cache.is_some() {
            self.shared.lock().background = jobs.into();
            self.shared.changed.notify_all();
        }
    }

    pub fn poll(&self) -> Option<Finished<T>> {
        let done = self.results.try_recv().ok()?;
        self.shared.lock().active.remove(&done.id);
        Some(done)
    }
}

impl<T> Drop for Previews<T> {
    /// Running jobs end by themselves. They hold nothing that would have to be waited for.
    fn drop(&mut self) {
        self.shared.lock().stopped = true;
        self.shared.changed.notify_all();
    }
}

fn work<T>(shared: &Shared, results: &Sender<Finished<T>>, prepare: &dyn Fn(RgbImage) -> T, wake: &dyn Fn()) {
    loop {
        let mut queue = shared.lock();
        let (job, visible) = loop {
            if queue.stopped {
                return;
            }
            if let Some(job) = queue.wanted.pop_front() {
                queue.active.insert(job.id);
                break (job, true);
            }
            if let Some(job) = queue.background.pop_front() {
                break (job, false);
            }
            queue = shared.changed.wait(queue).unwrap_or_else(PoisonError::into_inner);
        };
        drop(queue);

        if visible {
            // An unexpected error in a decoder must not end the thread.
            let load = std::panic::AssertUnwindSafe(|| load(&job, shared.cache.as_ref()).map(prepare));
            let result = std::panic::catch_unwind(load).unwrap_or_else(|_| Err(tr("Decoder crashed").into()));
            if results.send(Finished { id: job.id, result }).is_err() {
                return;
            }
            wake();
        } else if shared.cache.as_ref().is_some_and(|c| !c.contains(&job.photo, &job.edit)) {
            let fill = std::panic::AssertUnwindSafe(|| load(&job, shared.cache.as_ref()));
            let _ = std::panic::catch_unwind(fill);
        }
    }
}

/// Thumbnail right away, without the queue. Comes from the cache if it is there.
pub fn thumbnail(photo: PhotoEntry, edit: EditState, cache: Option<&Cache>) -> Result<RgbImage, String> {
    load(&Job { id: 0, photo, edit }, cache)
}

fn load(job: &Job, cache: Option<&Cache>) -> Result<RgbImage, String> {
    if let Some(image) = cache.and_then(|c| c.load(&job.photo, &job.edit)) {
        return Ok(image);
    }
    let image = create(job)?;
    if let Some(cache) = cache {
        // Full disk or missing permissions: then there is simply no cache.
        let _ = cache.store(&job.photo, &job.edit, &image);
    }
    Ok(image)
}

/// Quarter turns and mirroring if there is nothing else. The picture from the camera is enough then,
/// developing hundreds of raw files after rotating them would take minutes.
fn only_turned(edit: &EditState) -> Option<(u8, bool)> {
    let mut plain = edit.clone();
    (plain.crop.turns, plain.crop.flip) = (0, false);
    // The camera has already corrected its picture.
    plain.lens.enabled = None;
    (plain == EditState::default()).then_some((edit.crop.turns % 4, edit.crop.flip))
}

fn create(job: &Job) -> Result<RgbImage, String> {
    let path = &job.photo.path;
    if let Some((turns, flip)) = only_turned(&job.edit)
        && let Some(image) = rd_raw::load_preview(path).map_err(|e| e.to_string())?
    {
        let small =
            if image.width().max(image.height()) > EDGE { image.thumbnail(EDGE, EDGE) } else { image };
        let turned = match turns {
            1 => small.rotate90(),
            2 => small.rotate180(),
            3 => small.rotate270(),
            _ => small,
        };
        return Ok(if flip { turned.fliph() } else { turned }.into_rgb8());
    }
    // Edited or without embedded preview: develop it ourselves.
    let source = rd_raw::load(path).map_err(|e| e.to_string())?;
    let developed = Engine::cpu()
        .prepare(&source, &rd_lens::geometry(&source, &job.edit), &job.edit.spots, Some(EDGE))
        .and_then(|p| p.render(&job.edit))
        .map_err(|e| e.to_string())?;
    let rgb = developed.data.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect();
    RgbImage::from_raw(developed.width, developed.height, rgb)
        .ok_or_else(|| tr("Picture size is wrong").into())
}

#[cfg(test)]
#[path = "../../raw/tests/support/mod.rs"]
mod support;

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use rd_library::{FolderSource, PhotoSource};

    use super::*;

    #[test]
    fn creates_previews_and_reports_errors() {
        let dir = tempfile::tempdir().unwrap();
        // Without embedded preview, portrait: has to be developed and rotated.
        std::fs::write(dir.path().join("a.dng"), support::dng(1200, 800, 6, |_, _| [0.2; 3])).unwrap();
        RgbImage::from_pixel(1000, 500, image::Rgb([9, 200, 9])).save(dir.path().join("b.jpg")).unwrap();
        std::fs::write(dir.path().join("c.arw"), b"broken").unwrap();
        let photos = FolderSource::new(dir.path()).photos().unwrap();

        let cache = Cache::new(dir.path().join("cache")).unwrap();
        let previews = Previews::start(Some(cache.clone()), |image| image, || {});
        let jobs = photos
            .iter()
            .enumerate()
            .map(|(i, p)| Job { id: i as u64, photo: p.clone(), edit: EditState::default() })
            .collect();
        previews.want(jobs);
        let mut done: Vec<Finished<RgbImage>> =
            (0..3).map(|_| previews.results.recv_timeout(Duration::from_secs(30)).unwrap()).collect();
        done.sort_by_key(|d| d.id);
        assert_eq!(done[0].result.as_ref().unwrap().dimensions(), (341, 512));
        assert_eq!(done[1].result.as_ref().unwrap().dimensions(), (512, 256));
        assert!(done[2].result.is_err());
        assert!(
            cache.contains(&photos[0], &EditState::default())
                && cache.contains(&photos[1], &EditState::default())
                && !cache.contains(&photos[2], &EditState::default())
        );
    }

    #[test]
    fn background_jobs_only_fill_the_cache() {
        let dir = tempfile::tempdir().unwrap();
        RgbImage::new(20, 10).save(dir.path().join("a.png")).unwrap();
        let photo = FolderSource::new(dir.path()).photos().unwrap().remove(0);
        let cache = Cache::new(dir.path().join("cache")).unwrap();
        let previews = Previews::start(Some(cache.clone()), |image| image, || {});
        previews.fill_cache(vec![Job { id: 1, photo: photo.clone(), edit: EditState::default() }]);
        let start = std::time::Instant::now();
        while !cache.contains(&photo, &EditState::default()) {
            assert!(start.elapsed() < Duration::from_secs(30));
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(previews.poll().is_none());
    }

    /// Asking again for a picture that is ready but not picked up yet must not start it again.
    #[test]
    fn nothing_is_loaded_twice() {
        let dir = tempfile::tempdir().unwrap();
        RgbImage::new(20, 10).save(dir.path().join("a.png")).unwrap();
        let photo = FolderSource::new(dir.path()).photos().unwrap().remove(0);
        let (sender, loaded) = channel();
        let previews = Previews::start(None, move |_| _ = sender.send(()), || {});
        let want = || previews.want(vec![Job { id: 1, photo: photo.clone(), edit: EditState::default() }]);
        want();
        assert!(loaded.recv_timeout(Duration::from_secs(30)).is_ok());
        (0..3).for_each(|_| want());
        assert!(loaded.recv_timeout(Duration::from_millis(300)).is_err());
        // Whoever has picked it up may have it again.
        while previews.poll().is_none() {}
        want();
        assert!(loaded.recv_timeout(Duration::from_secs(30)).is_ok());
    }

    #[test]
    fn only_turned_photos_are_recognized() {
        let mut edit = EditState::default();
        assert_eq!(only_turned(&edit), Some((0, false)));
        edit.crop.rotate(false);
        assert_eq!(only_turned(&edit), Some((3, false)));
        edit.exposure = 0.1;
        assert_eq!(only_turned(&edit), None);
    }

    /// The turned preview has to look like the developed photo.
    #[test]
    fn turned_previews_match_the_developed_photo() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("a.jpg");
        let corner = |x: u32, y: u32| if x < 60 && y < 40 { [230, 30, 30] } else { [40, 90, 60] };
        RgbImage::from_fn(300, 200, |x, y| image::Rgb(corner(x, y))).save(&path).unwrap();
        let photo = FolderSource::new(dir.path()).photos().unwrap().remove(0);
        for (clockwise, flip) in [(true, false), (false, false), (true, true)] {
            let mut edit = EditState::default();
            edit.crop.flip = flip;
            edit.crop.rotate(clockwise);
            let quick = create(&Job { id: 0, photo: photo.clone(), edit: edit.clone() }).unwrap();
            edit.exposure = 0.001;
            let developed = create(&Job { id: 0, photo: photo.clone(), edit }).unwrap();
            assert_eq!(quick.dimensions(), developed.dimensions());
            for (x, y) in [(15, 15), (185, 15), (15, 285), (185, 285)] {
                let (a, b) = (quick.get_pixel(x, y), developed.get_pixel(x, y));
                assert!(a.0.iter().zip(b.0).all(|(a, b)| a.abs_diff(b) < 25), "{x} {y}: {a:?} {b:?}");
            }
        }
    }
}

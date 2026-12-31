//! Helpers for tests with the real window: screenshot and scroll measurement.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use eframe::egui::{self, ViewportCommand};
use rd_core::{Combine, Mask, MaskPart, Shape};

/// The last change, such as a mask, may still be on its way to the screen. Frames would be no measure,
/// some systems draw hundreds per second.
const SETTLE: Duration = Duration::from_millis(900);

/// Example for screenshots.
pub fn masks() -> Vec<Mask> {
    let shape = Shape::Radial { center: [0.45, 0.32], radius: [0.25, 0.14], angle: 20.0, feather: 50.0 };
    let part = |combine, shape| MaskPart { combine, inverted: false, shape };
    let bright = Shape::Luminance { low: 45.0, high: 100.0, feather: 20.0 };
    let sky = Shape::Linear { from: [0.5, 0.0], to: [0.5, 0.35] };
    vec![
        Mask {
            name: "Radial gradient 1".into(),
            parts: vec![part(Combine::Add, shape), part(Combine::Intersect, bright)],
            ..Default::default()
        },
        Mask {
            name: "Sky".into(),
            parts: vec![part(Combine::Add, sky)],
            enabled: false,
            ..Default::default()
        },
    ]
}

pub struct Screenshot {
    path: Option<PathBuf>,
    done: Arc<AtomicBool>,
    /// How long everything has been ready.
    ready: Option<Instant>,
}

impl Screenshot {
    pub fn new(path: PathBuf) -> Self {
        Self { path: Some(path), done: Arc::default(), ready: None }
    }

    /// `ready` reports whether everything visible has been loaded.
    pub fn update(&mut self, ctx: &egui::Context, ready: bool) {
        if self.done.load(Ordering::Acquire) {
            ctx.send_viewport_cmd(ViewportCommand::Close);
            return;
        }
        if !ready {
            self.ready = None;
            return;
        }
        ctx.request_repaint();
        if self.ready.get_or_insert_with(Instant::now).elapsed() < SETTLE {
            return;
        }
        let Some(path) = self.path.take() else { return };
        let (done, repaint) = (self.done.clone(), ctx.clone());
        let callback = egui::ScreenshotCallback::new(move |image| {
            let bytes: Vec<u8> = image.pixels().iter().flat_map(|p| p.to_array()).collect();
            let [w, h] = image.resolution().map(|v| v as u32);
            if let Err(e) = image::save_buffer(&path, &bytes, w, h, image::ExtendedColorType::Rgba8) {
                eprintln!("Screenshot failed: {e}");
            }
            done.store(true, Ordering::Release);
            repaint.request_repaint();
        });
        ctx.send_viewport_cmd(ViewportCommand::Screenshot(callback));
    }
}

/// Time for loading what is around the visible photos before counting.
const CALM: Duration = Duration::from_secs(4);
const COUNTING: Duration = Duration::from_secs(2);

/// Scrolls for 600 frames, about 40 points per frame, and then watches whether everything calms down.
#[derive(Default)]
pub struct ScrollTest {
    /// End of scrolling, and pictures loaded when counting began.
    stopped: Option<Instant>,
    loaded: Option<usize>,
    offset: f32,
    last: Option<Instant>,
    cpu: Vec<f32>,
    interval: Vec<f32>,
}

impl ScrollTest {
    /// Returns the next scroll position, `None` after the end.
    pub fn update(&mut self, ctx: &egui::Context, cpu_seconds: Option<f32>, uploads: usize) -> Option<f32> {
        let now = Instant::now();
        if let Some(stopped) = self.stopped {
            ctx.request_repaint_after(Duration::from_millis(100));
            if stopped.elapsed() > CALM {
                let before = *self.loaded.get_or_insert(uploads);
                if stopped.elapsed() > CALM + COUNTING {
                    println!("Pictures still being loaded while standing still: {}", uploads - before);
                    ctx.send_viewport_cmd(ViewportCommand::Close);
                }
            }
            return None;
        }
        if let Some(last) = self.last.replace(now) {
            self.interval.push((now - last).as_secs_f32() * 1e3);
            self.cpu.extend(cpu_seconds.map(|s| s * 1e3));
        }
        if self.interval.len() >= 600 {
            self.stopped = Some(now);
            for (name, values) in [("CPU time", &mut self.cpu), ("Frame interval", &mut self.interval)] {
                values.sort_by(f32::total_cmp);
                let at = |q: f32| values.get((values.len() as f32 * q) as usize).copied().unwrap_or_default();
                println!(
                    "{name}: Median {:.1} ms, 99 % {:.1} ms, Maximum {:.1} ms",
                    at(0.5),
                    at(0.99),
                    at(0.999)
                );
            }
            let late = self.interval.iter().filter(|ms| **ms > 25.0).count();
            println!("Late frames (over 25 ms): {late} of {}", self.interval.len());
            println!("Window: {:?}, pictures loaded: {uploads}", ctx.content_rect().size());
            ctx.request_repaint();
            return None;
        }
        self.offset += 40.0;
        ctx.request_repaint();
        Some(self.offset)
    }
}

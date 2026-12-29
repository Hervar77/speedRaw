//! Keeps the conversion to the colors of the monitor up to date.

use std::sync::Arc;
use std::sync::mpsc::{Receiver, channel};
use std::time::{Duration, Instant};

use eframe::egui;
use lrc_core::Lut;
use lrc_i18n::tr;

use crate::app::App;
use crate::settings::MonitorProfile;

/// How often to check whether the window is on another monitor.
const INTERVAL: Duration = Duration::from_secs(1);

#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Unknown,
    /// The system converts by itself.
    System,
    /// The monitor shows sRGB, or nothing is known about it.
    Unchanged,
    Converted,
}

struct Found {
    state: State,
    table: Option<Arc<Lut>>,
}

pub struct Screen {
    /// `None` shows sRGB unchanged.
    pub table: Option<Arc<Lut>>,
    state: State,
    /// Monitor the table belongs to.
    monitor: Option<String>,
    checked: Option<Instant>,
    pending: Option<Receiver<Found>>,
}

impl Default for Screen {
    fn default() -> Self {
        Self { table: None, state: State::Unknown, monitor: None, checked: None, pending: None }
    }
}

impl Screen {
    /// Look for the profile again, after the settings changed.
    pub fn forget(&mut self) {
        (self.monitor, self.checked) = (None, None);
    }

    pub fn description(&self) -> &'static str {
        match self.state {
            State::Unknown => "",
            State::System => tr("The system manages the colors of this monitor."),
            State::Unchanged => tr("Photos are shown as sRGB."),
            State::Converted => tr("Photos are converted to the profile of this monitor."),
        }
    }
}

fn find(setting: &MonitorProfile, icc: impl FnOnce() -> Option<Vec<u8>>) -> Found {
    let icc = match setting {
        MonitorProfile::Off => None,
        MonitorProfile::File(path) => std::fs::read(path).ok(),
        MonitorProfile::Automatic if lrc_display::is_managed_by_system() => {
            return Found { state: State::System, table: None };
        }
        MonitorProfile::Automatic => icc(),
    };
    let table = icc.and_then(|icc| lrc_display::table(&icc)).map(Arc::new);
    Found { state: if table.is_some() { State::Converted } else { State::Unchanged }, table }
}

impl App {
    pub fn update_screen(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        // Tests have no monitor, and screenshots must look the same everywhere.
        if cfg!(test) {
            return;
        }
        if let Some(found) = self.screen.pending.as_ref().and_then(|p| p.try_recv().ok()) {
            self.screen.pending = None;
            self.screen.state = found.state;
            if found.table != self.screen.table {
                self.screen.table = found.table;
                self.thumbs.set_monitor(self.screen.table.clone());
                self.render(false);
            }
        }
        if self.screen.pending.is_some() || self.screen.checked.is_some_and(|c| c.elapsed() < INTERVAL) {
            return;
        }
        self.screen.checked = Some(Instant::now());
        let monitor = frame.winit_window().and_then(|w| w.current_monitor()?.name()).unwrap_or_default();
        if self.screen.monitor.as_ref() == Some(&monitor) {
            return;
        }
        self.screen.monitor = Some(monitor.clone());
        let (sender, receiver) = channel();
        self.screen.pending = Some(receiver);
        let (setting, ctx) = (self.settings.monitor.clone(), ctx.clone());
        if cfg!(target_os = "linux") {
            // Asking a system service may take a while.
            std::thread::spawn(move || {
                let _ = sender.send(find(&setting, || lrc_display::profile(None, &monitor)));
                ctx.request_repaint();
            });
        } else {
            let _ = sender.send(find(&setting, || lrc_display::profile(Some(frame), &monitor)));
            ctx.request_repaint();
        }
    }
}

//! What the program remembers until the next start without being asked: the state of the
//! interface and the window. Its size and maximized state are kept by eframe, its position by eframe
//! or on Wayland by the desktop.

use std::collections::{BTreeMap, HashSet};
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use eframe::egui::{self, Id, Vec2, ViewportCommand, vec2};
use serde::{Deserialize, Serialize};
use winit::dpi::PhysicalPosition;
use winit::monitor::MonitorHandle;
use winit::window::Window;

use crate::app::{App, SIDE_WIDTH, Tab};
use crate::browser::CELL_SIZES;
use crate::filter::Sort;
use crate::settings;

const KEY: &str = "session";
/// How long after the start the desktop may still change the window.
const SETTLING: Duration = Duration::from_millis(1500);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    maximized: bool,
    /// Open at the end without the catalog.
    last_folder: Option<PathBuf>,
    folders_open: bool,
    pub side_width: f32,
    panel_open: bool,
    presets_open: bool,
    filmstrip_open: bool,
    tab: Tab,
    thumbnail_size: f32,
    sort: Sort,
    descending: bool,
    histogram_channel: usize,
    #[serde(rename = "expanded")]
    sections: Sections,
}

/// Expanded sections of the panels by their title.
type Sections = BTreeMap<String, bool>;

impl Default for Session {
    fn default() -> Self {
        Self {
            maximized: false,
            last_folder: None,
            folders_open: true,
            side_width: SIDE_WIDTH,
            panel_open: true,
            presets_open: true,
            filmstrip_open: true,
            tab: Tab::Edit,
            thumbnail_size: 220.0,
            sort: Sort::default(),
            descending: false,
            histogram_channel: 0,
            sections: Sections::new(),
        }
    }
}

pub fn file() -> Option<PathBuf> {
    settings::folder().map(|f| f.join("session.ron"))
}

/// Name under which the desktop keeps the state of the window.
#[cfg(target_os = "linux")]
fn desktop_file() -> Option<PathBuf> {
    settings::folder().map(|f| f.join("window-session"))
}

/// Lets the desktop put the window where it was. Call before the window is created.
pub fn prepare_window() {
    #[cfg(target_os = "linux")]
    {
        let id = desktop_file().and_then(|f| std::fs::read_to_string(f).ok());
        rd_display::window_session::remember(id.filter(|id| !id.is_empty()));
        winit::platform::wayland::set_before_first_commit(rd_display::window_session::begin);
    }
}

/// Whether the desktop has restored the window. Remembers the name for the next start.
fn restored_by_desktop() -> bool {
    #[cfg(target_os = "linux")]
    if let (Some(outcome), Some(file)) = (rd_display::window_session::outcome(), desktop_file()) {
        if std::fs::read_to_string(&file).ok().as_ref() != Some(&outcome.id) {
            let _ = std::fs::create_dir_all(file.parent().unwrap_or(&file));
            if let Err(e) = std::fs::write(&file, &outcome.id) {
                eprintln!("{}: {e}", file.display());
            }
        }
        return outcome.restored;
    }
    false
}

/// Waiting for the drive of the last folder.
pub struct Reopening {
    path: PathBuf,
    exists: Receiver<bool>,
    since: Instant,
}

/// Network drives that take longer than this do not hold up the start.
const PATIENCE: Duration = Duration::from_secs(3);

/// Where the window is.
#[derive(Default)]
pub struct Place {
    monitors: usize,
    fitted: bool,
    maximized: bool,
    /// The window was not maximized last time. GNOME maximizes large windows on its own at the start.
    keep_normal: Option<Instant>,
}

impl App {
    pub fn restore_session(&mut self, cc: &eframe::CreationContext<'_>) {
        if self.test_run {
            return;
        }
        let restored = restored_by_desktop();
        let Some(session) = cc.storage.and_then(|s| eframe::get_value::<Session>(s, KEY)) else { return };
        if let Some(window) = cc.winit_window() {
            self.window_place.keep_normal = (!session.maximized && !restored).then(Instant::now);
            show_on_a_monitor(window);
        }
        self.apply_session(session, &cc.egui_ctx);
    }

    pub fn apply_session(&mut self, session: Session, ctx: &egui::Context) {
        self.last_folder = session.last_folder;
        self.folders_open = session.folders_open;
        self.side_width = session.side_width;
        self.panel_open = session.panel_open;
        self.presets_open = session.presets_open;
        self.filmstrip_open = session.filmstrip_open;
        self.tab = session.tab;
        if self.tab == Tab::Colors {
            self.sliders = Tab::Colors;
        }
        self.grid.cell = session.thumbnail_size.clamp(*CELL_SIZES.start(), *CELL_SIZES.end());
        self.filter.sort = session.sort;
        self.filter.descending = session.descending;
        self.histogram_channel = session.histogram_channel.min(4);
        ctx.data_mut(|d| d.insert_temp(sections_id(), session.sections.clone()));
        self.sections = session.sections;
    }

    pub fn session(&self) -> Session {
        Session {
            maximized: self.window_place.maximized,
            last_folder: self.last_folder.clone(),
            folders_open: self.folders_open,
            side_width: self.side_width,
            panel_open: self.panel_open,
            presets_open: self.presets_open,
            filmstrip_open: self.filmstrip_open,
            // Cropping belongs to one photo.
            tab: if self.tab == Tab::Crop { self.sliders } else { self.tab },
            thumbnail_size: self.grid.cell,
            sort: self.filter.sort,
            descending: self.filter.descending,
            histogram_channel: self.histogram_channel,
            sections: self.sections.clone(),
        }
    }

    /// Opens the last folder again if it is still there. Otherwise the catalog appears as usual.
    pub fn reopen_last_folder(&mut self, ctx: &egui::Context) {
        let Some(path) = self.last_folder.clone() else { return };
        let (sender, exists) = channel();
        let (folder, ctx) = (path.clone(), ctx.clone());
        // Asking an unreachable network drive can take minutes.
        std::thread::spawn(move || {
            let _ = sender.send(folder.is_dir());
            ctx.request_repaint();
        });
        self.manage.show_at_start = false;
        self.loading = true;
        self.reopening = Some(Reopening { path, exists, since: Instant::now() });
    }

    pub fn receive_last_folder(&mut self, ctx: &egui::Context) {
        let Some(Reopening { path, exists, since }) = &self.reopening else { return };
        match exists.try_recv() {
            Ok(true) => {
                let path = path.clone();
                self.open_path(ctx, path);
            }
            Err(TryRecvError::Empty) if since.elapsed() < PATIENCE => {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
            _ => {
                self.reopening = None;
                self.loading = false;
                self.manage.show_at_start = true;
                self.show_catalog_at_start();
            }
        }
    }

    pub fn save_session(&self, storage: &mut dyn eframe::Storage) {
        if !self.test_run {
            eframe::set_value(storage, KEY, &self.session());
        }
    }

    pub fn update_session(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        self.sections = ctx.data(|d| d.get_temp(sections_id())).unwrap_or_default();
        if let Some(window) = frame.winit_window() {
            self.window_place.update(ctx, window);
        }
    }
}

impl Place {
    fn update(&mut self, ctx: &egui::Context, window: &Window) {
        let Some(monitor) = window.current_monitor() else { return };
        if self.keep_normal.is_some_and(|since| since.elapsed() > SETTLING) {
            self.keep_normal = None;
        }
        if self.keep_normal.is_some() && window.is_maximized() {
            self.keep_normal = None;
            window.set_maximized(false);
            ctx.request_repaint();
            return;
        }
        self.maximized = window.is_maximized();

        // The window may come from a larger monitor that has been unplugged.
        let monitors = monitors(window).len();
        let lost = monitors < self.monitors;
        self.monitors = monitors;
        if (self.fitted && !lost) || window.is_maximized() || window.fullscreen().is_some() {
            return;
        }
        self.fitted = true;
        let available = monitor.size().to_logical::<f32>(f64::from(ctx.pixels_per_point()));
        if let Some(size) = fit(ctx.content_rect().size(), vec2(available.width, available.height)) {
            ctx.send_viewport_cmd(ViewportCommand::InnerSize(size));
        }
    }
}

/// On X11 programs restore the position by themselves, but the monitor may be gone.
fn show_on_a_monitor(window: &Window) {
    let monitors = monitors(window);
    let (true, Ok(position)) = (cfg!(target_os = "linux"), window.outer_position()) else { return };
    let visible = monitors.iter().any(|m| {
        let (at, size) = (m.position(), m.size());
        let inside = |p: i32, start: i32, length: u32| p >= start && p < start + length as i32;
        inside(position.x + 40, at.x, size.width) && inside(position.y + 20, at.y, size.height)
    });
    if let (false, Some(monitor)) = (visible, window.primary_monitor().or(monitors.first().cloned())) {
        let at = monitor.position();
        window.set_outer_position(PhysicalPosition::new(at.x + 60, at.y + 60));
    }
}

/// Every connected monitor once. On Wayland the library may list one several times.
fn monitors(window: &Window) -> Vec<MonitorHandle> {
    let mut seen = HashSet::new();
    window.available_monitors().filter(|m| seen.insert(m.name())).collect()
}

/// New size for a window that is too large for its monitor.
fn fit(window: Vec2, monitor: Vec2) -> Option<Vec2> {
    let too_large = window.x > monitor.x || window.y > monitor.y;
    // Leave room for the bars of the desktop.
    (too_large && monitor.min_elem() > 0.0).then(|| window.min(monitor * 0.9))
}

fn sections_id() -> Id {
    Id::unique("sections")
}

/// Whether the section with this title was expanded last time.
pub fn was_open(ui: &egui::Ui, title: &str) -> Option<bool> {
    ui.data(|d| d.get_temp::<Sections>(sections_id())?.get(title).copied())
}

/// `openness` from 0 to 1, anything in between is an animation.
pub fn remember_open(ui: &egui::Ui, title: &str, openness: f32) {
    if openness == 0.0 || openness == 1.0 {
        ui.data_mut(|d| {
            d.get_temp_mut_or_default::<Sections>(sections_id()).insert(title.to_owned(), openness == 1.0)
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn oversized_windows_shrink() {
        let monitor = vec2(1280.0, 800.0);
        assert_eq!(fit(vec2(1200.0, 700.0), monitor), None);
        assert_eq!(fit(vec2(2400.0, 700.0), monitor), Some(vec2(1152.0, 700.0)));
        assert_eq!(fit(vec2(2400.0, 1300.0), monitor), Some(vec2(1152.0, 720.0)));
        assert_eq!(fit(vec2(2400.0, 1300.0), Vec2::ZERO), None);
    }

    /// Entries that no longer exist must not cost the user everything else.
    #[test]
    fn unknown_entries_are_skipped() {
        struct Memory(String);
        impl eframe::Storage for Memory {
            fn get_string(&self, _: &str) -> Option<String> {
                Some(self.0.clone())
            }
            fn set_string(&mut self, _: &str, value: String) {
                self.0 = value;
            }
            fn remove_string(&mut self, _: &str) {}
            fn flush(&mut self) {}
        }
        let old = r#"(tab:Info,edit_page:Basics,descending:true,sections:{"Detail":false,"Effects":false})"#;
        let session: Session = eframe::get_value(&Memory(old.into()), KEY).unwrap();
        assert!(session.descending && session.tab == Tab::Info && session.sections.is_empty());
    }

    #[test]
    fn session_survives() {
        let session = Session {
            maximized: true,
            tab: Tab::Info,
            sort: Sort::Rating,
            sections: [("Light".to_owned(), false)].into(),
            ..Session::default()
        };
        let text = serde_json::to_string(&session).unwrap();
        assert_eq!(serde_json::from_str::<Session>(&text).unwrap(), session);
        assert_eq!(serde_json::from_str::<Session>("{}").unwrap(), Session::default());
    }
}

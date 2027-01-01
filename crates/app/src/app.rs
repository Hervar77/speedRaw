//! State and layout of the window.

use rd_i18n::{mark, tr};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration, Instant};

use eframe::egui::{
    self, Align, CornerRadius, Frame, Key, Layout, Margin, Modifiers, Panel, Rect, RichText, ScrollArea, Ui,
    vec2,
};
use eframe::egui_wgpu::RenderState;
use rd_ai::Denoiser;
use rd_catalog::Scope;
use rd_core::{EditState, Geometry, PhotoInfo};
use rd_library::{PhotoEntry, folder_name};
use rd_pipeline::{Clipping, Engine, GpuContext, Histogram, Overlay, Picture, wgpu};
use rd_presets::Collection;
use rd_sidecar::{Flag, Label, Place, Record, Store};
use serde::{Deserialize, Serialize};

use crate::ai::Ai;
use crate::browser::{self, Badge, Grid, Items, Pick, filmstrip, navigate_filmstrip};
use crate::chrome::{self, Chrome};
use crate::compare::Compare;
use crate::crash::{self, Guard, Last};
use crate::crop;
use crate::denoising::Denoising;
use crate::export_dialog::ExportDialog;
use crate::filter::{Counts, Filter};
use crate::folder::{Folder, FolderLoader, Message, Origin, RecordResult, read_record};
use crate::history::History;
use crate::imprint;
use crate::info::Details;
use crate::library::{Ask, Library};
use crate::looks::Looks;
use crate::manage::{self, Manage, Purpose};
use crate::manual::Help;
use crate::menu::{About, menu_id};
use crate::offer::Offer;
use crate::panel::section;
use crate::proof::Proofing;
use crate::removing::Removing;
use crate::saver::{Done, Saver, Task};
use crate::screen::Screen;
use crate::selftest::{self, Screenshot, ScrollTest};
use crate::session;
use crate::settings::{self, Page, Settings};
use crate::smart::Smart;
use crate::survey::Survey;
use crate::theme;
use crate::thumbs::Thumbs;
use crate::tools::{Kind, Placing, Tools};
use crate::widgets::{Slider, decimal, flag_button, label_name, labels, rating};
use crate::worker::{Automatic, Command, Event, Opened, RenderRequest, Worker};
use crate::zoom::Zoom;
use crate::{Args, Backend, StartView};

pub const TITLE: &str = rd_core::APP_NAME;
/// How long after the last change the photo is saved.
const SAVE_DELAY: Duration = Duration::from_millis(800);

/// Width of the side panel at the first start.
pub const SIDE_WIDTH: f32 = 250.0;
/// Height of the bar above the photos.
const ACTION_ROW: f32 = 44.0;

pub const SHORTCUTS: &[(&str, &str)] = &[
    (mark("Arrow keys, Page Up/Down, Home, End"), mark("Select photo")),
    (mark("Enter or D"), mark("Develop photo")),
    (mark("G or Esc"), mark("Back to the library")),
    ("E", mark("Basic adjustments on/off")),
    ("K", mark("Curves and colors on/off")),
    (mark("Shift + P"), mark("Presets and history on/off")),
    (mark("Ctrl + Shift + C, Ctrl + Shift + V"), mark("Copy settings, paste to selected photos")),
    ("M", mark("Masks on/off, O shows the mask in red")),
    ("H", mark("Healing on/off")),
    (mark("Shift + mouse wheel"), mark("Size of brush and healing, Alt erases")),
    (mark("Del"), mark("Remove selected mask or repair")),
    ("C", mark("Crop, Enter applies, Esc cancels")),
    ("V", mark("Before/after")),
    ("S", mark("Soft proof on/off")),
    (mark("Ctrl + U"), mark("Adjust light automatically")),
    ("I", mark("Information on/off")),
    ("J", mark("Mark areas without detail on/off")),
    (mark("0 to 5"), mark("Rate all selected photos")),
    (mark("Ctrl + click, Shift + click, Ctrl + A"), mark("Select several photos")),
    ("N", mark("Compare 2 to 8 selected photos side by side")),
    (mark("Ctrl + F"), mark("Search")),
    (mark("R, Shift + R"), mark("Rotate selected photos right, left")),
    (mark("Right click on a photo"), mark("Albums, export, presets, transfer settings")),
    ("P, X, U", mark("Pick, reject, remove flag")),
    (mark("6 to 9"), mark("Red, yellow, green or blue label, once more removes it")),
    (mark("Ctrl + Z, Ctrl + Shift + Z"), mark("Undo, redo")),
    (mark("Ctrl + E"), mark("Export photo")),
    (mark("Space or Z"), mark("Switch between fit and 100 %")),
    (mark("Ctrl + ,"), mark("Settings")),
    (mark("+ and -"), mark("Zoom, in the library size of the thumbnails")),
    (mark("Mouse wheel"), mark("Zoom the photo smoothly, hold it down to move the photo")),
    ("F", mark("Filmstrip on/off")),
    ("F5", mark("Reload folder or sync catalog")),
    (mark("Ctrl + O"), mark("Open folder")),
    ("F1", mark("Manual and all keys")),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum View {
    Grid,
    Photo,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Tab {
    /// Light, color, effects, detail and optics.
    Edit,
    /// Tone curve, color mixer and color grading.
    Colors,
    Masks,
    Heal,
    Crop,
    Info,
}

/// Photo open in the single view.
pub struct Photo {
    pub path: PathBuf,
    /// Known once the file has been read.
    pub opened: Option<Opened>,
    /// Size after cropping and rotating, known after the first picture.
    pub size: Option<[usize; 2]>,
    pub error: Option<String>,
    /// Most recently requested region.
    pub region: Option<rd_core::Rect>,
    pub status: Option<(String, Duration)>,
    pub histogram: Option<Box<Histogram>>,
    /// Matches the picture shown last.
    pub geometry: Option<Arc<Geometry>>,
}

/// Stored data about a photo of the folder.
pub enum Saved {
    /// Sidecar not read yet.
    Pending,
    Known(Box<Record>),
    /// Unreadable. It is never overwritten, editing is locked.
    Broken(String),
}

/// Answer of a file dialog.
type Picked = (Purpose, PathBuf);

/// Slot for a picture whose texture is reused.
#[derive(Default)]
pub struct Layer {
    native: Option<egui::TextureId>,
    managed: Option<egui::TextureHandle>,
    pub shown: Option<(egui::TextureId, [usize; 2])>,
}

impl Layer {
    fn set(&mut self, ctx: &egui::Context, frame: &eframe::Frame, picture: Picture) {
        match picture {
            Picture::Gpu(texture) => {
                let Some(state) = frame.wgpu_render_state() else { return };
                let view = texture.create_view(&Default::default());
                let filter = wgpu::FilterMode::Linear;
                let mut renderer = state.renderer.write();
                let id = match self.native {
                    Some(id) => {
                        renderer.update_egui_texture_from_wgpu_texture(&state.device, &view, filter, id);
                        id
                    }
                    None => renderer.register_native_texture(&state.device, &view, filter),
                };
                self.native = Some(id);
                self.shown = Some((id, [texture.width() as usize, texture.height() as usize]));
            }
            Picture::Cpu(image) => {
                let size = [image.width as usize, image.height as usize];
                let image = egui::ColorImage::from_rgba_unmultiplied(size, &image.data);
                let options = egui::TextureOptions::LINEAR;
                let handle = match &mut self.managed {
                    Some(handle) => {
                        handle.set(image, options);
                        handle
                    }
                    None => self.managed.insert(ctx.load_texture("photo", image, options)),
                };
                self.shown = Some((handle.id(), size));
            }
        }
    }
}

pub struct App {
    pub worker: Worker,
    /// Present if the graphics card can compute.
    pub gpu: Option<Engine>,
    pub use_gpu: bool,
    picked: (Sender<Picked>, Receiver<Picked>),

    /// `Err` if the catalog could not be opened. Folders work anyway.
    pub library: Result<Library, String>,
    pub manage: Manage,
    /// Scope whose photos were requested last.
    pub wanted_scope: Option<Scope>,
    /// Saved, but not yet confirmed by the catalog.
    pub recent: HashMap<PathBuf, Box<Record>>,

    pub store: Store,
    loader: FolderLoader,
    pub loading: bool,
    pub folder: Option<Folder>,
    folder_error: Option<String>,
    /// Index of the selected photo in the list of all photos.
    pub selected: usize,
    /// Indices of the photos the filter shows, in display order.
    pub shown: Vec<usize>,
    /// Position of the selected photo in `shown`.
    pub place: Option<usize>,
    /// Multiple selection in the grid, always includes the selected photo.
    pub marked: BTreeSet<usize>,
    pub filter: Filter,
    /// Numbers for the filters, of all photos that are open.
    pub counts: Counts,
    /// Filter or data changed, `shown` has to be rebuilt.
    pub filter_changed: bool,
    pub thumbs: Thumbs,
    pub grid: Grid,
    /// Photos next to each other, instead of the grid.
    pub survey: Survey,
    reveal_in_filmstrip: bool,

    /// One entry per photo of the folder.
    pub records: Vec<Saved>,
    pub saver: Saver,
    /// Unsaved change to the selected photo.
    pub unsaved: Option<Instant>,
    pub histories: HashMap<PathBuf, History>,
    /// Message in the status bar, `true` for errors.
    pub notice: Option<(String, bool)>,

    pub view: View,
    pub photo: Option<Photo>,
    photo_id: u64,
    pub edit: EditState,
    pub fit: Layer,
    pub detail: Layer,
    pub detail_region: Option<rd_core::Rect>,
    pub zoom: Zoom,
    pub crop: Option<crop::Session>,
    pub turning: crop::Turning,
    pub compare: Compare,
    /// The key V switches this one on and off.
    pub last_compare: Compare,
    /// Position of the divider, 0 to 1.
    pub divider: f32,
    /// The photo before the edit, for comparing.
    pub before_fit: Layer,
    pub before_detail: Layer,
    pub before_region: Option<rd_core::Rect>,
    pub picking: bool,
    pub curve_channel: usize,
    /// Selected color in the color mixer and selected range in color grading.
    pub mixer_color: usize,
    pub grading_range: usize,
    pub looks: Looks,
    pub tools: Tools,
    pub ai: Ai,
    pub offer: Offer,
    pub smart: Smart,
    pub removing: Removing,
    pub settings: Settings,
    pub settings_open: bool,
    pub settings_page: Page,
    /// Series of exposures that are being merged.
    pub merging: usize,
    pub denoiser: Arc<Denoiser>,
    pub denoising: Denoising,
    pub screen: Screen,
    /// Until the start counts as successful.
    guard: Option<Guard>,
    /// Afterwards, until the program ends.
    started_guard: Option<Guard>,
    started: Instant,

    pub tab: Tab,
    /// Sliders used last, a closed tool leads back there.
    pub sliders: Tab,
    pub panel_open: bool,
    /// Presets, snapshots and history, at the left while developing.
    pub presets_open: bool,
    pub histogram_channel: usize,
    pub clipping: Clipping,
    pub details: Details,
    /// Edits before and after the last change to several photos, for undoing it.
    pub replaced: Vec<(PathBuf, [EditState; 2])>,
    /// `None` if the system draws the window frame.
    chrome: Option<Chrome>,
    pub folders_open: bool,
    /// Width of the side panel, changed by dragging its edge.
    pub side_width: f32,
    pub filmstrip_open: bool,
    /// Expanded sections of the panels by their title.
    pub sections: BTreeMap<String, bool>,
    pub window_place: session::Place,
    /// Folder outside the catalog that is or was open.
    pub last_folder: Option<PathBuf>,
    pub reopening: Option<session::Reopening>,
    /// For screenshots and measurements. Nothing is remembered then.
    pub test_run: bool,
    pub help: Help,
    pub about: About,
    pub export: ExportDialog,
    pub proofing: Proofing,
    pub watermark_preview: imprint::Preview,

    start_view: Option<StartView>,
    screenshot: Option<Screenshot>,
    scroll_test: Option<ScrollTest>,
}

impl App {
    pub fn new(cc: &eframe::CreationContext<'_>, args: Args, guard: Option<Guard>) -> Self {
        let ctx = cc.egui_ctx.clone();
        theme::apply(&ctx);
        // egui only does this after the window has appeared. With a light desktop, Windows then
        // leaves the title bar light until the window loses the focus.
        if let Some(window) = cc.winit_window() {
            window.set_theme(Some(winit::window::Theme::Dark));
        }
        let settings = Settings::load(settings::folder().as_deref());
        for file in rd_i18n::load(settings::folder().map(|f| f.join("languages")).as_deref()) {
            eprintln!("{file}");
        }
        rd_i18n::select(&settings.language);
        let gpu = cc.wgpu_render_state.as_ref().and_then(gpu_engine);
        let use_gpu = gpu.is_some() && args.backend == Backend::Auto && settings.use_gpu;
        let engine = gpu.clone().filter(|_| use_gpu).unwrap_or_else(Engine::cpu);
        // Tests must not touch the user's data.
        let denoiser = Arc::new(if cfg!(test) { Denoiser::default() } else { Denoiser::for_user(use_gpu) });
        let thumbs = Thumbs::new(&ctx);
        let wake = ctx.clone();
        // Tests must not touch the user's data folder.
        let store = if cfg!(test) { Store::new(None) } else { Store::for_user() };
        let saver_wake = ctx.clone();
        let library_wake = ctx.clone();
        let survey_wake = ctx.clone();
        let survey = Survey::start(denoiser.clone(), move || survey_wake.request_repaint());
        let own = || dirs::data_dir().map(|d| d.join(settings::FOLDER).join("catalog.sqlite"));
        let catalog = args.catalog.clone().or_else(|| if cfg!(test) { None } else { own() });
        let library =
            Library::open(catalog.as_deref(), store.clone(), move || library_wake.request_repaint());
        let mut export = ExportDialog::default();
        export.restore(&settings.export);
        let mut app = Self {
            worker: Worker::start(engine, move || wake.request_repaint()),
            gpu,
            use_gpu,
            picked: channel(),
            library,
            manage: Manage::new(args.path.is_none()),
            wanted_scope: None,
            recent: HashMap::new(),
            loader: FolderLoader::new(store.clone()),
            saver: Saver::start(store.clone(), denoiser.clone(), move || saver_wake.request_repaint()),
            denoiser,
            store,
            records: Vec::new(),
            unsaved: None,
            histories: HashMap::new(),
            notice: None,
            loading: false,
            folder: None,
            folder_error: None,
            selected: 0,
            shown: Vec::new(),
            place: None,
            marked: BTreeSet::new(),
            filter: Filter::default(),
            counts: Counts::default(),
            filter_changed: false,
            thumbs,
            grid: Grid::default(),
            survey,
            reveal_in_filmstrip: true,
            view: View::Grid,
            photo: None,
            photo_id: 0,
            edit: EditState::default(),
            fit: Layer::default(),
            detail: Layer::default(),
            detail_region: None,
            zoom: Zoom::default(),
            crop: None,
            turning: crop::Turning::default(),
            compare: match args.view {
                Some(StartView::SideBySide) => Compare::SideBySide,
                Some(StartView::Stacked) => Compare::Stacked,
                Some(StartView::Slider) => Compare::Slider,
                _ => Compare::Off,
            },
            last_compare: Compare::Before,
            divider: 0.5,
            before_fit: Layer::default(),
            before_detail: Layer::default(),
            before_region: None,
            picking: false,
            curve_channel: 0,
            mixer_color: 0,
            grading_range: 0,
            tools: Tools::default(),
            // Not on a simulated graphics card either, as in virtual machines.
            ai: Ai::new(&ctx, use_gpu),
            offer: Offer::default(),
            smart: Smart::default(),
            removing: Removing::default(),
            settings,
            settings_open: false,
            settings_page: Page::General,
            merging: 0,
            denoising: Denoising::default(),
            screen: Screen::default(),
            guard,
            started_guard: None,
            started: Instant::now(),
            looks: Looks::new(if cfg!(test) { Collection::new(None) } else { Collection::for_user() }),
            tab: Tab::Edit,
            sliders: Tab::Edit,
            panel_open: true,
            presets_open: true,
            histogram_channel: 0,
            clipping: Clipping::default(),
            details: Details::new(&ctx),
            replaced: Vec::new(),
            chrome: chrome::is_needed().then(Chrome::new),
            folders_open: true,
            side_width: SIDE_WIDTH,
            filmstrip_open: true,
            sections: BTreeMap::new(),
            window_place: session::Place::default(),
            last_folder: None,
            reopening: None,
            test_run: args.is_test_run(),
            help: Help::default(),
            about: About::default(),
            export,
            proofing: Proofing::default(),
            watermark_preview: Default::default(),
            start_view: args.view,
            screenshot: args.screenshot.map(Screenshot::new),
            scroll_test: args.scroll_test.then(ScrollTest::default),
        };
        app.restore_session(cc);
        crash::set_details(app.worker_name());
        if let Some(last) = app.guard.as_ref().map(|g| g.last).filter(|l| *l != Last::Clean) {
            let folder = crash::folder().unwrap_or_default();
            let text = match last {
                Last::FailedToStart => tr!(
                    "The last start failed, so everything runs on the CPU this time. Reports: {}",
                    folder.display()
                ),
                _ => tr!("The program did not end normally last time. Reports: {}", folder.display()),
            };
            app.notice = Some((text, last == Last::FailedToStart));
        }
        // First catch up with what happened in the folders since last time.
        app.ask(Ask::Overview);
        app.ask(Ask::Sync);
        if let Some(path) = args.path {
            app.open_path(&ctx, path);
        } else if app.guard.as_ref().is_none_or(|g| g.last != Last::FailedToStart) {
            // After a failed start, the folder itself may be the reason.
            app.reopen_last_folder(&ctx);
        }
        app
    }

    pub fn worker_name(&self) -> String {
        self.gpu.as_ref().map_or_else(|| "CPU".into(), Engine::name)
    }

    /// After a few seconds with a working window the start counts as successful.
    fn watch_start(&mut self, ctx: &egui::Context) {
        const PROBATION: Duration = Duration::from_secs(3);
        let Some(guard) = &mut self.guard else { return };
        match PROBATION.checked_sub(self.started.elapsed()) {
            Some(rest) if !rest.is_zero() => ctx.request_repaint_after(rest),
            _ => {
                guard.started();
                self.started_guard = self.guard.take();
            }
        }
    }

    pub fn photos(&self) -> &[PhotoEntry] {
        self.folder.as_ref().map_or(&[], |f| &f.photos)
    }

    /// Folder or photo.
    pub fn open_path(&mut self, ctx: &egui::Context, path: PathBuf) {
        if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("lrcat")) {
            return self.manage.lightroom.open(path);
        }
        self.finish_editing();
        self.loading = true;
        self.wanted_scope = None;
        self.reopening = None;
        self.manage.show_at_start = false;
        let ctx = ctx.clone();
        // Finish saving first, otherwise the new folder reads old sidecars.
        self.loader.load(path, self.saver.finished(), move || ctx.request_repaint());
    }

    pub fn pick(&self, ctx: &egui::Context, purpose: Purpose, folder: bool) {
        // The dialog has to be created on the main thread (macOS), waiting happens in the
        // background.
        let mut dialog = rfd::AsyncFileDialog::new();
        if let Some(open) = self.folder.as_ref().filter(|f| f.origin == Origin::Folder) {
            dialog = dialog.set_directory(&open.path);
        }
        let title = match (&purpose, folder) {
            (Purpose::Open, true) => tr("Open folder"),
            (Purpose::Open, false) => tr("Open photo"),
            (Purpose::MonitorProfile | Purpose::ProofProfile, _) => tr("Choose color profile (.icc or .icm)"),
            (Purpose::Watermark, _) => tr("Choose picture for the watermark"),
            (Purpose::ImportSource, _) => tr("Import photos from"),
            (Purpose::ImportTarget, _) => tr("Copy photos to"),
            (Purpose::Relocate(_), _) => tr("New location of the folder"),
            (Purpose::LightroomCatalog, _) => tr("Open Lightroom catalog"),
            (Purpose::LightroomFolder(_), _) => tr("Folder with the photos"),
        };
        dialog = dialog.set_title(title);
        if purpose == Purpose::Watermark {
            dialog = dialog
                .add_filter("PNG, JPEG, TIFF", &["png", "jpg", "jpeg", "tif", "tiff", "PNG", "JPG", "JPEG"]);
        }
        if purpose == Purpose::ProofProfile {
            dialog = dialog.add_filter("ICC", &["icc", "icm", "ICC", "ICM"]);
        }
        if purpose == Purpose::LightroomCatalog {
            dialog = dialog.add_filter("Lightroom Classic", &["lrcat"]);
        }
        let (sender, ctx) = (self.picked.0.clone(), ctx.clone());
        let deliver = move |file: Option<rfd::FileHandle>| {
            if let Some(file) = file {
                let _ = sender.send((purpose, file.path().to_owned()));
                ctx.request_repaint();
            }
        };
        if folder {
            let choice = dialog.pick_folder();
            std::thread::spawn(move || deliver(pollster::block_on(choice)));
        } else {
            let choice = dialog.pick_file();
            std::thread::spawn(move || deliver(pollster::block_on(choice)));
        }
    }

    fn receive_folder(&mut self, ctx: &egui::Context) {
        while let Some(message) = self.loader.poll() {
            match message {
                // A catalog scope has been opened in the meantime.
                _ if self.wanted_scope.is_some() => {}
                Message::Folder(result) => self.receive_photos(ctx, result.map(|f| *f), None),
                Message::Records(records) => {
                    for (index, record) in records {
                        self.set_record(index, record);
                    }
                }
            }
        }
    }

    /// Data from the sidecar. Whatever the user changed in the meantime takes precedence.
    fn set_record(&mut self, index: usize, result: RecordResult) {
        let Some(Saved::Pending) = self.records.get(index) else { return };
        self.filter_changed = true;
        self.records[index] = match result {
            Ok(record) => {
                let record = record.unwrap_or_default();
                if record.edit != EditState::default() {
                    self.thumbs.invalidate(index);
                }
                Saved::Known(Box::new(record))
            }
            Err(e) => Saved::Broken(e),
        };
    }

    /// New list of photos. `records` is the data from the catalog, for folders it follows later.
    pub fn receive_photos(
        &mut self,
        ctx: &egui::Context,
        result: Result<Folder, String>,
        records: Option<Vec<Record>>,
    ) {
        self.loading = false;
        match result {
            Ok(folder) => {
                self.folder_error = None;
                if folder.origin == Origin::Folder {
                    self.last_folder = Some(folder.path.clone());
                }
                self.finish_editing();
                let old = self.folder.take();
                let old_photos = old.as_ref().map_or(&[][..], |f| &f.photos);
                self.thumbs.set_photos(&folder.photos, old_photos);
                // Reading a folder again keeps selection and photo.
                let path = |i: usize| old_photos.get(i).map(|p| &p.path);
                let current = path(self.selected).cloned();
                let marked: HashSet<&PathBuf> = self.marked.iter().filter_map(|i| path(*i)).collect();
                let kept = folder.photos.iter().position(|p| Some(&p.path) == current.as_ref());
                self.marked = match marked.len() {
                    0 | 1 => BTreeSet::new(),
                    _ => (0..folder.photos.len())
                        .filter(|i| marked.contains(&folder.photos[*i].path))
                        .collect(),
                };
                let open = folder.open;
                self.selected = open.or(kept).unwrap_or(0);
                self.set_title(ctx, &folder.title);
                let same = old.as_ref().is_some_and(|f| f.origin == folder.origin);
                let catalog = records.is_some();
                self.records = match records {
                    None => folder.photos.iter().map(|_| Saved::Pending).collect(),
                    Some(records) => folder
                        .photos
                        .iter()
                        .zip(records)
                        .map(|(p, r)| Saved::Known(Box::new(self.newest(&p.path, r))))
                        .collect(),
                };
                self.offer.look(&self.store, &folder.photos, same);
                self.folder = Some(folder);
                self.ai_photos();
                self.place = None;
                if !same {
                    self.filter.clear();
                    self.end_content_search();
                }
                if let Some(rule) = self.manage.wanted_rule.take() {
                    self.end_content_search();
                    self.filter.use_rule(&rule);
                }
                self.refresh_shown();
                if same && catalog && kept.is_some() && open.is_none() {
                    // Only refreshed, the open photo stays as it is.
                    self.start_view = None;
                    return;
                }
                // Another folder may contain other edits.
                self.photo = None;
                self.histories.clear();
                self.reveal_in_filmstrip = true;
                if open.is_some() || (self.view == View::Photo && kept.is_some()) {
                    self.show_photo();
                } else {
                    self.show_grid();
                }
                match self.start_view.take() {
                    Some(StartView::Grid) => self.show_grid(),
                    Some(
                        StartView::Photo
                        | StartView::Edit
                        | StartView::SideBySide
                        | StartView::Stacked
                        | StartView::Slider,
                    ) => self.show_photo(),
                    Some(StartView::Search) => {
                        self.filter.text = "Reiterin mit roter Jacke".into();
                        self.search_content();
                    }
                    Some(view @ (StartView::Subject | StartView::Sky | StartView::Object)) => {
                        self.show_photo();
                        self.tab = Tab::Masks;
                        match view {
                            StartView::Object => self.object_click([0.5, 0.33], true, None),
                            StartView::Sky => self.start_smart(Placing { kind: Kind::Sky, combine: None }),
                            _ => self.start_smart(Placing { kind: Kind::Subject, combine: None }),
                        }
                    }
                    Some(StartView::Proof) => {
                        self.show_photo();
                        self.toggle_proof();
                    }
                    Some(StartView::PhotoInfo) => {
                        self.show_photo();
                        self.tab = Tab::Info;
                    }
                    Some(StartView::Heal) => {
                        self.show_photo();
                        self.tab = Tab::Heal;
                    }
                    Some(StartView::Masks) => {
                        self.show_photo();
                        self.tab = Tab::Masks;
                        self.edit.masks = selftest::masks();
                        self.tools.mask = Some(0);
                        self.render(false);
                    }
                    Some(StartView::Info) => {
                        self.marked = self.shown.iter().copied().skip(3).take(3).collect();
                        self.set_selected(self.shown[3.min(self.shown.len() - 1)]);
                    }
                    Some(StartView::Survey) => {
                        self.marked = self.shown.iter().copied().take(4).collect();
                        self.start_survey();
                    }
                    Some(StartView::Settings) => self.settings_open = true,
                    Some(StartView::SettingsExport) => {
                        (self.settings_open, self.settings_page) = (true, Page::Export);
                    }
                    Some(StartView::SettingsAi) => {
                        (self.settings_open, self.settings_page) = (true, Page::Ai);
                    }
                    Some(StartView::Menu) => egui::Popup::open_id(ctx, menu_id()),
                    Some(StartView::About) => self.about.open = true,
                    Some(StartView::Help) => self.help.open = true,
                    Some(StartView::Export) => self.export.open = true,
                    Some(StartView::CopySettings) => self.choose_copy(),
                    Some(StartView::NewAlbum) => self.act(browser::Action::NewAlbum),
                    Some(StartView::RemoveDialog) => self.act(browser::Action::RemoveFromCatalog),
                    Some(StartView::Import) => self.act(browser::Action::AddToCatalog),
                    Some(StartView::Zoom) => {
                        self.show_photo();
                        self.zoom.set_scale(
                            Rect::from_min_size(egui::Pos2::ZERO, vec2(1000.0, 700.0)),
                            vec2(6000.0, 4000.0),
                            1.0,
                            1.0 / ctx.pixels_per_point(),
                            egui::pos2(500.0, 350.0),
                        );
                    }
                    Some(view @ (StartView::Crop | StartView::CropGrid)) => {
                        if view == StartView::CropGrid {
                            self.turning = crop::Turning::Grid;
                        }
                        self.show_photo();
                        self.start_crop();
                    }
                    None => {}
                }
            }
            // The previous folder stays open.
            Err(e) => self.folder_error = Some(e),
        }
    }

    pub fn show_grid(&mut self) {
        self.finish_editing();
        self.view = View::Grid;
        self.grid.reveal = true;
    }

    pub fn show_photo(&mut self) {
        let Some(entry) = self.photos().get(self.selected) else { return };
        let path = entry.path.clone();
        self.view = View::Photo;
        if self.photo.as_ref().is_some_and(|p| p.path == path && p.error.is_none()) {
            return;
        }
        self.ensure_known(self.selected);
        self.edit = self.record().edit;
        self.histories.entry(path.clone()).or_insert_with(|| History::new(self.edit.clone()));
        self.photo_id += 1;
        self.fit.shown = None;
        self.detail.shown = None;
        self.before_fit.shown = None;
        self.before_detail.shown = None;
        self.leave_before();
        self.looks.preview = None;
        self.picking = false;
        if self.tab == Tab::Crop {
            self.tab = self.sliders;
        }
        let overlay = self.overlay(None);
        let request = RenderRequest {
            edit: self.settings.resolve(self.edit.clone()),
            overlay,
            compare: self.compare.is_double().then(|| self.compared()),
            ..Default::default()
        };
        self.worker.send(Command::Open { id: self.photo_id, path: path.clone(), request });
        self.photo = Some(Photo {
            path,
            opened: None,
            size: None,
            error: None,
            region: None,
            status: None,
            histogram: None,
            geometry: None,
        });
        self.tools.forget_photo();
        self.forget_smart();
        self.removing.cancel();
    }

    /// Stored data of the selected photo.
    fn record(&self) -> Record {
        match self.records.get(self.selected) {
            Some(Saved::Known(record)) => (**record).clone(),
            _ => Record::default(),
        }
    }

    /// Reason why the selected photo must not be edited.
    pub fn locked(&self) -> Option<&str> {
        match self.records.get(self.selected) {
            Some(Saved::Broken(e)) => Some(e),
            _ => None,
        }
    }

    /// Reads the sidecar of a photo if that has not happened yet.
    pub fn ensure_known(&mut self, index: usize) {
        if matches!(self.records.get(index), Some(Saved::Pending)) {
            // A single small file, waiting for it goes unnoticed.
            let record = read_record(&self.store, &self.photos()[index]);
            self.set_record(index, record);
        }
    }

    /// Changes the selected photo. It is saved shortly afterwards.
    pub fn change_record(&mut self, change: impl FnOnce(&mut Record)) {
        self.ensure_known(self.selected);
        if let Some(error) = self.locked() {
            self.notice = Some((error.to_owned(), true));
            return;
        }
        let Some(Saved::Known(record)) = self.records.get_mut(self.selected) else { return };
        let before = record.clone();
        change(record);
        if *record != before {
            self.unsaved = Some(Instant::now());
        }
    }

    /// Changes any photo and saves immediately.
    pub fn change_and_save(&mut self, index: usize, change: &impl Fn(&mut Record)) {
        self.ensure_known(index);
        match self.records.get_mut(index) {
            Some(Saved::Known(record)) => {
                let before = record.clone();
                change(record);
                if *record != before {
                    self.save_photo(index);
                }
            }
            Some(Saved::Broken(e)) => self.notice = Some((e.clone(), true)),
            _ => {}
        }
    }

    /// Takes over the slider values. `finished` completes a step for undo.
    pub fn edited(&mut self, finished: bool) {
        self.edited_as(finished, None);
    }

    /// `name` is for the list of steps.
    pub fn edited_as(&mut self, finished: bool, name: Option<String>) {
        self.leave_before();
        self.looks.preview = None;
        let edit = self.edit.clone();
        if finished && let Some(history) = self.photo.as_ref().and_then(|p| self.histories.get_mut(&p.path)) {
            history.push(&edit, name);
        }
        self.change_record(|record| record.edit = edit);
        if self.edit == EditState::default() {
            // Show the camera's JPEG again.
            self.thumbs.invalidate(self.selected);
        }
        self.render(!finished);
    }

    pub fn history(&self) -> Option<&History> {
        self.histories.get(&self.photo.as_ref()?.path)
    }

    pub fn step_history(&mut self, back: bool) {
        self.travel(|history| if back { history.undo() } else { history.redo() }.cloned());
    }

    /// Takes over another step of the history.
    pub fn travel(&mut self, to: impl FnOnce(&mut History) -> Option<EditState>) {
        let Some(path) = self.photo.as_ref().map(|p| &p.path) else { return };
        let Some(edit) = self.histories.get_mut(path).and_then(to) else { return };
        self.edit = edit.clone();
        self.leave_before();
        self.looks.preview = None;
        self.change_record(|record| record.edit = edit);
        if self.edit == EditState::default() {
            // Show the camera's JPEG again.
            self.thumbs.invalidate(self.selected);
        }
        self.render(false);
    }

    /// Saves whatever is still waiting right now.
    pub fn save(&mut self) {
        if self.unsaved.take().is_some() {
            self.save_photo(self.selected);
        }
    }

    fn save_photo(&mut self, index: usize) {
        if let (Some(entry), Some(Saved::Known(record))) = (self.photos().get(index), self.records.get(index))
        {
            let (photo, record) = (entry.path.clone(), record.clone());
            self.recent.insert(photo.clone(), record.clone());
            self.saver.send(Task::Save { photo, record });
        }
    }

    /// Before every change of the photo.
    pub fn finish_editing(&mut self) {
        self.end_crop(true);
        self.save();
    }

    fn receive_saved(&mut self, ctx: &egui::Context) {
        while let Some(done) = self.saver.poll() {
            match done {
                Done::Saved { photo, record, result } => {
                    let beside = matches!(result, Ok(Place::Beside | Place::Nowhere));
                    match &result {
                        Ok(Place::Fallback) => {
                            let text = tr(
                                "Saving next to the photo is not possible, the change is stored in the application folder",
                            );
                            self.notice = Some((text.into(), false));
                        }
                        Err(e) => {
                            self.notice = Some((tr!("{} not saved: {e}", folder_name(&photo), e), true));
                        }
                        // An earlier error has been resolved.
                        _ if self.notice.as_ref().is_some_and(|n| n.1) => self.notice = None,
                        _ => {}
                    }
                    // It is in the catalog even while the drive is missing.
                    if self.library.is_ok() {
                        self.ask(Ask::Saved { photo, record, beside });
                    } else {
                        self.recent.remove(&photo);
                    }
                }
                Done::Merged(result) => {
                    self.merging = self.merging.saturating_sub(1);
                    self.merged(ctx, result);
                }
                Done::Exported(result) => {
                    if let Some(notice) = self.export.finished(result) {
                        self.notice = Some(notice);
                    }
                }
            }
        }
    }

    /// Shows the new photo in the open list.
    fn merged(&mut self, ctx: &egui::Context, result: Result<PathBuf, String>) {
        let photo = match result {
            Ok(photo) => photo,
            Err(e) => {
                self.notice = Some((tr!("Not merged: {e}", e), true));
                return;
            }
        };
        self.notice = Some((tr!("Merged: {}", photo.file_name().unwrap_or_default().display()), false));
        match self.folder.as_ref().map(|f| (f.origin, f.path.clone())) {
            Some((Origin::Catalog(_), _)) => self.ask(Ask::Add(photo)),
            // Whoever is developing right now is not disturbed.
            Some((Origin::Folder, path)) if self.view == View::Grid && photo.parent() == Some(&path) => {
                self.open_path(ctx, path);
            }
            _ => {}
        }
    }

    /// Changes the selected photo without touching the multiple selection.
    pub fn set_selected(&mut self, index: usize) {
        if index != self.selected {
            self.finish_editing();
        }
        self.selected = index;
        self.place = self.shown.iter().position(|i| *i == index);
        self.reveal_in_filmstrip = true;
    }

    pub fn select(&mut self, index: usize) {
        self.mark(index, Pick::Single);
        self.grid.reveal = true;
        if self.view == View::Photo {
            self.show_photo();
        }
    }

    fn receive_pictures(&mut self, ctx: &egui::Context, frame: &eframe::Frame) {
        while let Some((id, event)) = self.worker.poll() {
            // Answers about photos that have already been left.
            let Some(photo) = self.photo.as_mut().filter(|_| id == self.photo_id) else { continue };
            match event {
                Event::Opened(opened) => photo.opened = Some(*opened),
                Event::Noisy(model) => self.denoise(ctx, model),
                Event::Rendered { picture, region, size, geometry, took, engine } => {
                    photo.geometry = Some(geometry);
                    if photo.size.replace(size).is_some_and(|old| old != size) {
                        // The old region no longer fits the new picture.
                        photo.region = None;
                        self.detail.shown = None;
                    }
                    let layer = if region.is_some() { &mut self.detail } else { &mut self.fit };
                    layer.set(ctx, frame, picture);
                    if region.is_some() {
                        self.detail_region = region;
                    }
                    if region.is_some() || photo.region.is_none() {
                        photo.status = Some((engine, took));
                    }
                }
                Event::Compared { picture, region } => {
                    let layer = if region.is_some() { &mut self.before_detail } else { &mut self.before_fit };
                    layer.set(ctx, frame, picture);
                    if region.is_some() {
                        self.before_region = region;
                    }
                }
                Event::Summary { thumbnail, histogram, masks } => {
                    photo.histogram = Some(histogram);
                    if let Some(masks) = masks {
                        self.tools.set_previews(ctx, &masks);
                    }
                    // Unedited photos keep showing the camera's JPEG.
                    if let Some(image) = thumbnail.filter(|_| self.edit != EditState::default()) {
                        self.thumbs.set(ctx, self.selected, &image);
                    }
                }
                Event::PickedNeutral(white_balance) => {
                    self.edit.white_balance = Some(white_balance);
                    self.edited(true);
                }
                Event::Automatic(found) => self.automatic_found(found),
                Event::PickedColor(sample) => self.picked_color(sample),
                Event::Placed(spot) => self.placed_spot(spot),
                Event::Question(id, question) => self.spot_question(id, question),
                Event::Upright(upright) => self.upright_ready(*upright),
                Event::Aligned(found) => {
                    let Some(crop) = self.crop.as_mut() else { continue };
                    crop.aligning = false;
                    match (found, photo.size) {
                        (Some(found), Some([w, h])) => {
                            crop.apply(found, vec2(w as f32, h as f32));
                            self.notice = None;
                            self.render(false);
                        }
                        (None, _) => {
                            let text = tr("No clear lines found, please align by hand");
                            self.notice = Some((text.into(), false));
                        }
                        _ => {}
                    }
                }
                Event::Failed(e) => photo.error = Some(e),
            }
        }
    }

    fn overlay(&self, mask: Option<usize>) -> Overlay {
        let monitor = self.screen.table.clone();
        Overlay { mask, monitor, proof: self.proof(), clipping: self.clipping }
    }

    /// What the edited photo is compared with: the one before, or the same without soft proof.
    fn compared(&self) -> EditState {
        self.settings.resolve(if self.proofing.on { self.edit.clone() } else { self.edit.before() })
    }

    pub fn render(&self, draft: bool) {
        let (edit, region) = match (&self.crop, &self.photo) {
            (Some(crop), _) => (EditState { crop: crop.crop, ..self.edit.clone() }, None),
            (None, photo) => {
                let edit = match &self.looks.preview {
                    Some(preview) => preview.clone(),
                    None if self.compare == Compare::Before && !self.proofing.on => self.edit.before(),
                    None => self.edit.clone(),
                };
                (edit, photo.as_ref().and_then(|p| p.region))
            }
        };
        let backdrop = self.crop.is_some();
        let plain = !backdrop && self.compare == Compare::Off && self.looks.preview.is_none();
        let mask = self.shown_mask().filter(|_| plain);
        let overlay = self.overlay(mask);
        let temporary = self.compare == Compare::Before || backdrop || self.looks.preview.is_some();
        self.worker.send(Command::Render(RenderRequest {
            edit: self.settings.resolve(edit),
            draft,
            temporary,
            backdrop,
            region,
            overlay,
            compare: (self.compare.is_double() && !backdrop).then(|| self.compared()),
        }));
    }

    fn keyboard(&mut self, ui: &mut Ui) {
        let ctx = ui.ctx().clone();
        let pressed = |modifiers, key| ctx.input_mut(|i| i.consume_key(modifiers, key));
        if ctx.input(|i| i.key_pressed(Key::Escape)) {
            if egui::DragAndDrop::has_any_payload(&ctx) {
                egui::DragAndDrop::clear_payload(&ctx);
                pressed(Modifiers::NONE, Key::Escape);
                return;
            }
            if egui::Popup::is_any_open(&ctx) || self.manage.is_asking() || self.looks.is_asking() {
                // Closes the open menu or window, nothing else.
                return;
            }
            if self.help.open || self.about.open || self.settings_open {
                (self.help.open, self.about.open, self.settings_open) = (false, false, false);
                pressed(Modifiers::NONE, Key::Escape);
            }
        }
        if pressed(Modifiers::COMMAND, Key::O) {
            self.pick(&ctx, Purpose::Open, true);
        }
        if pressed(Modifiers::NONE, Key::F1) {
            self.help.open = !self.help.open;
        }
        if pressed(Modifiers::COMMAND, Key::Comma) {
            self.settings_open = !self.settings_open;
        }
        if pressed(Modifiers::NONE, Key::F5) {
            match self.folder.as_ref().map(|f| (f.origin, f.path.clone())) {
                Some((Origin::Folder, path)) => self.open_path(&ctx, path),
                Some((Origin::Catalog(_), _)) => {
                    self.save();
                    self.ask(Ask::Sync);
                    self.ask(Ask::Overview);
                }
                None => {}
            }
        }
        if pressed(Modifiers::COMMAND, Key::F) && self.folder.is_some() {
            if self.survey.is_open() {
                self.end_survey();
            }
            self.show_grid();
            self.manage.focus_search = true;
        }
        // In a text field, letters and arrows are not commands.
        if std::mem::take(&mut self.manage.typing) {
            return;
        }
        if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::Z) | pressed(Modifiers::COMMAND, Key::Y) {
            self.step_history(false);
        } else if pressed(Modifiers::COMMAND, Key::Z) && !(self.view == View::Grid && self.undo_change()) {
            self.step_history(true);
        }
        if pressed(Modifiers::NONE, Key::J) {
            let on = self.clipping == Clipping::default();
            self.set_clipping(Clipping { shadows: on, highlights: on });
        }
        if pressed(Modifiers::COMMAND, Key::E) && !self.photos().is_empty() {
            self.open_export();
        }
        // The export window has number fields.
        if pressed(Modifiers::COMMAND, Key::A) && self.view == View::Grid && !self.survey.is_open() {
            self.marked = self.shown.iter().copied().collect();
        }
        if self.shown.is_empty() || self.export.open {
            return;
        }

        for (key, stars) in
            [Key::Num0, Key::Num1, Key::Num2, Key::Num3, Key::Num4, Key::Num5].into_iter().zip(0..)
        {
            if pressed(Modifiers::NONE, key) {
                self.change_targets(|r| r.rating = stars);
            }
        }
        if self.crop.is_none() && pressed(Modifiers::SHIFT, Key::P) {
            self.presets_open = !(self.view == View::Photo && self.presets_open);
            self.show_photo();
        }
        for (key, flag) in [(Key::P, Flag::Pick), (Key::X, Flag::Reject), (Key::U, Flag::None)] {
            if pressed(Modifiers::NONE, key) {
                self.change_targets(|r| r.flag = flag);
            }
        }
        for (key, label) in [Key::Num6, Key::Num7, Key::Num8, Key::Num9].into_iter().zip(Label::COLORS) {
            if pressed(Modifiers::NONE, key) {
                self.change_label(label);
            }
        }
        if self.crop.is_some() {
            // Arrows and letters would otherwise end cropping by accident.
            if pressed(Modifiers::NONE, Key::Enter) || pressed(Modifiers::NONE, Key::C) {
                self.end_crop(true);
            } else if pressed(Modifiers::NONE, Key::Escape) {
                self.end_crop(false);
            }
            return;
        }
        if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::C) {
            self.choose_copy();
        }
        if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::V) {
            self.paste_edit();
        }
        for (modifiers, clockwise) in [(Modifiers::SHIFT, false), (Modifiers::NONE, true)] {
            if pressed(modifiers, Key::R) && !self.photos().is_empty() {
                self.act(browser::Action::Rotate(clockwise));
            }
        }
        for (key, tab) in [(Key::M, Tab::Masks), (Key::H, Tab::Heal)] {
            if pressed(Modifiers::NONE, key) {
                self.toggle_tool(tab);
            }
        }
        if self.view == View::Photo && self.panel_open {
            if self.tab == Tab::Masks && pressed(Modifiers::NONE, Key::O) {
                self.tools.overlay = !self.tools.overlay;
            }
            if pressed(Modifiers::NONE, Key::Delete) || pressed(Modifiers::NONE, Key::Backspace) {
                self.delete_selected();
            }
            if ctx.input(|i| i.key_pressed(Key::Escape)) && self.cancel_tool() {
                pressed(Modifiers::NONE, Key::Escape);
            }
        }
        if self.picking && pressed(Modifiers::NONE, Key::Escape) {
            self.picking = false;
        }
        if pressed(Modifiers::NONE, Key::C) {
            self.show_photo();
            self.start_crop();
        }
        if pressed(Modifiers::NONE, Key::S) && self.view == View::Photo {
            self.toggle_proof();
        }
        if pressed(Modifiers::NONE, Key::V) && self.view == View::Photo {
            self.toggle_compare();
        }

        if pressed(Modifiers::NONE, Key::N) {
            self.show_grid();
            if self.survey.is_open() { self.end_survey() } else { self.start_survey() }
        }
        if pressed(Modifiers::NONE, Key::G) {
            if self.in_survey() {
                self.end_survey();
            }
            self.show_grid();
        }
        if pressed(Modifiers::NONE, Key::D) {
            self.show_photo();
        }
        if pressed(Modifiers::COMMAND, Key::U) && self.view == View::Photo {
            self.automatic(Automatic::Light);
        }
        for (key, tab) in [(Key::E, Tab::Edit), (Key::K, Tab::Colors)] {
            if pressed(Modifiers::NONE, key) {
                // Pressed again, the key hides the right side.
                let open = self.view == View::Photo && self.panel_open && self.tab == tab;
                self.toggle_tool(tab);
                self.panel_open = !open;
            }
        }
        // The library always shows the information.
        if pressed(Modifiers::NONE, Key::I) && self.view == View::Photo {
            self.toggle_tool(Tab::Info);
        }
        if pressed(Modifiers::NONE, Key::F) {
            self.filmstrip_open = !self.filmstrip_open;
        }

        // A focused slider or button keeps arrows, space and enter.
        if let Some(focus) = ctx.memory(|m| m.focused()) {
            if pressed(Modifiers::NONE, Key::Escape) {
                ctx.memory_mut(|m| m.surrender_focus(focus));
            }
            return;
        }

        let count = self.shown.len();
        let place = self.place.unwrap_or(0);
        let target = match self.view {
            View::Grid => {
                if pressed(Modifiers::NONE, Key::Enter) {
                    self.show_photo();
                }
                if self.survey.is_open() {
                    if pressed(Modifiers::NONE, Key::Escape) {
                        self.end_survey();
                    }
                    return self.step_survey(ui);
                }
                if pressed(Modifiers::NONE, Key::Escape) {
                    self.marked = BTreeSet::from([self.selected]);
                }
                self.grid.navigate(ui, place, count)
            }
            View::Photo => {
                if pressed(Modifiers::NONE, Key::Escape) {
                    self.show_grid();
                }
                navigate_filmstrip(ui, place, count)
            }
        };
        if let Some(target) = target {
            self.select(self.shown[target]);
        }
    }

    fn top_bar(&mut self, ui: &mut Ui) {
        let center = ui.max_rect().center().x;
        ui.horizontal_centered(|ui| {
            if let Some(chrome) = self.chrome.as_ref().filter(|c| c.has_left()) {
                chrome.left_buttons(ui);
                ui.add_space(6.0);
            }
            // Other systems already show both in the title bar of the window.
            if self.chrome.is_some() {
                ui.add_space(2.0);
                self.program_icon(ui, 28.0);
                let name = RichText::new(TITLE).size(theme::TITLE_SIZE).strong();
                ui.add(egui::Label::new(name).selectable(false));
                ui.add_space(14.0);
            }
            let has_photos = !self.shown.is_empty();
            let module = |text: &str| RichText::new(text).size(theme::TITLE_SIZE);
            let library = self.view == View::Grid;
            if ui.selectable_label(library, module(tr("Library"))).on_hover_text("G").clicked() {
                if self.in_survey() {
                    self.end_survey();
                }
                self.show_grid();
            }
            ui.add_enabled_ui(has_photos, |ui| {
                if ui.selectable_label(!library, module(tr("Develop"))).on_hover_text("D").clicked() {
                    self.show_photo();
                }
            });
            if self.loading {
                ui.spinner();
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                if let Some(chrome) = &self.chrome {
                    chrome.right_buttons(ui);
                    ui.add_space(6.0);
                }
                self.menu_button(ui);
                ui.add_space(8.0);
                if let Some((done, total)) = self.export.progress() {
                    if ui.button(tr("Cancel")).on_hover_text(tr("Cancel the running export")).clicked() {
                        self.export.cancel();
                    }
                    ui.weak(tr!("Export {done} of {total}", done, total));
                    ui.spinner();
                }
                if self.merging > 0 {
                    let text = match self.saver.merged.load(std::sync::atomic::Ordering::Relaxed) {
                        0 => tr("Merging photos …").to_owned(),
                        percent => format!("{} {percent} %", tr("Merging photos …")),
                    };
                    ui.weak(text);
                    ui.spinner();
                }
                if let Some((done, total)) = self.ai.progress() {
                    let text = tr!("Analyzing {done} of {total}", done, total);
                    if ui
                        .button(text)
                        .on_hover_text(tr("Keywords and search by content, see settings"))
                        .clicked()
                    {
                        (self.settings_open, self.settings_page) = (true, Page::Ai);
                    }
                }
                if let Some(progress) = &self.manage.import.progress {
                    let text = tr!("Import {} of {}", progress.done, progress.total);
                    if ui.button(text).clicked() {
                        self.manage.import.open = true;
                    }
                }
                self.title(ui, center);
            });
        });
    }

    /// What is open, in the middle of the window, as far as the buttons leave room for it.
    fn title(&self, ui: &mut Ui, center: f32) {
        let place = self.folder.as_ref().map(|folder| match folder.photos.get(self.selected) {
            Some(photo) if self.view == View::Photo => format!("{} › {}", folder.title, photo.name),
            _ => folder.title.clone(),
        });
        let text = match (&self.folder_error, place) {
            (Some(error), _) => RichText::new(error).color(theme::ERROR),
            (None, Some(place)) => RichText::new(place),
            (None, None) => return,
        };
        let space = ui.available_rect_before_wrap().shrink2(vec2(12.0, 0.0));
        let font = egui::TextStyle::Body.resolve(ui.style());
        let wanted = ui.painter().layout_no_wrap(text.text().to_owned(), font, theme::TEXT).size().x + 1.0;
        let width = wanted.min(space.width()).max(0.0);
        let left = (center - width / 2.0).min(space.right() - width).max(space.left());
        let rect = Rect::from_min_size(egui::pos2(left, space.top()), vec2(width, space.height()));
        ui.put(rect, egui::Label::new(text).truncate().selectable(false));
    }

    /// Switches between graphics card and processor, also for future starts.
    pub fn use_gpu(&mut self, on: bool) {
        self.use_gpu = on;
        self.settings.use_gpu = on;
        let engine = self.gpu.clone().filter(|_| on).unwrap_or_else(Engine::cpu);
        self.worker.send(Command::UseEngine(engine));
        self.ai.use_gpu(on);
        let denoiser = self.denoiser.clone();
        // Waits for work that is running.
        std::thread::spawn(move || denoiser.use_gpu(on));
        self.save_settings();
    }

    pub fn message(&self, ui: &mut Ui, title: &str, text: &str, error: bool) {
        ui.vertical_centered(|ui| {
            ui.add_space(ui.available_height() * 0.4);
            ui.heading(title);
            ui.colored_label(if error { theme::ERROR } else { theme::TEXT_DIM }, text);
        });
    }

    fn grid_view(&mut self, ui: &mut Ui) {
        let Some(folder) = &self.folder else {
            return match (&self.folder_error, self.loading) {
                (Some(error), _) => self.message(ui, tr("This could not be opened"), error, true),
                (_, true) => self.message(ui, tr("Reading folder …"), "", false),
                _ => self.message(
                    ui,
                    tr("Drop a folder or photo here"),
                    tr("or choose “Open folder” above"),
                    false,
                ),
            };
        };
        if folder.photos.is_empty() {
            let (title, text) = match folder.origin {
                Origin::Folder => {
                    (tr("No photos in this folder"), tr("You can choose another folder on the left."))
                }
                Origin::Catalog(_) => {
                    (tr("There are no photos here yet"), tr("Use “Import photos” on the left to add some."))
                }
            };
            return self.message(ui, title, text, false);
        }
        if self.shown.is_empty() {
            return self.message(
                ui,
                tr("No photo matches the filter"),
                tr("“Clear filter” above shows all of them again."),
                false,
            );
        }
        let factor = ui.input(|i| {
            let keys = i.num_presses(Key::Plus) as i32 + i.num_presses(Key::Equals) as i32
                - i.num_presses(Key::Minus) as i32;
            i.zoom_delta() * 1.15f32.powi(keys)
        });
        if factor != 1.0 {
            self.grid.cell =
                (self.grid.cell * factor).clamp(*browser::CELL_SIZES.start(), *browser::CELL_SIZES.end());
            self.grid.reveal = true;
        }
        let has_settings = |i: usize| self.offer.has(&folder.photos[i]);
        let badges = |i: usize| Badge { waiting: has_settings(i), ..badge(folder, &self.records, i) };
        let in_catalog = matches!(folder.origin, Origin::Catalog(_));
        let presets = self.looks.names();
        let items = Items {
            presets: &presets,
            can_paste: self.looks.copied.is_some(),
            photos: &folder.photos,
            shown: &self.shown,
            badges: &badges,
            has_settings: &has_settings,
            marked: &self.marked,
            selected: self.selected,
            place: self.place,
            albums: in_catalog.then_some(&self.manage.overview.albums[..]),
            album: match folder.origin {
                // Whatever fits belongs to an album that fills itself.
                Origin::Catalog(Scope::Album(album)) if folder.rule.is_none() => Some(album),
                _ => None,
            },
        };
        let output = self.grid.show(ui, &items, &mut self.thumbs);
        let order = browser::priority(output.visible, self.shown.len()).map(|p| self.shown[p]);
        self.thumbs.request(&folder.photos, order, |i| {
            self.settings.resolve_thumbnail(saved_edit(&self.records[i]))
        });
        if let Some((index, pick)) = output.select {
            self.mark(index, pick);
            if output.open {
                self.show_photo();
            }
        }
        if let Some(action) = output.action {
            self.act(action);
        }
        if output.drag {
            self.start_drag(ui.ctx());
        }
    }

    pub fn request_thumbs(&mut self, order: impl Iterator<Item = usize>) {
        if let Some(folder) = &self.folder {
            self.thumbs.request(&folder.photos, order, |i| {
                self.settings.resolve_thumbnail(saved_edit(&self.records[i]))
            });
        }
    }

    fn filmstrip(&mut self, ui: &mut Ui) {
        let Some(folder) = &self.folder else { return };
        let reveal = std::mem::take(&mut self.reveal_in_filmstrip);
        let has_settings = |i: usize| self.offer.has(&folder.photos[i]);
        let badges = |i: usize| Badge { waiting: has_settings(i), ..badge(folder, &self.records, i) };
        let items = Items {
            presets: &[],
            can_paste: false,
            photos: &folder.photos,
            shown: &self.shown,
            badges: &badges,
            has_settings: &has_settings,
            marked: &BTreeSet::new(),
            selected: self.selected,
            place: self.place,
            albums: None,
            album: None,
        };
        let output = filmstrip(ui, &items, reveal, &mut self.thumbs);
        // The selected photo first, its preview bridges the loading time.
        let near = browser::priority(output.visible, self.shown.len()).map(|p| self.shown[p]);
        let order = std::iter::once(self.selected).chain(near);
        self.thumbs.request(&folder.photos, order, |i| {
            self.settings.resolve_thumbnail(saved_edit(&self.records[i]))
        });
        if let Some((index, _)) = output.select {
            self.select(index);
        }
    }

    /// Stars and flags for the selected photos. Changes only what was clicked.
    pub fn rating_section(&mut self, ui: &mut Ui) {
        if self.shown.is_empty() {
            return;
        }
        section(ui, tr("Rating"), |ui| self.rating_bar(ui));
    }

    /// A label that all selected photos have already is removed.
    fn change_label(&mut self, label: Label) {
        let all = self
            .targets()
            .iter()
            .all(|i| matches!(self.records.get(*i), Some(Saved::Known(r)) if r.label == label));
        let label = if all { Label::None } else { label };
        self.change_targets(|r| r.label = label);
    }

    fn rating_bar(&mut self, ui: &mut Ui) {
        let record = self.record();
        ui.horizontal(|ui| {
            if let Some(stars) = ui.scope(|ui| rating(ui, record.rating)).inner {
                self.change_targets(|r| r.rating = stars);
            }
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                for (flag, hint) in [(Flag::Reject, tr("Reject (X)")), (Flag::Pick, tr("Pick (P)"))] {
                    if flag_button(ui, flag, record.flag, hint) {
                        let flag = if record.flag == flag { Flag::None } else { flag };
                        self.change_targets(|r| r.flag = flag);
                    }
                }
            });
        });
        ui.horizontal(|ui| {
            let hint = |label: Label| label_name(label).to_owned();
            if let Some(label) = labels(ui, record.label, &hint) {
                self.change_label(label);
            }
        });
    }

    fn status_bar(&mut self, ui: &mut Ui) {
        ui.horizontal_centered(|ui| {
            ui.style_mut().override_text_style = Some(egui::TextStyle::Small);
            let count = self.shown.len();
            if let Some(place) = self.place {
                ui.weak(tr!("{} of {count}", place + 1, count));
                if count < self.photos().len() {
                    ui.weak(tr!("(filtered from {})", self.photos().len()));
                }
                if self.view == View::Grid && self.marked.len() > 1 {
                    ui.colored_label(theme::ACCENT, tr!("{} selected", self.marked.len()));
                }
            }
            let photo = self.photo.as_ref().filter(|_| self.view == View::Photo);
            if let Some([w, h]) = photo.and_then(|p| p.size) {
                ui.weak(format!("{w} × {h}"));
            }
            if let Some(opened) = photo.and_then(|p| p.opened.as_ref()) {
                ui.weak(exposure_line(&opened.info));
            }
            let photo = self.photo.as_ref().filter(|_| self.view == View::Photo);
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                match (self.view, photo.and_then(|p| p.status.as_ref())) {
                    (View::Photo, Some((engine, took))) => {
                        ui.weak(format!(
                            "{engine} · {} ms",
                            decimal(format!("{:.1}", took.as_secs_f64() * 1e3))
                        ));
                    }
                    (View::Grid, _) if count > 0 && !self.survey.is_open() => {
                        let size = Slider {
                            range: browser::CELL_SIZES,
                            default: 220.0,
                            ..Slider::new(tr("Size of the thumbnails"), 1.0, 1.0)
                        };
                        let response = size.show_bare(ui, 120.0, &mut self.grid.cell);
                        if response.on_hover_text(tr("Size of the thumbnails")).changed() {
                            self.grid.reveal = true;
                        }
                    }
                    _ => {}
                }
                if let Some((text, error)) = &self.notice {
                    ui.add_space(10.0);
                    let color = if *error { theme::ERROR } else { theme::TEXT };
                    ui.add(egui::Label::new(RichText::new(text).color(color)).truncate());
                }
            });
        });
    }

    fn export_window(&mut self, ctx: &egui::Context) {
        let targets = if self.export.open { self.targets() } else { return };
        let Some(first) = targets.first().map(|i| self.photos()[*i].path.clone()) else {
            self.export.open = false;
            return;
        };
        self.export.watermark = self.settings.watermark.is_ready().then_some(self.settings.watermark.on);
        let job = self.export.show(ctx, &first, targets.len());
        self.exported(&targets, job);
    }

    /// After the choices for exporting have been shown.
    pub fn exported(&mut self, targets: &[usize], job: Option<(rd_export::Options, PathBuf)>) {
        if let Some(on) = self.export.watermark.filter(|on| *on != self.settings.watermark.on) {
            self.settings.watermark.on = on;
            self.save_settings();
        }
        // The folder counts as soon as it was chosen, everything else with the export.
        let now = self.export.settings();
        let folder = (now.fixed, &now.folder) != (self.settings.export.fixed, &self.settings.export.folder);
        if now != self.settings.export && (folder || job.is_some()) {
            self.settings.export = now;
            self.save_settings();
        }
        if std::mem::take(&mut self.export.set_up) {
            (self.settings_open, self.settings_page) = (true, Page::Export);
        }
        let Some((mut options, folder)) = job else { return };
        match self.imprint(&mut options) {
            Ok(()) => self.start_export(targets, options, folder),
            // Nothing is exported without the watermark the user wanted.
            Err(e) => self.notice = Some((tr!("Watermark not usable: {e}", e), true)),
        }
    }

    pub fn start_export(&mut self, targets: &[usize], options: rd_export::Options, folder: PathBuf) {
        let engine = self.gpu.clone().filter(|_| self.use_gpu).unwrap_or_else(Engine::cpu);
        let cancel = self.export.begin(targets.len());
        for &index in targets {
            self.ensure_known(index);
            let record = match &self.records[index] {
                Saved::Known(record) => record.clone(),
                // Unreadable edit: otherwise the photo would be exported unedited without notice.
                Saved::Broken(e) => {
                    if let Some(notice) = self.export.finished(Err(e.clone())) {
                        self.notice = Some(notice);
                    }
                    continue;
                }
                Saved::Pending => Box::default(),
            };
            let mut record = record;
            // A DNG gets the edit as it is stored.
            if options.format != rd_export::Format::Dng {
                record.edit = self.settings.resolve(record.edit);
            }
            let photo = self.photos()[index].path.clone();
            let (options, folder, engine) = (Box::new(options.clone()), folder.clone(), engine.clone());
            self.saver.send(Task::Export { photo, record, options, folder, engine, cancel: cancel.clone() });
        }
    }

    /// Shows the open photo and all edited thumbnails with the new setting.
    pub fn lens_correction_changed(&mut self) {
        for index in 0..self.photos().len() {
            if self.is_edited(index) {
                self.thumbs.invalidate(index);
            }
        }
        if self.crop.is_none() {
            self.render(false);
        }
    }

    pub fn is_edited(&self, index: usize) -> bool {
        matches!(self.records.get(index), Some(Saved::Known(r)) if r.edit != EditState::default())
    }

    /// Whether everything visible has been loaded.
    fn settled(&mut self) -> bool {
        if let Some(settled) = self.manage.lightroom.settled() {
            return settled;
        }
        if self.is_denoising() {
            return false;
        }
        if self.ai.is_busy() || self.smart.is_busy() || self.removing.is_busy() {
            return false;
        }
        if self.loading {
            return false;
        }
        if self.in_survey() {
            return self.survey.settled();
        }
        match (self.view, &self.photo) {
            (View::Photo, Some(photo)) => {
                photo.error.is_some()
                    || (self.fit.shown.is_some()
                        && (!self.compare.is_double() || self.before_fit.shown.is_some())
                        && (photo.region.is_none() || self.detail.shown.is_some()))
            }
            _ => self.thumbs.idle() && self.details.idle(),
        }
    }
}

impl eframe::App for App {
    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        self.save_session(storage);
    }

    /// Only what [`crate::session`] lists is remembered, not every position of every window.
    fn persist_egui_memory(&self) -> bool {
        false
    }

    /// The rounded corners of our own frame are transparent.
    fn clear_color(&self, _: &egui::Visuals) -> [f32; 4] {
        if self.chrome.is_some() { [0.0; 4] } else { theme::PANEL.to_normalized_gamma_f32() }
    }

    fn ui(&mut self, ui: &mut Ui, frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();
        self.watch_start(&ctx);
        self.update_session(&ctx, frame);
        self.update_screen(&ctx, frame);
        self.receive_last_folder(&ctx);
        self.receive_folder(&ctx);
        self.thumbs.receive(&ctx);
        self.receive_pictures(&ctx, frame);
        self.receive_saved(&ctx);
        self.receive_library(&ctx);
        self.receive_ai();
        self.receive_offer(&ctx);
        self.receive_denoised();
        let dropped = ctx.input(|i| i.raw.dropped_files.iter().map(|f| f.path().to_owned()).next());
        if let Some(path) = dropped {
            self.open_path(&ctx, path);
        }
        if let Ok((purpose, path)) = self.picked.1.try_recv() {
            self.picked_path(&ctx, purpose, path);
        }
        self.keyboard(ui);
        if self.filter_changed {
            self.refresh_shown();
        }
        if let Some(test) = self.scroll_test.as_mut().filter(|_| self.folder.is_some()) {
            self.grid.forced_offset = test.update(&ctx, frame.info().cpu_usage, self.thumbs.uploads);
        }

        if let Some(since) = self.unsaved {
            // During a movement, saving keeps being postponed.
            match SAVE_DELAY.checked_sub(since.elapsed()) {
                Some(rest) if !rest.is_zero() => ctx.request_repaint_after(rest),
                _ => self.save(),
            }
        }

        let bar = |x, y| Frame::new().fill(theme::PANEL).inner_margin(Margin::symmetric(x, y));
        let (top, bottom) = match &self.chrome {
            Some(_) => (Chrome::top(&ctx), Chrome::bottom(&ctx)),
            None => Default::default(),
        };
        Panel::top("top").exact_size(48.0).frame(bar(10, 0).corner_radius(top)).show(ui, |ui| {
            if self.chrome.is_some() {
                Chrome::handle_bar(ui);
            }
            self.top_bar(ui);
        });
        Panel::bottom("status")
            .exact_size(28.0)
            .frame(bar(14, 0).corner_radius(bottom))
            .show(ui, |ui| self.status_bar(ui));

        let in_photo = self.view == View::Photo;
        // Comparing needs the room.
        let survey = self.in_survey();
        let mut left = if in_photo { self.presets_open } else { self.folders_open && !survey };
        Panel::left("folders")
            .default_size(self.side_width)
            .size_range(150.0..=420.0)
            .frame(bar(0, 0).inner_margin(Margin { left: 14, right: 0, top: 0, bottom: 0 }))
            .show_collapsible(ui, &mut left, |ui| {
                if in_photo { self.develop_side(ui) } else { self.library_panel(ui) }
            })
            .inspect(|r| self.side_width = r.response.rect.width());
        if in_photo && self.filmstrip_open {
            Panel::bottom("filmstrip")
                .exact_size(browser::FILMSTRIP_HEIGHT)
                .resizable(false)
                .frame(bar(8, 4))
                .show(ui, |ui| self.filmstrip(ui));
        }
        let mut panel =
            // The library always shows it.
            !in_photo || self.panel_open;
        Panel::right("panel")
            .exact_size(292.0)
            .resizable(false)
            .frame(bar(0, 0).inner_margin(Margin { left: 14, right: 0, top: 0, bottom: 0 }))
            .show_collapsible(ui, &mut panel, |ui| {
                if in_photo {
                    return self.develop_panel(ui);
                }
                ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                    theme::leave_room_for_scroll_bar(ui, theme::SIDE_MARGIN);
                    self.library_info(ui);
                });
            });
        if !in_photo {
            Panel::top("actions")
                .exact_size(ACTION_ROW)
                .frame(bar(12, 0))
                .show(ui, |ui| if survey { self.survey_bar(ui) } else { self.action_bar(ui) });
        }
        if in_photo {
            Panel::top("edit bar").exact_size(ACTION_ROW).frame(bar(12, 0)).show(ui, |ui| self.edit_bar(ui));
            self.proof_bar(ui);
        }
        self.offer_bar(ui);
        self.update_preview();
        self.update_proof();
        self.update_overlay();
        egui::CentralPanel::default()
            .frame(Frame::new().fill(theme::CANVAS).corner_radius(CornerRadius::ZERO))
            .show(ui, |ui| match (in_photo, self.survey.is_open()) {
                (true, _) => self.photo_view(ui),
                (_, true) => self.survey_view(ui),
                _ => self.grid_view(ui),
            });
        self.help_window(&ctx);
        self.dialogs(&ctx);
        self.export_window(&ctx);
        self.settings_window(&ctx);
        self.about_window(&ctx);
        manage::paint_drag(&ctx);
        if self.chrome.is_some() {
            Chrome::frame(&ctx);
        }

        if self.screenshot.is_some() {
            let ready = self.settled();
            if let Some(screenshot) = &mut self.screenshot {
                screenshot.update(&ctx, ready);
            }
        }
    }
}

impl Drop for App {
    /// When the window closes. Afterwards `Saver` waits until everything is written.
    fn drop(&mut self) {
        self.finish_editing();
        // While unwinding after a panic the marker has to stay.
        if !std::thread::panicking()
            && let Some(guard) = self.guard.take().or(self.started_guard.take())
        {
            guard.ended();
        }
    }
}

fn badge(folder: &Folder, records: &[Saved], index: usize) -> Badge {
    let missing = folder.missing.get(index).copied().unwrap_or(false);
    match &records[index] {
        Saved::Known(r) => Badge {
            rating: r.rating,
            flag: r.flag,
            label: r.label,
            edited: r.edit != EditState::default(),
            missing,
            waiting: false,
        },
        _ => Badge { missing, ..Default::default() },
    }
}

pub fn saved_edit(saved: &Saved) -> EditState {
    match saved {
        Saved::Known(r) => r.edit.clone(),
        _ => EditState::default(),
    }
}

/// `None` for software drivers: the CPU backend is faster then.
fn gpu_engine(state: &RenderState) -> Option<Engine> {
    if state.adapter.get_info().device_type == wgpu::DeviceType::Cpu {
        return None;
    }
    GpuContext::from_device(&state.adapter, state.device.clone(), state.queue.clone())
        .ok()
        .map(Engine::from_gpu)
}

pub fn exposure_line(info: &PhotoInfo) -> String {
    let number = |v: f32| decimal(((v * 10.0).round() / 10.0).to_string());
    let shutter = info
        .shutter_seconds
        .map(|s| if s < 0.3 { format!("1/{} s", (1.0 / s).round()) } else { format!("{} s", number(s)) });
    [
        info.focal_length.map(|v| format!("{} mm", number(v))),
        info.aperture.map(|v| format!("f/{}", number(v))),
        shutter,
        info.iso.map(|v| format!("ISO {v}")),
    ]
    .into_iter()
    .flatten()
    .collect::<Vec<_>>()
    .join("  ")
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use egui_kittest::Harness;

    use super::*;

    fn wait(harness: &mut Harness<'_, App>, what: &str, done: impl Fn(&App) -> bool) {
        let start = Instant::now();
        while !done(harness.state()) {
            assert!(start.elapsed() < Duration::from_secs(30), "timeout: {what}");
            std::thread::sleep(Duration::from_millis(5));
            harness.step();
        }
        harness.step();
    }

    fn press(harness: &mut Harness<'_, App>, key: Key) {
        harness.key_press(key);
        harness.step();
        harness.step();
    }

    fn mouse(harness: &mut Harness<'_, App>, pos: egui::Pos2, pressed: Option<bool>) {
        harness.event(egui::Event::PointerMoved(pos));
        if let Some(pressed) = pressed {
            let button = egui::PointerButton::Primary;
            harness.event(egui::Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE });
        }
        harness.step();
    }

    fn click(harness: &mut Harness<'_, App>, pos: egui::Pos2) {
        mouse(harness, pos, Some(true));
        mouse(harness, pos, Some(false));
    }

    fn start(path: &std::path::Path) -> Harness<'static, App> {
        let args = Args {
            maximized: false,
            path: Some(path.to_owned()),
            backend: Backend::Cpu,
            view: Some(StartView::Photo),
            window: None,
            catalog: None,
            screenshot: None,
            scroll_test: false,
        };
        let mut harness = Harness::builder()
            .with_step_dt(1.0 / 60.0)
            .with_size(vec2(1200.0, 800.0))
            .build_eframe(|cc| App::new(cc, args, None));
        harness.input_mut().max_texture_side = Some(8192);
        wait(&mut harness, "Photo", |a| a.photo.as_ref().is_some_and(|p| p.size.is_some()));
        harness
    }

    fn steps(harness: &mut Harness<'_, App>, count: usize) {
        (0..count).for_each(|_| harness.step());
    }

    fn command(harness: &mut Harness<'_, App>, modifiers: Modifiers, key: Key) {
        harness.key_press_modifiers(modifiers, key);
        harness.step();
        harness.step();
    }

    /// Edit, close, reopen, export.
    #[test]
    fn edits_survive_a_restart() {
        let dir = std::env::temp_dir().join(format!("rd-restart-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for name in ["a.jpg", "b.jpg"] {
            image::RgbImage::from_pixel(600, 400, image::Rgb([120, 90, 60])).save(dir.join(name)).unwrap();
        }
        let original = std::fs::read(dir.join("a.jpg")).unwrap();

        let mut harness = start(&dir);
        for exposure in [0.5, 1.0, 1.5] {
            harness.state_mut().edit.exposure = exposure;
            harness.state_mut().edited(true);
            harness.step();
        }
        command(&mut harness, Modifiers::COMMAND, Key::Z);
        assert_eq!(harness.state().edit.exposure, 1.0);
        command(&mut harness, Modifiers::COMMAND | Modifiers::SHIFT, Key::Z);
        assert_eq!(harness.state().edit.exposure, 1.5);
        command(&mut harness, Modifiers::COMMAND, Key::Z);
        press(&mut harness, Key::Num4);
        press(&mut harness, Key::P);

        // Cropping: cancel first, then apply.
        for (key, kept) in [(Key::Escape, false), (Key::Enter, true)] {
            press(&mut harness, Key::C);
            assert!(harness.state().crop.is_some());
            wait(&mut harness, "picture for cropping", |a| a.photo.as_ref().unwrap().size.is_some());
            harness.state_mut().crop.as_mut().unwrap().set_aspect(2, vec2(600.0, 400.0));
            press(&mut harness, key);
            assert!(harness.state().crop.is_none());
            assert_eq!(harness.state().edit.crop.rect.is_some(), kept);
            let size = if kept { [400, 400] } else { [600, 400] };
            wait(&mut harness, "new size", |a| a.photo.as_ref().unwrap().size == Some(size));
        }
        // Close immediately without waiting for the save delay.
        let edit = harness.state().edit.clone();
        drop(harness);
        assert!(dir.join("a.jpg.xmp").exists());
        assert!(!dir.join("b.jpg.xmp").exists(), "only viewed, not edited");

        let mut harness = start(&dir);
        assert_eq!(harness.state().edit, edit);
        let record = harness.state().record();
        assert_eq!((record.rating, record.flag), (4, Flag::Pick));
        assert_eq!(harness.state().photo.as_ref().unwrap().size, Some([400, 400]));

        // One photo further everything is unedited, going back restores it.
        press(&mut harness, Key::ArrowRight);
        assert_eq!(harness.state().edit, EditState::default());
        press(&mut harness, Key::ArrowLeft);
        assert_eq!(harness.state().edit, edit);

        let format = rd_export::Format::Jpeg { quality: 90 };
        let app = harness.state_mut();
        let cancel = app.export.begin(1);
        app.saver.send(Task::Export {
            photo: dir.join("a.jpg"),
            record: Box::new(Record { edit, ..Default::default() }),
            options: rd_export::Options { max_edge: Some(200), ..rd_export::Options::new(format) }.into(),
            folder: dir.join("Export"),
            engine: Engine::cpu(),
            cancel,
        });
        wait(&mut harness, "Export", |a| a.export.progress().is_none());
        assert!(!harness.state().notice.as_ref().unwrap().1, "{:?}", harness.state().notice);
        assert_eq!(image::image_dimensions(dir.join("Export/a.jpg")).unwrap(), (200, 200));
        drop(harness);

        // A broken file locks editing instead of being overwritten.
        std::fs::write(dir.join("a.jpg.xmp"), "<broken").unwrap();
        let mut harness = start(&dir);
        assert!(harness.state().locked().is_some());
        press(&mut harness, Key::Num1);
        drop(harness);
        assert_eq!(std::fs::read_to_string(dir.join("a.jpg.xmp")).unwrap(), "<broken");
        assert_eq!(std::fs::read(dir.join("a.jpg")).unwrap(), original);
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn side_panel_keeps_its_width() {
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.jpg", "b.jpg"] {
            image::RgbImage::new(60, 40).save(dir.path().join(name)).unwrap();
        }
        let mut harness = start(dir.path());
        press(&mut harness, Key::G);
        steps(&mut harness, 30);
        let edge = harness.state().side_width;
        let at = |x: f32| egui::pos2(edge + x, 500.0);
        mouse(&mut harness, at(-0.5), None);
        mouse(&mut harness, at(-0.5), Some(true));
        for x in [20.0, 60.0, 90.0] {
            mouse(&mut harness, at(x), None);
        }
        mouse(&mut harness, at(90.0), Some(false));
        steps(&mut harness, 10);
        let wide = harness.state().side_width;
        assert!(wide > edge + 80.0, "{edge} {wide}");
        for open in [false, true] {
            harness.state_mut().folders_open = open;
            steps(&mut harness, 60);
        }
        assert_eq!(harness.state().side_width, wide);
        assert_eq!(harness.state().session().side_width, wide);
    }

    /// Undo, comparing and automatic values are in the bar above the photo and in the panel.
    #[test]
    fn comparing_and_automatic_values() {
        use egui_kittest::kittest::Queryable;
        let dir = tempfile::tempdir().unwrap();
        image::RgbImage::from_fn(600, 400, |x, _| image::Rgb([(x / 12) as u8 + 5; 3]))
            .save(dir.path().join("a.jpg"))
            .unwrap();
        let mut harness = start(dir.path());
        wait(&mut harness, "photo", |a| a.fit.shown.is_some());
        steps(&mut harness, 10);

        // Dark photo: brighter, and one step back undoes everything.
        harness.get_by_label("Automatic").click();
        wait(&mut harness, "automatic light", |a| a.edit.exposure > 0.3);
        steps(&mut harness, 5);
        let found = harness.state().edit.clone();
        harness.get_by_label("Undo (Ctrl + Z)").click();
        steps(&mut harness, 5);
        assert_eq!(harness.state().edit, EditState::default());
        harness.get_by_label("Redo (Ctrl + Shift + Z)").click();
        steps(&mut harness, 5);
        assert_eq!(harness.state().edit, found);

        // A long name in the list of white balances must not make the panel wider.
        let right = |harness: &Harness<'_, App>, label: &str| harness.get_by_label(label).rect().right();
        harness.state_mut().edit.white_balance = Some(rd_core::WhiteBalance { kelvin: 3160.0, tint: -2.0 });
        steps(&mut harness, 5);
        assert_eq!(right(&harness, "Temperature"), right(&harness, "Exposure"));
        assert!(right(&harness, "White balance") < right(&harness, "Exposure"));

        for (button, mode) in [
            ("Before and after side by side", Compare::SideBySide),
            ("Before above after", Compare::Stacked),
            ("Before and after with a slider", Compare::Slider),
        ] {
            harness.get_by_label(button).click();
            wait(&mut harness, "second picture", |a| a.before_fit.shown.is_some());
            assert_eq!(harness.state().compare, mode);
        }
        // Drag the divider, the photo itself does not move or zoom.
        steps(&mut harness, 5);
        let middle = egui::pos2(harness.ctx.content_rect().center().x, 400.0);
        let edge = harness.get_by_label("Automatic").rect().left() - 16.0;
        let center = egui::pos2((harness.state().side_width + edge) / 2.0, middle.y);
        mouse(&mut harness, center, None);
        mouse(&mut harness, center, Some(true));
        mouse(&mut harness, center + vec2(-60.0, 0.0), None);
        mouse(&mut harness, center + vec2(-120.0, 0.0), None);
        mouse(&mut harness, center + vec2(-120.0, 0.0), Some(false));
        let state = harness.state();
        assert!(state.divider < 0.4 && state.zoom.is_fit(), "{}", state.divider);

        // V switches the last comparison off and on again.
        press(&mut harness, Key::V);
        assert_eq!(harness.state().compare, Compare::Off);
        press(&mut harness, Key::V);
        assert_eq!(harness.state().compare, Compare::Slider);
    }

    /// The first title stays in place when switching between the tools.
    #[test]
    fn titles_have_the_same_height() {
        use egui_kittest::kittest::Queryable;
        let dir = tempfile::tempdir().unwrap();
        image::RgbImage::new(600, 400).save(dir.path().join("a.jpg")).unwrap();
        let mut harness = start(dir.path());
        wait(&mut harness, "photo", |a| a.fit.shown.is_some());
        let mut tops = Vec::new();
        for (tab, title) in [(Tab::Masks, "New mask"), (Tab::Heal, "Heal")] {
            harness.state_mut().tab = tab;
            steps(&mut harness, 5);
            // "Heal" is also the name of a button further down.
            let all = harness.get_all_by_label(title).map(|n| n.rect().top());
            tops.push(all.fold(f32::MAX, f32::min));
        }
        press(&mut harness, Key::C);
        wait(&mut harness, "crop", |a| a.photo.as_ref().is_some_and(|p| p.size.is_some()));
        steps(&mut harness, 5);
        tops.push(harness.get_all_by_label("Crop").map(|n| n.rect().top()).fold(f32::MAX, f32::min));
        assert!(tops.iter().all(|t| (t - tops[0]).abs() < 0.5), "{tops:?}");
    }

    /// Panels, sorting and expanded sections are the same after the next start.
    #[test]
    fn interface_state_is_remembered() {
        use egui_kittest::kittest::Queryable;
        let dir = tempfile::tempdir().unwrap();
        image::RgbImage::new(60, 40).save(dir.path().join("a.jpg")).unwrap();
        let mut harness = start(dir.path());
        let app = harness.state_mut();
        (app.folders_open, app.tab, app.grid.cell) = (false, Tab::Edit, 300.0);
        (app.filter.sort, app.filter.descending, app.histogram_channel) =
            (crate::filter::Sort::Name, true, 4);
        press(&mut harness, Key::D);
        steps(&mut harness, 5);
        assert!(harness.query_by_label("Exposure").is_some());
        harness.get_by_label("Light").click_accesskit();
        steps(&mut harness, 60);
        assert!(harness.query_by_label("Exposure").is_none());
        // The second button has its own sections, and a closed tool leads back there.
        assert!(harness.query_by_label("Tone curve").is_none());
        harness.get_by_label("Curves and colors (K)").click_accesskit();
        steps(&mut harness, 5);
        for section in ["Tone curve", "Color mixer", "Color grading", "History"] {
            assert!(harness.query_by_label(section).is_some(), "{section}");
        }
        assert!(harness.query_by_label("Light").is_none());
        for open in [true, false] {
            harness.get_by_label("Healing (H)").click_accesskit();
            steps(&mut harness, 5);
            assert_eq!(harness.state().tab == Tab::Heal, open);
            assert_eq!(harness.query_by_label("Color mixer").is_none(), open);
        }
        assert!(harness.state().tab == Tab::Colors);
        let mut session = harness.state().session();
        session.side_width = 317.0;
        drop(harness);

        let mut harness = start(dir.path());
        assert_ne!(harness.state().session(), session);
        let ctx = harness.ctx.clone();
        // As in a new program, where nothing has been drawn yet.
        ctx.memory_mut(|m| *m = egui::Memory::default());
        harness.state_mut().apply_session(session.clone(), &ctx);
        press(&mut harness, Key::D);
        steps(&mut harness, 60);
        assert_eq!(harness.state().session(), session);
        press(&mut harness, Key::E);
        steps(&mut harness, 60);
        assert!(harness.query_by_label("Light").is_some() && harness.query_by_label("Exposure").is_none());
    }

    #[test]
    fn menu_leads_to_help_and_about() {
        use egui_kittest::kittest::Queryable;
        let dir = tempfile::tempdir().unwrap();
        image::RgbImage::new(60, 40).save(dir.path().join("a.jpg")).unwrap();
        let mut harness = start(dir.path());
        assert!(SHORTCUTS.iter().any(|(keys, _)| *keys == "E"));
        for (entry, content) in [
            ("Keys", "Back to the library"),
            ("User manual", "Search the manual"),
            ("About the program", rd_core::COPYRIGHT),
        ] {
            harness.get_by_label("Menu").click();
            steps(&mut harness, 5);
            harness.get_by_label_contains(entry).click();
            steps(&mut harness, 5);
            if entry == "User manual" {
                // The chapters lead to their text, and the search to the chapter.
                harness.get_by_label("Export (Ctrl + E)").click();
                steps(&mut harness, 3);
                assert!(harness.query_by_label_contains("Existing files are never overwritten").is_some());
                harness.get_by_role(egui::accesskit::Role::TextInput).focus();
                steps(&mut harness, 2);
                harness.event(egui::Event::Text("yunet xyz".into()));
                steps(&mut harness, 3);
                assert!(
                    harness.query_by_label(content).is_none()
                        && harness.query_by_label("Nothing found").is_some()
                );
            } else {
                assert!(harness.query_by_label(content).is_some(), "{entry}");
            }
            harness.state_mut().help.open = false;
            steps(&mut harness, 20);
        }
        press(&mut harness, Key::Escape);
        assert!(!harness.state().about.open);
        command(&mut harness, Modifiers::COMMAND, Key::Comma);
        assert!(harness.state().settings_open);
        steps(&mut harness, 5);
        let ai = "This version does not contain the AI program.";
        assert!(
            harness.query_by_label("Color profile of the monitor").is_some()
                && harness.query_by_label(ai).is_none()
        );
        let place = harness.get_by_label("General").rect();
        harness.get_by_label("Artificial intelligence").click();
        steps(&mut harness, 5);
        assert_eq!(harness.get_by_label("General").rect(), place, "the window must not jump");
        assert!(
            harness.query_by_label("Color profile of the monitor").is_none()
                && harness.query_by_label(ai).is_some()
        );
    }

    #[test]
    fn last_folder_opens_again_if_it_exists() {
        let dir = tempfile::tempdir().unwrap();
        let (first, second) = (dir.path().join("first"), dir.path().join("second"));
        for folder in [&first, &second] {
            std::fs::create_dir(folder).unwrap();
            image::RgbImage::new(60, 40).save(folder.join("a.jpg")).unwrap();
        }
        let mut harness = start(&first);
        assert_eq!(harness.state().last_folder.as_ref(), Some(&first));
        let ctx = harness.ctx.clone();
        let opened = |app: &App| app.folder.as_ref().map(|f| f.path.clone());

        harness.state_mut().last_folder = Some(second.clone());
        harness.state_mut().reopen_last_folder(&ctx);
        wait(&mut harness, "last folder", |a| opened(a).as_ref() == Some(&second));

        // The drive is not there: no error, and it is tried again next time.
        let gone = dir.path().join("gone");
        harness.state_mut().last_folder = Some(gone.clone());
        harness.state_mut().reopen_last_folder(&ctx);
        wait(&mut harness, "answer", |a| a.reopening.is_none());
        assert!(!harness.state().loading && harness.state().folder_error.is_none());
        assert_eq!(harness.state().last_folder, Some(gone));
        assert_eq!(opened(harness.state()), Some(second));

        // Whoever opens something else in the meantime gets that.
        harness.state_mut().reopen_last_folder(&ctx);
        harness.state_mut().open_path(&ctx, first.clone());
        wait(&mut harness, "chosen folder", |a| opened(a).as_ref() == Some(&first));
    }

    /// Selected photos next to each other. Ratings are only for the one that was clicked.
    #[test]
    fn photos_are_compared_side_by_side() {
        use egui_kittest::kittest::Queryable;
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.jpg", "b.jpg", "c.jpg", "d.jpg"] {
            image::RgbImage::from_pixel(900, 600, image::Rgb([90, 120, 60]))
                .save(dir.path().join(name))
                .unwrap();
        }
        let mut harness = start(dir.path());
        press(&mut harness, Key::G);
        steps(&mut harness, 20);
        // One photo is not enough.
        press(&mut harness, Key::N);
        assert!(!harness.state().in_survey() && harness.state().notice.is_some());
        harness.state_mut().marked = [0, 1, 2].into();
        press(&mut harness, Key::N);
        assert!(harness.state().in_survey());
        wait(&mut harness, "developed photos", |a| a.survey.settled());
        steps(&mut harness, 3);

        harness.get_by_role_and_label(egui::accesskit::Role::Button, "b.jpg").click();
        steps(&mut harness, 3);
        press(&mut harness, Key::Num4);
        press(&mut harness, Key::ArrowRight);
        press(&mut harness, Key::X);
        steps(&mut harness, 3);
        let known = |app: &App, i: usize| match &app.records[i] {
            Saved::Known(r) => (r.rating, r.flag),
            _ => (0, Flag::None),
        };
        let app = harness.state();
        assert_eq!(
            [0, 1, 2, 3].map(|i| known(app, i)),
            [(0, Flag::None), (4, Flag::None), (0, Flag::Reject), (0, Flag::None)]
        );

        // Space shows all of them at 100 %, and back in the grid the remaining ones are selected.
        press(&mut harness, Key::Space);
        steps(&mut harness, 3);
        assert!(harness.state().survey.settled());

        // Dragging moves all of them, with Ctrl only the one under the mouse.
        let places = |h: &Harness<'_, App>| [0, 1, 2].map(|i| h.state().survey.place(i));
        let middle = harness.get_by_role_and_label(egui::accesskit::Role::Button, "b.jpg").rect().center();
        let mut drag = |modifiers: Modifiers| {
            let before = places(&harness);
            harness.event(egui::Event::ModifiersChanged(modifiers));
            mouse(&mut harness, middle, Some(true));
            mouse(&mut harness, middle + vec2(-15.0, 0.0), None);
            mouse(&mut harness, middle + vec2(-30.0, 0.0), None);
            mouse(&mut harness, middle + vec2(-30.0, 0.0), Some(false));
            harness.event(egui::Event::ModifiersChanged(Modifiers::NONE));
            steps(&mut harness, 2);
            let after = places(&harness);
            [0, 1, 2].map(|i| (after[i] - before[i]).x > 0.01)
        };
        assert_eq!(drag(Modifiers::NONE), [true; 3]);
        assert_eq!(drag(Modifiers::COMMAND), [false, true, false]);
        assert_eq!(drag(Modifiers::NONE), [true; 3]);
        harness.get_all_by_label("Remove from the comparison").next().unwrap().click();
        steps(&mut harness, 3);
        assert!(harness.state().in_survey());
        press(&mut harness, Key::Escape);
        assert!(!harness.state().in_survey());
        assert_eq!(harness.state().marked, [1, 2].into());
        assert_eq!(harness.state().selected, 2);

        // With too few left, the grid comes back by itself.
        press(&mut harness, Key::N);
        steps(&mut harness, 3);
        harness.get_all_by_label("Remove from the comparison").next().unwrap().click();
        steps(&mut harness, 3);
        assert!(!harness.state().in_survey());
    }

    /// Whoever exports always wants the same folder, also after the next start.
    #[test]
    fn export_choices_are_remembered() {
        use egui_kittest::kittest::Queryable;
        let dir = tempfile::tempdir().unwrap();
        image::RgbImage::new(60, 40).save(dir.path().join("a.jpg")).unwrap();
        let fixed = dir.path().join("Always here");
        std::fs::create_dir(&fixed).unwrap();
        let mut harness = start(dir.path());
        harness.state_mut().export.open = true;
        steps(&mut harness, 5);
        harness.get_by_label("PNG").click();
        steps(&mut harness, 3);
        let mut saved = harness.state().export.settings();
        (saved.fixed, saved.folder) = (true, Some(fixed.clone()));
        harness.state_mut().export.restore(&saved);
        steps(&mut harness, 3);
        // The folder is remembered even without an export.
        assert_eq!(harness.state().settings.export.folder, Some(fixed.clone()));
        harness.get_by_role_and_label(egui::accesskit::Role::Button, "Export").click();
        steps(&mut harness, 2);
        wait(&mut harness, "export", |a| a.export.progress().is_none());
        assert!(fixed.join("a.png").exists() && !dir.path().join("Export").exists());

        // The same after a restart, unless the drive is missing.
        let text = serde_json::to_string(&harness.state().settings.export).unwrap();
        let mut next = ExportDialog::default();
        next.restore(&serde_json::from_str(&text).unwrap());
        assert_eq!(next.settings(), saved);
        std::fs::remove_dir_all(&fixed).unwrap();
        harness.state_mut().export.open = true;
        wait(&mut harness, "missing folder", |a| a.export.is_missing());
        steps(&mut harness, 2);
        assert!(harness.query_by_label("This folder cannot be reached right now.").is_some());
    }

    /// Author and watermark are set up once and then added to every export.
    #[test]
    fn author_and_watermark_are_exported() {
        use egui_kittest::kittest::Queryable;
        let dir = tempfile::tempdir().unwrap();
        image::RgbImage::from_pixel(600, 400, image::Rgb([40, 50, 60]))
            .save(dir.path().join("a.png"))
            .unwrap();
        let mut harness = start(dir.path());
        harness.state_mut().export.open = true;
        steps(&mut harness, 5);
        // Without a watermark, the window leads to the settings.
        harness.get_by_label("Set up …").click();
        steps(&mut harness, 5);
        assert!(harness.state().settings_open && harness.query_by_label("Author and rights").is_some());
        let settings = &mut harness.state_mut().settings;
        settings.author.name = "Jörg Müller".into();
        settings.author.copyright = "© {year} Jörg Müller".into();
        settings.watermark.text = "© Jörg".into();
        settings.watermark.opacity = 100.0;
        steps(&mut harness, 5);
        harness.state_mut().settings_open = false;
        steps(&mut harness, 5);
        harness.get_by_label("PNG").click();
        steps(&mut harness, 5);
        harness.get_by_label("Add watermark").click();
        steps(&mut harness, 5);
        assert!(harness.state().settings.watermark.on);
        harness.get_by_role_and_label(egui::accesskit::Role::Button, "Export").click();
        steps(&mut harness, 2);
        wait(&mut harness, "export", |a| a.export.progress().is_none());
        let target = dir.path().join("Export/a.png");
        let details = rd_raw::load_details(&target).unwrap();
        assert_eq!(details.artist.as_deref(), Some("Jörg Müller"));
        assert!(!details.copyright.unwrap().contains('{'));
        let photo = image::open(&target).unwrap().into_rgb8();
        let bright = |x: std::ops::Range<u32>, y: std::ops::Range<u32>| {
            x.flat_map(|x| y.clone().map(move |y| (x, y)))
                .filter(|(x, y)| photo.get_pixel(*x, *y)[0] > 200)
                .count()
        };
        assert!(bright(300..600, 200..400) > 50 && bright(0..300, 0..200) == 0);

        // A missing picture stops the export instead of leaving out the watermark.
        let watermark = &mut harness.state_mut().settings.watermark;
        (watermark.picture, watermark.file) = (true, Some(dir.path().join("missing.png")));
        let options = rd_export::Options::new(rd_export::Format::Tiff);
        harness.state_mut().exported(&[0], Some((options, dir.path().join("Export"))));
        assert!(harness.state().notice.as_ref().unwrap().1 && harness.state().export.progress().is_none());
    }

    /// The photo as a print, compared with the same one without it.
    #[test]
    fn soft_proof_shows_the_print() {
        use egui_kittest::kittest::Queryable;
        let dir = tempfile::tempdir().unwrap();
        image::RgbImage::from_pixel(300, 200, image::Rgb([200, 90, 40]))
            .save(dir.path().join("a.jpg"))
            .unwrap();
        let mut harness = start(dir.path());
        // In a narrow window the options are in a menu.
        harness.set_size(vec2(1500.0, 800.0));
        assert!(harness.state().proof().is_none());
        press(&mut harness, Key::S);
        steps(&mut harness, 5);
        assert!(harness.state().proof().is_some_and(|p| !p.mark));
        harness.get_by_label("Mark colors").click();
        steps(&mut harness, 3);
        assert!(harness.state().proof().is_some_and(|p| p.mark));
        // Papers are only for printers.
        assert!(harness.query_by_label("Show paper").is_none() && harness.state().paper_color().is_none());

        harness.state_mut().set_compare(Compare::SideBySide);
        wait(&mut harness, "both pictures", |a| a.before_fit.shown.is_some());
        assert!(harness.query_by_label("After").is_none());
        harness.state_mut().set_compare(Compare::Before);
        assert!(harness.state().proof().is_none());
        harness.state_mut().set_compare(Compare::Off);

        // Exporting takes the color space along.
        harness.state_mut().proofing.color = rd_export::Color::DisplayP3;
        steps(&mut harness, 3);
        harness.get_by_label("Export …").click();
        steps(&mut harness, 5);
        assert!(harness.state().export.open);
        assert!(harness.query_by_label_contains("Stronger colors on newer phones").is_some());
        harness.state_mut().export.open = false;
        steps(&mut harness, 3);
        press(&mut harness, Key::S);
        assert!(harness.state().proof().is_none());

        // A file that is no profile leaves everything as it was.
        let broken = dir.path().join("x.icc");
        std::fs::write(&broken, "nothing").unwrap();
        harness.state_mut().proof_with(broken);
        assert_eq!(harness.state().proofing.color, rd_export::Color::DisplayP3);
        assert!(harness.state().settings.proof.profile.is_none());
    }

    /// ProPhoto RGB needs 16 bits, JPEG does not have them.
    #[test]
    fn color_spaces_fit_the_format() {
        use egui_kittest::kittest::Queryable;
        let dir = tempfile::tempdir().unwrap();
        image::RgbImage::new(60, 40).save(dir.path().join("a.jpg")).unwrap();
        let mut harness = start(dir.path());
        harness.state_mut().export.open = true;
        steps(&mut harness, 5);
        let choose = |harness: &mut Harness<'_, App>, name: &str| {
            harness.get_by_role_and_label(egui::accesskit::Role::ComboBox, "Color space").click();
            steps(harness, 5);
            let found =
                harness.query_by_role_and_label(egui::accesskit::Role::Button, name).map(|n| n.click());
            steps(harness, 5);
            found.is_some()
        };
        assert!(choose(&mut harness, "Display P3"));
        assert!(!choose(&mut harness, "ProPhoto RGB"));
        press(&mut harness, Key::Escape);
        harness.state_mut().export.open = true;
        steps(&mut harness, 5);
        harness.get_by_label("PNG").click();
        steps(&mut harness, 5);
        assert!(choose(&mut harness, "ProPhoto RGB"));
        assert!(harness.query_by_label_contains("saved with 16 bits").is_some());
        harness.get_by_label("JPEG").click();
        steps(&mut harness, 5);
        assert!(harness.query_by_label_contains("Looks right everywhere").is_some());
    }

    /// Two exposures become a third photo in the open folder.
    #[test]
    fn exposures_are_merged() {
        use egui_kittest::kittest::NodeT;
        use egui_kittest::kittest::Queryable;
        let dir = tempfile::tempdir().unwrap();
        for (name, speed) in [("a.dng", 100), ("b.dng", 400)] {
            let bytes = crate::worker::support::exposed(320, 240, 1, speed, |x, y| {
                let light = 0.2 + 0.1 * (x as f32 * 0.2).sin() * (y as f32 * 0.15).cos();
                [light * 100.0 / speed as f32; 3]
            });
            std::fs::write(dir.path().join(name), bytes).unwrap();
        }
        image::RgbImage::new(60, 40).save(dir.path().join("c.jpg")).unwrap();
        let mut harness = start(dir.path());
        // Wide enough for all buttons of the bar.
        harness.set_size(vec2(1700.0, 800.0));
        press(&mut harness, Key::G);
        steps(&mut harness, 20);
        // Only raw photos can be merged.
        for (marked, offered) in [([0, 2], false), ([0, 1], true)] {
            harness.state_mut().marked = marked.into();
            steps(&mut harness, 2);
            harness.get_by_role_and_label(egui::accesskit::Role::Button, "a.dng").click_secondary();
            steps(&mut harness, 5);
            assert_eq!(harness.query_by_label("Merge exposures to HDR").is_some(), offered);
            assert_eq!(harness.query_by_label("Join focus series").is_some(), offered);
            assert_eq!(harness.get_by_label("HDR").accesskit_node().is_disabled(), !offered);
            if !offered {
                press(&mut harness, Key::Escape);
                steps(&mut harness, 5);
            }
        }
        harness.get_by_label("Merge exposures to HDR").click();
        wait(&mut harness, "merged photo", |a| a.photos().len() == 4 && a.merging == 0);
        steps(&mut harness, 20);
        let app = harness.state_mut();
        let place = app.photos().iter().position(|p| p.name == "b-HDR.dng").unwrap();
        app.ensure_known(place);
        assert!(matches!(&app.records[place], Saved::Known(r) if r.edit == rd_export::hdr::look()));

        app.marked =
            [0, 1].map(|i| app.photos().iter().position(|p| p.name == ["a.dng", "b.dng"][i]).unwrap()).into();
        app.act(crate::browser::Action::Merge(crate::saver::Merge::Focus));
        wait(&mut harness, "joined photo", |a| a.photos().len() == 5 && a.merging == 0);
        assert!(dir.path().join("a-Focus.dng").exists());
    }

    /// One look for many photos, with presets, transferring and snapshots.
    /// A click on a flag must not touch the stars of the selected photos, and the other way round.
    #[test]
    fn stars_and_flags_are_independent() {
        use egui_kittest::kittest::Queryable;
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.jpg", "b.jpg"] {
            image::RgbImage::new(60, 40).save(dir.path().join(name)).unwrap();
        }
        let mut harness = start(dir.path());
        let known = |app: &App| -> Vec<(u8, Flag)> {
            let known = |r: &Saved| match r {
                Saved::Known(r) => (r.rating, r.flag),
                _ => (0, Flag::None),
            };
            app.records.iter().map(known).collect()
        };
        press(&mut harness, Key::Num4);
        // While developing the buttons are with the information, the keys work everywhere.
        assert!(harness.state().view == View::Photo && harness.query_by_label("Pick (P)").is_none());
        press(&mut harness, Key::I);
        steps(&mut harness, 5);
        assert!(harness.query_by_label("Pick (P)").is_some());
        assert_eq!(known(harness.state())[0].0, 4);
        press(&mut harness, Key::G);
        harness.state_mut().marked = [0, 1].into();
        (0..20).for_each(|_| harness.step());
        let place = harness.get_by_label("Pick (P)").rect().center();
        click(&mut harness, place);
        harness.step();
        assert_eq!(known(harness.state()), [(4, Flag::Pick), (0, Flag::Pick)]);

        // Labels work the same way. Once more removes them, but only if all photos have it.
        let colors = |a: &App| -> Vec<Label> {
            let label = |r: &Saved| if let Saved::Known(r) = r { r.label } else { Label::None };
            a.records.iter().take(2).map(label).collect()
        };
        press(&mut harness, Key::Num7);
        assert_eq!(colors(harness.state()), [Label::Yellow; 2]);
        harness.state_mut().change_and_save(0, &|r| r.label = Label::Red);
        press(&mut harness, Key::Num7);
        assert_eq!(colors(harness.state()), [Label::Yellow; 2]);
        press(&mut harness, Key::Num7);
        assert_eq!(colors(harness.state()), [Label::None; 2]);
    }

    /// Without the model there is no trace of it. With it, keywords are suggested for each photo and
    /// photos are found by what is in them.
    #[test]
    fn keywords_are_suggested_and_content_is_found() {
        use egui_kittest::kittest::Queryable;
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.jpg", "b.jpg", "c.jpg"] {
            image::RgbImage::new(60, 40).save(dir.path().join(name)).unwrap();
        }
        let mut harness = start(dir.path());
        press(&mut harness, Key::G);
        steps(&mut harness, 20);
        assert!(harness.query_by_label("Suggestions").is_none());

        // An owl, an airplane and one photo that has not been analyzed yet.
        let print = |place: usize| {
            let mut values = [0.0; rd_ai::LENGTH];
            values[place] = 1.0;
            rd_ai::Fingerprint::new(&values).unwrap()
        };
        let photos = vec![Some((print(0), &["owl", "bird"][..])), Some((print(1), &["airplane"][..])), None];
        harness.state_mut().ai.pretend(photos);
        steps(&mut harness, 2);
        assert!(harness.query_by_label("+ owl").is_some() && harness.query_by_label("+ airplane").is_none());
        harness.state_mut().marked = [0, 1, 2].into();
        steps(&mut harness, 2);
        harness.get_by_label("+ owl  1").click_accesskit();
        steps(&mut harness, 2);
        let keywords = |app: &App, i: usize| match &app.records[i] {
            Saved::Known(record) => record.keywords.clone(),
            _ => Vec::new(),
        };
        assert_eq!(keywords(harness.state(), 0), ["owl"]);
        assert!(keywords(harness.state(), 1).is_empty() && harness.query_by_label("+ owl  1").is_none());
        harness.get_by_label("Add all 2 suggestions").click_accesskit();
        steps(&mut harness, 2);
        assert!(keywords(harness.state(), 0).contains(&"bird".to_owned()));
        assert!(keywords(harness.state(), 1).contains(&"airplane".to_owned()));
        assert!(keywords(harness.state(), 2).is_empty());

        // The answer to an older search does not count any more.
        let text = |place| vec![rd_ai::to_text(&print(place))];
        let mut new = Vec::new();
        harness.state_mut().filter.text = "plane".into();
        harness.state_mut().ai.pretend_search(7);
        for (id, place) in [(6, 0), (7, 1)] {
            let event = rd_ai::Event::Texts { id, fingerprints: text(place) };
            harness.state_mut().ai_event(event, &mut new);
        }
        steps(&mut harness, 2);
        assert_eq!(harness.state().shown, [1]);

        // The same field finds keywords and names. Those come first.
        harness.state_mut().filter.text = "owl".into();
        harness.state_mut().filter_changed = true;
        steps(&mut harness, 2);
        assert_eq!(harness.state().shown, [0, 1]);

        // A text that fits none of the photos finds none, instead of the least bad ones.
        harness.state_mut().filter.text = "submarine".into();
        harness.state_mut().ai.pretend_search(8);
        harness.state_mut().ai_event(rd_ai::Event::Texts { id: 8, fingerprints: text(2) }, &mut new);
        steps(&mut harness, 2);
        assert!(harness.state().shown.is_empty());
        assert!(harness.query_by_label("No picture looks like that").is_some());
        harness.get_by_label("Clear filter").click_accesskit();
        steps(&mut harness, 2);
        assert_eq!(harness.state().shown.len(), 3);
    }

    /// Something painted over is imagined by a model, and again after it was moved.
    #[test]
    fn things_are_removed_from_the_photo() {
        use base64::Engine;
        let dir = tempfile::tempdir().unwrap();
        image::RgbImage::from_pixel(900, 600, image::Rgb([120, 140, 90]))
            .save(dir.path().join("a.jpg"))
            .unwrap();
        let mut harness = start(dir.path());
        harness.state_mut().ai.pretend(vec![None]);
        wait(&mut harness, "photo", |a| a.photo.as_ref().is_some_and(|p| p.geometry.is_some()));
        let spot = |x: f32| rd_core::Spot {
            mode: rd_core::SpotMode::Remove,
            points: vec![[x, 0.3]],
            radius: 0.04,
            ..harness_heal()
        };
        // The helper answers with something blue.
        let mut file = std::io::Cursor::new(Vec::new());
        let blue = image::RgbImage::from_pixel(512, 512, image::Rgb([20, 40, 200]));
        blue.write_to(&mut file, image::ImageFormat::Png).unwrap();
        let picture = base64::engine::general_purpose::STANDARD.encode(file.into_inner());
        let answer = |harness: &mut Harness<'_, App>| {
            wait(harness, "question", |a| a.removing.waits_for_answer().is_some());
            let id = harness.state().removing.waits_for_answer().unwrap();
            // An older answer does not count.
            for id in [id + 7, id] {
                let event = rd_ai::Event::Filled { id, picture: picture.clone() };
                harness.state_mut().ai_event(event, &mut Vec::new());
            }
            steps(harness, 2);
        };
        // Two at once are worked on one after another.
        harness.state_mut().remove_spot(spot(0.3), None);
        harness.state_mut().remove_spot(spot(0.6), None);
        answer(&mut harness);
        assert_eq!(harness.state().edit.spots.len(), 1);
        answer(&mut harness);
        let spots = harness.state().edit.spots.clone();
        assert!(
            spots.len() == 2 && spots.iter().all(|s| s.fill.is_some()) && !harness.state().removing.is_busy()
        );
        // Somewhere else it has to be imagined again, in the same place of the list.
        let mut moved = spots[0].clone();
        moved.points[0][0] = 0.4;
        harness.state_mut().edit.spots[0] = moved.clone();
        harness.state_mut().remove_spot(moved, Some(0));
        answer(&mut harness);
        let new = &harness.state().edit.spots;
        assert!(new.len() == 2 && new[0].points[0][0] == 0.4 && new[0].fill != spots[0].fill);
        // Whatever goes wrong is said, and nothing keeps waiting.
        harness.state_mut().remove_spot(spot(0.5), None);
        let failed = rd_ai::Event::FillFailed { id: 9, error: "no memory".into() };
        harness.state_mut().ai_event(failed, &mut Vec::new());
        assert!(!harness.state().removing.is_busy() && harness.state().notice.as_ref().is_some_and(|n| n.1));
    }

    /// The tools need the clicks, so there have to be other ways.
    #[test]
    fn photos_can_be_zoomed_while_repairing() {
        use egui_kittest::kittest::Queryable;
        let dir = tempfile::tempdir().unwrap();
        image::RgbImage::from_pixel(3000, 2000, image::Rgb([99, 99, 99]))
            .save(dir.path().join("a.jpg"))
            .unwrap();
        let mut harness = start(dir.path());
        wait(&mut harness, "photo", |a| a.photo.as_ref().is_some_and(|p| p.geometry.is_some()));
        harness.state_mut().tab = Tab::Heal;
        steps(&mut harness, 3);
        let full = |a: &App| a.zoom.is_full(1.0);
        harness.get_by_label("100 %").click();
        steps(&mut harness, 3);
        assert!(full(harness.state()));
        harness.get_by_label("100 %").click();
        steps(&mut harness, 3);
        assert!(harness.state().zoom.is_fit());
        let scroll = |harness: &mut Harness<'_, App>, unit, delta, modifiers| {
            let phase = egui::TouchPhase::Move;
            let source = egui::MouseWheelSource::Unknown;
            harness.event(egui::Event::ModifiersChanged(modifiers));
            harness.event(egui::Event::MouseWheel { unit, delta, phase, source, modifiers });
            steps(harness, 30);
            harness.event(egui::Event::ModifiersChanged(Modifiers::NONE));
        };
        let (line, point) = (egui::MouseWheelUnit::Line, egui::MouseWheelUnit::Point);
        mouse(&mut harness, egui::pos2(500.0, 400.0), None);
        // A touchpad only moves, and there is nothing to move yet.
        scroll(&mut harness, point, vec2(0.0, 90.0), Modifiers::NONE);
        assert!(harness.state().zoom.is_fit());
        // Together with shift the wheel is for the size of the tool.
        let radius = harness.state().tools.heal.radius;
        scroll(&mut harness, line, vec2(0.0, 2.0), Modifiers::SHIFT);
        assert!(harness.state().zoom.is_fit() && harness.state().tools.heal.radius > radius);
        scroll(&mut harness, line, vec2(0.0, 5.0), Modifiers::NONE);
        assert!(!harness.state().zoom.is_fit());
        // Zoomed in, the touchpad moves the photo, and so does the pressed wheel.
        let area = egui::Rect::from_min_size(egui::Pos2::ZERO, vec2(600.0, 400.0));
        let shown = |a: &App| a.zoom.image_rect(area, vec2(3000.0, 2000.0), 1.0);
        let before = shown(harness.state());
        scroll(&mut harness, point, vec2(0.0, 90.0), Modifiers::NONE);
        let after = shown(harness.state());
        assert!((after.size() - before.size()).length() < 0.1 && after.min.y > before.min.y + 10.0);
        let mut pos = egui::pos2(500.0, 400.0);
        let button = egui::PointerButton::Middle;
        for pressed in [true, false] {
            harness.event(egui::Event::PointerButton { pos, button, pressed, modifiers: Modifiers::NONE });
            harness.step();
            for _ in 0..3 {
                pos.x -= 20.0;
                mouse(&mut harness, pos, None);
            }
        }
        assert!(shown(harness.state()).min.x < after.min.x - 20.0);
        scroll(&mut harness, line, vec2(0.0, -20.0), Modifiers::NONE);
        assert!(harness.state().zoom.is_fit() && harness.state().edit.spots.is_empty());
        // Also right after a repair, which is selected then: this is for the next one.
        let place = egui::pos2(500.0, 400.0);
        click(&mut harness, place);
        wait(&mut harness, "repair", |a| a.edit.spots.len() == 1);
        steps(&mut harness, 2);
        assert_eq!(harness.state().tools.spot, Some(0));
        let radius = harness.state().edit.spots[0].radius;
        scroll(&mut harness, line, vec2(0.0, 3.0), Modifiers::SHIFT);
        assert!(harness.state().tools.heal.radius > radius * 1.2);
        assert_eq!(harness.state().edit.spots[0].radius, radius);
        // The brush for masks.
        harness.state_mut().tab = Tab::Masks;
        harness.state_mut().edit.masks = selftest::masks();
        harness.state_mut().tools.mask = Some(0);
        steps(&mut harness, 3);
        let radius = harness.state().tools.radius;
        scroll(&mut harness, line, vec2(0.0, 3.0), Modifiers::SHIFT);
        assert!(harness.state().tools.radius > radius * 1.2 && harness.state().zoom.is_fit());
    }

    /// Choosing the other tool is for whatever comes next, not for what is already there.
    #[test]
    fn repairs_do_not_turn_into_removals() {
        use egui_kittest::kittest::Queryable;
        use rd_core::SpotMode;
        let dir = tempfile::tempdir().unwrap();
        image::RgbImage::from_pixel(900, 600, image::Rgb([120, 140, 90]))
            .save(dir.path().join("a.jpg"))
            .unwrap();
        let mut harness = start(dir.path());
        harness.state_mut().ai.pretend(vec![None]);
        wait(&mut harness, "photo", |a| a.photo.as_ref().is_some_and(|p| p.geometry.is_some()));
        harness.state_mut().tab = Tab::Heal;
        steps(&mut harness, 3);
        let place = egui::pos2(500.0, 400.0);
        click(&mut harness, place);
        wait(&mut harness, "repair", |a| a.edit.spots.len() == 1);
        steps(&mut harness, 2);
        assert_eq!(harness.state().tools.spot, Some(0));
        harness.get_by_label("Remove (AI)").click();
        steps(&mut harness, 3);
        let app = harness.state();
        assert_eq!((app.edit.spots[0].mode, app.tools.spot), (SpotMode::Heal, None));
        assert!(app.tools.heal.mode == SpotMode::Remove && !app.removing.is_busy());
        // Painting on top of the repair asks the model instead of grabbing the repair.
        click(&mut harness, place);
        assert!(harness.state().removing.is_busy() && harness.state().tools.spot.is_none());
        harness.state_mut().removing.cancel();
        // Back again, heal and clone may be exchanged as before.
        harness.get_by_label("Clone").click();
        steps(&mut harness, 3);
        assert_eq!(harness.state().edit.spots[0].mode, SpotMode::Heal);
        click(&mut harness, place);
        assert_eq!(harness.state().tools.spot, Some(0));
        steps(&mut harness, 2);
        harness.get_by_label("Clone").click();
        steps(&mut harness, 3);
        assert_eq!(harness.state().edit.spots[0].mode, SpotMode::Clone);
    }

    /// The photo would cover part of the panel if anything in it was too wide.
    #[test]
    fn downloads_fit_into_the_side_panel() {
        use egui_kittest::kittest::Queryable;
        let dir = tempfile::tempdir().unwrap();
        image::RgbImage::from_pixel(300, 200, image::Rgb([9, 9, 9])).save(dir.path().join("a.jpg")).unwrap();
        let mut harness = start(dir.path());
        wait(&mut harness, "photo", |a| a.photo.as_ref().is_some_and(|p| p.geometry.is_some()));
        // The bar above the photo ends where the panel begins.
        let end = |harness: &Harness<'_, App>| harness.get_by_label("Export …").rect().right();
        let before = end(&harness);
        harness.state_mut().tools.heal.mode = rd_core::SpotMode::Remove;
        for tab in [Tab::Heal, Tab::Masks] {
            harness.state_mut().tab = tab;
            harness.state_mut().ai.pretend_loading();
            steps(&mut harness, 5);
            assert!(harness.query_all_by_label("Cancel download").count() > 0);
            assert_eq!(end(&harness), before);
        }
    }

    fn harness_heal() -> rd_core::Spot {
        crate::tools::Tools::default().heal
    }

    /// Faces that belong together are offered for naming, and the name becomes a suggestion.
    #[test]
    fn people_are_named_and_found_again() {
        use base64::Engine;
        use egui_kittest::kittest::Queryable;
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.jpg", "b.jpg", "c.jpg", "d.jpg"] {
            image::RgbImage::new(60, 40).save(dir.path().join(name)).unwrap();
        }
        let mut harness = start(dir.path());
        press(&mut harness, Key::G);
        steps(&mut harness, 20);
        harness.state_mut().ai.pretend(vec![None; 4]);
        steps(&mut harness, 2);
        // Off until the user wants it.
        assert!(harness.query_by_label("People").is_none());
        harness.state_mut().settings.people = true;

        let mut jpeg = std::io::Cursor::new(Vec::new());
        image::RgbImage::new(8, 8).write_to(&mut jpeg, image::ImageFormat::Jpeg).unwrap();
        let picture = base64::engine::general_purpose::STANDARD.encode(jpeg.into_inner());
        let face = |person: usize, turn: usize| {
            let mut values = [0.0; 128];
            (values[person], values[50 + turn]) = (1.0, 0.5);
            let print = rd_ai::to_text(&rd_ai::FacePrint::new(&values).unwrap());
            rd_ai::Face { area: [0.1; 4], print, picture: picture.clone() }
        };
        // One person in two photos together with others, somebody else in the third, nobody in the last.
        let crowd = &mut harness.state_mut().ai.crowd;
        crowd.set(0, &[face(1, 0), face(2, 1)]);
        crowd.set(1, &[face(1, 2)]);
        crowd.set(2, &[face(3, 3)]);
        crowd.set(3, &[]);
        crowd.refresh(false);
        steps(&mut harness, 3);
        harness.get_by_label("Unknown person in 2 photos").click_accesskit();
        steps(&mut harness, 3);
        assert_eq!(harness.state().shown, [0, 1]);
        harness.state_mut().name_faces("Anna", &[(0, 0), (1, 0)]);
        steps(&mut harness, 3);
        assert_eq!(harness.state().shown, [0, 1]);
        assert!(harness.query_by_label("Unknown person in 2 photos").is_none());
        harness.get_by_label("Add “Anna” as keyword to 2 photos").click_accesskit();
        steps(&mut harness, 3);
        let keywords = |app: &App| -> Vec<usize> {
            let known = |r: &Saved| matches!(r, Saved::Known(r) if r.keywords == ["Anna"]);
            (0..4).filter(|i| known(&app.records[*i])).collect()
        };
        assert_eq!(keywords(harness.state()), [0, 1]);

        // Photos added later are recognized, and everything can be forgotten.
        harness.get_by_label("Clear filter").click_accesskit();
        let crowd = &mut harness.state_mut().ai.crowd;
        crowd.set(3, &[face(1, 5)]);
        crowd.refresh(false);
        harness.state_mut().mark(3, Pick::Single);
        steps(&mut harness, 3);
        harness.get_by_label("+ Anna").click_accesskit();
        steps(&mut harness, 3);
        assert_eq!(keywords(harness.state()), [0, 1, 3]);

        // What is not a person is removed with everything that looks like it, until it is restored.
        let crowd = &mut harness.state_mut().ai.crowd;
        crowd.set(1, &[face(1, 2), face(7, 6)]);
        crowd.set(2, &[face(7, 7)]);
        crowd.refresh(false);
        steps(&mut harness, 3);
        harness.get_by_label("Unknown person in 2 photos").click_secondary();
        steps(&mut harness, 5);
        harness.get_by_label("Not a person, remove").click();
        steps(&mut harness, 5);
        assert!(harness.query_by_label("Unknown person in 2 photos").is_none());
        assert_eq!(harness.state().ai.crowd.dismissed(), 2);
        harness.state_mut().mark(2, Pick::Single);
        steps(&mut harness, 3);
        assert!(harness.query_by_label("Unknown, click to name").is_none());
        harness.state_mut().restore_faces();
        steps(&mut harness, 3);
        assert!(harness.query_by_label("Unknown person in 2 photos").is_some());
        harness.state_mut().forget_people();
        steps(&mut harness, 3);
        assert!(harness.state().ai.crowd.is_empty());
    }

    #[test]
    fn looks_are_shared_between_photos() {
        use egui_kittest::kittest::Queryable;
        let dir = tempfile::tempdir().unwrap();
        for name in ["a.jpg", "b.jpg", "c.jpg", "d.jpg"] {
            let path = dir.path().join(name);
            image::RgbImage::from_pixel(600, 400, image::Rgb([120, 90, 60])).save(path).unwrap();
        }
        let edits = |harness: &Harness<'_, App>| -> Vec<EditState> {
            harness.state().records.iter().map(saved_edit).collect()
        };
        let choose = Modifiers::COMMAND | Modifiers::SHIFT;
        let mut harness = start(dir.path());
        // Otherwise the less common commands are in a menu.
        harness.set_size(vec2(1700.0, 800.0));
        let collection = Collection::new(Some(dir.path().join("presets")));
        harness.state_mut().looks = Looks::new(collection.clone());

        // Hovering only previews, clicking applies.
        for open in [false, true] {
            command(&mut harness, Modifiers::SHIFT, Key::P);
            assert_eq!(harness.state().presets_open, open);
        }
        for _ in 0..30 {
            harness.step();
        }
        let place = harness.get_by_label("Vivid").rect().center();
        mouse(&mut harness, place, None);
        harness.step();
        assert_eq!(harness.state().looks.preview.as_ref().map(|e| e.contrast), Some(20.0));
        assert_eq!(harness.state().edit, EditState::default());
        mouse(&mut harness, egui::pos2(300.0, 300.0), None);
        harness.step();
        assert_eq!(harness.state().looks.preview, None);
        click(&mut harness, place);
        assert_eq!(harness.state().edit.contrast, 20.0);
        // Its strength can be changed, and undoing leads back to the slider as it was.
        steps(&mut harness, 2);
        let slider = harness.get_by_role_and_label(egui::accesskit::Role::Slider, "Strength").rect();
        let at = |x: f32| egui::pos2(slider.left() + slider.width() * x, slider.center().y);
        mouse(&mut harness, at(0.5), Some(true));
        mouse(&mut harness, at(0.4), None);
        mouse(&mut harness, at(0.25), None);
        mouse(&mut harness, at(0.25), Some(false));
        steps(&mut harness, 2);
        let weaker = harness.state().edit.contrast;
        assert!(weaker > 5.0 && weaker < 15.0, "{weaker}");
        command(&mut harness, Modifiers::COMMAND, Key::Z);
        assert_eq!(harness.state().edit.contrast, 20.0);
        assert!(harness.query_by_label("Strength").is_some());
        command(&mut harness, Modifiers::COMMAND, Key::Z);
        assert!(harness.query_by_label("Strength").is_none());
        assert_eq!(harness.state().edit, EditState::default());
        command(&mut harness, choose, Key::Z);

        // The other groups are closed until they are needed. The menus count through all of them.
        assert!(harness.query_by_label("Reportage").is_none());
        harness.get_by_label("Black and white").click_accesskit();
        steps(&mut harness, 30);
        assert!(harness.query_by_label("Reportage").is_some());
        harness.get_by_label("Black and white").click_accesskit();
        steps(&mut harness, 30);
        let names: Vec<String> = harness.state().looks.names().into_iter().flat_map(|g| g.1).collect();
        let presets: Vec<String> = harness.state().looks.all().map(|p| p.name.clone()).collect();
        assert_eq!(names, presets);

        // Take a snapshot, keep editing, return.
        harness.get_by_label("Take snapshot").click_accesskit();
        harness.step();
        harness.step();
        let kept = harness.state().edit.clone();
        harness.state_mut().edit.exposure = 1.0;
        harness.state_mut().edit.crop.angle = 3.0;
        harness.state_mut().edited(true);
        harness.step();
        harness.get_by_label("Snapshot 1").click_accesskit();
        harness.step();
        harness.step();
        assert_eq!(harness.state().edit, kept);
        command(&mut harness, Modifiers::COMMAND, Key::Z);
        assert_eq!(harness.state().edit.exposure, 1.0);

        // The history leads to any step and back again.
        let before = harness.state().edit.clone();
        harness.get_by_label("Photo opened").click_accesskit();
        steps(&mut harness, 2);
        assert_eq!(harness.state().edit, EditState::default());
        harness.get_by_label("Several settings").click_accesskit();
        steps(&mut harness, 2);
        assert_eq!(harness.state().edit, before);
        assert!(harness.query_by_label("Preset “Vivid”").is_some());

        // Save an own preset.
        harness.get_by_label("Save as preset …").click_accesskit();
        harness.step();
        harness.step();
        harness.event(egui::Event::Text("My look".into()));
        harness.step();
        harness.get_by_label("Save").click();
        harness.step();
        harness.step();
        assert_eq!(collection.load().len(), 1);
        assert_eq!(collection.load()[0].edit.exposure, 1.0);

        // Transfer everything except the crop to two other photos.
        command(&mut harness, choose, Key::C);
        harness.get_by_label("Copy").click();
        harness.step();
        harness.step();
        press(&mut harness, Key::G);
        harness.state_mut().mark(1, Pick::Single);
        harness.state_mut().mark(2, Pick::Toggle);
        harness.step();
        command(&mut harness, choose, Key::V);
        let all = edits(&harness);
        for i in [1, 2] {
            assert_eq!((all[i].exposure, all[i].contrast, all[i].crop.angle), (1.0, 20.0, 0.0));
        }
        assert_eq!(all[3], EditState::default());

        // The bar above the grid resets both, undoing brings back only what was not edited since.
        harness.get_by_label("Reset edits").click();
        steps(&mut harness, 2);
        assert!(edits(&harness)[1..].iter().all(|e| *e == EditState::default()));
        command(&mut harness, Modifiers::COMMAND, Key::Z);
        assert_eq!(edits(&harness)[1..3], all[1..3]);
        harness.get_by_label("Reset edits").click();
        steps(&mut harness, 2);
        harness.state_mut().change_and_save(1, &|r| r.edit.contrast = -5.0);
        command(&mut harness, Modifiers::COMMAND, Key::Z);
        assert_eq!((edits(&harness)[1].contrast, &edits(&harness)[2]), (-5.0, &all[2]));

        // Rotating works for all selected photos and can be undone. Four turns are none.
        press(&mut harness, Key::R);
        assert!(edits(&harness)[1..3].iter().all(|e| e.crop.turns == 1));
        harness.get_by_label("Rotate left (Shift + R)").click();
        steps(&mut harness, 2);
        harness.get_by_label("Rotate left (Shift + R)").click();
        steps(&mut harness, 2);
        assert!(edits(&harness)[1..3].iter().all(|e| e.crop.turns == 3));
        command(&mut harness, Modifiers::COMMAND, Key::Z);
        assert!(edits(&harness)[1..3].iter().all(|e| e.crop.turns == 0));

        // Histogram, warning and capture data of the selected photo.
        steps(&mut harness, 3);
        wait(&mut harness, "histogram", |a| a.thumbs.histogram(a.selected).is_some());
        assert!(harness.query_by_label("Image and file").is_some());
        press(&mut harness, Key::J);
        assert!(harness.state().clipping.shadows && harness.state().clipping.highlights);
        press(&mut harness, Key::J);
        assert_eq!(harness.state().clipping, Clipping::default());

        // The photo open in the background must not bring back its old state.
        harness.state_mut().mark(0, Pick::Single);
        harness.state_mut().act(browser::Action::ResetEdit);
        press(&mut harness, Key::D);
        assert_eq!(harness.state().edit, EditState::default());
        press(&mut harness, Key::Num2);
        drop(harness);

        let stored = |name: &str| rd_sidecar::Store::new(None).load(&dir.path().join(name)).unwrap().unwrap();
        let first = stored("a.jpg");
        assert_eq!((first.edit, first.rating), (EditState::default(), 2));
        assert_eq!((first.snapshots.len(), &first.snapshots[0].edit), (1, &kept));
        assert_eq!(stored("c.jpg").edit.exposure, 1.0);
        assert!(!dir.path().join("d.jpg.xmp").exists());
    }

    /// Rating and keywords count at once, the settings only on demand and for all selected photos.
    #[test]
    fn adobe_settings_are_taken_over() {
        use egui_kittest::kittest::Queryable;

        let dir = tempfile::tempdir().unwrap();
        for name in ["a.jpg", "b.jpg", "c.jpg"] {
            image::RgbImage::from_pixel(60, 40, image::Rgb([120, 90, 60]))
                .save(dir.path().join(name))
                .unwrap();
        }
        let text = r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
            <rdf:Description rdf:about="" xmlns:xmp="http://ns.adobe.com/xap/1.0/" xmp:Rating="4"
            xmlns:crs="http://ns.adobe.com/camera-raw-settings/1.0/" crs:Exposure2012="+1.25" crs:HasCrop="True"
            crs:CropLeft="0.5" crs:CropTop="0" crs:CropRight="1" crs:CropBottom="1"/></rdf:RDF></x:xmpmeta>"#;
        std::fs::write(dir.path().join("a.xmp"), text).unwrap();
        let mut harness = start(dir.path());
        press(&mut harness, Key::G);
        let record = |a: &App, i: usize| match &a.records[i] {
            Saved::Known(record) => (**record).clone(),
            _ => Record::default(),
        };
        wait(&mut harness, "rating", |a| record(a, 0).rating == 4);
        assert_eq!(record(harness.state(), 0).edit, EditState::default());

        // The bar offers them, in both views, and is gone afterwards.
        let offer = "1 photo has develop settings from Adobe.";
        wait(&mut harness, "offer", |a| a.offer.has(&a.photos()[0]));
        assert!(!harness.state().offer.has(&harness.state().photos()[1]));
        steps(&mut harness, 2);
        assert!(harness.query_by_label(offer).is_some());
        harness.get_by_label("Take over").click();
        wait(&mut harness, "taken over", |a| record(a, 0).edit.exposure == 1.25);
        steps(&mut harness, 2);
        assert!(harness.query_by_label(offer).is_none());
        command(&mut harness, Modifiers::COMMAND, Key::Z);
        steps(&mut harness, 2);
        assert_eq!(record(harness.state(), 0).edit, EditState::default());
        assert!(harness.query_by_label(offer).is_some());
        harness.get_by_label("Later").click();
        steps(&mut harness, 2);
        assert!(harness.query_by_label(offer).is_none());

        harness.state_mut().mark(0, Pick::Single);
        harness.state_mut().mark(1, Pick::Toggle);
        harness.state_mut().act(browser::Action::TakeOverSettings);
        wait(&mut harness, "settings", |a| record(a, 0).edit.exposure == 1.25);
        let notice = harness.state().notice.clone().unwrap().0;
        assert!(notice.contains('1') && notice.contains('2'), "{notice}");
        let crop = record(harness.state(), 0).edit.crop.rect.unwrap();
        assert_eq!((crop.cx, crop.width, crop.height), (0.75, 0.5, 1.0));
        assert_eq!(record(harness.state(), 1).edit, EditState::default());
        harness.step();
        command(&mut harness, Modifiers::COMMAND, Key::Z);
        assert_eq!(record(harness.state(), 0).edit, EditState::default());

        harness.state_mut().mark(2, Pick::Single);
        harness.state_mut().act(browser::Action::TakeOverSettings);
        wait(&mut harness, "nothing found", |a| {
            a.notice.as_ref().is_some_and(|n| n.0.starts_with("No settings"))
        });
        drop(harness);
        assert_eq!(std::fs::read_to_string(dir.path().join("a.xmp")).unwrap(), text);
    }

    /// From the button to the stored mask, with the answer the helper would give.
    #[test]
    fn found_masks_become_part_of_the_edit() {
        use base64::Engine;
        use egui_kittest::kittest::Queryable;
        use rd_core::{Motif, Shape};
        let dir = tempfile::tempdir().unwrap();
        image::RgbImage::from_pixel(600, 400, image::Rgb([90, 120, 60]))
            .save(dir.path().join("a.jpg"))
            .unwrap();
        let mut harness = start(dir.path());
        wait(&mut harness, "photo", |a| a.fit.shown.is_some());
        press(&mut harness, Key::M);
        steps(&mut harness, 5);
        assert!(harness.query_by_label("Subject").is_none(), "only with the helper");
        harness.state_mut().ai.pretend(vec![None]);
        steps(&mut harness, 3);
        let answer = |left: bool| {
            let mut file = std::io::Cursor::new(Vec::new());
            let mask =
                image::GrayImage::from_fn(60, 40, |x, _| image::Luma([255 * u8::from((x < 30) == left)]));
            mask.write_to(&mut file, image::ImageFormat::Png).unwrap();
            base64::engine::general_purpose::STANDARD.encode(file.into_inner())
        };
        harness.get_by_label("Background").click();
        wait(&mut harness, "picture for the model", |a| a.smart.waits_for_answer().is_some());
        let id = harness.state().smart.waits_for_answer().unwrap();
        harness.state_mut().mask_found(id + 7, &answer(true));
        assert!(harness.state().edit.masks.is_empty(), "answer to something else");
        harness.state_mut().mask_found(id, &answer(true));
        steps(&mut harness, 3);
        let edit = &harness.state().edit;
        assert_eq!((edit.masks.len(), edit.masks[0].name.as_str()), (1, "Background 1"));
        assert!(edit.masks[0].parts[0].inverted);
        harness.state_mut().edit.masks[0].adjust.exposure = -3.0;
        harness.state_mut().edited(true);

        // Objects grow with every click.
        harness.get_by_label("Object").click();
        steps(&mut harness, 2);
        let place = egui::pos2(500.0, 400.0);
        click(&mut harness, place);
        wait(&mut harness, "first click", |a| a.smart.waits_for_answer().is_some());
        let id = harness.state().smart.waits_for_answer().unwrap();
        harness.state_mut().mask_found(id, &answer(true));
        steps(&mut harness, 3);
        assert_eq!(harness.state().edit.masks.len(), 2);
        let before = harness.state().edit.masks[1].parts[0].shape.clone();
        assert!(matches!(before, Shape::Picture { of: Motif::Object, .. }));
        click(&mut harness, place + vec2(60.0, 0.0));
        wait(&mut harness, "second click", |a| a.smart.waits_for_answer().is_some());
        assert!(harness.state().zoom.is_fit(), "clicking must not zoom");
        let id = harness.state().smart.waits_for_answer().unwrap();
        harness.state_mut().mask_found(id, &answer(false));
        steps(&mut harness, 3);
        let masks = &harness.state().edit.masks;
        assert!(masks.len() == 2 && masks[1].parts.len() == 1 && masks[1].parts[0].shape != before);
        // Undoing takes the click back as well.
        assert_eq!(harness.state().object_points(), 2);
        harness.state_mut().step_history(true);
        assert_eq!(harness.state().edit.masks[1].parts[0].shape, before);
        assert_eq!(harness.state().object_points(), 1);
        harness.state_mut().start_smart(Placing { kind: Kind::Sky, combine: None });
        wait(&mut harness, "sky", |a| a.smart.waits_for_answer().is_some());
        harness.state_mut().smart_failed("no sky");
        assert!(harness.state().notice.as_ref().is_some_and(|n| n.1) && !harness.state().smart.is_busy());

        let edit = harness.state().edit.clone();
        drop(harness);
        let stored = rd_sidecar::Store::new(None).load(&dir.path().join("a.jpg")).unwrap().unwrap();
        assert_eq!(stored.edit, edit);
    }

    /// Paint and drag masks, remove spots, and everything is kept.
    #[test]
    fn masks_and_repairs_work_with_the_mouse() {
        use egui_kittest::kittest::Queryable;
        use rd_core::Shape;
        let dir = tempfile::tempdir().unwrap();
        image::RgbImage::from_fn(900, 600, |x, y| {
            let far = (x as f32 - 450.0).hypot(y as f32 - 300.0);
            image::Rgb(if far < 8.0 { [10, 10, 10] } else { [120, 100, 80] })
        })
        .save(dir.path().join("a.jpg"))
        .unwrap();
        let mut harness = start(dir.path());
        let drag = |harness: &mut Harness<'_, App>, points: &[[f32; 2]]| {
            let at = |p: &[f32; 2]| egui::pos2(p[0], p[1]);
            mouse(harness, at(&points[0]), None);
            mouse(harness, at(&points[0]), Some(true));
            points[1..].iter().for_each(|p| mouse(harness, at(p), None));
            mouse(harness, at(&points[points.len() - 1]), Some(false));
        };

        // Brush: two strokes, one of them undone.
        press(&mut harness, Key::M);
        assert!(harness.state().tab == Tab::Masks);
        steps(&mut harness, 30);
        harness.get_by_label("Brush").click();
        steps(&mut harness, 2);
        assert_eq!(harness.state().shown_mask(), Some(0));
        drag(&mut harness, &[[250.0, 250.0], [300.0, 260.0], [380.0, 300.0]]);
        drag(&mut harness, &[[300.0, 400.0], [360.0, 400.0]]);
        let strokes = |a: &App| match &a.edit.masks[0].parts[0].shape {
            Shape::Brush { strokes } => strokes.clone(),
            _ => panic!("brush expected"),
        };
        assert_eq!(strokes(harness.state()).len(), 2);
        assert!(strokes(harness.state())[0].points.len() >= 3);
        assert!(harness.state().zoom.is_fit(), "painting must not zoom");
        command(&mut harness, Modifiers::COMMAND, Key::Z);
        assert_eq!(strokes(harness.state()).len(), 1);

        // Like layers: hide with the eye, delete with the trash can.
        wait(&mut harness, "mask preview", |a| a.tools.previews.len() == 1);
        harness.get_by_label("Hide Brush 1").click();
        steps(&mut harness, 2);
        assert!(!harness.state().edit.masks[0].enabled);
        harness.get_by_label("Show Brush 1").click();
        steps(&mut harness, 2);
        assert!(harness.state().edit.masks[0].enabled);
        harness.get_by_label("Delete Brush 1").click();
        steps(&mut harness, 2);
        assert!(harness.state().edit.masks.is_empty() && harness.state().tools.mask.is_none());
        command(&mut harness, Modifiers::COMMAND, Key::Z);
        assert_eq!(strokes(harness.state()).len(), 1);
        harness.get_by_label("Brush 1").click();
        steps(&mut harness, 2);
        assert_eq!(harness.state().tools.mask, Some(0));

        // Moving a slider of the mask hides the red area.
        harness.state_mut().edit.masks[0].adjust.exposure = 1.0;
        harness.state_mut().edited(true);
        press(&mut harness, Key::O);
        assert_eq!(harness.state().shown_mask(), None);

        // Second mask: drag out a gradient, then move its end.
        harness.get_by_label("Linear gradient").click();
        steps(&mut harness, 2);
        assert!(harness.state().tools.placing.is_some());
        drag(&mut harness, &[[300.0, 200.0], [300.0, 260.0], [300.0, 350.0]]);
        let line = |a: &App| match a.edit.masks[1].parts[0].shape {
            Shape::Linear { from, to } => [from, to],
            _ => panic!("gradient expected"),
        };
        let [from, to] = line(harness.state());
        assert!(to[1] > from[1] + 0.1 && (to[0] - from[0]).abs() < 0.01, "{from:?} {to:?}");
        drag(&mut harness, &[[300.0, 350.0], [330.0, 380.0], [400.0, 400.0]]);
        let [same, moved] = line(harness.state());
        assert!(same == from && moved[0] > to[0] + 0.05, "{moved:?}");

        // Esc clears the selection first, then a click zooms again.
        press(&mut harness, Key::Escape);
        assert!(harness.state().view == View::Photo && harness.state().tools.mask.is_none());

        // Click the spot in the middle of the picture, the program finds the source.
        press(&mut harness, Key::H);
        steps(&mut harness, 30);
        let size = harness.state().photo.as_ref().unwrap().size;
        assert_eq!(size, Some([900, 600]));
        let geometry = harness.state().photo.as_ref().unwrap().geometry.clone().unwrap();
        let spot = rd_core::Spot {
            points: vec![geometry.to_sensor([0.5, 0.5])],
            radius: 0.02,
            ..harness.state().tools.heal.clone()
        };
        harness.state().worker.send(Command::PlaceSpot(spot));
        wait(&mut harness, "source", |a| a.edit.spots.len() == 1);
        assert_ne!(harness.state().edit.spots[0].offset, [0.0; 2]);
        click(&mut harness, egui::pos2(250.0, 250.0));
        wait(&mut harness, "second repair", |a| a.edit.spots.len() == 2);
        assert_eq!(harness.state().tools.spot, Some(1));
        press(&mut harness, Key::Delete);
        assert_eq!(harness.state().edit.spots.len(), 1);

        let edit = harness.state().edit.clone();
        drop(harness);
        let mut harness = start(dir.path());
        assert_eq!(harness.state().edit, edit);
        assert_eq!(harness.state().tools.mask, None);
        // Not transferred to another photo unless chosen explicitly.
        let copied = EditState::default().with(&edit, rd_core::Parts::default());
        assert!(copied.masks.is_empty() && copied.spots.is_empty());
        press(&mut harness, Key::G);
    }

    /// Import, organize, find, export together.
    #[test]
    fn catalog_from_import_to_batch_export() {
        use egui_kittest::kittest::Queryable;
        use rd_catalog::import::Job;

        let dir = tempfile::tempdir().unwrap();
        let photos = dir.path().join("shoot");
        std::fs::create_dir_all(photos.join("tag 2")).unwrap();
        for (i, name) in ["a.jpg", "b.jpg", "c.jpg", "tag 2/d.jpg"].iter().enumerate() {
            let color = image::Rgb([40 * i as u8 + 50, 90, 60]);
            image::RgbImage::from_pixel(300, 200, color).save(photos.join(name)).unwrap();
        }
        let open = || {
            let args = Args {
                maximized: false,
                path: None,
                backend: Backend::Cpu,
                view: None,
                window: None,
                catalog: Some(dir.path().join("catalog.sqlite")),
                screenshot: None,
                scroll_test: false,
            };
            let mut harness = Harness::builder()
                .with_step_dt(1.0 / 60.0)
                .with_size(vec2(1300.0, 800.0))
                .build_eframe(|cc| App::new(cc, args, None));
            harness.input_mut().max_texture_side = Some(8192);
            harness
        };
        let mut harness = open();
        harness.state_mut().manage.import_shows_catalog = true;
        harness.state_mut().ask(Ask::Import(Job { source: photos.clone(), recursive: true, copy: None }));
        wait(&mut harness, "Import", |a| a.photos().len() == 4 && a.scope() == Some(Scope::All));
        let name = |a: &App, i: usize| a.photos()[i].name.clone();

        // Select two photos, rate them and add keywords together.
        let find = |a: &App, wanted: &str| a.photos().iter().position(|p| p.name == wanted).unwrap();
        let (a, c) = (find(harness.state(), "a.jpg"), find(harness.state(), "c.jpg"));
        harness.state_mut().mark(a, Pick::Single);
        harness.state_mut().mark(c, Pick::Toggle);
        press(&mut harness, Key::Num5);
        harness.state_mut().change_targets(|r| r.add_keyword("Tournament"));
        harness.state_mut().act(browser::Action::Export);
        harness.state_mut().export.open = false;
        let ids = harness.state().target_ids();
        assert_eq!(ids.len(), 2);
        harness.state_mut().ask(Ask::CreateAlbum { name: "Best".into(), photos: ids });
        wait(&mut harness, "album", |a| a.manage.overview.albums.iter().any(|b| b.photos == 2));
        wait(&mut harness, "keyword", |a| a.manage.overview.keywords == ["Tournament"]);
        // Also without any other change to the catalog.
        harness.state_mut().change_targets(|r| r.add_keyword("Riding"));
        wait(&mut harness, "new keyword", |a| a.manage.overview.keywords == ["Riding", "Tournament"]);
        assert!(photos.join("a.jpg.xmp").exists() && !photos.join("b.jpg.xmp").exists());

        // Search and filter hide photos, navigation stays within the rest.
        harness.state_mut().filter.text = "tourn".into();
        harness.state_mut().filter_changed = true;
        harness.step();
        assert_eq!(harness.state().shown.len(), 2);
        press(&mut harness, Key::End);
        press(&mut harness, Key::ArrowRight);
        let state = harness.state();
        assert!(["a.jpg", "c.jpg"].contains(&name(state, state.selected).as_str()));
        drop(harness);

        // Restart: the catalog opens by itself. A photo was edited directly in its folder in the
        // meantime, which must show up.
        let store = Store::new(None);
        let mut record = store.load(&photos.join("b.jpg")).unwrap().unwrap_or_default();
        record.edit.exposure = 1.0;
        record.rating = 2;
        store.save(&photos.join("b.jpg"), &record).unwrap();
        let mut harness = open();
        wait(&mut harness, "catalog after restart", |a| a.photos().len() == 4);
        wait(&mut harness, "sync", |a| {
            let b = find(a, "b.jpg");
            matches!(&a.records[b], Saved::Known(r) if r.edit.exposure == 1.0 && r.rating == 2)
        });
        let album = harness.state().manage.overview.albums[0].id;

        // Esc leads back to the library, also after the older versions of a photo were read.
        harness.state_mut().tab = Tab::Info;
        press(&mut harness, Key::D);
        steps(&mut harness, 30);
        assert!(harness.state().view == View::Photo);
        press(&mut harness, Key::Escape);
        assert!(harness.state().view == View::Grid);

        // Drag a photo onto the album. Esc in between cancels, an unselected photo goes alone.
        let drag = |harness: &mut Harness<'_, App>, cancel: bool| {
            let photo = egui::accesskit::Role::Button;
            let from = harness.get_by_role_and_label(photo, "b.jpg").rect().center();
            let to = harness.get_by_label_contains("Best").rect().center();
            mouse(harness, from, None);
            mouse(harness, from, Some(true));
            for step in [0.1, 0.5, 1.0, 1.0] {
                mouse(harness, from + (to - from) * step, None);
            }
            assert!(egui::DragAndDrop::has_any_payload(&harness.ctx));
            if cancel {
                press(harness, Key::Escape);
            }
            mouse(harness, to, Some(false));
            steps(harness, 5);
        };
        steps(&mut harness, 10);
        harness.state_mut().notice = None;
        drag(&mut harness, true);
        assert_eq!(harness.state().notice, None);
        drag(&mut harness, false);
        assert_eq!(harness.state().notice.as_ref().unwrap().0, "1 photo added to “Best”");
        wait(&mut harness, "dropped photo", |a| a.manage.overview.albums[0].photos == 3);
        let photos_back = harness.state().target_ids();
        assert_eq!(harness.state().targets(), [find(harness.state(), "b.jpg")]);
        harness.state_mut().ask(Ask::RemoveFromAlbum { album, photos: photos_back });
        wait(&mut harness, "photo removed from album", |a| a.manage.overview.albums[0].photos == 2);

        harness.state_mut().load_scope(Scope::Album(album));
        wait(&mut harness, "album", |a| a.scope() == Some(Scope::Album(album)));
        assert_eq!(harness.state().photos().len(), 2);

        // An album that fills itself takes in whatever fits later on, and loses what no longer does.
        harness.state_mut().load_scope(Scope::All);
        wait(&mut harness, "everything", |a| a.scope() == Some(Scope::All) && a.photos().len() == 4);
        harness.state_mut().filter.stars = 5;
        harness.state_mut().filter_changed = true;
        steps(&mut harness, 2);
        harness.get_by_label("Save as album …").click_accesskit();
        steps(&mut harness, 3);
        assert!(harness.query_by_label("at least 5 stars").is_some());
        harness.event(egui::Event::Text("Top".into()));
        steps(&mut harness, 2);
        harness.get_by_label("Save").click();
        let count = |a: &App| a.manage.overview.albums.iter().find(|b| b.name == "Top").map(|b| b.photos);
        wait(&mut harness, "filling album", |a| count(a) == Some(2));
        harness.state_mut().filter.clear();
        harness.state_mut().filter_changed = true;
        steps(&mut harness, 2);
        let b = find(harness.state(), "b.jpg");
        harness.state_mut().mark(b, Pick::Single);
        press(&mut harness, Key::Num5);
        wait(&mut harness, "another photo", |a| count(a) == Some(3));
        let top = harness.state().manage.overview.albums.iter().find(|b| b.name == "Top").unwrap().clone();
        harness.state_mut().load_scope(Scope::Album(top.id));
        wait(&mut harness, "filling album", |a| a.scope() == Some(Scope::Album(top.id)));
        assert_eq!(harness.state().shown.len(), 3);
        let b = find(harness.state(), "b.jpg");
        harness.state_mut().mark(b, Pick::Single);
        press(&mut harness, Key::Num0);
        assert_eq!(harness.state().shown.len(), 2);
        wait(&mut harness, "one photo less", |a| count(a) == Some(2));
        // Changing the conditions leads back to the filter.
        harness.state_mut().adjust_album(top.id, top.name.clone(), top.rule.as_ref().unwrap());
        wait(&mut harness, "conditions", |a| a.scope() == Some(Scope::All) && a.filter.stars == 5);
        harness.state_mut().filter.text = "a.jp".into();
        harness.state_mut().filter_changed = true;
        steps(&mut harness, 2);
        harness.get_by_label("Save for “Top”").click_accesskit();
        wait(&mut harness, "narrower album", |a| count(a) == Some(1) && a.photos().len() == 1);
        assert!(!harness.state().filter.is_active());
        harness.state_mut().ask(Ask::DeleteAlbum(top.id));
        harness.state_mut().load_scope(Scope::Album(album));
        wait(&mut harness, "album", |a| a.scope() == Some(Scope::Album(album)) && count(a).is_none());

        // Select all and export.
        command(&mut harness, Modifiers::COMMAND, Key::A);
        assert_eq!(harness.state().targets().len(), 2);
        let target = dir.path().join("Export");
        let app = harness.state_mut();
        let cancel = app.export.begin(2);
        for index in app.targets() {
            app.saver.send(Task::Export {
                photo: app.photos()[index].path.clone(),
                record: Box::default(),
                options: rd_export::Options::new(rd_export::Format::Jpeg { quality: 80 }).into(),
                folder: target.clone(),
                engine: Engine::cpu(),
                cancel: cancel.clone(),
            });
        }
        wait(&mut harness, "batch export", |a| a.export.progress().is_none());
        assert_eq!(std::fs::read_dir(&target).unwrap().count(), 2);
        assert!(harness.state().notice.as_ref().unwrap().0.starts_with("2 photos exported"));

        // Removing from the catalog leaves the files alone.
        let ids = harness.state().target_ids();
        harness.state_mut().ask(Ask::Remove(ids));
        wait(&mut harness, "Remove", |a| a.manage.overview.total == 2 && a.photos().is_empty());
        assert!(photos.join("a.jpg").exists() && photos.join("a.jpg.xmp").exists());

        // Whole folders with a right click, Esc keeps them.
        let folder =
            |a: &App, name: &str| a.manage.overview.folders.iter().any(|(f, _)| f.path.ends_with(name));
        let choose = |harness: &mut Harness<'_, App>, name: &str, entry: &str| {
            harness.get_by_label_contains(name).click_secondary();
            steps(harness, 5);
            harness.get_by_label(entry).click();
            steps(harness, 5);
        };
        choose(&mut harness, "tag 2", "Remove from catalog …");
        assert!(harness.state().manage.is_asking());
        press(&mut harness, Key::Escape);
        assert!(!harness.state().manage.is_asking() && folder(harness.state(), "tag 2"));
        choose(&mut harness, "tag 2", "Remove from catalog …");
        harness.get_by_label("Remove").click();
        wait(&mut harness, "folder removed", |a| !folder(a, "tag 2"));
        assert!(photos.join("tag 2/d.jpg").exists());

        std::fs::remove_file(photos.join("b.jpg")).unwrap();
        harness.state_mut().ask(Ask::Sync);
        wait(&mut harness, "missing photo", |a| a.manage.overview.folders[0].0.missing == 1);
        choose(&mut harness, "shoot", "Remove missing photos …");
        harness.get_by_label("Remove").click();
        wait(&mut harness, "empty catalog", |a| a.manage.overview.folders.is_empty());
    }

    #[test]
    fn keyboard_controls_the_viewer() {
        let dir = std::env::temp_dir().join(format!("rd-app-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..40u8 {
            let image = image::RgbImage::from_pixel(3000, 2000, image::Rgb([i * 6, 90, 120]));
            image.save(dir.join(format!("bild{i}.jpg"))).unwrap();
        }
        let args = Args {
            maximized: false,
            path: Some(dir.clone()),
            backend: Backend::Cpu,
            view: None,
            window: None,
            catalog: None,
            screenshot: None,
            scroll_test: false,
        };
        let mut harness = Harness::builder()
            .with_step_dt(1.0 / 60.0)
            .with_size(vec2(1200.0, 800.0))
            .build_eframe(|cc| App::new(cc, args, None));
        // Like real graphics cards. The test environment assumes 2048 otherwise.
        harness.input_mut().max_texture_side = Some(8192);
        wait(&mut harness, "Folders", |a| a.folder.is_some());
        assert_eq!(harness.state().photos().len(), 40);
        assert_eq!(harness.state().photos()[10].name, "bild10.jpg");

        // Grid: sideways, one row down, to the end and back.
        press(&mut harness, Key::ArrowRight);
        assert_eq!(harness.state().selected, 1);
        let columns = harness.state().grid.columns;
        assert!(columns > 1);
        press(&mut harness, Key::ArrowDown);
        assert_eq!(harness.state().selected, 1 + columns);
        press(&mut harness, Key::End);
        assert_eq!(harness.state().selected, 39);
        wait(&mut harness, "thumbnails at the end", |a| a.thumbs.idle());
        press(&mut harness, Key::Home);
        assert_eq!(harness.state().selected, 0);

        // Single view, zoom to 100 % and browse with the same region.
        press(&mut harness, Key::Enter);
        assert!(harness.state().view == View::Photo);
        wait(&mut harness, "Photo", |a| a.fit.shown.is_some() && a.photo.as_ref().unwrap().size.is_some());
        press(&mut harness, Key::Space);
        wait(&mut harness, "region", |a| a.detail.shown.is_some());
        press(&mut harness, Key::ArrowRight);
        assert_eq!(harness.state().selected, 1);
        assert!(!harness.state().zoom.is_fit());
        wait(&mut harness, "region of the next photo", |a| a.detail.shown.is_some());
        press(&mut harness, Key::Z);
        assert!(harness.state().zoom.is_fit());

        // Mouse: click zooms, dragging moves, click fits again.
        let middle = egui::pos2(400.0, 350.0);
        click(&mut harness, middle);
        assert!(!harness.state().zoom.is_fit());
        let before = harness.state().zoom;
        mouse(&mut harness, middle, Some(true));
        mouse(&mut harness, middle + vec2(-60.0, -40.0), None);
        mouse(&mut harness, middle + vec2(-120.0, -80.0), None);
        mouse(&mut harness, middle + vec2(-120.0, -80.0), Some(false));
        assert!(!harness.state().zoom.is_fit() && harness.state().zoom != before);
        click(&mut harness, middle);
        assert!(harness.state().zoom.is_fit());

        // Edits are kept while browsing.
        harness.state_mut().edit.exposure = 1.0;
        harness.state_mut().edited(true);
        let edit = harness.state().edit.clone();
        press(&mut harness, Key::ArrowRight);
        assert_eq!(harness.state().edit, EditState::default());
        press(&mut harness, Key::ArrowLeft);
        assert_eq!(harness.state().edit, edit);

        // Panel, filmstrip, back to the grid.
        press(&mut harness, Key::I);
        assert!(harness.state().tab == Tab::Info && harness.state().panel_open);
        press(&mut harness, Key::I);
        assert!(harness.state().tab == Tab::Edit && harness.state().panel_open);
        press(&mut harness, Key::E);
        assert!(!harness.state().panel_open);
        press(&mut harness, Key::F);
        assert!(!harness.state().filmstrip_open);
        press(&mut harness, Key::Escape);
        assert!(harness.state().view == View::Grid);
        assert_eq!(harness.state().selected, 1);

        // A double click on the first photo opens it.
        press(&mut harness, Key::Home);
        for _ in 0..40 {
            harness.step();
        }
        let first = egui::pos2(330.0, 140.0);
        click(&mut harness, first);
        click(&mut harness, first);
        assert!(harness.state().view == View::Photo);
        assert_eq!(harness.state().selected, 0);
        std::fs::remove_dir_all(dir).unwrap();
    }
}

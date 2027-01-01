//! The application window: browse and develop photos.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod actions;
mod ai;
mod app;
mod browser;
mod chrome;
mod compare;
mod crash;
mod crop;
mod denoising;
mod develop;
mod dialog;
mod export_dialog;
mod filter;
mod folder;
mod history;
mod imprint;
mod info;
mod library;
mod lightroom;
mod looks;
mod manage;
mod manual;
mod menu;
mod offer;
mod panel;
mod people;
mod proof;
mod removing;
mod saver;
mod screen;
mod selftest;
mod session;
mod settings;
mod sidebar;
mod smart;
mod survey;
mod theme;
mod thumbs;
mod tools;
mod widgets;
mod worker;
mod zoom;

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use crate::crash::{Guard, Last};
use app::{App, TITLE};
use clap::{Parser, ValueEnum};
use eframe::egui;
use eframe::egui_wgpu::WgpuSetup;
use rd_pipeline::{device_descriptor, wgpu};

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum Backend {
    Auto,
    Cpu,
}

#[derive(Clone, Copy, PartialEq, Eq, ValueEnum)]
enum StartView {
    Grid,
    Photo,
    /// Photo with all sections of the edit panel
    Edit,
    /// Comparisons of before and after
    SideBySide,
    Stacked,
    Slider,
    /// Photo as a print
    Proof,
    /// Photo with an example mask
    Masks,
    Heal,
    /// Photo with its information
    PhotoInfo,
    /// Search by content
    Search,
    /// Masks found by models
    Subject,
    Sky,
    Object,
    Zoom,
    Crop,
    CropGrid,
    /// Grid with multiple selection and information
    Info,
    /// Four photos next to each other
    Survey,
    /// Import window
    Import,
    Settings,
    SettingsAi,
    SettingsExport,
    Menu,
    About,
    Help,
    Export,
    CopySettings,
    NewAlbum,
    RemoveDialog,
}

#[derive(Clone, Parser)]
#[command(about = "Organize and develop raw photos")]
struct Args {
    /// Folder or photo to open at startup
    path: Option<PathBuf>,
    /// What to compute on
    #[arg(long, value_enum, default_value = "auto")]
    backend: Backend,
    /// Catalog file. Defaults to your own catalog in the data folder.
    #[arg(long)]
    catalog: Option<PathBuf>,
    /// View after startup
    #[arg(long, value_enum, hide = true)]
    view: Option<StartView>,
    /// Window height
    #[arg(long, hide = true)]
    window: Option<f32>,
    /// Fill the whole screen (for tests)
    #[arg(long, hide = true)]
    maximized: bool,
    /// Save a picture of the window as PNG and quit (for tests)
    #[arg(long, hide = true)]
    screenshot: Option<PathBuf>,
    /// Scroll through the grid, print frame times and quit (for tests)
    #[arg(long, hide = true)]
    scroll_test: bool,
}

impl Args {
    fn is_test_run(&self) -> bool {
        self.view.is_some()
            || self.window.is_some()
            || self.maximized
            || self.screenshot.is_some()
            || self.scroll_test
    }
}

fn main() -> eframe::Result {
    let mut args = Args::parse();
    let folder = crash::folder();
    let guard = folder.as_deref().map(Guard::new);
    if let Some(folder) = folder {
        crash::write_reports(folder);
    }
    if guard.as_ref().is_some_and(|g| g.last == Last::FailedToStart) {
        // Usually a broken graphics driver. OpenGL and the CPU avoid most of it.
        args.backend = Backend::Cpu;
        return run(args, eframe::Renderer::Glow, guard);
    }
    let guard = Rc::new(RefCell::new(guard));
    match run_with(args.clone(), eframe::Renderer::Wgpu, guard.clone()) {
        Err(e) => {
            // Without Vulkan, DirectX 12 or Metal, OpenGL remains for display, computing happens on
            // the CPU.
            eprintln!("Display through wgpu is not possible ({e}), trying OpenGL.");
            run_with(args, eframe::Renderer::Glow, guard)
        }
        ok => ok,
    }
}

fn icon() -> egui::IconData {
    eframe::icon_data::from_png_bytes(include_bytes!("../../../packaging/icon/icon.png"))
        .expect("the icon is part of the program")
}

fn run(args: Args, renderer: eframe::Renderer, guard: Option<Guard>) -> eframe::Result {
    run_with(args, renderer, Rc::new(RefCell::new(guard)))
}

/// `guard` moves into the window once it has been created.
fn run_with(args: Args, renderer: eframe::Renderer, guard: Rc<RefCell<Option<Guard>>>) -> eframe::Result {
    if !args.is_test_run() {
        session::prepare_window();
    }
    let mut options = eframe::NativeOptions {
        renderer,
        viewport: egui::ViewportBuilder::default()
            .with_title(TITLE)
            // Desktops find the icon by this name, inside of a Flatpak it is a longer one.
            .with_app_id(std::env::var("FLATPAK_ID").unwrap_or_else(|_| settings::FOLDER.to_owned()))
            .with_icon(icon())
            .with_decorations(!chrome::is_needed())
            .with_transparent(chrome::is_needed())
            .with_inner_size(args.window.map_or([1360.0, 860.0], |h| [1360.0, h]))
            .with_maximized(args.maximized)
            .with_min_inner_size([980.0, 560.0]),
        window_builder: Some(Box::new(|mut builder| {
            // An explicit "not full screen" makes GNOME put the window into the corner.
            builder.fullscreen = builder.fullscreen.filter(|on| *on);
            builder
        })),
        persist_window: !args.is_test_run(),
        // Test runs neither read nor change what the user sees next time.
        persistence_path: if args.is_test_run() {
            Some(std::env::temp_dir().join("speedraw-test.ron"))
        } else {
            session::file()
        },
        ..Default::default()
    };
    if cfg!(target_os = "linux") && std::env::var_os("WAYLAND_DISPLAY").is_some() {
        // The desktop already sets the pace here and never shows half a picture. Waiting for the
        // screen as well makes every sixth frame late while scrolling, measured with GNOME.
        options.wgpu_options.surface.present_mode = wgpu::PresentMode::AutoNoVsync;
    }
    if let WgpuSetup::CreateNew(setup) = &mut options.wgpu_options.wgpu_setup {
        // OpenGL through wgpu cannot guarantee compute shaders, that is what the Glow path is for.
        setup.instance_descriptor.backends = wgpu::Backends::from_env().unwrap_or(wgpu::Backends::PRIMARY);
        setup.device_descriptor = Arc::new(device_descriptor);
    }
    eframe::run_native(
        settings::FOLDER,
        options,
        Box::new(move |cc| Ok(Box::new(App::new(cc, args, guard.take())))),
    )
}

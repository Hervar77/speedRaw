//! Main menu with settings, help and information about the program.

use std::collections::HashMap;

use eframe::egui::{self, Button, Id, Popup, RichText, TextureHandle, TextureOptions, Ui, vec2};
use rd_core::{APP_NAME, COPYRIGHT};
use rd_i18n::tr;

use crate::app::App;
use crate::dialog;
use crate::manage::Purpose;
use crate::manual::Page;
use crate::theme;
use crate::widgets::{Icon, icon_button};

const SYSTEM: &str = if cfg!(target_os = "linux") {
    "Linux"
} else if cfg!(target_os = "macos") {
    "macOS"
} else {
    "Windows"
};

pub fn menu_id() -> Id {
    Id::unique("main menu")
}

#[derive(Default)]
pub struct About {
    pub open: bool,
    /// Program icon by its size in pixels.
    icons: HashMap<u32, TextureHandle>,
}

impl App {
    pub fn menu_button(&mut self, ui: &mut Ui) {
        let open = Popup::is_id_open(ui.ctx(), menu_id());
        let button = icon_button(ui, Icon::Menu, tr("Menu"), open);
        Popup::menu(&button).id(menu_id()).show(|ui| {
            ui.set_min_width(200.0);
            let entry = |ui: &mut Ui, text: &str, keys: &str| {
                ui.add(Button::new(text).shortcut_text(RichText::new(keys).color(theme::TEXT_DIM))).clicked()
            };
            if entry(ui, tr("Open folder …"), tr("Ctrl + O")) {
                self.pick(ui.ctx(), Purpose::Open, true);
            }
            if entry(ui, tr("Open photo …"), "") {
                self.pick(ui.ctx(), Purpose::Open, false);
            }
            if entry(ui, tr("Import photos …"), "") {
                self.manage.import.start(None);
            }
            if entry(ui, tr("Take over Lightroom catalog …"), "") {
                self.pick(ui.ctx(), Purpose::LightroomCatalog, false);
            }
            ui.separator();
            if entry(ui, tr("Settings"), tr("Ctrl + ,")) {
                self.settings_open = true;
            }
            if entry(ui, tr("User manual"), "F1") {
                (self.help.open, self.help.page) = (true, Page::Manual);
            }
            if entry(ui, tr("Keys"), "") {
                (self.help.open, self.help.page) = (true, Page::Keys);
            }
            ui.separator();
            if entry(ui, tr("About the program"), "") {
                self.about.open = true;
            }
        });
    }

    /// Draws the program icon. It is scaled to the pixels of the screen beforehand, the graphics
    /// card would skip most of them.
    pub fn program_icon(&mut self, ui: &mut egui::Ui, size: f32) {
        let scale = ui.pixels_per_point();
        let pixels = (size * scale).round().max(1.0) as u32;
        let texture = self.about.icons.entry(pixels).or_insert_with(|| {
            let icon = crate::icon();
            // With transparency applied, otherwise the invisible pixels darken the edge.
            let data = icon.rgba.as_chunks::<4>().0.iter().flat_map(|p| {
                let color = egui::Color32::from_rgba_unmultiplied(p[0], p[1], p[2], p[3]);
                color.to_array()
            });
            let full = image::RgbaImage::from_raw(icon.width, icon.height, data.collect())
                .expect("the size matches the data");
            let small = image::imageops::resize(&full, pixels, pixels, image::imageops::FilterType::Lanczos3);
            let image = egui::ColorImage::from_rgba_premultiplied([pixels as usize; 2], &small);
            ui.ctx().load_texture("icon", image, TextureOptions::LINEAR)
        });
        let (rect, _) = ui.allocate_exact_size(vec2(size, size), egui::Sense::hover());
        // Exactly on the pixels, one to one.
        let corner = (rect.min.to_vec2() * scale).round() / scale;
        let rect = egui::Rect::from_min_size(corner.to_pos2(), vec2(1.0, 1.0) * (pixels as f32 / scale));
        egui::Image::new((texture.id(), rect.size())).paint_at(ui, rect);
    }

    pub fn about_window(&mut self, ctx: &egui::Context) {
        if !self.about.open {
            return;
        }
        let mut open = true;
        dialog::show(ctx, tr("About the program"), &mut open, 420.0, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(8.0);
                self.program_icon(ui, 96.0);
                ui.add_space(4.0);
                ui.label(RichText::new(APP_NAME).size(20.0).strong());
                ui.label(format!("{} {}", tr("Version"), env!("CARGO_PKG_VERSION")));
                ui.add_space(8.0);
                ui.label(COPYRIGHT);
                ui.weak(tr("Free software under the GNU\nGeneral Public License 3 or later."));
                ui.add_space(8.0);
                ui.weak(tr("Camera and lens data: Lensfun project, CC BY-SA 3.0"));
                ui.weak(tr("All libraries and their licenses are listed in THIRD-PARTY.md."));
                ui.add_space(8.0);
                ui.weak(format!("{SYSTEM} · {}", self.worker_name()));
                ui.add_space(8.0);
            });
        });
        self.about.open = open;
    }
}

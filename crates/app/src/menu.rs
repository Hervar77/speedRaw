//! Main menu with settings, help and information about the program.

use eframe::egui::{self, Button, Id, Popup, RichText, TextureHandle, TextureOptions, Ui, vec2};
use lrc_core::{APP_NAME, COPYRIGHT};
use lrc_i18n::tr;

use crate::app::App;
use crate::dialog;
use crate::manage::Purpose;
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
    icon: Option<TextureHandle>,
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
            ui.separator();
            if entry(ui, tr("Settings"), tr("Ctrl + ,")) {
                self.settings_open = true;
            }
            if entry(ui, tr("Help"), "F1") {
                self.help_open = true;
            }
            ui.separator();
            if entry(ui, tr("About the program"), "") {
                self.about.open = true;
            }
        });
    }

    /// Program icon as a texture, loaded once.
    pub fn program_icon(&mut self, ctx: &egui::Context) -> egui::TextureId {
        let load = || {
            let icon = crate::icon();
            let size = [icon.width as usize, icon.height as usize];
            let image = egui::ColorImage::from_rgba_unmultiplied(size, &icon.rgba);
            let options = TextureOptions::LINEAR.with_mipmap_mode(Some(egui::TextureFilter::Linear));
            ctx.load_texture("icon", image, options)
        };
        self.about.icon.get_or_insert_with(load).id()
    }

    pub fn about_window(&mut self, ctx: &egui::Context) {
        if !self.about.open {
            return;
        }
        let icon = self.program_icon(ctx);
        let mut open = true;
        dialog::show(ctx, tr("About the program"), &mut open, 420.0, |ui| {
            ui.vertical_centered(|ui| {
                ui.add_space(8.0);
                ui.image((icon, vec2(96.0, 96.0)));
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

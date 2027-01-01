//! Colors and spacing. Only neutral gray around the picture, so that colors do not look distorted.

use eframe::egui::{self, Color32, CornerRadius, FontId, Stroke, TextStyle, vec2};

pub const CANVAS: Color32 = Color32::from_gray(24);
pub const PANEL: Color32 = Color32::from_gray(34);
/// Title bars of the groups in the side panels.
pub const BAR: Color32 = Color32::from_gray(43);
pub const RAISED: Color32 = Color32::from_gray(48);
pub const HOVER: Color32 = Color32::from_gray(60);
pub const LINE: Color32 = Color32::from_gray(52);
pub const TRACK: Color32 = Color32::from_gray(78);
pub const TEXT: Color32 = Color32::from_gray(222);
pub const TEXT_DIM: Color32 = Color32::from_gray(150);
pub const ACCENT: Color32 = Color32::from_rgb(232, 168, 84);
pub const ERROR: Color32 = Color32::from_rgb(240, 128, 112);

/// Titles within the panels, and the names of the modules at the top.
pub const TITLE_SIZE: f32 = 13.5;

/// Left and right of the content in the side panels.
pub const SIDE_MARGIN: f32 = 14.0;

/// Part of the program, so that it looks the same on every system. The default fonts stay for
/// characters it does not have.
pub fn fonts() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    let data = egui::FontData::from_static(include_bytes!("../fonts/AdwaitaSans-Regular.ttf"));
    fonts.font_data.insert("Adwaita Sans".to_owned(), data.into());
    fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "Adwaita Sans".to_owned());
    fonts
}

pub fn apply(ctx: &egui::Context) {
    ctx.set_fonts(fonts());
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        style.text_styles = [
            (TextStyle::Heading, FontId::proportional(15.5)),
            (TextStyle::Body, FontId::proportional(12.5)),
            (TextStyle::Button, FontId::proportional(12.5)),
            (TextStyle::Small, FontId::proportional(11.0)),
            (TextStyle::Monospace, FontId::monospace(12.0)),
        ]
        .into();
        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.spacing.button_padding = vec2(11.0, 5.5);
        style.animation_time = 0.14;
        // Neutral gray, and narrow enough for the margin of the panels.
        style.spacing.scroll.bar_width = 8.0;
        style.spacing.scroll.foreground_color = false;

        let v = &mut style.visuals;
        v.panel_fill = PANEL;
        v.window_fill = PANEL;
        v.extreme_bg_color = CANVAS;
        v.override_text_color = Some(TEXT);
        v.weak_text_color = Some(TEXT_DIM);
        v.selection.bg_fill = ACCENT.gamma_multiply(0.35);
        v.selection.stroke = Stroke::new(1.0, ACCENT);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0, LINE);
        for (w, fill) in [
            (&mut v.widgets.inactive, RAISED),
            (&mut v.widgets.hovered, HOVER),
            (&mut v.widgets.active, HOVER),
            (&mut v.widgets.open, HOVER),
        ] {
            // Checkboxes and the like are small and need more contrast than buttons.
            w.bg_fill = if fill == RAISED { TRACK } else { fill };
            w.weak_bg_fill = fill;
            w.bg_stroke = Stroke::NONE;
            w.corner_radius = CornerRadius::same(7);
            w.expansion = 0.0;
        }
    });
}

/// Scroll bars lie on top of the content. The margin of a panel is therefore inside the scroll area:
/// call this first in there.
pub fn leave_room_for_scroll_bar(ui: &mut egui::Ui, margin: f32) {
    ui.set_max_width(ui.available_width() - margin);
}

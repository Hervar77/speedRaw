//! Single view with zoom and the panels for editing, cropping and information.

use eframe::egui::{
    self, Align, Color32, ComboBox, CursorIcon, Key, Layout, Modifiers, Rect, RichText, Sense, Ui, vec2,
};
use rd_core::{EditState, KELVIN_RANGE, TINT_RANGE, ToneMap, WhiteBalance};
use rd_i18n::{mark, tr};
use rd_pipeline::HUES;
use rd_upright::Mode;

use crate::app::{App, Tab, View};
use crate::compare::{self, Compare};
use crate::panel::{self, divider, heading, section};
use crate::thumbs::Thumb;
use crate::widgets::{Icon, Slider, color_dots, color_wheel, curve_editor, hue_color, icon_button};
use crate::worker::{Automatic, Command, Found, VIEW_EDGE};
use crate::zoom::{self, Zoom, unit_uv};
use crate::{browser, crop, theme};
use eframe::egui::ScrollArea;

/// Largest scale: one picture pixel on 8 x 8 screen pixels.
const MAX_ZOOM: f32 = 8.0;

const LIGHTS: &[(&str, f32, f32)] = &[
    (mark("Daylight"), 5500.0, 5.0),
    (mark("Cloudy"), 6500.0, 5.0),
    (mark("Shade"), 7500.0, 5.0),
    (mark("Tungsten"), 2850.0, 0.0),
    (mark("Fluorescent"), 3800.0, 20.0),
    (mark("Flash"), 5700.0, 0.0),
];

const CHANNELS: [(&str, Color32); 4] = [
    (mark("All"), Color32::from_gray(225)),
    (mark("Red"), Color32::from_rgb(230, 100, 100)),
    (mark("Green"), Color32::from_rgb(110, 200, 120)),
    (mark("Blue"), Color32::from_rgb(110, 145, 240)),
];

const MIXER_NAMES: [&str; 8] = [
    mark("Red"),
    mark("Orange"),
    mark("Yellow"),
    mark("Green"),
    mark("Aqua"),
    mark("Blue"),
    mark("Purple"),
    mark("Magenta"),
];
/// Name and explanation.
pub fn tone_map_name(map: ToneMap) -> (&'static str, &'static str) {
    match map {
        ToneMap::Standard => (tr("Standard"), tr("Similar to the picture of the camera")),
        ToneMap::Linear => {
            (tr("Linear"), tr("Flat and dark, as the sensor saw it, for editing from scratch"))
        }
        ToneMap::Aces => {
            ("ACES Filmic", tr("Film look with firm contrast, bright areas are softer than with Standard"))
        }
        ToneMap::Agx => ("AgX", tr("Soft, bright colors fade gently to white")),
    }
}

const GRADING_NAMES: [&str; 4] = [mark("Shadows"), mark("Midtones"), mark("Highlights"), mark("Global")];

/// Slider from 0 to 100.
pub fn positive(label: &'static str) -> Slider {
    Slider { range: 0.0..=100.0, ..Slider::new(label, 100.0, 1.0) }
}

/// Whether something is being dragged, has changed, and whether a step is complete.
#[derive(Default)]
pub struct Changes {
    pub changed: bool,
    pub dragging: bool,
    pub finished: bool,
}

impl Changes {
    pub fn slider(&mut self, ui: &mut Ui, slider: &Slider, value: &mut f32) {
        self.track(slider.show(ui, value));
    }

    pub fn track(&mut self, response: egui::Response) {
        self.changed |= response.changed();
        self.dragging |= response.dragged();
        self.finished |= response.drag_stopped() || (response.changed() && !response.dragged());
    }

    pub fn click(&mut self, changed: bool) {
        self.changed |= changed;
        self.finished |= changed;
    }
}

impl App {
    /// Right side while developing: histogram and tools at the top, the chosen one below.
    pub fn develop_panel(&mut self, ui: &mut Ui) {
        // Everything scrolls in low windows, too little would remain for the sliders otherwise.
        let fixed = ui.available_height() > 530.0;
        if fixed {
            ui.scope(|ui| {
                theme::leave_room_for_scroll_bar(ui, theme::SIDE_MARGIN);
                self.panel_head(ui);
            });
        }
        ScrollArea::vertical().id_salt("sliders").auto_shrink(false).show(ui, |ui| {
            theme::leave_room_for_scroll_bar(ui, theme::SIDE_MARGIN);
            if fixed {
                panel::start(ui);
            } else {
                self.panel_head(ui);
            }
            match self.tab {
                Tab::Edit | Tab::Colors => self.edit_panel(ui),
                Tab::Masks => self.mask_panel(ui),
                Tab::Heal => self.heal_panel(ui),
                Tab::Crop => self.crop_panel(ui),
                Tab::Info => self.info_panel(ui),
            }
            ui.add_space(16.0);
        });
    }

    fn panel_head(&mut self, ui: &mut Ui) {
        self.histogram_section(ui);
        divider(ui);
        ui.horizontal(|ui| {
            let tools = [
                (Tab::Edit, Icon::Sliders, tr("Basic adjustments (E)")),
                (Tab::Colors, Icon::Curve, tr("Curves and colors (K)")),
                (Tab::Crop, Icon::Crop, tr("Crop (C)")),
                (Tab::Heal, Icon::Heal, tr("Healing (H)")),
                (Tab::Masks, Icon::Mask, tr("Masks (M)")),
                (Tab::Info, Icon::Info, tr("Information (I)")),
            ];
            let gaps = ui.available_width() - 36.0 * tools.len() as f32;
            ui.spacing_mut().item_spacing.x = gaps / tools.len() as f32;
            ui.add_space(gaps / tools.len() as f32 / 2.0);
            for (tab, icon, label) in tools {
                if icon_button(ui, icon, label, self.tab == tab).clicked() {
                    self.toggle_tool(tab);
                }
            }
        });
        panel::end_here(ui);
    }

    /// Opens a tool or the sliders. A tool that is already open leads back to the sliders used last.
    pub fn toggle_tool(&mut self, tab: Tab) {
        let open = self.view == View::Photo && self.panel_open && self.tab == tab;
        self.end_crop(true);
        self.show_photo();
        self.panel_open = true;
        self.picking = false;
        match tab {
            _ if open => self.tab = self.sliders,
            Tab::Crop => self.start_crop(),
            _ => self.tab = tab,
        }
        if matches!(tab, Tab::Edit | Tab::Colors) {
            (self.tab, self.sliders) = (tab, tab);
        }
    }

    pub fn start_crop(&mut self) {
        let ready = self.photo.as_ref().is_some_and(|p| p.error.is_none());
        if self.crop.is_some() || !ready || self.locked().is_some() {
            return;
        }
        self.tab = Tab::Crop;
        self.panel_open = true;
        self.leave_before();
        self.picking = false;
        self.zoom.reset();
        self.crop = Some(crop::Session::new(self.edit.crop));
        self.clear_size();
        self.render(false);
    }

    /// Ends cropping, `keep` applies the frame.
    pub fn end_crop(&mut self, keep: bool) {
        let Some(session) = self.crop.take() else { return };
        // Without a known size nothing has been shown, so nothing has been changed either.
        let image = self.photo.as_ref().and_then(|p| p.size).map(to_vec);
        self.tab = self.sliders;
        self.clear_size();
        if let Some(image) = image.filter(|_| keep) {
            self.edit.crop = session.result(image);
            self.edited(true);
        } else {
            self.render(false);
        }
    }

    /// Frame and picture belong to different sizes until the new picture arrives.
    fn clear_size(&mut self) {
        self.fit.shown = None;
        self.detail.shown = None;
        if let Some(photo) = &mut self.photo {
            photo.size = None;
            photo.region = None;
            photo.geometry = None;
        }
    }

    /// The sliders, spread over two buttons.
    fn edit_panel(&mut self, ui: &mut Ui) {
        if let Some(error) = self.locked() {
            ui.add_space(8.0);
            ui.colored_label(theme::ERROR, tr!("Editing is locked. {error}", error));
        }
        let ready = self.locked().is_none()
            && self.photo.as_ref().is_some_and(|p| p.opened.is_some() && p.error.is_none());
        ui.add_enabled_ui(ready, |ui| {
            let mut changes = Changes::default();
            if self.tab == Tab::Edit {
                self.light_section(ui, &mut changes);
                self.color_section(ui, &mut changes);
                self.effects_section(ui, &mut changes);
                self.detail_section(ui, &mut changes);
                self.lens_section(ui, &mut changes);
            } else {
                self.curve_section(ui, &mut changes);
                self.mixer_section(ui, &mut changes);
                self.grading_section(ui, &mut changes);
            }
            ui.add_space(12.0);
            let reset = egui::Button::new(tr("Reset all"));
            if ui.add_enabled(self.edit != EditState::default(), reset).clicked() {
                self.edit = EditState::default();
                changes.click(true);
            }
            ui.add_space(16.0);
            if changes.changed || changes.finished {
                self.edited(!changes.dragging);
            }
        });
    }

    /// Asks for suitable slider values, [`Self::automatic_found`] receives them.
    pub fn automatic(&mut self, kind: Automatic) {
        let ready = self.photo.as_ref().is_some_and(|p| p.size.is_some() && p.error.is_none());
        if ready && self.locked().is_none() && self.crop.is_none() {
            self.leave_before();
            let edit = self.settings.resolve(self.edit.clone());
            self.worker.send(Command::Automatic { edit, kind });
        }
    }

    pub fn automatic_found(&mut self, found: Found) {
        match found {
            Found::Light(light) => light.apply(&mut self.edit),
            Found::Exposure(exposure) => self.edit.exposure = exposure,
            Found::WhiteBalance(Some(white_balance)) => self.edit.white_balance = Some(white_balance),
            Found::WhiteBalance(None) => {
                let text = tr("Nothing gray found in the photo, please use the eyedropper or the sliders");
                self.notice = Some((text.into(), false));
                return;
            }
        }
        self.edited(true);
    }

    fn light_section(&mut self, ui: &mut Ui, changes: &mut Changes) {
        section(ui, tr("Light"), |ui| {
            ui.horizontal(|ui| {
                let hint = tr("Sets all sliders of this group to match the photo (Ctrl + U)");
                if ui.button(tr("Automatic")).on_hover_text(hint).clicked() {
                    self.automatic(Automatic::Light);
                }
                let hint = tr("Leaves the other sliders as they are");
                if ui.button(tr("Only exposure")).on_hover_text(hint).clicked() {
                    self.automatic(Automatic::Exposure);
                }
            });
            ui.add_space(4.0);
            ui.label(tr("Tone mapping"));
            let e = &mut self.edit;
            let list = ComboBox::from_id_salt("tone-map")
                .selected_text(tone_map_name(e.tone_map).0)
                .width(ui.available_width())
                .show_ui(ui, |ui| {
                    for map in ToneMap::ALL {
                        let (name, hint) = tone_map_name(map);
                        if ui.selectable_value(&mut e.tone_map, map, name).on_hover_text(hint).changed() {
                            changes.click(true);
                        }
                    }
                });
            name_list(&list.response, tr("Tone mapping"));
            list.response.on_hover_text(tone_map_name(e.tone_map).1);
            ui.add_space(4.0);
            changes.slider(ui, &Slider::new(tr("Exposure"), 5.0, 0.01), &mut e.exposure);
            for (label, value) in [
                (tr("Contrast"), &mut e.contrast),
                (tr("Highlights"), &mut e.highlights),
                (tr("Shadows"), &mut e.shadows),
                (tr("Whites"), &mut e.whites),
                (tr("Blacks"), &mut e.blacks),
            ] {
                changes.slider(ui, &Slider::new(label, 100.0, 1.0), value);
            }
        });
    }

    fn curve_section(&mut self, ui: &mut Ui, changes: &mut Changes) {
        section(ui, tr("Tone curve"), |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().button_padding = vec2(9.0, 4.0);
                for (i, (name, color)) in CHANNELS.iter().enumerate() {
                    ui.selectable_value(&mut self.curve_channel, i, RichText::new(tr(name)).color(*color));
                }
            });
            let curves = &mut self.edit.curves;
            let points = match self.curve_channel {
                0 => &mut curves.master,
                1 => &mut curves.red,
                2 => &mut curves.green,
                _ => &mut curves.blue,
            };
            let before = points.clone();
            let (dragging, finished) = curve_editor(ui, points, CHANNELS[self.curve_channel].1);
            changes.changed |= *points != before;
            changes.dragging |= dragging;
            changes.finished |= finished;
        });
    }

    fn color_section(&mut self, ui: &mut Ui, changes: &mut Changes) {
        let as_shot = self
            .photo
            .as_ref()
            .and_then(|p| p.opened.as_ref())
            .map_or(WhiteBalance { kelvin: 5500.0, tint: 0.0 }, |o| o.as_shot);
        section(ui, tr("Color"), |ui| {
            // From the right, so that the list gets exactly the rest. Its text would otherwise make the
            // whole panel wider.
            let row = vec2(ui.available_width(), 36.0);
            ui.allocate_ui_with_layout(row, Layout::right_to_left(Align::Center), |ui| {
                let hint = tr("Eyedropper: click on something gray or white in the photo");
                if icon_button(ui, Icon::Pipette, hint, self.picking).clicked() {
                    self.picking = !self.picking;
                }
                let hint = tr("Finds the white balance from the nearly gray parts of the photo");
                if ui.button(tr("Auto")).on_hover_text(hint).clicked() {
                    self.automatic(Automatic::WhiteBalance);
                }
                let current = self.edit.white_balance;
                let name = match current {
                    None => tr("As shot"),
                    Some(wb) => LIGHTS
                        .iter()
                        .find(|(_, k, t)| wb.kelvin == *k && wb.tint == *t)
                        .map_or(tr("Custom white balance"), |l| tr(l.0)),
                };
                let list = ComboBox::from_id_salt("white-balance")
                    .selected_text(name)
                    .width(ui.available_width())
                    .truncate()
                    .show_ui(ui, |ui| {
                        let mut chosen = current;
                        ui.selectable_value(&mut chosen, None, tr("As shot"));
                        for (name, kelvin, tint) in LIGHTS {
                            let light = WhiteBalance { kelvin: *kelvin, tint: *tint };
                            ui.selectable_value(&mut chosen, Some(light), tr(name));
                        }
                        if chosen != current {
                            self.edit.white_balance = chosen;
                            changes.click(true);
                        }
                    });
                name_list(&list.response, tr("White balance"));
            });

            let mut wb = self.edit.white_balance.unwrap_or(as_shot);
            let before = wb;
            let temperature = Slider {
                label: tr("Temperature"),
                range: KELVIN_RANGE,
                default: as_shot.kelvin,
                step: 10.0,
                gradient: Some((Color32::from_rgb(70, 120, 200), Color32::from_rgb(225, 180, 70))),
                logarithmic: true,
                unit: " K",
            };
            changes.slider(ui, &temperature, &mut wb.kelvin);
            let tint = Slider {
                range: TINT_RANGE,
                default: as_shot.tint,
                gradient: Some((Color32::from_rgb(80, 165, 90), Color32::from_rgb(190, 85, 175))),
                ..Slider::new(tr("Tint"), 150.0, 1.0)
            };
            changes.slider(ui, &tint, &mut wb.tint);
            if wb != before {
                // Both back at the values of the shot: store it that way.
                let same = (wb.kelvin - as_shot.kelvin).abs() < 5.1 && (wb.tint - as_shot.tint).abs() < 0.51;
                self.edit.white_balance = (!same).then_some(wb);
            }
            changes.slider(ui, &Slider::new(tr("Vibrance"), 100.0, 1.0), &mut self.edit.vibrance);
            changes.slider(ui, &Slider::new(tr("Saturation"), 100.0, 1.0), &mut self.edit.saturation);
        });
    }

    fn mixer_section(&mut self, ui: &mut Ui, changes: &mut Changes) {
        section(ui, tr("Color mixer"), |ui| {
            let color = |i: usize| hue_color(HUES[i % 8], 0.95, 0.66);
            let dots: Vec<(&str, Color32)> =
                MIXER_NAMES.iter().enumerate().map(|(i, n)| (tr(n), color(i))).collect();
            if let Some(chosen) = color_dots(ui, &dots, self.mixer_color) {
                self.mixer_color = chosen;
            }
            let i = self.mixer_color;
            let mixer = &mut self.edit.mixer;
            ui.weak(tr(MIXER_NAMES[i]));
            for (label, value, from, to) in [
                (tr("Hue"), &mut mixer.hue[i], color(i + 7), color(i + 1)),
                (tr("Color saturation"), &mut mixer.saturation[i], Color32::from_gray(125), color(i)),
                (
                    tr("Color luminance"),
                    &mut mixer.luminance[i],
                    hue_color(HUES[i], 0.5, 0.25),
                    hue_color(HUES[i], 0.5, 0.92),
                ),
            ] {
                let slider = Slider { gradient: Some((from, to)), ..Slider::new(label, 100.0, 1.0) };
                changes.slider(ui, &slider, value);
            }
        });
    }

    fn grading_section(&mut self, ui: &mut Ui, changes: &mut Changes) {
        section(ui, tr("Color grading"), |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().button_padding = vec2(9.0, 4.0);
                for (i, name) in GRADING_NAMES.iter().enumerate() {
                    ui.selectable_value(&mut self.grading_range, i, tr(name));
                }
            });
            let grading = &mut self.edit.grading;
            let tint = match self.grading_range {
                0 => &mut grading.shadows,
                1 => &mut grading.midtones,
                2 => &mut grading.highlights,
                _ => &mut grading.global,
            };
            let name = tr(GRADING_NAMES[self.grading_range]);
            changes.track(color_wheel(
                ui,
                &tr!("Color wheel {name}", name),
                &mut tint.hue,
                &mut tint.saturation,
            ));
            let hue = Slider { range: 0.0..=360.0, unit: "°", ..Slider::new(tr("Tint hue"), 360.0, 1.0) };
            changes.slider(ui, &hue, &mut tint.hue);
            let strength = Slider {
                range: 0.0..=100.0,
                gradient: Some((Color32::from_gray(125), hue_color(tint.hue, 0.95, 0.66))),
                ..Slider::new(tr("Tint strength"), 100.0, 1.0)
            };
            changes.slider(ui, &strength, &mut tint.saturation);
            changes.slider(ui, &Slider::new(tr("Luminance"), 100.0, 1.0), &mut tint.luminance);
            ui.separator();
            let blending = Slider { default: 50.0, ..positive(tr("Blending")) };
            changes.slider(ui, &blending, &mut grading.blending);
            changes.slider(ui, &Slider::new(tr("Balance"), 100.0, 1.0), &mut grading.balance);
        });
    }

    fn effects_section(&mut self, ui: &mut Ui, changes: &mut Changes) {
        section(ui, tr("Effects"), |ui| {
            let e = &mut self.edit;
            for (label, value) in [
                (tr("Texture"), &mut e.texture),
                (tr("Clarity"), &mut e.clarity),
                (tr("Dehaze"), &mut e.dehaze),
                (tr("Vignette"), &mut e.vignette.amount),
            ] {
                changes.slider(ui, &Slider::new(label, 100.0, 1.0), value);
            }
            // Show secondary sliders only once they have an effect.
            if e.vignette.amount != 0.0 {
                let half = |label| Slider { default: 50.0, ..positive(label) };
                changes.slider(ui, &half(tr("Midpoint")), &mut e.vignette.midpoint);
                changes.slider(ui, &half(tr("Feather")), &mut e.vignette.feather);
            }
            changes.slider(ui, &positive(tr("Grain")), &mut e.grain.amount);
            if e.grain.amount != 0.0 {
                changes.slider(
                    ui,
                    &Slider { default: 25.0, ..positive(tr("Grain size")) },
                    &mut e.grain.size,
                );
            }
        });
    }

    fn detail_section(&mut self, ui: &mut Ui, changes: &mut Changes) {
        let raw = self.photo.as_ref().and_then(|p| p.opened.as_ref()).is_some_and(|o| o.raw);
        section(ui, tr("Detail"), |ui| {
            self.ai_noise(ui, changes);
            let (auto_sharpen, auto_color) = self.edit.automatic(raw);
            // The automatic value stays stored as "automatic".
            let mut automatic = |ui: &mut Ui, slider: Slider, value: &mut Option<f32>| {
                let mut shown = value.unwrap_or(slider.default);
                changes.slider(ui, &slider, &mut shown);
                *value = (shown != slider.default).then_some(shown);
            };
            let sharpen = Slider { range: 0.0..=150.0, default: auto_sharpen, ..positive(tr("Sharpening")) };
            automatic(ui, sharpen, &mut self.edit.sharpening.amount);
            let color = Slider { default: auto_color, ..positive(tr("Color noise reduction")) };
            automatic(ui, color, &mut self.edit.noise.color);
            changes.slider(ui, &positive(tr("Noise reduction")), &mut self.edit.noise.luminance);
            if self.edit.noise.luminance != 0.0 {
                let keep = Slider { default: 50.0, ..positive(tr("Preserve detail")) };
                changes.slider(ui, &keep, &mut self.edit.noise.detail);
            }
            if self.edit.sharpening.amount.unwrap_or(auto_sharpen) != 0.0 {
                let radius = Slider {
                    range: 0.5..=3.0,
                    default: 1.0,
                    unit: " px",
                    ..Slider::new(tr("Radius"), 3.0, 0.1)
                };
                changes.slider(ui, &radius, &mut self.edit.sharpening.radius);
                changes.slider(ui, &positive(tr("Edges only")), &mut self.edit.sharpening.masking);
            }
            if self.zoom.is_fit() {
                ui.weak(tr("Judge at 100 %: click into the photo"));
            }
        });
    }

    fn lens_section(&mut self, ui: &mut Ui, changes: &mut Changes) {
        let Some(opened) = self.photo.as_ref().and_then(|p| p.opened.as_ref()) else { return };
        section(ui, tr("Optics"), |ui| {
            let lens = &mut self.edit.lens;
            let automatic = opened.raw && self.settings.lens_correction;
            let mut enabled = lens.enabled.unwrap_or(automatic);
            if ui.checkbox(&mut enabled, tr("Lens correction")).changed() {
                lens.enabled = (enabled != automatic).then_some(enabled);
                changes.click(true);
            }
            let mut fringes = lens.fringes.unwrap_or(opened.raw);
            let hint =
                tr("Measures color fringes at edges directly in the photo, works without a lens profile too");
            if ui.checkbox(&mut fringes, tr("Remove chromatic aberration")).on_hover_text(hint).changed() {
                lens.fringes = (fringes != opened.raw).then_some(fringes);
                changes.click(true);
            }
            let defringe = Slider {
                range: 0.0..=100.0,
                gradient: Some((Color32::from_rgb(150, 70, 190), Color32::from_gray(120))),
                ..Slider::new(tr("Purple fringes"), 100.0, 1.0)
            };
            changes.slider(ui, &defringe, &mut lens.defringe);
            if !enabled {
                return;
            }
            let name = match (&lens.profile, &opened.lens) {
                (Some(name), _) => name.clone(),
                (None, Some(name)) => name.clone(),
                (None, None) => tr("No profile found").to_owned(),
            };
            let list = ComboBox::from_id_salt("lens").selected_text(name).width(250.0).truncate().show_ui(
                ui,
                |ui| {
                    let before = lens.profile.clone();
                    ui.selectable_value(&mut lens.profile, None, tr("Automatic"));
                    for profile in &opened.profiles {
                        ui.selectable_value(&mut lens.profile, Some(profile.clone()), profile);
                    }
                    changes.click(lens.profile != before);
                },
            );
            name_list(&list.response, tr("Lens profile"));
            for (label, value) in
                [(tr("Distortion"), &mut lens.distortion), (tr("Vignetting"), &mut lens.vignetting)]
            {
                let slider =
                    Slider { range: 0.0..=200.0, default: 100.0, unit: " %", ..Slider::new(label, 1.0, 1.0) };
                changes.slider(ui, &slider, value);
            }
            ui.weak(tr("Camera and lens data: Lensfun project, CC BY-SA 3.0"));
        });
    }

    pub fn crop_panel(&mut self, ui: &mut Ui) {
        heading(ui, tr("Crop"));
        let image = self.photo.as_ref().and_then(|p| p.size).map(to_vec);
        let (Some(session), Some(image)) = (&mut self.crop, image) else {
            ui.weak(tr("Preparing photo …"));
            return;
        };
        let backdrop = session.backdrop();
        ui.weak(tr("Aspect ratio"));
        let list = ComboBox::from_id_salt("verhaeltnis")
            .selected_text(tr(crop::ASPECTS[session.aspect].0))
            .width(190.0)
            .show_ui(ui, |ui| {
                for (i, (name, _)) in crop::ASPECTS.iter().enumerate() {
                    if ui.selectable_label(session.aspect == i, tr(name)).clicked() {
                        session.set_aspect(i, image);
                    }
                }
            });
        name_list(&list.response, tr("Aspect ratio"));
        ui.add_space(8.0);
        ui.weak(tr("Rotating moves"));
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.turning, crop::Turning::Photo, tr("Photo"))
                .on_hover_text(tr("The frame stays upright, the photo rotates behind it"));
            ui.selectable_value(&mut self.turning, crop::Turning::Grid, tr("Grid"))
                .on_hover_text(tr("The photo stands still, the frame rotates"));
        });
        ui.add_space(6.0);
        let mut angle = session.crop.angle;
        let slider = Slider { unit: "°", ..Slider::new(tr("Angle"), 45.0, 0.05) };
        if slider.show(ui, &mut angle).changed() {
            session.set_angle(angle, image);
        }
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            if ui.button(tr("Rotate left")).clicked() {
                session.rotate(false);
            }
            if ui.button(tr("Rotate right")).clicked() {
                session.rotate(true);
            }
            if ui.button(tr("Mirror")).clicked() {
                session.mirror();
            }
        });

        ui.add_space(14.0);
        ui.label(RichText::new(tr("Align and perspective")).strong());
        ui.add_space(4.0);
        let mut mode = None;
        ui.add_enabled_ui(!session.aligning, |ui| {
            ui.horizontal(|ui| {
                for (name, wanted, hint) in [
                    (tr("Level"), Mode::Level, tr("Rotates until horizon and walls are straight")),
                    (tr("Vertical"), Mode::Vertical, tr("Also makes converging lines vertical")),
                    (tr("Full"), Mode::Full, tr("Aligns vertical and horizontal lines")),
                ] {
                    if ui.button(name).on_hover_text(hint).clicked() {
                        mode = Some(wanted);
                    }
                }
                if session.aligning {
                    ui.spinner();
                }
            });
        });
        if let Some(mode) = mode {
            session.aligning = true;
            let edit = EditState { crop: session.crop, ..self.edit.clone() };
            self.worker.send(Command::Align { edit: self.settings.resolve(edit), mode });
        }
        ui.add_space(4.0);
        let mut dragging = false;
        let mut settled = false;
        for (label, value) in
            [(tr("Vertical"), &mut session.crop.vertical), (tr("Horizontal"), &mut session.crop.horizontal)]
        {
            let response = Slider::new(label, 100.0, 1.0).show(ui, value);
            dragging |= response.dragged();
            settled |= response.drag_stopped();
        }
        ui.add_space(8.0);
        if ui.button(tr("Reset")).clicked() {
            session.reset();
        }
        let now = session.backdrop();
        if now != backdrop {
            // After a quarter turn the picture lies crosswise.
            let across = now.turns % 2 != backdrop.turns % 2;
            session.refit(if across { image.yx() } else { image });
        }
        // Quarter turns change the size of the backdrop, so wait for the new picture first.
        let turned = (now.turns, now.flip) != (backdrop.turns, backdrop.flip);
        if turned {
            self.clear_size();
        }
        if now != backdrop || settled {
            self.render(dragging);
        }
        ui.add_space(16.0);
        ui.horizontal(|ui| {
            if ui.button(RichText::new(tr("Done")).color(theme::ACCENT)).on_hover_text(tr("Enter")).clicked()
            {
                self.end_crop(true);
            }
            if ui.button(tr("Cancel")).on_hover_text("Esc").clicked() {
                self.end_crop(false);
            }
        });
    }

    pub fn photo_view(&mut self, ui: &mut Ui) {
        let area = ui.available_rect_before_wrap();
        if !self.filmstrip_open {
            // Otherwise the filmstrip requests the previews.
            self.request_near();
        }
        let Some(photo) = &mut self.photo else { return };
        if let Some(error) = &photo.error {
            let error = error.clone();
            return self.message(ui, tr("The photo could not be opened"), &error, true);
        }
        let pixel = 1.0 / ui.ctx().pixels_per_point();
        if let Some(session) = &mut self.crop {
            match photo.size {
                Some(size) => {
                    session.show(ui, area, self.fit.shown.map(|s| s.0), to_vec(size), self.turning);
                }
                None => spinner(ui, area),
            }
            return;
        }

        let thumb = match self.thumbs.get(self.selected) {
            Thumb::Ready(texture) => Some((texture.id(), texture.resolution())),
            _ => None,
        };
        // Until the file has been read, the preview fills in at roughly the right size.
        let size = match (photo.size, thumb) {
            (Some(size), _) => size,
            (None, Some((_, [w, h]))) => [w * 12, h * 12],
            _ => return spinner(ui, area),
        };
        let image = to_vec(size);
        let ready = photo.size.is_some();

        let response = ui.interact(area, ui.scope_id().with("photo"), Sense::click_and_drag());
        // Both pictures of a comparison show the same part, everything is computed for the edited one.
        let whole = area;
        let (area, before_area) = self.compare.places(area);
        let place = |p: egui::Pos2| compare::same_place(p, area, before_area);
        // A margin remains when fitted, zoomed in the whole area counts.
        let fit_area = area.shrink(20.0);
        let full = |zoom: &Zoom| if zoom.is_fit() { fit_area } else { area };
        if response.clicked() || response.dragged() {
            // After a click into the picture the arrow keys belong to the navigation again.
            if let Some(focus) = ui.memory(|m| m.focused()) {
                ui.memory_mut(|m| m.surrender_focus(focus));
            }
        }
        // Masks and repairs get the mouse first.
        let before = self.zoom.image_rect(full(&self.zoom), image, pixel);
        let tool = ready && self.tool_input(ui, &response, before);
        let Some(photo) = &mut self.photo else { return };
        let clicked = response
            .clicked()
            .then(|| response.interact_pointer_pos())
            .flatten()
            .filter(|_| !tool)
            .map(place);
        if self.picking {
            if let Some(p) = clicked.filter(|_| ready) {
                let rect = self.zoom.image_rect(full(&self.zoom), image, pixel);
                if rect.contains(p) {
                    let p = (p - rect.min) / rect.size();
                    self.worker.send(Command::PickNeutral { x: p.x, y: p.y });
                    self.picking = false;
                }
            }
        } else if ready {
            let toggle = ui.memory(|m| m.focused().is_none())
                && ui.input_mut(|i| {
                    i.consume_key(Modifiers::NONE, Key::Space) | i.consume_key(Modifiers::NONE, Key::Z)
                });
            if std::mem::take(&mut self.zoom.switch) {
                if self.zoom.is_full(pixel) {
                    self.zoom.reset();
                } else {
                    let now = full(&self.zoom);
                    self.zoom.set_scale(now, image, pixel, pixel, area.center());
                }
            } else if clicked.is_some() || toggle {
                let anchor = clicked.or(response.hover_pos().map(place)).unwrap_or(area.center());
                if self.zoom.is_fit() {
                    self.zoom.set_scale(fit_area, image, pixel, pixel, anchor);
                } else {
                    self.zoom.reset();
                }
            }
            // Shift and mouse wheel change the brush size there.
            let resizing = tool && ui.input(|i| i.modifiers.shift);
            let (factor, scroll) = ui.input(|i| {
                for event in &i.events {
                    if let egui::Event::MouseWheel { unit, source, .. } = event {
                        self.zoom.wheel = match source {
                            egui::MouseWheelSource::Wheel => true,
                            // Most systems do not say, but a wheel turns by whole lines there.
                            egui::MouseWheelSource::Unknown => *unit != egui::MouseWheelUnit::Point,
                            _ => false,
                        };
                    }
                }
                let mut scroll = i.smooth_scroll_delta();
                if !response.hovered() || resizing {
                    scroll = egui::Vec2::ZERO;
                }
                let keys = i.num_presses(Key::Plus) as i32 + i.num_presses(Key::Equals) as i32
                    - i.num_presses(Key::Minus) as i32;
                let wheel = if response.hovered() { i.zoom_delta() } else { 1.0 };
                let mut factor = wheel * 1.25f32.powi(keys);
                if self.zoom.wheel {
                    factor *= (scroll.y / 200.0).exp();
                    scroll = egui::Vec2::ZERO;
                }
                (factor, scroll)
            });
            if factor != 1.0 {
                let area = full(&self.zoom);
                let scale = self.zoom.scale(area, image, pixel) * factor;
                if scale <= Zoom::fit_scale(fit_area, image, pixel) {
                    self.zoom.reset();
                } else {
                    let anchor = response.hover_pos().map_or(area.center(), place);
                    self.zoom.set_scale(area, image, pixel, scale.min(MAX_ZOOM * pixel), anchor);
                }
            }
            let grabbed = !tool || response.dragged_by(egui::PointerButton::Middle);
            let dragged = if grabbed { response.drag_delta() } else { egui::Vec2::ZERO };
            self.zoom.pan(area, image, dragged + scroll);
        }
        let cursor = match (self.picking, self.zoom.is_fit(), response.dragged()) {
            _ if tool => self.tools.cursor(),
            (true, ..) => CursorIcon::Crosshair,
            (_, true, _) => CursorIcon::ZoomIn,
            (_, _, true) => CursorIcon::Grabbing,
            _ => CursorIcon::Grab,
        };
        let response = response.on_hover_cursor(cursor);

        let rect = self.zoom.image_rect(full(&self.zoom), image, pixel);
        // The divider lies on top of the photo and gets the mouse first.
        let divider = (self.compare == Compare::Slider && ready).then(|| {
            let visible = rect.intersect(area);
            (visible, compare::divider(ui, visible, &mut self.divider))
        });
        let painter = ui.painter_at(area);
        if let Some((texture, _)) = self.fit.shown.or(thumb) {
            painter.image(texture, rect, unit_uv(), Color32::WHITE);
        }
        if !ready {
            return;
        }
        let mut zoomed = false;

        // If the fitted view is no longer sufficient, the visible part is computed at full
        // resolution.
        let long = image.max_elem();
        let shown = rect.size().max_elem() / pixel;
        if shown > (VIEW_EDGE as f32).min(long) * 1.01 || (!self.zoom.is_fit() && shown >= long) {
            zoomed = true;
            if let (Some((texture, _)), Some(region)) = (self.detail.shown, self.detail_region) {
                painter.image(texture, zoom::region_rect(region, rect, size), unit_uv(), Color32::WHITE);
            }
            if let Some(needed) = zoom::visible_region(area, rect, size, 0.0)
                && !photo.region.is_some_and(|have| zoom::contains(have, needed))
            {
                photo.region = zoom::visible_region(area, rect, size, 0.35);
                self.render(false);
            }
        } else if photo.region.take().is_some() {
            self.detail.shown = None;
            self.before_detail.shown = None;
            self.render(false);
        }
        if let Some(place) = before_area {
            let visible = match divider {
                Some((_, x)) => place.with_max_x(x),
                None => place,
            };
            let painter = ui.painter_at(visible);
            let rect = rect.translate(place.min - area.min);
            if let Some((texture, _)) = self.before_fit.shown {
                painter.image(texture, rect, unit_uv(), Color32::WHITE);
            }
            if let (true, Some((texture, _)), Some(region)) =
                (zoomed, self.before_detail.shown, self.before_region)
            {
                painter.image(texture, zoom::region_rect(region, rect, size), unit_uv(), Color32::WHITE);
            }
        }
        self.tool_paint(&painter, &response, rect);
        let painter = ui.painter_at(whole);
        if let Some((visible, x)) = divider {
            compare::paint_divider(&painter, visible, x);
        }
        match (self.compare, before_area) {
            (Compare::Off, _) => {}
            (Compare::Slider, _) => {
                compare::paint_label(&painter, whole, false, tr("Before"));
                compare::paint_label(&painter, whole, true, tr("After"));
            }
            (_, Some(place)) => {
                compare::paint_label(&painter, place, false, tr("Before"));
                compare::paint_label(&painter, area, false, tr("After"));
            }
            (_, None) => compare::paint_label(&painter, area, false, tr("Before")),
        }
    }

    fn request_near(&mut self) {
        let place = self.place.unwrap_or(0);
        let near = browser::priority(place..place + 1, self.shown.len());
        let order: Vec<usize> = near.map(|p| self.shown[p]).collect();
        self.request_thumbs(order.into_iter());
    }
}

fn spinner(ui: &mut Ui, area: Rect) {
    ui.put(Rect::from_center_size(area.center(), vec2(32.0, 32.0)), egui::Spinner::new());
}

fn to_vec(size: [usize; 2]) -> egui::Vec2 {
    vec2(size[0] as f32, size[1] as f32)
}

/// Name of a combo box for screen readers.
pub fn name_list(response: &egui::Response, name: &str) {
    response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::ComboBox, true, name));
}

/// "2026:05:27 14:03:11" to a readable date.
pub fn date(exif: &str) -> String {
    let parts: Vec<&str> = exif.split([':', ' ']).collect();
    match parts.as_slice() {
        [year, month, day, hour, minute, ..] => {
            tr!("{year}-{month}-{day}, {hour}:{minute}", year, month, day, hour, minute)
        }
        _ => exif.to_owned(),
    }
}

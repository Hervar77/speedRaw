//! What every exported photo gets along: who made it, and a visible watermark. Page of the settings.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use eframe::egui::epaint::text::{Fonts, TextOptions};
use eframe::egui::{
    self, Align, Color32, FontId, Key, Layout, Sense, StrokeKind, TextEdit, TextureHandle, TextureOptions,
    Ui, vec2,
};
use rd_export::{Credits, Stamp};
use rd_i18n::tr;
use serde::{Deserialize, Serialize};

use crate::app::App;
use crate::manage::Purpose;
use crate::widgets::Slider;
use crate::{dialog, theme};

/// Height of the letters as they are drawn once, before they are scaled down for each photo.
const LETTERS: f32 = 180.0;
/// Larger logos are never needed.
const MOST: u32 = 3000;
const PREVIEW: [usize; 2] = [720, 480];
/// Width on the screen.
const PREVIEW_WIDTH: f32 = 228.0;
/// Becomes the year of the photo.
const YEAR: &str = "{year}";

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Author {
    pub name: String,
    pub copyright: String,
    pub email: String,
    pub website: String,
    pub terms: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Watermark {
    /// Chosen when exporting.
    pub on: bool,
    pub picture: bool,
    pub text: String,
    pub file: Option<PathBuf>,
    /// Column and row, 0 to 2.
    pub place: [u8; 2],
    /// Width and opacity in percent.
    pub size: f32,
    pub opacity: f32,
    /// Dark letters for bright photos.
    pub dark: bool,
}

impl Default for Watermark {
    fn default() -> Self {
        Self {
            on: false,
            picture: false,
            text: String::new(),
            file: None,
            place: [2, 2],
            size: 20.0,
            opacity: 60.0,
            dark: false,
        }
    }
}

impl Author {
    pub fn credits(&self) -> Credits {
        Credits {
            author: self.name.clone(),
            copyright: self.copyright.clone(),
            email: self.email.clone(),
            website: self.website.clone(),
            terms: self.terms.clone(),
        }
    }
}

impl Watermark {
    /// Whether there is something to show.
    pub fn is_ready(&self) -> bool {
        if self.picture { self.file.is_some() } else { !self.text.trim().is_empty() }
    }

    /// Reads or draws it.
    pub fn stamp(&self) -> Result<Stamp, String> {
        let (size, pixels) = match &self.file {
            Some(file) if self.picture => load(file)?,
            _ => draw(self.text.trim(), self.dark),
        };
        let (width, opacity) = (self.size / 100.0, self.opacity / 100.0);
        Ok(Stamp { size, pixels, place: self.place, width, opacity })
    }
}

type Pixels = ([usize; 2], Vec<[u8; 4]>);

fn load(file: &Path) -> Result<Pixels, String> {
    let failed = |e: &dyn std::fmt::Display| format!("{}: {e}", file.display());
    let mut image = image::ImageReader::open(file)
        .and_then(image::ImageReader::with_guessed_format)
        .map_err(|e| failed(&e))?
        .decode()
        .map_err(|e| failed(&e))?;
    if image.width().max(image.height()) > MOST {
        image = image.thumbnail(MOST, MOST);
    }
    let image = image.into_rgba8();
    let size = [image.width() as usize, image.height() as usize];
    Ok((size, image.pixels().map(|p| p.0).collect()))
}

/// Draws one line of text in the font of the program, with a soft edge in the opposite color, so that
/// it can be read on any background.
fn draw(text: &str, dark: bool) -> Pixels {
    let options = TextOptions { max_texture_side: 8192, ..Default::default() };
    let mut fonts = Fonts::new(options, theme::fonts());
    let galley = fonts.with_pixels_per_point(1.0).layout_no_wrap(
        text.to_owned(),
        FontId::proportional(LETTERS),
        Color32::WHITE,
    );
    let atlas = fonts.image();
    let edge = (LETTERS * 0.08) as usize;
    let size = [galley.size().x, galley.size().y].map(|v| v.ceil().max(1.0) as usize + 2 * edge);
    let [width, height] = size;
    let mut letters = vec![0.0f32; width * height];
    for row in &galley.rows {
        for glyph in &row.glyphs {
            let uv = glyph.uv_rect;
            let at = row.pos + glyph.pos.to_vec2() + uv.offset;
            let (x0, y0) = (at.x.round() as isize + edge as isize, at.y.round() as isize + edge as isize);
            for v in uv.min[1]..uv.max[1] {
                for u in uv.min[0]..uv.max[0] {
                    let (x, y) = (x0 + (u - uv.min[0]) as isize, y0 + (v - uv.min[1]) as isize);
                    if x >= 0 && y >= 0 && (x as usize) < width && (y as usize) < height {
                        let target = &mut letters[y as usize * width + x as usize];
                        *target = target.max(f32::from(atlas[(u as usize, v as usize)].a()) / 255.0);
                    }
                }
            }
        }
    }
    let mut shade = letters.clone();
    for _ in 0..2 {
        shade = soften(&shade, width, edge / 2);
    }
    let (ink, around) = if dark { (20.0, 255.0) } else { (255.0, 0.0) };
    let pixels = letters.iter().zip(&shade).map(|(letter, shade)| {
        let below = (shade * 0.9).min(0.6) * (1.0 - letter);
        let all = letter + below;
        let tone = ((ink * letter + around * below) / all.max(1e-6)) as u8;
        [tone, tone, tone, (all * 255.0 + 0.5) as u8]
    });
    (size, pixels.collect())
}

/// Mean of the neighbors within `reach`, first in rows, then in columns.
fn soften(values: &[f32], width: usize, reach: usize) -> Vec<f32> {
    let height = values.len() / width;
    let line = |from: &[f32], at: &dyn Fn(usize, usize) -> usize, lines: usize, length: usize| {
        let mut out = vec![0.0; from.len()];
        for i in 0..lines {
            let mut sum: f32 = (0..reach.min(length)).map(|k| from[at(i, k)]).sum();
            for k in 0..length {
                sum += if k + reach < length { from[at(i, k + reach)] } else { 0.0 };
                sum -= if k > reach { from[at(i, k - reach - 1)] } else { 0.0 };
                out[at(i, k)] = sum / (2 * reach + 1) as f32;
            }
        }
        out
    };
    let rows = line(values, &|i, k| i * width + k, height, width);
    line(&rows, &|i, k| k * width + i, width, height)
}

/// The watermark as it was last drawn for the settings window.
#[derive(Default)]
pub struct Preview {
    shown: Option<(Watermark, Result<TextureHandle, String>)>,
}

impl Preview {
    /// A click chooses the place.
    fn show(&mut self, ui: &mut Ui, watermark: &mut Watermark) {
        let same = |shown: &Watermark| Watermark { on: watermark.on, ..shown.clone() } == *watermark;
        if !self.shown.as_ref().is_some_and(|s| same(&s.0)) {
            let [width, height] = PREVIEW;
            // From dark to bright, because photos are both.
            let tone = |i: usize| {
                let (x, y) = ((i % width) as f32 / width as f32, (i / width) as f32 / height as f32);
                let light = 50.0 + 150.0 * (0.7 * x + 0.3 * (1.0 - y));
                [light * 0.85, light * 0.95, light].map(|v| v as u8)
            };
            let mut photo: Vec<[u8; 3]> = (0..width * height).map(tone).collect();
            let drawn = if watermark.is_ready() {
                watermark.stamp().map(|stamp| stamp.preview(&mut photo, width))
            } else {
                Ok(())
            };
            let texture = drawn.map(|()| {
                let image = egui::ColorImage::from_rgb(PREVIEW, photo.as_flattened());
                ui.ctx().load_texture("watermark", image, TextureOptions::LINEAR)
            });
            self.shown = Some((watermark.clone(), texture));
        }
        let size = vec2(PREVIEW_WIDTH, PREVIEW_WIDTH * PREVIEW[1] as f32 / PREVIEW[0] as f32);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        match self.shown.as_ref().map(|s| &s.1) {
            Some(Ok(texture)) => egui::Image::new((texture.id(), size)).corner_radius(6).paint_at(ui, rect),
            Some(Err(error)) => {
                let mut inner = ui.new_child(egui::UiBuilder::new().max_rect(rect));
                inner.colored_label(theme::ERROR, error);
            }
            None => {}
        }
        places(ui, rect, &mut watermark.place);
    }
}

/// Nine places to choose from, right in the preview.
fn places(ui: &mut Ui, area: egui::Rect, place: &mut [u8; 2]) {
    let names = [
        [tr("Top left"), tr("Top"), tr("Top right")],
        [tr("Left"), tr("Center"), tr("Right")],
        [tr("Bottom left"), tr("Bottom"), tr("Bottom right")],
    ];
    let cell = area.size() / 3.0;
    for (row, names) in (0u8..).zip(names) {
        for (column, name) in (0u8..).zip(names) {
            let corner = area.min + cell * vec2(column.into(), row.into());
            let rect = egui::Rect::from_min_size(corner, cell);
            let id = ui.scope_id().with(("watermark place", row, column));
            let response = ui.interact(rect, id, Sense::click());
            let on = *place == [column, row];
            let strength = match (on, response.hovered() || response.has_focus()) {
                (true, _) => 1.0,
                (_, true) => 0.6,
                _ => 0.0,
            };
            if strength > 0.0 {
                let stroke = egui::Stroke::new(1.5, theme::ACCENT.gamma_multiply(strength));
                ui.painter().rect_stroke(rect.shrink(2.0), 4, stroke, StrokeKind::Inside);
            }
            response.widget_info(|| egui::WidgetInfo::selected(egui::Role::RadioButton, true, on, name));
            if response.on_hover_text(name).clicked() {
                *place = [column, row];
            }
        }
    }
}

/// Nobody finds the sign on a keyboard.
fn with_sign(text: &str) -> String {
    text.replace("(c)", "©").replace("(C)", "©")
}

/// Puts the sign in front. An empty field becomes a complete line with the name of the author.
fn add_sign(text: &mut String, name: &str, year: bool) {
    let rest = match text.trim() {
        "" if year => format!("{{year}} {}", name.trim()),
        "" => name.trim().to_owned(),
        text => text.to_owned(),
    };
    *text = format!("© {rest}").trim_end().to_owned();
}

/// Button for it, next to the field.
fn sign_button(ui: &mut Ui, label: &str, text: &mut String, name: &str, year: bool) {
    let button = ui.add_enabled(!text.contains('©'), egui::Button::new("©").min_size(vec2(30.0, 0.0)));
    let hint = tr("Inserts the copyright sign. Typing (c) works, too.");
    button.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, format!("© {label}")));
    if button.on_hover_text(hint).on_disabled_hover_text(hint).clicked() {
        add_sign(text, name, year);
    }
}

/// Puts the placeholder for the year behind the sign, or in front of everything else.
fn add_year(text: &mut String) {
    let rest = text.trim();
    let new = match rest.strip_prefix('©') {
        Some(rest) => format!("© {YEAR} {}", rest.trim_start()),
        None => format!("{YEAR} {rest}"),
    };
    *text = new.trim_end().to_owned();
}

fn year_button(ui: &mut Ui, text: &mut String) {
    let button = ui.add_enabled(!text.contains(YEAR), egui::Button::new(tr("Year")));
    let hint = tr(
        "Inserts {year}. For every photo, it becomes the year in which it was taken, so you never have to change it.",
    );
    if button.on_hover_text(hint).on_disabled_hover_text(hint).clicked() {
        add_year(text);
    }
}

/// A field with buttons at its right end, which come first.
fn with_buttons(ui: &mut Ui, content: impl FnOnce(&mut Ui)) {
    let size = vec2(ui.available_width(), 28.0);
    ui.allocate_ui_with_layout(size, Layout::right_to_left(Align::Center), |ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        content(ui);
    });
}

impl App {
    pub fn imprint_settings(&mut self, ui: &mut Ui) {
        let mut typing = false;
        let mut field = |ui: &mut Ui, label: &str, hint: &str, value: &mut String| {
            let field = TextEdit::singleline(value).hint_text(hint).desired_width(f32::INFINITY);
            let response = ui.add(field.margin(vec2(10.0, 6.0)));
            response.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, label));
            typing |= response.has_focus();
            if response.has_focus() && ui.input(|i| i.key_pressed(Key::Escape)) {
                response.surrender_focus();
            }
        };
        let author = &mut self.settings.author;
        dialog::group(ui, tr("Author and rights"), |ui| {
            dialog::hint(ui, tr("Written into exported JPEG, PNG and TIFF files. All of it is optional."));
            ui.add_space(4.0);
            egui::Grid::new("author").num_columns(2).spacing(vec2(12.0, 8.0)).show(ui, |ui| {
                ui.label(tr("Author"));
                field(ui, tr("Author"), tr("Your name"), &mut author.name);
                ui.end_row();
                ui.label(tr("Copyright"));
                with_buttons(ui, |ui| {
                    let label = tr("Copyright");
                    author.copyright = with_sign(&author.copyright);
                    year_button(ui, &mut author.copyright);
                    sign_button(ui, label, &mut author.copyright, &author.name, true);
                    field(ui, label, tr("© {year} Your name"), &mut author.copyright);
                });
                ui.end_row();
                for (label, hint, value) in [
                    (tr("Email"), "", &mut author.email),
                    (tr("Website"), "https://", &mut author.website),
                    (tr("Terms of use"), tr("All rights reserved"), &mut author.terms),
                ] {
                    ui.label(label);
                    field(ui, label, hint, value);
                    ui.end_row();
                }
            });
            dialog::hint(ui, tr("{year} becomes the year in which the photo was taken."));
        });
        let watermark = &mut self.settings.watermark;
        let mut choose = false;
        dialog::group(ui, tr("Watermark"), |ui| {
            dialog::hint(ui, tr("Visible in the photo. You turn it on when exporting."));
            ui.horizontal(|ui| {
                ui.radio_value(&mut watermark.picture, false, tr("Text"));
                ui.radio_value(&mut watermark.picture, true, tr("Own picture"));
                if !watermark.picture {
                    ui.add_space(12.0);
                    ui.checkbox(&mut watermark.dark, tr("Dark letters"));
                }
            });
            if watermark.picture {
                choose = dialog::folder(ui, watermark.file.as_deref(), tr("Choose"));
                dialog::hint(ui, tr("Best as a PNG with a transparent background."));
            } else {
                egui::Grid::new("watermark text").num_columns(2).spacing(vec2(12.0, 8.0)).show(ui, |ui| {
                    ui.label(tr("Text"));
                    with_buttons(ui, |ui| {
                        watermark.text = with_sign(&watermark.text);
                        sign_button(ui, tr("Text"), &mut watermark.text, &author.name, false);
                        field(ui, tr("Text"), tr("© Your name"), &mut watermark.text);
                    });
                    ui.end_row();
                });
            }
            ui.add_space(4.0);
            ui.horizontal(|ui| {
                self.watermark_preview.show(ui, watermark);
                ui.add_space(12.0);
                ui.vertical(|ui| {
                    dialog::hint(ui, tr("Click into the preview to choose the place."));
                    ui.add_space(6.0);
                    let slider = |label, default| Slider {
                        range: 5.0..=100.0,
                        default,
                        unit: " %",
                        ..Slider::new(label, 100.0, 1.0)
                    };
                    slider(tr("Size"), 20.0).show(ui, &mut watermark.size);
                    slider(tr("Opacity"), 60.0).show(ui, &mut watermark.opacity);
                });
            });
        });
        self.manage.typing |= typing;
        if choose {
            self.pick(ui.ctx(), Purpose::Watermark, false);
        }
    }

    /// Author and watermark for the next export.
    pub fn imprint(&mut self, options: &mut rd_export::Options) -> Result<(), String> {
        options.credits = self.settings.author.credits();
        let watermark = &self.settings.watermark;
        if watermark.on && watermark.is_ready() && options.format != rd_export::Format::Dng {
            options.stamp = Some(Arc::new(watermark.stamp()?));
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_copyright_sign_is_easy_to_enter() {
        assert_eq!(with_sign("(c) 2027 A, (C) B"), "© 2027 A, © B");
        for (before, year, after) in
            [("", true, "© {year} Jörg"), ("", false, "© Jörg"), ("2027 Jörg", true, "© 2027 Jörg")]
        {
            let mut text = before.to_owned();
            add_sign(&mut text, "Jörg ", year);
            assert_eq!(text, after);
        }
        let mut text = String::new();
        add_sign(&mut text, "", false);
        assert_eq!(text, "©");
        for (before, after) in
            [("© Jörg", "© {year} Jörg"), ("Jörg", "{year} Jörg"), ("", "{year}"), ("©Jörg", "© {year} Jörg")]
        {
            let mut text = before.to_owned();
            add_year(&mut text);
            assert_eq!(text, after);
        }
    }

    #[test]
    fn text_is_drawn() {
        let (size, pixels) = draw("© 2027 Jörg", false);
        assert!(size[0] > 3 * size[1] && pixels.len() == size[0] * size[1]);
        let strong = pixels.iter().filter(|p| p[3] > 250 && p[0] > 250).count();
        // Letters cover a part of it, and nothing is cut off at the edges.
        assert!(strong > pixels.len() / 20 && strong < pixels.len() / 2, "{strong} of {}", pixels.len());
        assert!((0..size[1]).all(|y| pixels[y * size[0]][3] < 40 && pixels[(y + 1) * size[0] - 1][3] < 40));
        let (_, dark) = draw("© 2027 Jörg", true);
        assert!(dark.iter().any(|p| p[3] > 250 && p[0] < 30));
    }

    #[test]
    fn a_missing_picture_is_an_error() {
        let file = Some("/missing/logo.png".into());
        let watermark = Watermark { picture: true, file, ..Default::default() };
        assert!(watermark.is_ready() && watermark.stamp().unwrap_err().contains("logo.png"));
        assert!(!Watermark::default().is_ready());
    }
}

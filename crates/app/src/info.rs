//! The information panel: histogram with clipping warning, capture data and keywords.

use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};

use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Pos2, Rect, Response, Sense, Stroke, StrokeKind, Ui, pos2,
    vec2,
};
use rd_core::{PhotoInfo, ShotDetails};
use rd_i18n::{mark, tr};
use rd_pipeline::Histogram;

use crate::app::{App, View};
use crate::develop::date;
use crate::panel::section;
use crate::theme;
use crate::widgets::{Icon, decimal, histogram, icon_button};

type Known = (PathBuf, PhotoInfo, ShotDetails);

/// Reads details of the selected photo in the background, because the file may be on a slow drive.
pub struct Details {
    asks: Sender<PathBuf>,
    answers: Receiver<Known>,
    asked: Option<PathBuf>,
    known: Option<Known>,
}

impl Details {
    pub fn new(ctx: &egui::Context) -> Self {
        let (asks, asked) = channel::<PathBuf>();
        let (sender, answers) = channel();
        let ctx = ctx.clone();
        std::thread::spawn(move || {
            while let Ok(first) = asked.recv() {
                // While browsing quickly only the last photo counts.
                let path = asked.try_iter().last().unwrap_or(first);
                let mut details = rd_raw::load_details(&path).unwrap_or_default();
                let info = rd_raw::load_info(&path).unwrap_or_default();
                // Not every camera writes it, Canon for example does not.
                if details.full_frame_focal_length.is_none() {
                    let crop = rd_lens::crop_factor(&info);
                    details.full_frame_focal_length = info.focal_length.zip(crop).map(|(f, c)| f * c);
                }
                if sender.send((path, info, details)).is_err() {
                    return;
                }
                ctx.request_repaint();
            }
        });
        Self { asks, answers, asked: None, known: None }
    }

    fn get(&mut self, path: &PathBuf) -> Option<(PhotoInfo, ShotDetails)> {
        self.known = self.answers.try_iter().last().or(self.known.take());
        if self.asked.as_ref() != Some(path) {
            self.asked = Some(path.clone());
            let _ = self.asks.send(path.clone());
        }
        self.known.as_ref().filter(|k| k.0 == *path).map(|k| (k.1.clone(), k.2.clone()))
    }

    /// Nothing is being read any more.
    pub fn idle(&self) -> bool {
        self.asked.as_ref() == self.known.as_ref().map(|k| &k.0)
    }
}

const CHANNELS: [&str; 5] = [mark("RGB"), mark("R"), mark("G"), mark("B"), mark("L")];

fn program(value: Option<u16>) -> (&'static str, &'static str) {
    match value {
        Some(1) => ("M", tr("Manual exposure")),
        Some(2) => ("P", tr("Program")),
        Some(3) => ("A", tr("Aperture priority")),
        Some(4) => ("S", tr("Shutter priority")),
        Some(5..=8) => ("Auto", tr("Automatic")),
        _ => ("–", tr("Exposure program unknown")),
    }
}

fn metering(value: Option<u16>) -> &'static str {
    match value {
        Some(1) => tr("Average metering"),
        Some(2) => tr("Center-weighted metering"),
        Some(3 | 4) => tr("Spot metering"),
        Some(5) => tr("Multi-segment metering"),
        Some(6) => tr("Partial metering"),
        _ => tr("Metering unknown"),
    }
}

/// Share of all pixels without any detail: completely black, or with a channel at its limit.
fn clipped(data: &Histogram) -> [f32; 2] {
    let total = data[3].iter().sum::<u32>().max(1) as f32;
    let brightest = data[..3].iter().map(|c| c[255]).max().unwrap_or(0);
    [data[3][0] as f32 / total, brightest as f32 / total]
}

impl App {
    pub fn info_panel(&mut self, ui: &mut Ui) {
        self.rating_section(ui);
        self.keyword_section(ui);
        self.metadata(ui);
    }

    /// Right side of the library: information about the selected photo, and the export.
    pub fn library_info(&mut self, ui: &mut Ui) {
        self.histogram_section(ui);
        self.rating_section(ui);
        self.keyword_section(ui);
        self.metadata(ui);
        let targets = self.targets();
        if let Some(first) = targets.first().map(|i| self.photos()[*i].path.clone()) {
            section(ui, tr("Export"), |ui| {
                let watermark = &self.settings.watermark;
                self.export.watermark = watermark.is_ready().then_some(watermark.on);
                let job = self.export.panel(ui, &first, targets.len());
                self.exported(&targets, job);
            });
        }
        ui.add_space(16.0);
    }

    pub fn histogram_section(&mut self, ui: &mut Ui) {
        section(ui, tr("Histogram"), |ui| self.histogram_with_buttons(ui));
    }

    fn histogram_with_buttons(&mut self, ui: &mut Ui) {
        let open = self.photos().get(self.selected).map(|p| &p.path) == self.photo.as_ref().map(|p| &p.path);
        // The open photo is up to date even while a slider moves.
        let photo = self.photo.as_ref().filter(|_| open && self.view == View::Photo);
        let data = photo.and_then(|p| p.histogram.as_deref()).or(self.thumbs.histogram(self.selected));
        histogram(ui, data, self.histogram_channel);
        let shares = data.map_or([0.0; 2], clipped);
        let mut marks = self.clipping;
        ui.horizontal(|ui| {
            ui.spacing_mut().button_padding = vec2(7.0, 3.0);
            ui.spacing_mut().item_spacing.x = 3.0;
            for (i, name) in CHANNELS.iter().enumerate() {
                ui.selectable_value(&mut self.histogram_channel, i, tr(name));
            }
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                // More than a few pixels are worth a warning.
                let warn = |share: f32, color: Color32| (share > 0.0005).then_some(color);
                let red = warn(shares[1], Color32::from_rgb(255, 95, 85));
                let label = tr!("Overexposed: {} %. Click to mark in red (J)", percent(shares[1]));
                if warning(ui, Icon::Sun, &label, marks.highlights, red).clicked() {
                    marks.highlights = !marks.highlights;
                }
                let blue = warn(shares[0], Color32::from_rgb(105, 150, 255));
                let label = tr!("Underexposed: {} %. Click to mark in blue (J)", percent(shares[0]));
                if warning(ui, Icon::Moon, &label, marks.shadows, blue).clicked() {
                    marks.shadows = !marks.shadows;
                }
            });
        });
        self.set_clipping(marks);
    }

    pub fn set_clipping(&mut self, marks: rd_pipeline::Clipping) {
        if marks != self.clipping {
            self.clipping = marks;
            self.thumbs.set_clipping(marks);
            if self.crop.is_none() {
                self.render(false);
            }
        }
    }

    /// What the file says about the photo, in groups. Groups without any entry are left out.
    fn metadata(&mut self, ui: &mut Ui) {
        let Some(entry) = self.photos().get(self.selected).cloned() else { return };
        let read = self.details.get(&entry.path);
        // The open photo knows everything exactly, in the grid the catalog helps.
        let photo = self.photo.as_ref().filter(|p| p.path == entry.path);
        let known = self.folder.as_ref().and_then(|f| f.infos.get(self.selected));
        let info = photo.and_then(|p| p.opened.as_ref()).map(|o| &o.info).or(known).cloned();
        let (basics, details) = read.unwrap_or_default();
        let info = info.unwrap_or(basics);
        let d = &details;

        section(ui, tr("Shot"), |ui| {
            exposure_table(ui, &info, d, &entry.path);
            ui.add_space(6.0);
            let offset = d.utc_offset.as_ref().map(|o| format!(" ({o})")).unwrap_or_default();
            rows(
                ui,
                &[
                    (tr("Captured"), info.taken.as_deref().map(|t| date(t) + &offset)),
                    (tr("Exposure program"), d.program.map(|_| program(d.program).1.to_owned())),
                    (tr("Exposure"), d.exposure_mode.and_then(exposure_mode).map(str::to_owned)),
                    (tr("Metering"), d.metering.map(|_| metering(d.metering).to_owned())),
                    (tr("White balance"), white_balance(d)),
                    (tr("Flash"), d.flash.map(flash)),
                    (tr("Scene"), d.scene.and_then(scene).map(str::to_owned)),
                    (tr("Distance"), d.subject_distance.map(|v| format!("{} m", number(v)))),
                    (
                        tr("Digital zoom"),
                        d.digital_zoom.filter(|z| *z > 1.0).map(|z| format!("{}×", number(z))),
                    ),
                ],
            );
        });

        // Some write the make into the model as well.
        let model = info.model.strip_prefix(&info.make).unwrap_or(&info.model).trim();
        let camera = format!("{} {model}", info.make).trim().to_owned();
        let range = d.lens_range.map(lens_range);
        let real = info.focal_length.map(|f| format!("{} mm", number(f)));
        group(
            ui,
            tr("Camera and lens"),
            &[
                (tr("Camera"), (!camera.is_empty()).then_some(camera)),
                (tr("Lens"), info.lens.clone().or(range)),
                (tr("Focal length"), full_frame(info.focal_length, d.full_frame_focal_length).or(real)),
                (tr("Largest aperture"), d.max_aperture.map(|a| format!("f/{}", number(a)))),
                (tr("Serial number"), d.serial.clone()),
                (tr("Lens number"), d.lens_serial.clone()),
            ],
        );

        let pixels = d.size.map(|[w, h]| {
            let megapixels = decimal(format!("{:.1} MP", f64::from(w) * f64::from(h) / 1e6));
            format!("{w} × {h}, {megapixels}")
        });
        let raw = rd_raw::is_raw(&entry.path);
        let folder =
            entry.path.parent().and_then(|f| f.file_name()).map(|f| f.to_string_lossy().into_owned());
        group(
            ui,
            tr("Image and file"),
            &[
                (tr("File"), Some(entry.name.clone())),
                (tr("Folder"), folder),
                (tr("Dimensions"), pixels),
                (tr("File size"), Some(decimal(format!("{:.1} MB", entry.size as f64 / 1e6)))),
                // Raw data has no color space, the camera only notes the one for its own JPEG files.
                (tr("Color space"), d.color_space.filter(|c| *c == 1 && !raw).map(|_| "sRGB".to_owned())),
                (if raw { tr("Firmware") } else { tr("Software") }, d.software.clone()),
            ],
        );

        group(
            ui,
            tr("Description and rights"),
            &[
                (tr("Title"), d.title.clone()),
                (tr("Headline"), d.headline.clone()),
                (tr("Description"), d.description.clone()),
                (tr("In the file"), (!d.keywords.is_empty()).then(|| d.keywords.join(", "))),
                (tr("Artist"), d.artist.clone()),
                (tr("Owner"), d.owner.clone().filter(|o| d.artist.as_ref() != Some(o))),
                (tr("Copyright"), d.copyright.clone()),
            ],
        );

        group(
            ui,
            tr("Location"),
            &[
                (tr("Place"), (!d.place.is_empty()).then(|| d.place.join(", "))),
                (tr("Position"), d.position.map(position)),
                (tr("Altitude"), d.altitude.map(|m| format!("{m:.0} m"))),
                (tr("Direction"), d.direction.map(|v| format!("{v:.0}°"))),
            ],
        );
    }
}

/// "9 mm (24 mm full frame)", nothing if both are practically the same.
fn full_frame(real: Option<f32>, equivalent: Option<f32>) -> Option<String> {
    let (real, equivalent) = (real?, equivalent?);
    let differs = (equivalent - real).abs() > real * 0.04;
    differs.then(|| tr!("{real} mm ({equivalent} mm full frame)", number(real), equivalent.round()))
}

type Row<'a> = (&'a str, Option<String>);

/// Section with the known entries, or nothing at all.
fn group(ui: &mut Ui, title: &str, entries: &[Row]) {
    if entries.iter().any(|e| e.1.is_some()) {
        section(ui, title, |ui| rows(ui, entries));
    }
}

/// Labels and values in two columns, long values wrap.
fn rows(ui: &mut Ui, entries: &[Row]) {
    const LABEL: f32 = 104.0;
    for (label, value) in entries {
        let Some(value) = value else { continue };
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = 6.0;
            ui.allocate_ui_with_layout(vec2(LABEL, 0.0), egui::Layout::top_down(egui::Align::Min), |ui| {
                ui.set_width(LABEL);
                ui.weak(*label);
            });
            ui.vertical(|ui| ui.add(egui::Label::new(value).wrap()));
        });
    }
}

fn number(v: f32) -> String {
    decimal(((v * 10.0).round() / 10.0).to_string())
}

fn exposure_mode(value: u16) -> Option<&'static str> {
    Some(match value {
        0 => tr("Automatic"),
        1 => tr("Manual"),
        2 => tr("Bracketing"),
        _ => return None,
    })
}

fn white_balance(d: &ShotDetails) -> Option<String> {
    let mode = match d.white_balance? {
        0 => tr("Automatic"),
        _ => tr("Manual"),
    };
    let light = match d.light_source {
        Some(1 | 9) => tr("Daylight"),
        Some(2 | 12..=15) => tr("Fluorescent light"),
        Some(3 | 24) => tr("Tungsten light"),
        Some(4) => tr("Flash"),
        Some(10) => tr("Cloudy"),
        Some(11) => tr("Shade"),
        _ => return Some(mode.to_owned()),
    };
    Some(format!("{mode}, {light}"))
}

fn flash(value: u16) -> String {
    let fired = if value & 1 == 1 { tr("Flash fired") } else { tr("Without flash") };
    match value & 0x40 != 0 {
        true => format!("{fired}, {}", tr("red-eye reduction")),
        false => fired.to_owned(),
    }
}

/// `None` for the standard, which says nothing.
fn scene(value: u16) -> Option<&'static str> {
    Some(match value {
        1 => tr("Landscape"),
        2 => tr("Portrait"),
        3 => tr("Night"),
        _ => return None,
    })
}

/// "9–72 mm f/2.8–4.5" for cameras whose lens has no name.
fn lens_range([short, long, wide, tele]: [f32; 4]) -> String {
    let range = |a: f32, b: f32| if a == b { number(a) } else { format!("{}–{}", number(a), number(b)) };
    let focal = format!("{} mm", range(short, long));
    if wide > 0.0 && tele > 0.0 { format!("{focal} f/{}", range(wide, tele)) } else { focal }
}

fn percent(share: f32) -> String {
    decimal(format!("{:.1}", share * 100.0))
}

fn position([latitude, longitude]: [f64; 2]) -> String {
    let part = |v: f64, positive: &str, negative: &str| {
        decimal(format!("{:.5}° ", v.abs())) + if v < 0.0 { negative } else { positive }
    };
    format!("{}, {}", part(latitude, tr("N"), tr("S")), part(longitude, tr("E"), tr("W")))
}

/// Button that shows a warning in color and whether the areas are being marked.
fn warning(ui: &mut Ui, icon: Icon, label: &str, on: bool, color: Option<Color32>) -> Response {
    let response = icon_button(ui, icon, label, on);
    if let Some(color) = color {
        let corner = response.rect.right_top() + vec2(-8.0, 9.0);
        ui.painter().circle(corner, 4.0, color, Stroke::new(1.5, theme::PANEL));
    }
    response
}

/// Two rows of five fields, readable at a glance like the display of a camera.
fn exposure_table(ui: &mut Ui, info: &PhotoInfo, details: &ShotDetails, path: &std::path::Path) {
    let dash = || "–".to_owned();
    let shutter = info
        .shutter_seconds
        .map(|s| if s < 0.3 { format!("1/{} s", (1.0 / s).round()) } else { format!("{} s", number(s)) });
    let bias = details.bias.map(|b| decimal(format!("{:+.1} EV", if b == 0.0 { 0.0 } else { b })));
    let first = [
        (info.iso.map(|v| format!("ISO {v}")), tr("Sensitivity")),
        (info.aperture.map(|v| format!("f/{}", number(v))), tr("Aperture")),
        (shutter, tr("Shutter speed")),
        (bias, tr("Exposure compensation")),
        (info.focal_length.map(|v| format!("{} mm", number(v))), tr("Focal length")),
    ];

    let cell = vec2(ui.available_width() / 5.0, 36.0);
    let (rect, _) = ui.allocate_exact_size(vec2(cell.x * 5.0, cell.y * 2.0), Sense::hover());
    let painter = ui.painter_at(rect.expand(1.0));
    painter.rect_filled(rect, CornerRadius::same(5), theme::CANVAS);
    let line = Stroke::new(1.0, theme::LINE);
    for i in 1..5 {
        painter.vline(rect.left() + cell.x * i as f32, rect.y_range(), line);
    }
    painter.hline(rect.x_range(), rect.center().y, line);
    painter.rect_stroke(rect, CornerRadius::same(5), line, StrokeKind::Inside);

    let place = |column: usize, row: usize| {
        Rect::from_min_size(rect.min + vec2(column as f32 * cell.x, row as f32 * cell.y), cell)
    };
    let hover = |column: usize, row: usize, text: &str| {
        let id = ui.scope_id().with(("shot", column, row));
        ui.interact(place(column, row), id, Sense::hover()).on_hover_text(text);
    };
    let write = |column: usize, row: usize, text: &str, known: bool| {
        let color = if known { theme::TEXT } else { theme::TEXT_DIM };
        // Long values such as "1/8000 s" have to fit as well.
        let size = if text.chars().count() > 7 { 9.5 } else { 11.0 };
        painter.text(
            place(column, row).center(),
            Align2::CENTER_CENTER,
            text,
            FontId::proportional(size),
            color,
        );
    };
    for (i, (value, label)) in first.into_iter().enumerate() {
        write(i, 0, &value.clone().unwrap_or_else(dash), value.is_some());
        hover(i, 0, label);
    }

    let (letter, name) = program(details.program);
    write(0, 1, letter, details.program.is_some());
    hover(0, 1, name);
    paint_metering(&painter, place(1, 1).center(), details.metering);
    hover(1, 1, metering(details.metering));
    let fired = details.flash.map(|f| f & 1 == 1);
    paint_flash(&painter, place(2, 1).center(), fired);
    hover(
        2,
        1,
        match fired {
            Some(true) => tr("Flash fired"),
            Some(false) => tr("Without flash"),
            None => tr("Flash unknown"),
        },
    );
    let extension = path.extension().unwrap_or_default().to_string_lossy().to_uppercase();
    write(3, 1, &extension, true);
    hover(3, 1, if rd_raw::is_raw(path) { tr("Raw photo") } else { tr("Finished picture") });
    paint_pin(&painter, place(4, 1).center(), details.position.is_some());
    let text = details.position.map_or_else(|| tr("No position").to_owned(), position);
    hover(4, 1, &text);
}

fn shade(known: bool) -> Stroke {
    Stroke::new(1.4, if known { theme::TEXT } else { Color32::from_gray(90) })
}

fn paint_metering(painter: &egui::Painter, c: Pos2, mode: Option<u16>) {
    let stroke = shade(mode.is_some());
    painter.rect_stroke(Rect::from_center_size(c, vec2(22.0, 15.0)), 2, stroke, StrokeKind::Middle);
    match mode {
        Some(3 | 4) => {
            painter.circle_filled(c, 2.0, stroke.color);
        }
        Some(2 | 6) => {
            painter.circle_stroke(c, 4.0, stroke);
        }
        Some(5) => {
            painter.circle_stroke(c, 3.6, stroke);
            for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0)] {
                painter.line_segment([c + vec2(x * 4.0, y * 3.0), c + vec2(x * 9.5, y * 6.0)], stroke);
            }
        }
        _ => {}
    }
}

fn paint_flash(painter: &egui::Painter, c: Pos2, fired: Option<bool>) {
    let stroke = shade(fired == Some(true));
    let bolt = [(1.5, -8.0), (-4.0, 1.0), (0.0, 1.0), (-1.5, 8.0), (4.0, -2.0), (0.0, -2.0)];
    painter.add(egui::Shape::closed_line(bolt.map(|(x, y)| c + vec2(x, y)).to_vec(), stroke));
    if fired == Some(false) {
        painter.line_segment([c + vec2(-7.0, -7.0), c + vec2(7.0, 7.0)], stroke);
    }
}

fn paint_pin(painter: &egui::Painter, c: Pos2, known: bool) {
    let stroke = shade(known);
    let top = pos2(c.x, c.y - 2.5);
    let arc = (0..=16).map(|i| {
        let angle = std::f32::consts::PI * (0.86 + 1.28 * i as f32 / 16.0);
        top + vec2(angle.cos(), angle.sin()) * 5.5
    });
    let mut line: Vec<Pos2> = arc.collect();
    line.push(pos2(c.x, c.y + 8.0));
    painter.add(egui::Shape::closed_line(line, stroke));
    painter.circle_filled(top, 1.8, stroke.color);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lenses_without_a_name() {
        assert_eq!(lens_range([9.0, 72.0, 2.8, 4.5]), "9–72 mm f/2.8–4.5");
        assert_eq!(lens_range([24.0, 240.0, 0.0, 0.0]), "24–240 mm");
        assert_eq!(lens_range([50.0, 50.0, 1.8, 1.8]), "50 mm f/1.8");
    }

    #[test]
    fn full_frame_only_where_it_differs() {
        assert_eq!(full_frame(Some(9.0), Some(24.0)).unwrap(), "9 mm (24 mm full frame)");
        assert_eq!(full_frame(Some(8.8), Some(24.2)).unwrap(), "8.8 mm (24 mm full frame)");
        assert_eq!(full_frame(Some(50.0), Some(50.4)), None);
        assert_eq!(full_frame(Some(50.0), None), None);
    }

    #[test]
    fn clipping_and_positions() {
        let mut data: Histogram = [[0; 256]; 4];
        (data[3][0], data[3][128]) = (10, 90);
        (data[0][255], data[1][255]) = (5, 20);
        assert_eq!(clipped(&data), [0.1, 0.2]);
        assert_eq!(clipped(&[[0; 256]; 4]), [0.0, 0.0]);
        assert_eq!(position([52.5, -13.25]), "52.50000° N, 13.25000° W");
    }
}

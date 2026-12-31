//! Help window with the manual and all keys. The manual is the one in `docs/`, it is part of the
//! program and needs no internet.

use std::collections::BTreeSet;

use eframe::egui::text::{LayoutJob, TextFormat};
use eframe::egui::{self, Color32, CornerRadius, FontId, Frame, Grid, Margin, RichText, TextEdit, Ui, vec2};
use rd_i18n::tr;

use crate::app::{App, SHORTCUTS};
use crate::sidebar::list;
use crate::{dialog, theme};

/// Every other language shows the English one until somebody translates it.
const TRANSLATED: &[(&str, &str)] = &[("de", include_str!("../../../docs/MANUAL.de.md"))];
const ENGLISH: &str = include_str!("../../../docs/MANUAL.md");

const WIDTH: f32 = 940.0;
const HEIGHT: f32 = 620.0;
const CONTENTS_WIDTH: f32 = 230.0;
const SIZE: f32 = 13.5;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Style {
    Plain,
    Strong,
    /// Names of buttons and the like.
    Name,
    Code,
}

type Text = Vec<(Style, String)>;

#[derive(Debug)]
enum Block {
    Paragraph(Text),
    Item(Text),
    /// The first row contains the titles.
    Table(Vec<Vec<Text>>),
    Code(String),
}

#[derive(Debug)]
struct Chapter {
    title: String,
    blocks: Vec<Block>,
    /// Everything in lower case, for the search.
    plain: String,
}

/// Bold, names in italics, and code. Nothing else is used in the manual.
fn text(line: &str) -> Text {
    let mut all: Text = Vec::new();
    let (mut strong, mut name, mut code) = (false, false, false);
    let mut part = String::new();
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        let mark = match c {
            '`' => "`",
            '*' if !code && rest.starts_with("**") => "**",
            '*' if !code => "*",
            _ => "",
        };
        if mark.is_empty() {
            part.push(c);
            rest = &rest[c.len_utf8()..];
            continue;
        }
        let style = match (code, name, strong) {
            (true, ..) => Style::Code,
            (_, true, _) => Style::Name,
            (_, _, true) => Style::Strong,
            _ => Style::Plain,
        };
        if !part.is_empty() {
            all.push((style, std::mem::take(&mut part)));
        }
        match mark {
            "`" => code = !code,
            "*" => name = !name,
            _ => strong = !strong,
        }
        rest = &rest[mark.len()..];
    }
    if !part.is_empty() {
        all.push((Style::Plain, part));
    }
    all
}

fn chapters(manual: &str) -> Vec<Chapter> {
    let mut all: Vec<Chapter> = Vec::new();
    let mut lines = manual.lines().peekable();
    while let Some(line) = lines.next() {
        if let Some(title) = line.strip_prefix("# ").or_else(|| line.strip_prefix("## ")) {
            all.push(Chapter { title: title.to_owned(), blocks: Vec::new(), plain: title.to_lowercase() });
            continue;
        }
        let Some(chapter) = all.last_mut() else { continue };
        if line.trim().is_empty() {
            continue;
        }
        let block = if line.starts_with("```") {
            Block::Code(lines.by_ref().take_while(|l| !l.starts_with("```")).collect::<Vec<_>>().join("\n"))
        } else if let Some(item) = line.strip_prefix("- ") {
            Block::Item(text(item))
        } else if line.starts_with('|') {
            let mut rows = vec![line];
            while let Some(row) = lines.next_if(|l| l.starts_with('|')) {
                rows.push(row);
            }
            let cells = |row: &str| row.trim_matches('|').split('|').map(|c| text(c.trim())).collect();
            // The second line only separates the titles.
            Block::Table(rows.iter().filter(|r| !r.starts_with("|---")).map(|r| cells(r)).collect())
        } else {
            Block::Paragraph(text(line))
        };
        let mut add = |text: &Text| {
            chapter.plain.push('\n');
            text.iter().for_each(|(_, part)| chapter.plain.push_str(&part.to_lowercase()));
        };
        match &block {
            Block::Paragraph(text) | Block::Item(text) => add(text),
            Block::Table(rows) => rows.iter().flatten().for_each(add),
            Block::Code(code) => add(&vec![(Style::Code, code.clone())]),
        }
        chapter.blocks.push(block);
    }
    all
}

/// Parts of the text between `true` and `false`: whether it is one of the words.
fn found<'a>(text: &'a str, words: &[String]) -> Vec<(bool, &'a str)> {
    // Lower case letters may be longer or shorter, then nothing is highlighted.
    let lower = text.to_lowercase();
    if words.is_empty() || lower.len() != text.len() {
        return vec![(false, text)];
    }
    let mut edges = BTreeSet::from([0, text.len()]);
    let mut hits = Vec::new();
    for word in words {
        for (start, _) in lower.match_indices(word.as_str()) {
            hits.push(start..start + word.len());
            edges.extend([start, start + word.len()]);
        }
    }
    let edges: Vec<usize> = edges.into_iter().filter(|e| text.is_char_boundary(*e)).collect();
    edges.windows(2).map(|w| (hits.iter().any(|h| h.contains(&w[0])), &text[w[0]..w[1]])).collect()
}

fn show_text(ui: &mut Ui, text: &Text, words: &[String]) {
    let mut job = LayoutJob::default();
    for (style, part) in text {
        let mut format = TextFormat {
            font_id: FontId::proportional(SIZE),
            color: Color32::from_gray(196),
            line_height: Some(SIZE * 1.5),
            ..TextFormat::default()
        };
        match style {
            Style::Plain => {}
            Style::Strong => format.color = Color32::WHITE,
            Style::Name => (format.italics, format.color) = (true, theme::TEXT),
            Style::Code => {
                (format.font_id, format.color) = (FontId::monospace(SIZE - 1.0), theme::ACCENT);
            }
        }
        for (hit, part) in found(part, words) {
            let mut format = format.clone();
            if hit {
                (format.background, format.color) = (theme::ACCENT, theme::CANVAS);
            }
            job.append(part, 0.0, format);
        }
    }
    ui.add(egui::Label::new(job).wrap());
}

fn show_block(ui: &mut Ui, number: usize, block: &Block, words: &[String]) {
    match block {
        Block::Paragraph(text) => {
            show_text(ui, text, words);
            ui.add_space(4.0);
        }
        Block::Item(text) => {
            ui.horizontal_top(|ui| {
                let (rect, _) = ui.allocate_exact_size(vec2(10.0, SIZE * 1.5), egui::Sense::hover());
                ui.painter().circle_filled(rect.center(), 2.0, theme::ACCENT);
                ui.vertical(|ui| show_text(ui, text, words));
            });
        }
        Block::Table(rows) => {
            let columns = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
            let width = ui.available_width() / columns as f32 - 16.0;
            Grid::new(("table", number)).num_columns(columns).striped(true).spacing([16.0, 8.0]).show(
                ui,
                |ui| {
                    for (i, row) in rows.iter().enumerate() {
                        for cell in row {
                            ui.vertical(|ui| {
                                ui.set_width(width);
                                if i == 0 {
                                    let title: String = cell.iter().map(|p| p.1.as_str()).collect();
                                    ui.label(RichText::new(title).color(theme::TEXT_DIM));
                                } else {
                                    show_text(ui, cell, words);
                                }
                            });
                        }
                        ui.end_row();
                    }
                },
            );
            ui.add_space(6.0);
        }
        Block::Code(code) => {
            let frame = Frame::new().fill(theme::CANVAS).corner_radius(CornerRadius::same(7));
            frame.inner_margin(Margin::same(12)).show(ui, |ui| {
                ui.set_width(ui.available_width());
                show_text(ui, &vec![(Style::Code, code.clone())], words);
            });
        }
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Manual,
    Keys,
}

#[derive(Default)]
pub struct Help {
    pub open: bool,
    pub page: Page,
    /// The language of the chapters.
    language: String,
    chapters: Vec<Chapter>,
    chosen: usize,
    search: String,
}

impl Help {
    fn read(&mut self, language: &str) {
        if self.chapters.is_empty() || self.language != language {
            let manual = TRANSLATED.iter().find(|t| t.0 == language).map_or(ENGLISH, |t| t.1);
            self.chapters = chapters(manual);
            self.language = language.to_owned();
            // The chapters are the same in all languages.
            self.chosen = self.chosen.min(self.chapters.len() - 1);
        }
    }

    /// Returns whether the search field is active.
    fn manual(&mut self, ui: &mut Ui) -> bool {
        let mut typing = false;
        ui.horizontal_top(|ui| {
            let mut words = Vec::new();
            ui.vertical(|ui| {
                ui.set_width(CONTENTS_WIDTH.min(ui.available_width() * 0.4));
                let field = TextEdit::singleline(&mut self.search).hint_text(tr("Search the manual"));
                let field = ui.add(field.desired_width(f32::INFINITY));
                typing = field.has_focus();
                words = self.search.split_whitespace().map(str::to_lowercase).collect();
                let fits = |c: &Chapter| words.iter().all(|w| c.plain.contains(w.as_str()));
                if field.changed()
                    && !fits(&self.chapters[self.chosen])
                    && let Some(first) = self.chapters.iter().position(fits)
                {
                    self.chosen = first;
                }
                ui.add_space(6.0);
                ui.push_id("contents", |ui| {
                    dialog::page(ui, HEIGHT - 50.0, |ui| {
                        if !self.chapters.iter().any(fits) {
                            ui.weak(tr("Nothing found"));
                        }
                        list(ui, |ui| {
                            for (i, chapter) in self.chapters.iter().enumerate().filter(|c| fits(c.1)) {
                                ui.selectable_value(&mut self.chosen, i, chapter.title.as_str());
                            }
                        });
                    });
                });
            });
            ui.add_space(10.0);
            ui.vertical(|ui| {
                // Every chapter starts at its beginning.
                ui.push_id(("chapter", self.chosen), |ui| {
                    dialog::page(ui, HEIGHT, |ui| {
                        let chapter = &self.chapters[self.chosen];
                        ui.label(RichText::new(&chapter.title).size(20.0).strong());
                        ui.add_space(6.0);
                        for (i, block) in chapter.blocks.iter().enumerate() {
                            show_block(ui, i, block, &words);
                        }
                    });
                });
            });
        });
        typing
    }
}

fn keys(ui: &mut Ui) {
    dialog::page(ui, HEIGHT, |ui| {
        Grid::new("keys").num_columns(2).spacing([32.0, 10.0]).show(ui, |ui| {
            for (keys, action) in SHORTCUTS {
                // Single letters are on the keyboard as they are, "E" is not the east.
                let keys = if keys.len() > 1 { tr(keys) } else { keys };
                ui.label(RichText::new(keys).strong());
                ui.weak(tr(action));
                ui.end_row();
            }
        });
    });
}

impl App {
    pub fn help_window(&mut self, ctx: &egui::Context) {
        if !self.help.open {
            return;
        }
        self.help.read(&self.settings.language);
        let mut open = true;
        let help = &mut self.help;
        let mut typing = false;
        dialog::show(ctx, tr("Help"), &mut open, WIDTH, |ui| {
            ui.horizontal(|ui| {
                ui.selectable_value(&mut help.page, Page::Manual, tr("User manual"));
                ui.selectable_value(&mut help.page, Page::Keys, tr("Keys"));
            });
            ui.add_space(8.0);
            match help.page {
                Page::Manual => typing = help.manual(ui),
                Page::Keys => keys(ui),
            }
        });
        self.help.open &= open;
        self.manage.typing |= typing;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn everything_in_the_manual_is_understood() {
        let all: Vec<Vec<Chapter>> = TRANSLATED.iter().map(|t| t.1).chain([ENGLISH]).map(chapters).collect();
        for manual in &all {
            assert_eq!(manual.len(), all[0].len(), "one language has more chapters");
            for (chapter, other) in manual.iter().zip(&all[0]) {
                assert_eq!(chapter.blocks.len(), other.blocks.len(), "{} / {}", chapter.title, other.title);
                assert!(!chapter.blocks.is_empty(), "{}", chapter.title);
                // Leftovers of anything the window does not know.
                for block in &chapter.blocks {
                    let texts: Vec<&Text> = match block {
                        Block::Paragraph(text) | Block::Item(text) => vec![text],
                        Block::Table(rows) => rows.iter().flatten().collect(),
                        Block::Code(_) => continue,
                    };
                    for (style, part) in texts.into_iter().flatten() {
                        let odd = ["**", "](", "#", "  ", "1. "].iter().find(|m| part.contains(**m));
                        assert!(*style == Style::Code || odd.is_none(), "{odd:?} in {part}");
                    }
                }
            }
        }
    }

    #[test]
    fn styles_and_search_hits() {
        let parts = text("**A *b*:** c `d*e` *f*");
        let styles: Vec<_> = parts.iter().map(|(style, part)| (*style, part.as_str())).collect();
        let (strong, name, plain) = (Style::Strong, Style::Name, Style::Plain);
        let code = (Style::Code, "d*e");
        let wanted =
            [(strong, "A "), (name, "b"), (strong, ":"), (plain, " c "), code, (plain, " "), (name, "f")];
        assert_eq!(styles, wanted);
        let words = ["än".to_owned(), "der".to_owned()];
        assert_eq!(found("Ändern", &words), [(true, "Än"), (true, "der"), (false, "n")]);
        assert_eq!(found("abc", &[]), [(false, "abc")]);
    }
}

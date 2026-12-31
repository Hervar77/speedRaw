//! Faces in the photos, and naming people.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::PathBuf;
use std::time::{Duration, Instant};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use eframe::egui::{
    self, ColorImage, Key, Response, Role, Sense, Stroke, StrokeKind, TextEdit, TextureHandle,
    TextureOptions, Ui, WidgetInfo, vec2,
};
use rd_ai::{Face, FacePrint, People, groups};
use rd_i18n::tr;

use crate::app::{App, Saved};
use crate::sidebar::{list, row};
use crate::theme;

/// Edge of the round pictures.
const PICTURE: f32 = 46.0;
/// Unknown people are only offered if they are in several photos.
const LEAST: usize = 2;
const MAX_GROUPS: usize = 16;
/// While faces are still being found, they are sorted this often.
const PAUSE: Duration = Duration::from_secs(2);

/// Photo of the folder and face in it.
type Place = (usize, usize);

struct Known {
    print: FacePrint,
    /// JPEG
    picture: Vec<u8>,
    who: Option<String>,
    /// The user has said that this is not a person.
    dismissed: bool,
}

#[derive(Clone, PartialEq)]
pub enum Chosen {
    Person(String),
    /// Faces that are about to be named, and whether they were chosen at the photo.
    Faces(Vec<Place>, bool),
}

/// All faces of the open photos.
#[derive(Default)]
pub struct Crowd {
    people: People,
    /// `None`: not searched yet.
    faces: Vec<Option<Vec<Known>>>,
    /// Unknown people, the most frequent first.
    unknown: Vec<Vec<Place>>,
    /// Photos of each person.
    photos: BTreeMap<String, Vec<usize>>,
    /// Something has changed since faces were sorted.
    changed: Option<Instant>,
    pub chosen: Option<Chosen>,
    name: String,
    pictures: HashMap<Place, TextureHandle>,
}

impl Crowd {
    pub fn new(path: Option<PathBuf>) -> Self {
        Self { people: People::open(path), ..Self::default() }
    }

    /// Nobody is known and no face was found.
    pub fn is_empty(&self) -> bool {
        self.people.dismissed() == 0
            && self.people.names().next().is_none()
            && self.faces.iter().flatten().all(Vec::is_empty)
    }

    pub fn set_photos(&mut self, count: usize) {
        self.faces = (0..count).map(|_| None).collect();
        self.pictures.clear();
        self.unknown.clear();
        self.photos.clear();
        self.chosen = None;
        self.changed = None;
    }

    pub fn is_known(&self, photo: usize) -> bool {
        self.faces[photo].is_some()
    }

    pub fn set(&mut self, photo: usize, faces: &[Face]) {
        let read = |face: &Face| {
            let picture = STANDARD.decode(&face.picture).ok()?;
            Some(Known { print: rd_ai::from_text(&face.print)?, picture, who: None, dismissed: false })
        };
        self.faces[photo] = Some(faces.iter().filter_map(read).collect());
        self.changed.get_or_insert_with(Instant::now);
    }

    /// Sorts all faces again if necessary. `more`: others are still being found.
    pub fn refresh(&mut self, more: bool) {
        if self.changed.is_none_or(|t| more && t.elapsed() < PAUSE) {
            return;
        }
        self.changed = None;
        self.photos.clear();
        let mut strangers: Vec<Place> = Vec::new();
        for (photo, faces) in self.faces.iter_mut().enumerate() {
            for (i, face) in faces.iter_mut().flatten().enumerate() {
                face.who = self.people.who(&face.print).map(str::to_owned);
                face.dismissed = face.who.is_none() && self.people.is_nobody(&face.print);
                match &face.who {
                    Some(name) => {
                        let photos = self.photos.entry(name.clone()).or_default();
                        if photos.last() != Some(&photo) {
                            photos.push(photo);
                        }
                    }
                    None if face.dismissed => {}
                    None => strangers.push((photo, i)),
                }
            }
        }
        let prints: Vec<&FacePrint> = strangers.iter().filter_map(|p| Some(&self.face(*p)?.print)).collect();
        let sorted = groups(&prints);
        self.unknown =
            sorted.into_iter().map(|group| group.into_iter().map(|i| strangers[i]).collect()).collect();
    }

    fn face(&self, (photo, i): Place) -> Option<&Known> {
        self.faces.get(photo)?.as_ref()?.get(i)
    }

    /// Names of people in the selected photos that are not among the keywords yet.
    pub fn names(&self, targets: &[usize], records: &[Saved]) -> Vec<(String, Vec<usize>)> {
        let targets: BTreeSet<usize> = targets.iter().copied().collect();
        let mut names: Vec<_> = self
            .photos
            .iter()
            .map(|(name, photos)| {
                let photos = photos.iter().copied();
                (name.clone(), photos.filter(|p| targets.contains(p) && lacks(&records[*p], name)).collect())
            })
            .filter(|(_, photos): &(_, Vec<usize>)| !photos.is_empty())
            .collect();
        names.sort_by_key(|(_, photos)| std::cmp::Reverse(photos.len()));
        names
    }

    fn picture(&mut self, ctx: &egui::Context, place: Place) -> Option<egui::TextureId> {
        if let Some(texture) = self.pictures.get(&place) {
            return Some(texture.id());
        }
        let image = image::load_from_memory(&self.face(place)?.picture).ok()?.into_rgba8();
        let size = [image.width() as usize, image.height() as usize];
        let image = ColorImage::from_rgba_unmultiplied(size, &image);
        let texture = ctx.load_texture("face", image, TextureOptions::LINEAR);
        Some(self.pictures.entry(place).or_insert(texture).id())
    }

    /// Round picture that can be clicked.
    fn button(&mut self, ui: &mut Ui, place: Place, label: &str, selected: bool) -> Response {
        let (rect, response) = ui.allocate_exact_size(vec2(PICTURE, PICTURE), Sense::click());
        let radius = PICTURE as u8 / 2;
        if let Some(texture) = self.picture(ui.ctx(), place) {
            egui::Image::new((texture, rect.size())).corner_radius(radius).paint_at(ui, rect);
        }
        if selected || response.hovered() || response.has_focus() {
            let stroke = Stroke::new(2.0, if selected { theme::ACCENT } else { theme::TEXT });
            ui.painter().rect_stroke(rect, radius, stroke, StrokeKind::Inside);
        }
        response.widget_info(|| WidgetInfo::selected(Role::Button, true, selected, label));
        response.on_hover_text(label)
    }

    /// Faces that have been removed.
    pub fn dismissed(&self) -> usize {
        self.people.dismissed()
    }

    /// All faces that look like this unknown one.
    fn similar(&self, place: Place) -> Vec<Place> {
        self.unknown.iter().find(|g| g.contains(&place)).cloned().unwrap_or_else(|| vec![place])
    }
}

/// Menu of an unknown face with the only thing that can be done apart from naming it.
fn dismissing(response: &Response) -> bool {
    let mut clicked = false;
    response.context_menu(|ui| {
        if ui.button(tr("Not a person, remove")).clicked() {
            clicked = true;
            ui.close();
        }
    });
    clicked
}

/// Whether a photo does not have a keyword yet.
fn lacks(record: &Saved, keyword: &str) -> bool {
    let keyword = keyword.to_lowercase();
    matches!(record, Saved::Known(r) if !r.keywords.iter().any(|k| k.to_lowercase() == keyword))
}

fn photos_of(faces: &[Place]) -> Vec<usize> {
    let photos: BTreeSet<usize> = faces.iter().map(|f| f.0).collect();
    photos.into_iter().collect()
}

impl App {
    fn people_failed(&mut self, result: std::io::Result<()>) {
        if let Err(e) = result {
            self.notice = Some((tr!("People not saved: {e}", e), true));
        }
        self.ai.crowd.changed.get_or_insert_with(Instant::now);
    }

    fn choose_people(&mut self, chosen: Option<Chosen>) {
        self.filter.found = match &chosen {
            Some(Chosen::Person(name)) => self.ai.crowd.photos.get(name).cloned(),
            Some(Chosen::Faces(faces, false)) => Some(photos_of(faces)),
            _ => None,
        };
        self.filter_changed = true;
        self.ai.crowd.name.clear();
        self.ai.crowd.chosen = chosen;
    }

    /// Left panel: people that are known, and faces that appear several times.
    pub fn people_section(&mut self, ui: &mut Ui) {
        if self.filter.found.is_none() && !matches!(self.ai.crowd.chosen, Some(Chosen::Faces(_, true)) | None)
        {
            // The filter was cleared somewhere else.
            self.ai.crowd.chosen = None;
        }
        let chosen = self.ai.crowd.chosen.clone();
        let (mut choose, mut forget, mut dismiss) = (None, None, None);
        if self.ai.crowd.people.names().next().is_some() {
            list(ui, |ui| {
                for name in self.ai.crowd.people.names() {
                    let count = self.ai.crowd.photos.get(name).map_or(0, Vec::len);
                    let selected = chosen == Some(Chosen::Person(name.clone()));
                    let response = row(ui, selected, name, count);
                    if response.clicked() {
                        choose = Some((!selected).then(|| Chosen::Person(name.clone())));
                    }
                    response.context_menu(|ui| {
                        if ui.button(tr("Forget this person")).clicked() {
                            forget = Some(name.clone());
                            ui.close();
                        }
                    });
                }
            });
        }
        if let Some(Chosen::Person(name)) = &chosen {
            let photos = self.ai.crowd.photos.get(name).into_iter().flatten().copied();
            let photos: Vec<usize> = photos.filter(|p| lacks(&self.records[*p], name)).collect();
            let text = match photos.len() {
                1 => tr!("Add “{name}” as keyword to 1 photo", name),
                n => tr!("Add “{name}” as keyword to {n} photos", name, n),
            };
            if !photos.is_empty() && ui.button(text).clicked() {
                self.add_keywords(&[(name.clone(), photos)]);
            }
        }

        let groups: Vec<Vec<Place>> = self.ai.crowd.unknown.iter().take(MAX_GROUPS).cloned().collect();
        let groups: Vec<_> = groups.into_iter().filter(|g| photos_of(g).len() >= LEAST).collect();
        if !groups.is_empty() {
            ui.weak(tr("Who is this?"));
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
                for group in groups {
                    let selected = chosen == Some(Chosen::Faces(group.clone(), false));
                    let label = tr!("Unknown person in {n} photos", photos_of(&group).len());
                    let response = self.ai.crowd.button(ui, group[0], &label, selected);
                    if dismissing(&response) {
                        dismiss = Some(group);
                    } else if response.clicked() {
                        choose = Some((!selected).then_some(Chosen::Faces(group, false)));
                    }
                }
            });
            if matches!(chosen, Some(Chosen::Faces(_, false))) {
                self.naming_field(ui);
            }
        } else if self.ai.crowd.people.names().next().is_none() {
            let text = match self.ai.finds_faces() {
                true => tr("Looking for faces …"),
                false => tr("Nobody appears several times in these photos"),
            };
            ui.add(egui::Label::new(egui::RichText::new(text).color(theme::TEXT_DIM)).wrap());
        }
        if let Some(chosen) = choose {
            self.choose_people(chosen);
        }
        if let Some(name) = forget {
            let result = self.ai.crowd.people.forget(&name);
            self.people_failed(result);
            self.choose_people(None);
        }
        if let Some(faces) = dismiss {
            self.dismiss_faces(&faces);
        }
    }

    /// They are not people. This is remembered, similar faces stay away as well.
    pub fn dismiss_faces(&mut self, faces: &[Place]) {
        let crowd = &mut self.ai.crowd;
        let prints: Vec<FacePrint> =
            faces.iter().filter_map(|f| Some(crowd.face(*f)?.print.clone())).collect();
        let result = crowd.people.dismiss(&prints.iter().collect::<Vec<_>>());
        self.people_failed(result);
        self.ai.crowd.refresh(false);
        self.choose_people(None);
    }

    /// Shows all faces again that have been removed.
    pub fn restore_faces(&mut self) {
        let result = self.ai.crowd.people.restore();
        self.people_failed(result);
    }

    /// Right side: faces in the selected photo.
    pub fn faces_in_photo(&mut self, ui: &mut Ui, photo: usize) {
        if !self.people_on() {
            return;
        }
        let Some(Some(faces)) = self.ai.crowd.faces.get(photo) else { return };
        let faces: Vec<(usize, Option<String>)> =
            faces.iter().enumerate().filter(|f| !f.1.dismissed).map(|(i, f)| (i, f.who.clone())).collect();
        if faces.is_empty() {
            return;
        }
        let chosen = self.ai.crowd.chosen.clone();
        let naming = matches!(&chosen, Some(Chosen::Faces(all, true)) if all.iter().any(|f| f.0 == photo));
        let (mut choose, mut reject, mut dismiss) = (None, None, None);
        ui.add_space(4.0);
        ui.weak(tr("People"));
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(6.0, 6.0);
            for (i, who) in &faces {
                let place = (photo, *i);
                let selected =
                    naming && matches!(&chosen, Some(Chosen::Faces(all, _)) if all.contains(&place));
                let label = who.clone().unwrap_or_else(|| tr("Unknown, click to name").to_owned());
                let response = self.ai.crowd.button(ui, place, &label, selected);
                // A known face may be somebody else, then only this one is meant.
                let all = || if who.is_some() { vec![place] } else { self.ai.crowd.similar(place) };
                if response.clicked() {
                    choose = Some((!selected).then_some(Chosen::Faces(all(), true)));
                }
                response.context_menu(|ui| {
                    if let Some(name) = who
                        && ui.button(tr!("This is not {name}", name)).clicked()
                    {
                        reject = Some((name.clone(), place));
                        ui.close();
                    }
                    if ui.button(tr("Not a person, remove")).clicked() {
                        dismiss = Some(all());
                        ui.close();
                    }
                });
            }
        });
        if naming {
            self.naming_field(ui);
        }
        if let Some(chosen) = choose {
            self.ai.crowd.name.clear();
            self.ai.crowd.chosen = chosen;
        }
        if let Some((name, place)) = reject
            && let Some(print) = self.ai.crowd.face(place).map(|f| f.print.clone())
        {
            let result = self.ai.crowd.people.reject(&name, &print);
            self.people_failed(result);
        }
        if let Some(faces) = dismiss {
            self.dismiss_faces(&faces);
        }
    }

    fn naming_field(&mut self, ui: &mut Ui) {
        let Some(Chosen::Faces(faces, _)) = self.ai.crowd.chosen.clone() else { return };
        let field = TextEdit::singleline(&mut self.ai.crowd.name)
            .hint_text(tr("Name, Enter saves"))
            .desired_width(f32::INFINITY);
        let response = ui.add(field);
        self.manage.typing |= response.has_focus();
        let mut name = None;
        if response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter)) {
            name = Some(self.ai.crowd.name.clone());
        }
        let typed = self.ai.crowd.name.trim().to_lowercase();
        let known: Vec<String> = self
            .ai
            .crowd
            .people
            .names()
            .filter(|n| typed.is_empty() || n.to_lowercase().contains(&typed))
            .take(6)
            .cloned()
            .collect();
        ui.horizontal_wrapped(|ui| {
            for person in known {
                if ui.small_button(&person).clicked() {
                    name = Some(person);
                }
            }
        });
        if let Some(name) = name.filter(|n| !n.trim().is_empty()) {
            self.name_faces(name.trim(), &faces);
        }
    }

    pub fn name_faces(&mut self, name: &str, faces: &[Place]) {
        let crowd = &mut self.ai.crowd;
        let known: Vec<(FacePrint, Option<String>)> =
            faces.iter().filter_map(|f| crowd.face(*f)).map(|f| (f.print.clone(), f.who.clone())).collect();
        let mut result = Ok(());
        for (print, who) in &known {
            if let Some(who) = who.as_ref().filter(|w| w.to_lowercase() != name.to_lowercase()) {
                result = result.and(crowd.people.reject(who, print));
            }
        }
        let prints: Vec<&FacePrint> = known.iter().map(|k| &k.0).collect();
        result = result.and(crowd.people.name(name, &prints));
        self.people_failed(result);
        self.ai.crowd.refresh(false);
        let left = matches!(self.ai.crowd.chosen, Some(Chosen::Faces(_, false)));
        // Show the person right away, there may be more photos than before.
        let name = self.ai.crowd.people.names().find(|n| n.to_lowercase() == name.to_lowercase()).cloned();
        if left {
            self.choose_people(name.map(Chosen::Person));
        } else {
            self.ai.crowd.chosen = None;
        }
    }

    /// Deletes everything about faces and people.
    pub fn forget_people(&mut self) {
        let result = self.ai.crowd.people.forget_all();
        self.people_failed(result);
        if let Some(Err(e)) = self.ai.store.as_mut().map(rd_ai::Store::remove_faces) {
            self.ai.error = Some(e.to_string());
        }
        self.ai_photos();
    }
}

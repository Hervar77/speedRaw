//! Undo and redo for one photo, and the list of all steps.

use rd_core::EditState;
use rd_i18n::tr;

use crate::develop::tone_map_name;
use crate::widgets::decimal;

/// Nobody remembers more steps, and memory stays small.
const LIMIT: usize = 200;

struct Step {
    edit: EditState,
    /// What was changed, for the list.
    name: String,
}

pub struct History {
    steps: Vec<Step>,
    at: usize,
}

impl History {
    pub fn new(start: EditState) -> Self {
        Self { steps: vec![Step { edit: start, name: tr("Photo opened").to_owned() }], at: 0 }
    }

    /// Remembers a completed step. Identical states do not count. Without a name the step is
    /// described by what changed.
    pub fn push(&mut self, edit: &EditState, name: Option<String>) {
        let now = &self.steps[self.at].edit;
        if now == edit {
            return;
        }
        let name = name.unwrap_or_else(|| describe(now, edit));
        self.steps.truncate(self.at + 1);
        self.steps.push(Step { edit: edit.clone(), name });
        if self.steps.len() > LIMIT {
            self.steps.remove(0);
        }
        self.at = self.steps.len() - 1;
    }

    pub fn can_undo(&self) -> bool {
        self.at > 0
    }

    pub fn can_redo(&self) -> bool {
        self.at + 1 < self.steps.len()
    }

    pub fn undo(&mut self) -> Option<&EditState> {
        self.can_undo().then(|| self.go_to(self.at - 1))?
    }

    pub fn redo(&mut self) -> Option<&EditState> {
        self.go_to(self.at + 1)
    }

    /// Any step. The later ones stay until something is changed.
    pub fn go_to(&mut self, index: usize) -> Option<&EditState> {
        let step = self.steps.get(index)?;
        self.at = index;
        Some(&step.edit)
    }

    /// Position of the current step.
    pub fn at(&self) -> usize {
        self.at
    }

    /// Name and state of every step, the oldest first.
    pub fn steps(&self) -> impl DoubleEndedIterator<Item = (&str, &EditState)> + ExactSizeIterator {
        self.steps.iter().map(|s| (s.name.as_str(), &s.edit))
    }
}

/// "Exposure +0.35", or the group if several values changed.
fn describe(old: &EditState, new: &EditState) -> String {
    let signed = |v: f32, digits: usize| match v {
        0.0 => "0".to_owned(),
        _ => decimal(format!("{v:+.digits$}")),
    };
    let mut light = Vec::new();
    for (name, a, b, digits) in [
        (tr("Exposure"), old.exposure, new.exposure, 2),
        (tr("Contrast"), old.contrast, new.contrast, 0),
        (tr("Highlights"), old.highlights, new.highlights, 0),
        (tr("Shadows"), old.shadows, new.shadows, 0),
        (tr("Whites"), old.whites, new.whites, 0),
        (tr("Blacks"), old.blacks, new.blacks, 0),
    ] {
        if a != b {
            light.push(format!("{name} {}", signed(b, digits)));
        }
    }
    let mut other = Vec::new();
    for (name, a, b) in [
        (tr("Vibrance"), old.vibrance, new.vibrance),
        (tr("Saturation"), old.saturation, new.saturation),
        (tr("Texture"), old.texture, new.texture),
        (tr("Clarity"), old.clarity, new.clarity),
        (tr("Dehaze"), old.dehaze, new.dehaze),
    ] {
        if a != b {
            other.push(format!("{name} {}", signed(b, 0)));
        }
    }
    if old.white_balance != new.white_balance {
        other.push(match (old.white_balance, new.white_balance) {
            (Some(a), Some(b)) if a.kelvin == b.kelvin => format!("{} {}", tr("Tint"), signed(b.tint, 0)),
            (Some(a), Some(b)) if a.tint == b.tint => format!("{} {:.0} K", tr("Temperature"), b.kelvin),
            _ => tr("White balance").to_owned(),
        });
    }
    if old.tone_map != new.tone_map {
        light.push(format!("{} {}", tr("Tone mapping"), tone_map_name(new.tone_map).0));
    }
    for (name, changed) in [
        (tr("Tone curve"), old.curves != new.curves),
        (tr("Color mixer"), old.mixer != new.mixer),
        (tr("Color grading"), old.grading != new.grading),
        (tr("Sharpening"), old.sharpening != new.sharpening),
        (tr("Noise reduction"), old.noise != new.noise),
        (tr("Vignette"), old.vignette != new.vignette),
        (tr("Grain"), old.grain != new.grain),
        (tr("Optics"), old.lens != new.lens),
        (tr("Crop and rotation"), old.crop != new.crop),
        (tr("Masks"), old.masks != new.masks),
        (tr("Repairs"), old.spots != new.spots),
    ] {
        if changed {
            other.push(name.to_owned());
        }
    }
    match (light.len(), other.len()) {
        (1, 0) => light.remove(0),
        (0, 1) => other.remove(0),
        _ if *new == EditState::default() => tr("Reset all").to_owned(),
        (_, 0) => tr("Light").to_owned(),
        _ => tr("Several settings").to_owned(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn undo_redo_and_new_branch() {
        let step = |exposure| EditState { exposure, ..Default::default() };
        let mut history = History::new(step(0.0));
        history.push(&step(0.0), None);
        assert!(!history.can_undo());
        history.push(&step(1.0), None);
        history.push(&step(2.0), None);
        assert_eq!(history.undo(), Some(&step(1.0)));
        assert_eq!(history.redo(), Some(&step(2.0)));
        assert_eq!(history.redo(), None);
        // Going back in the list keeps the later steps, changing something drops them.
        assert_eq!(history.go_to(0), Some(&step(0.0)));
        assert_eq!((history.steps().len(), history.can_undo()), (3, false));
        history.redo();
        history.push(&step(5.0), None);
        assert!(!history.can_redo());
        assert_eq!(history.undo(), Some(&step(1.0)));
        for i in 0..500 {
            history.push(&step(i as f32 / 100.0 + 0.001), None);
        }
        assert_eq!((history.steps().len(), history.at()), (LIMIT, LIMIT - 1));
    }

    #[test]
    fn steps_say_what_changed() {
        let mut history = History::new(EditState::default());
        let mut edit = EditState { exposure: 0.35, ..Default::default() };
        history.push(&edit, None);
        (edit.contrast, edit.shadows) = (10.0, 20.0);
        history.push(&edit, None);
        edit.crop.angle = 2.0;
        history.push(&edit, None);
        (edit.exposure, edit.clarity) = (0.0, 12.0);
        history.push(&edit, None);
        history.push(&EditState::default(), None);
        edit = EditState { dehaze: -7.0, ..Default::default() };
        history.push(&edit, Some("Preset".into()));
        history.push(&EditState::default(), None);
        let names: Vec<&str> = history.steps().map(|s| s.0).collect();
        let light = "Light";
        let expected =
            ["Photo opened", "Exposure +0.35", light, "Crop and rotation", "Several settings", "Reset all"];
        assert_eq!(names[..6], expected);
        assert_eq!(names[6..], ["Preset", "Dehaze 0"]);
    }
}

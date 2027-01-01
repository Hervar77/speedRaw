//! Files of RawTherapee (`IMG_1234.CR3.pp3`) and its relative ART (`.arp`): sections with names and
//! values. White balance, curves and local adjustments are left out.

use std::collections::HashMap;

use rd_core::EditState;

use crate::frame::centered;
use crate::{Flag, Label};

#[derive(Debug, Clone, PartialEq)]
pub struct RawTherapee {
    /// Everything except for crop and orientation.
    edit: EditState,
    /// Left, top, width and height in pixels of the turned and shown picture.
    crop: Option<[f32; 4]>,
    /// Against the clock.
    angle: f32,
    /// The turned picture is enlarged until there are no empty corners.
    fills: bool,
    turns: u8,
    mirrored: [bool; 2],
    pub rating: u8,
    pub flag: Flag,
    pub label: Label,
    pub keywords: Vec<String>,
}

pub fn read(text: &str) -> Option<RawTherapee> {
    let mut values: HashMap<(&str, &str), &str> = HashMap::new();
    let mut section = "";
    for line in text.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if let Some(name) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            section = name;
        } else if let Some((name, value)) = line.split_once('=') {
            values.insert((section, name.trim()), value.trim());
        }
    }
    values.keys().find(|(section, _)| *section == "Version")?;
    let get = |section, name| values.get(&(section, name)).copied();
    let number = |section, name| get(section, name)?.parse::<f32>().ok().filter(|v| v.is_finite());
    let slider = |section, name| number(section, name).unwrap_or(0.0).clamp(-100.0, 100.0);
    let yes = |section, name| get(section, name) == Some("true");
    // Not every section has a switch.
    let on = |section| get(section, "Enabled") != Some("false");

    let mut edit = EditState::default();
    if on("Exposure") {
        edit.exposure = number("Exposure", "Compensation").unwrap_or(0.0).clamp(-5.0, 5.0);
        edit.contrast = slider("Exposure", "Contrast");
        edit.saturation = slider("Exposure", "Saturation");
    }
    if yes("Luminance Curve", "Enabled") {
        edit.contrast = (edit.contrast + slider("Luminance Curve", "Contrast")).clamp(-100.0, 100.0);
        edit.saturation = (edit.saturation + slider("Luminance Curve", "Chromaticity")).clamp(-100.0, 100.0);
    }
    if yes("Shadows & Highlights", "Enabled") {
        // Both only weaken there.
        edit.highlights = 0.0 - slider("Shadows & Highlights", "Highlights");
        edit.shadows = slider("Shadows & Highlights", "Shadows");
    }
    if yes("Vibrance", "Enabled") {
        edit.vibrance = (slider("Vibrance", "Pastels") + slider("Vibrance", "Saturated")) / 2.0;
    }
    // Section of ART.
    if yes("Saturation", "Enabled") {
        edit.saturation = slider("Saturation", "Saturation");
        edit.vibrance = slider("Saturation", "Vibrance");
    }
    if yes("Dehaze", "Enabled") {
        edit.dehaze = slider("Dehaze", "Strength");
    }
    if yes("Black & White", "Enabled") {
        edit.saturation = -100.0;
    }

    let crop = ["X", "Y", "W", "H"].map(|name| number("Crop", name));
    let crop = match crop {
        [Some(x), Some(y), Some(w), Some(h)] if yes("Crop", "Enabled") && w >= 1.0 && h >= 1.0 => {
            Some([x.max(0.0), y.max(0.0), w, h])
        }
        _ => None,
    };
    let coarse = "Coarse Transformation";
    Some(RawTherapee {
        edit,
        crop,
        angle: if on("Rotation") {
            number("Rotation", "Degree").unwrap_or(0.0).clamp(-45.0, 45.0)
        } else {
            0.0
        },
        fills: get("Common Properties for Transformations", "AutoFill") != Some("false"),
        turns: (number(coarse, "Rotate").unwrap_or(0.0) / 90.0).round().rem_euclid(4.0) as u8,
        mirrored: [yes(coarse, "HorizontalFlip"), yes(coarse, "VerticalFlip")],
        rating: number("General", "Rank").unwrap_or(0.0).clamp(0.0, 5.0) as u8,
        keywords: get("IPTC", "Keywords").unwrap_or_default().split(';').map(str::to_owned).collect(),
        label: Label::from_number(number("General", "ColorLabel").unwrap_or(0.0) as i64),
        flag: if yes("General", "InTrash") { Flag::Reject } else { Flag::None },
    })
}

impl RawTherapee {
    pub fn changes_something(&self) -> bool {
        self.crop.is_some()
            || self.angle != 0.0
            || self.turns != 0
            || self.mirrored != [false; 2]
            || self.edit != EditState::default()
    }

    /// See [`crate::Foreign::edit`].
    pub fn edit(&self, size: Option<[u32; 2]>) -> EditState {
        let mut edit = self.edit.clone();
        // Mirrored from top to bottom is the same as mirrored from side to side and half a turn.
        edit.crop.turns = (self.turns + if self.mirrored[1] { 2 } else { 0 }) % 4;
        edit.crop.flip = self.mirrored[0] != self.mirrored[1];
        edit.crop.angle = 0.0 - self.angle;
        let (Some([x, y, w, h]), Some(size)) = (self.crop, size.filter(|s| s[0] > 0 && s[1] > 0)) else {
            return edit;
        };
        let size = size.map(|v| v as f32);
        let size = if self.turns % 2 == 1 { [size[1], size[0]] } else { size };
        let (sin, cos) = self.angle.abs().to_radians().sin_cos();
        let zoom = if self.fills { cos + sin * (size[0] / size[1]).max(size[1] / size[0]) } else { 1.0 };
        let (w, h) = (w.min(size[0] - x).max(1.0), h.min(size[1] - y).max(1.0));
        let offset = [(x + w / 2.0 - size[0] / 2.0) / zoom, (y + h / 2.0 - size[1] / 2.0) / zoom];
        edit.crop.rect = Some(centered(offset, [w / zoom, h / zoom], edit.crop.angle, size));
        edit
    }
}

#[cfg(test)]
mod tests {
    use rd_core::CropRect;

    use super::*;

    /// Compared with pictures RawTherapee 5.13 has developed from these settings.
    #[test]
    fn frames_lie_where_rawtherapee_has_them() {
        let crop = |coarse: &str, size| {
            let text = format!(
                "[Version]\nVersion=353\n\n[Crop]\nEnabled=true\nX=600\nY=300\nW=2400\nH=1600\n\n\
                 [Rotation]\nDegree=4\n\n[Coarse Transformation]\n{coarse}"
            );
            let crop = read(&text).unwrap().edit(Some(size)).crop;
            assert_eq!(crop.angle, -4.0);
            (crop.turns, crop.flip, crop.rect.unwrap())
        };
        let near = |a: CropRect, b: [f32; 4]| {
            let off = [a.cx - b[0], a.cy - b[1], a.width - b[2], a.height - b[3]];
            assert!(off.iter().all(|v| v.abs() < 1e-3), "{a:?}");
        };
        let (turns, flip, rect) = crop("Rotate=0\nHorizontalFlip=false\nVerticalFlip=false", [5472, 3648]);
        assert_eq!((turns, flip), (0, false));
        near(rect, LAND);
        let (turns, flip, rect) = crop("Rotate=90\nHorizontalFlip=true", [3648, 5472]);
        assert_eq!((turns, flip), (1, true));
        near(rect, LAND);
        let (turns, flip, _) = crop("VerticalFlip=true", [5472, 3648]);
        assert_eq!((turns, flip), (2, true));
    }

    const LAND: [f32; 4] = [0.3536, 0.3041, 0.3979, 0.3979];

    #[test]
    fn switched_off_sections_do_not_count() {
        let text = "[Version]\nVersion=353\n[General]\nRank=4\nColorLabel=3\nInTrash=true\n[Exposure]\nCompensation=0.5\nContrast=-20\n\
                    [Vibrance]\nEnabled=false\nPastels=50\n[Shadows & Highlights]\nEnabled=true\nHighlights=30\nShadows=10\n\
                    [Crop]\nEnabled=false\nX=-1\nY=-1\nW=15000\nH=15000\n[IPTC]\nKeywords=Horse;Müller;\n";
        let found = read(text).unwrap();
        assert_eq!((found.rating, found.flag, found.label), (4, Flag::Reject, Label::Green));
        assert_eq!(found.keywords[..2], ["Horse", "Müller"]);
        let wanted = EditState {
            exposure: 0.5,
            contrast: -20.0,
            highlights: -30.0,
            shadows: 10.0,
            ..Default::default()
        };
        assert_eq!(found.edit(Some([300, 200])), wanted);
        // ART has a switch for each section.
        let art = read("[Version]\nVersion=1\n[Exposure]\nEnabled=false\nCompensation=2\n").unwrap();
        assert!(!art.changes_something());
        assert_eq!(read("not a file of RawTherapee"), None);
    }
}

//! Files of DxO PhotoLab next to the photos (`IMG_1234.CR3.dop`). They look like tables of the
//! language Lua. Everything there has a switch of its own, and what is switched off does not count.
//! White balance, film looks, grain, local adjustments and noise reduction are left out.

use rd_core::{CropRect, EditState, Orientation};

use crate::adobe::{difference, shown};

/// Deeper than any real file.
const MAX_DEPTH: usize = 32;

#[derive(Debug, Clone, PartialEq)]
enum Value {
    Text(String),
    Number(f32),
    Switch(bool),
    /// Entries without a name are numbered in Lua, here they have no name.
    Table(Vec<(Option<String>, Value)>),
}

impl Value {
    fn get(&self, name: &str) -> Option<&Self> {
        let Self::Table(entries) = self else { return None };
        // What is set twice counts the way it was set last.
        entries.iter().rev().find(|(n, _)| n.as_deref() == Some(name)).map(|(_, v)| v)
    }

    fn entries(&self) -> impl Iterator<Item = &Self> {
        let entries = if let Self::Table(entries) = self { &entries[..] } else { &[] };
        entries.iter().map(|(_, v)| v)
    }

    fn text(&self) -> Option<&str> {
        if let Self::Text(text) = self { Some(text) } else { None }
    }

    fn number(&self) -> Option<f32> {
        if let Self::Number(number) = self { Some(*number) } else { None }
    }
}

struct Reader<'a>(&'a str);

impl<'a> Reader<'a> {
    fn peek(&mut self) -> Option<char> {
        self.0 = self.0.trim_start();
        self.0.chars().next()
    }

    fn take(&mut self, wanted: char) -> bool {
        let found = self.peek() == Some(wanted);
        if found {
            self.0 = &self.0[wanted.len_utf8()..];
        }
        found
    }

    fn word(&mut self) -> Option<&'a str> {
        self.peek()?;
        let end = self.0.find(|c: char| c.is_whitespace() || "{}=,\"".contains(c)).unwrap_or(self.0.len());
        let (word, rest) = self.0.split_at(end);
        self.0 = rest;
        (!word.is_empty()).then_some(word)
    }

    fn text(&mut self) -> Option<String> {
        let mut out = String::new();
        let mut chars = self.0.char_indices();
        while let Some((i, c)) = chars.next() {
            match c {
                '"' => {
                    self.0 = &self.0[i + 1..];
                    return Some(out);
                }
                '\\' => match chars.next()?.1 {
                    'n' => out.push('\n'),
                    't' => out.push('\t'),
                    c => out.push(c),
                },
                c => out.push(c),
            }
        }
        None
    }

    fn value(&mut self, depth: usize) -> Option<Value> {
        if self.take('"') {
            return self.text().map(Value::Text);
        }
        if self.take('{') {
            return (depth < MAX_DEPTH).then(|| self.table(depth + 1))?;
        }
        Some(match self.word()? {
            "true" => Value::Switch(true),
            "false" => Value::Switch(false),
            word => word.parse().map_or_else(|_| Value::Text(word.to_owned()), Value::Number),
        })
    }

    fn table(&mut self, depth: usize) -> Option<Value> {
        let mut entries = Vec::new();
        loop {
            if self.take('}') {
                return Some(Value::Table(entries));
            }
            if self.take(',') {
                continue;
            }
            let before = self.0;
            let name = self.word().filter(|_| self.take('='));
            if name.is_none() {
                self.0 = before;
            }
            entries.push((name.map(str::to_owned), self.value(depth)?));
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Dxo {
    /// Everything except for crop and orientation.
    edit: EditState,
    /// Left, top, width and height as fractions of the turned picture with its empty corners.
    crop: Option<[f32; 4]>,
    /// Clockwise.
    angle: f32,
    orientation: Option<u16>,
    pub rating: u8,
    pub keywords: Vec<String>,
}

/// `name` is the one of the photo. `None` if the text is something else.
pub fn read(text: &str, name: &str) -> Option<Dxo> {
    let mut reader = Reader(text.trim_start_matches('\u{feff}'));
    if reader.word()? != "Sidecar" || !reader.take('=') {
        return None;
    }
    let file = reader.value(0)?;
    let items = file.get("Source")?.get("Items")?;
    // Further ones are virtual copies.
    let same = |i: &&Value| i.get("Name").and_then(Value::text).is_some_and(|n| n.eq_ignore_ascii_case(name));
    let item = items.entries().find(same).or_else(|| items.entries().next())?;
    let settings = item.get("Settings")?;
    let get = |name: &str| {
        settings.get("Overrides").and_then(|o| o.get(name)).or_else(|| settings.get("Base")?.get(name))
    };
    let on = |name: &str| get(name) == Some(&Value::Switch(true));
    let number = |name: &str| get(name).and_then(Value::number).filter(|v| v.is_finite()).unwrap_or(0.0);
    let slider = |name: &str| number(name).clamp(-100.0, 100.0);

    let mut edit = EditState::default();
    if on("ExposureActive") {
        edit.exposure = number("ExposureBias").clamp(-5.0, 5.0);
    }
    if on("SelectiveTonalControlActive") {
        edit.highlights = slider("LightingV3Highlights");
        edit.shadows = slider("LightingV3Shadows");
        edit.whites = slider("LightingV3WhitePoint");
        edit.blacks = slider("LightingV3BlackPoint");
    }
    if on("ContrastEnhancementActive") {
        edit.contrast = slider("ContrastEnhancementGlobalIntensity");
    }
    if on("ContrastControlGroupActive") && !on("MicroContrastAuto") {
        edit.texture = slider("LightingV2LocalContrastAmount");
    }
    if on("HazeRemovalActive") {
        edit.dehaze = slider("DehazingValue");
    }
    edit.vibrance = slider("VibrancyIntensity");
    if on("HSLActive") {
        let part = |v: &Value, name: &str| {
            v.get(name).and_then(Value::number).filter(|v| v.is_finite()).unwrap_or(0.0).clamp(-100.0, 100.0)
        };
        edit.saturation = get("HSLMaster").map_or(0.0, |v| part(v, "Saturation"));
        let names = ["Red", "Orange", "Yellow", "Green", "Cyan", "Blue", "Purple", "Magenta"];
        for slice in get("HSLHueSlices").into_iter().flat_map(Value::entries) {
            let label = slice.get("Label").and_then(Value::text);
            let Some(i) = names.iter().position(|n| Some(*n) == label) else { continue };
            edit.mixer.saturation[i] = part(slice, "Saturation");
            edit.mixer.luminance[i] = part(slice, "Luminance");
        }
    }
    if on("ToneCurveActive") {
        let curve = |name: &str| {
            let values: Vec<f32> =
                get(name).into_iter().flat_map(Value::entries).filter_map(Value::number).collect();
            let points: Vec<[f32; 2]> =
                values.as_chunks::<2>().0.iter().map(|p| p.map(|v| v.clamp(0.0, 1.0))).collect();
            // A straight line changes nothing.
            if points.iter().all(|[x, y]| x == y) { Vec::new() } else { points }
        };
        edit.curves.master = curve("ToneCurveMasterPoints");
        edit.curves.red = curve("ToneCurveRedPoints");
        edit.curves.green = curve("ToneCurveGreenPoints");
        edit.curves.blue = curve("ToneCurveBluePoints");
    }

    let crop: Vec<f32> =
        get("CropRect").into_iter().flat_map(Value::entries).filter_map(Value::number).collect();
    let crop = <[f32; 4]>::try_from(crop).ok().filter(|c| {
        on("CropActive") && !on("CropAuto") && c.iter().all(|v| v.is_finite()) && c[2] > 0.01 && c[3] > 0.01
    });
    let angle =
        if on("KeystoningHorizonActive") { number("KeystoningHorizon").clamp(-45.0, 45.0) } else { 0.0 };
    // A keyword is a path from the general to the specific term.
    let keyword = |k: &Value| match k {
        Value::Text(text) => Some(text.clone()),
        _ => k.entries().filter_map(Value::text).last().map(str::to_owned),
    };
    Some(Dxo {
        edit,
        crop,
        angle,
        orientation: item.get("Orientation").and_then(Value::number).map(|v| v as u16),
        rating: item.get("Rating").and_then(Value::number).unwrap_or(0.0).clamp(0.0, 5.0) as u8,
        keywords: item.get("Keywords").into_iter().flat_map(Value::entries).filter_map(keyword).collect(),
    })
}

impl Dxo {
    pub fn changes_something(&self) -> bool {
        self.crop.is_some() || self.angle != 0.0 || self.edit != EditState::default()
    }

    /// See [`crate::Foreign::edit`].
    pub fn edit(&self, size: Option<[u32; 2]>, camera: Option<u16>) -> EditState {
        let mut edit = self.edit.clone();
        let camera = Orientation::from_exif(camera.unwrap_or(1));
        let wanted = self.orientation.map_or(camera, Orientation::from_exif);
        (edit.crop.turns, edit.crop.flip) = difference(camera, wanted);
        edit.crop.angle = self.angle;
        let (Some([x, y, w, h]), Some([width, height])) = (self.crop, size.filter(|s| s[0] > 0 && s[1] > 0))
        else {
            return edit;
        };
        let (width, height) = (width as f32, height as f32);
        // The frame lies on the picture as stored, without its orientation.
        let (width, height) = if camera.transpose { (height, width) } else { (width, height) };

        // Size of the turned picture with its empty corners. Its center stays where it is.
        let (sin, cos) = self.angle.to_radians().sin_cos();
        let outer = [width * cos + height * sin.abs(), width * sin.abs() + height * cos];
        let (dx, dy) = ((x + w / 2.0 - 0.5) * outer[0], (y + h / 2.0 - 0.5) * outer[1]);
        let center = [0.5 + (dx * cos + dy * sin) / width, 0.5 + (dy * cos - dx * sin) / height];
        let [cx, cy] = shown(wanted, center.map(|v| v.clamp(0.0, 1.0)));
        let (w, h) = ((w * outer[0] / width).min(1.0), (h * outer[1] / height).min(1.0));
        let (width, height) = if wanted.transpose { (h, w) } else { (w, h) };
        edit.crop.rect = Some(CropRect { cx, cy, width, height });
        edit
    }
}

#[cfg(test)]
mod tests {
    use rd_core::crop_corners;

    use super::*;

    fn file(item: &str, overrides: &str) -> String {
        format!(
            "\u{feff}Sidecar = {{\nDate = \"2026-04-21T20:53:01Z\",\nSource = {{\nItems = {{\n{{\nName = \"a.ARW\",\n{item}\n\
             Settings = {{\nBase = {{\nExposureActive = false,\nExposureBias = 2,\nVibrancyIntensity = 0,\n\
             CropRect = {{\n0,\n0,\n1,\n1,\n}}\n,\nCropAuto = true,\n}}\n,\nOverrides = {{\n{overrides}\n}}\n,\n}}\n,\n}}\n,\n}}\n,\n}}\n,\n}}\n"
        )
    }

    #[test]
    fn only_what_is_switched_on_counts() {
        let none = read(&file("Rating = 3,", ""), "a.ARW").unwrap();
        assert!(!none.changes_something());
        assert_eq!((none.rating, none.keywords.len()), (3, 0));

        let text = file(
            "Rating = 0,\nKeywords = {\n{\n\"Animals\",\n\"Horse \\\"Max\\\"\",\n}\n,\n\"Plain\",\n}\n,",
            "ExposureActive = true,\nSelectiveTonalControlActive = true,\nLightingV3Highlights = -25,\n\
             LightingV3BlackPoint = -300,\nContrastEnhancementGlobalIntensity = 40,\nVibrancyIntensity = 12.5,\n\
             HSLActive = true,\nHSLMaster = {\nHue = 0,\nSaturation = -18,\n}\n,\nHSLHueSlices = {\n{\n\
             Saturation = 24,\nLuminance = -9,\nLabel = \"Cyan\",\n}\n,\n}\n,\nToneCurveActive = true,\n\
             ToneCurveMasterPoints = {\n0,\n0,\n0.25,\n0.5,\n1,\n1,\n}\n,",
        );
        let found = read(&text, "A.arw").unwrap();
        assert_eq!(found.keywords, ["Horse \"Max\"", "Plain"]);
        let mut wanted = EditState {
            exposure: 2.0,
            highlights: -25.0,
            blacks: -100.0,
            vibrance: 12.5,
            saturation: -18.0,
            ..Default::default()
        };
        wanted.mixer.saturation[4] = 24.0;
        wanted.mixer.luminance[4] = -9.0;
        wanted.curves.master = vec![[0.0, 0.0], [0.25, 0.5], [1.0, 1.0]];
        assert_eq!(found.edit(Some([300, 200]), Some(1)), wanted);
    }

    /// Checked with pictures exported from PhotoLab: the frame lies on the turned picture with its
    /// empty corners, before the orientation of the camera is applied.
    #[test]
    fn crops_lie_on_the_turned_picture() {
        let rect = [0.1, 0.2, 0.6, 0.5];
        for (camera, angle) in [(1, 0.0f32), (1, 4.0), (1, -4.0), (6, 0.0), (6, 4.0), (8, -4.0)] {
            let text = file(
                &format!("Orientation = {camera},"),
                &format!(
                    "CropActive = true,\nCropAuto = false,\nCropRect = {{\n{},\n{},\n{},\n{},\n}}\n,\n\
                     KeystoningHorizonActive = true,\nKeystoningHorizon = {angle},",
                    rect[0], rect[1], rect[2], rect[3]
                ),
            );
            let orientation = Orientation::from_exif(camera);
            let size = if orientation.transpose { [4000, 6000] } else { [6000, 4000] };
            let crop = read(&text, "a.ARW").unwrap().edit(Some(size), Some(camera)).crop;
            assert_eq!((crop.angle, crop.turns, crop.flip), (angle, 0, false));
            let size = size.map(|v| v as f32);
            let found = crop_corners(crop.rect.unwrap(), crop.angle, size);

            let (sin, cos) = angle.to_radians().sin_cos();
            let outer = [6000.0 * cos + 4000.0 * sin.abs(), 6000.0 * sin.abs() + 4000.0 * cos];
            for (x, y) in [(rect[0], rect[1]), (rect[0] + rect[2], rect[1] + rect[3])] {
                let (dx, dy) = ((x - 0.5) * outer[0], (y - 0.5) * outer[1]);
                let stored = [0.5 + (dx * cos + dy * sin) / 6000.0, 0.5 + (dy * cos - dx * sin) / 4000.0];
                let [x, y] = shown(orientation, stored);
                let distance = |p: &[f32; 2]| (p[0] - x * size[0]).hypot(p[1] - y * size[1]);
                let nearest = found.iter().map(distance).fold(f32::INFINITY, f32::min);
                assert!(nearest < 1.0, "{camera} {angle}: {nearest}");
            }
        }
    }

    #[test]
    fn damaged_files_are_ignored() {
        let good = file("Rating = 3,", "ExposureActive = true,");
        for end in (0..good.len() - 2).filter(|i| good.is_char_boundary(*i)) {
            let _ = read(&good[..end], "a.ARW");
        }
        assert_eq!(read(&format!("Sidecar = {}", "{".repeat(100_000)), "a.ARW"), None);
        assert_eq!(read("local Sidecar = {}", "a.ARW"), None);
        assert_eq!(read("", "a.ARW"), None);
    }
}

//! Settings of darktable and its relative Ansel in XMP. They are stored as the memory of the program,
//! one block per module. Most modules compute so differently that only exposure, turning and cropping
//! can be taken over.

use std::io::Read;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use flate2::read::ZlibDecoder;
use rd_core::{EditState, Orientation};
use roxmltree::Document;

use crate::frame::{difference, on_turned, show, stored, stored_size};
use crate::xmp::{entries, value};

const DARKTABLE: &str = "http://darktable.sf.net/";
/// Raw photos are brightened by this much there unless something else is chosen. Ours are as well.
const USUAL_EXPOSURE: f32 = 0.7;
/// Modules that turn the light of the scene into a picture. With them the exposure above is usual.
const TONES: [&str; 3] = ["sigmoid", "filmicrgb", "agx"];
/// Larger than any block of a module.
const MAX_BLOCK: u64 = 1 << 20;

#[derive(Debug, Clone, PartialEq)]
pub struct Darktable {
    exposure: f32,
    /// Against the clock.
    angle: f32,
    /// Left, top, right and bottom on the turned picture as stored.
    turned: Option<[f32; 4]>,
    /// The same on the shown picture, what was cut off before does not count.
    crop: Option<[f32; 4]>,
    orientation: Option<Orientation>,
}

fn block(text: &str) -> Option<Vec<u8>> {
    if let Some(packed) = text.strip_prefix("gz") {
        // Two digits tell how well it was compressed.
        let packed = STANDARD.decode(packed.get(2..)?).ok()?;
        let mut out = Vec::new();
        ZlibDecoder::new(&packed[..]).take(MAX_BLOCK).read_to_end(&mut out).ok()?;
        return Some(out);
    }
    let digits: Option<Vec<u8>> = text.chars().map(|c| c.to_digit(16).map(|d| d as u8)).collect();
    Some(digits?.as_chunks::<2>().0.iter().map(|[a, b]| a * 16 + b).collect())
}

fn number(block: &[u8], place: usize) -> Option<f32> {
    let bytes = block.get(place * 4..place * 4 + 4)?;
    Some(f32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]])).filter(|v| v.is_finite())
}

fn four(block: &[u8], place: usize) -> Option<[f32; 4]> {
    let v = [0, 1, 2, 3].map(|i| number(block, place + i).map(|v| v.clamp(0.0, 1.0)));
    let [Some(left), Some(top), Some(right), Some(bottom)] = v else { return None };
    (right - left > 0.01 && bottom - top > 0.01).then_some([left, top, right, bottom])
}

const ALL: [f32; 4] = [0.0, 0.0, 1.0, 1.0];

/// `None` if darktable has not stored anything.
pub fn read(text: &str) -> Option<Darktable> {
    let document = Document::parse(text).ok()?;
    let end = value(&document, DARKTABLE, "history_end").and_then(|v| v.trim().parse::<usize>().ok());
    let history: Vec<_> = entries(&document, DARKTABLE, "history").collect();
    if history.is_empty() {
        return None;
    }
    let attribute = |n: &roxmltree::Node, name| n.attribute((DARKTABLE, name)).map(str::to_owned);
    // The last state of each module counts, further copies of a module usually have a mask.
    let state = |operation: &str| {
        let entry = history.iter().take(end.unwrap_or(usize::MAX)).rev().find(|n| {
            attribute(n, "operation").as_deref() == Some(operation)
                && attribute(n, "multi_priority").is_none_or(|p| p == "0")
        })?;
        let version = attribute(entry, "modversion")?.parse::<u32>().ok()?;
        (attribute(entry, "enabled")? == "1")
            .then(|| Some((version, block(&attribute(entry, "params")?)?)))?
    };

    let mut found = Darktable { exposure: 0.0, angle: 0.0, turned: None, crop: None, orientation: None };
    if let Some((version, data)) = state("exposure")
        && version >= 5
        // Otherwise the program chooses the exposure by itself.
        && data.get(..4) == Some(&[0; 4])
        && let Some(exposure) = number(&data, 2)
    {
        let usual = if TONES.iter().any(|t| state(t).is_some()) { USUAL_EXPOSURE } else { 0.0 };
        let exposure = (exposure - usual).clamp(-5.0, 5.0);
        found.exposure = if exposure.abs() < 0.005 { 0.0 } else { exposure };
    }
    if let Some((version, data)) = state("ashift") {
        found.angle = number(&data, 0).unwrap_or(0.0).clamp(-45.0, 45.0);
        if version >= 4 {
            // Stored as left, right, top and bottom.
            let places = [10, 12, 11, 13].map(|i| number(&data, i).map(f32::to_le_bytes));
            let sorted: Option<Vec<[u8; 4]>> = places.into_iter().collect();
            found.turned = sorted.and_then(|v| four(v.as_flattened(), 0)).filter(|c| *c != ALL);
        }
    }
    if let Some((_, data)) = state("crop") {
        found.crop = four(&data, 0).filter(|c| *c != ALL);
    }
    if let Some((_, data)) = state("flip") {
        let bits = data.get(..4).map(|b| i32::from_le_bytes([b[0], b[1], b[2], b[3]]));
        found.orientation = bits.filter(|b| (0..8).contains(b)).map(|b| Orientation {
            transpose: b & 4 != 0,
            flip_x: b & 2 != 0,
            flip_y: b & 1 != 0,
        });
    }
    Some(found)
}

impl Darktable {
    /// The orientation is only compared with the one of the camera later, this is rare.
    pub fn changes_something(&self) -> bool {
        self.exposure != 0.0 || self.angle != 0.0 || self.turned.is_some() || self.crop.is_some()
    }

    /// See [`crate::Foreign::edit`].
    pub fn edit(&self, size: Option<[u32; 2]>, camera: Option<u16>) -> EditState {
        let mut edit = EditState { exposure: self.exposure, ..EditState::default() };
        let camera = Orientation::from_exif(camera.unwrap_or(1));
        let wanted = self.orientation.unwrap_or(camera);
        (edit.crop.turns, edit.crop.flip) = difference(camera, wanted);
        edit.crop.angle = 0.0 - self.angle;
        let Some(size) = size.filter(|s| s[0] > 0 && s[1] > 0) else { return edit };
        if self.turned.is_none() && self.crop.is_none() {
            return edit;
        }
        let [left, top, right, bottom] = self.turned.unwrap_or(ALL);
        let crop = self.crop.unwrap_or(ALL);
        let (a, b) = (stored(wanted, [crop[0], crop[1]]), stored(wanted, [crop[2], crop[3]]));
        let (x, y) = (a[0].min(b[0]), a[1].min(b[1]));
        let (w, h) = ((a[0] - b[0]).abs(), (a[1] - b[1]).abs());
        let (width, height) = (right - left, bottom - top);
        let rect = [left + x * width, top + y * height, w * width, h * height];
        let rect = on_turned(rect, edit.crop.angle, stored_size(size, camera));
        edit.crop.rect = Some(show(rect, wanted));
        edit
    }
}

#[cfg(test)]
mod tests {
    use rd_core::CropRect;

    use super::*;

    /// Turned by -3 degrees and cut to 0.04, 0.06, 0.93 and 0.9.
    const TURNED: &str = "gz09eJxjYHA4wIACHjgyMDTYMzCccILQDAyMDAwMXNeVbatF8uz7D5XapqWlgcVHwSgYBQxkAwCDxwqc";
    /// Cut to 0.2, 0.1, 0.9 and 0.7.
    const CROP: &str = "cdcc4c3ecdcccc3d6666663f3333333fffffffffffffffff";
    /// Exposure 0.7 as usual, and 1.2.
    const USUAL: &str = "00000000000000003333333f00004842000080c00000000000000000";
    const BRIGHT: &str = "00000000000000009a99993f00004842000080c00000000000000000";

    fn file(end: usize, entries: &[(&str, u32, &str, u8)]) -> String {
        let entries: String = entries
            .iter()
            .map(|(name, version, params, on)| {
                format!(
                    r#"<rdf:li darktable:operation="{name}" darktable:enabled="{on}" darktable:modversion="{version}"
                    darktable:params="{params}" darktable:multi_priority="0"/>"#
                )
            })
            .collect();
        format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
            <rdf:Description xmlns:darktable="{DARKTABLE}" darktable:history_end="{end}"><darktable:history><rdf:Seq>{entries}</rdf:Seq>
            </darktable:history></rdf:Description></rdf:RDF></x:xmpmeta>"#
        )
    }

    #[test]
    fn untouched_photos_offer_nothing() {
        let text = file(3, &[("agx", 7, "00", 1), ("exposure", 7, USUAL, 1), ("flip", 2, "ffffffff", 1)]);
        assert!(!read(&text).unwrap().changes_something());
        assert_eq!(read(crate::xmp::EMPTY), None);
        // Undone steps and switched off modules do not count.
        let steps = [("agx", 7, "00", 1), ("exposure", 7, BRIGHT, 0), ("crop", 3, CROP, 1)];
        assert!(!read(&file(2, &steps)).unwrap().changes_something());
        for broken in ["", "gz", "gz09", "gz09!", "xyz", "0000"] {
            let text =
                file(3, &[("exposure", 7, broken, 1), ("ashift", 5, broken, 1), ("crop", 3, broken, 1)]);
            assert!(!read(&text).unwrap().changes_something(), "{broken}");
        }
    }

    /// Compared with pictures darktable 5.6 has developed from these settings.
    #[test]
    fn frames_lie_where_darktable_has_them() {
        let steps = [
            ("sigmoid", 3, "00", 1),
            ("exposure", 7, USUAL, 1),
            ("exposure", 7, BRIGHT, 1),
            ("ashift", 5, TURNED, 1),
            ("crop", 3, CROP, 1),
        ];
        let found = read(&file(5, &steps)).unwrap();
        for (camera, size, wanted) in [(1, [5472, 3648], LAND), (6, [3648, 5472], UPRIGHT)] {
            let edit = found.edit(Some(size), Some(camera));
            assert!((edit.exposure - 0.5).abs() < 1e-3);
            assert_eq!((edit.crop.angle, edit.crop.turns), (3.0, 0));
            let CropRect { cx, cy, width, height } = edit.crop.rect.unwrap();
            let off = [cx - wanted[0], cy - wanted[1], width - wanted[2], height - wanted[3]];
            assert!(off.iter().all(|v| v.abs() < 1e-3), "{:?}", edit.crop.rect);
        }
        let turned = read(&file(1, &[("flip", 2, "05000000", 1)])).unwrap().edit(Some([30, 20]), Some(1));
        assert_eq!((turned.crop.turns, turned.crop.flip), (1, false));
    }

    const LAND: [f32; 4] = [0.5265, 0.3857, 0.6439, 0.5429];
    const UPRIGHT: [f32; 4] = [0.5583, 0.3903, 0.6334, 0.5519];
}

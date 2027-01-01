//! Settings of Capture One. Sessions keep them in a folder next to the photos, one file per photo:
//! `CaptureOne/Settings1690/IMG_1234.CR3.cos`. Layers, white balance and film curves are left out.

use std::path::{Path, PathBuf};

use rd_core::{CropRect, EditState, Orientation};
use roxmltree::{Document, Node};

use crate::frame::{difference, show};

const FOLDER: &str = "CaptureOne";
const SETTINGS: &str = "Settings";

// Compared with pictures exported from Capture One 16: how strong its sliders are with ours.
const CONTRAST: f32 = 0.3;
const HIGHLIGHTS: f32 = 1.8;
const SHADOWS: f32 = 1.3;
const SATURATION: f32 = 0.6;
/// Stops per step, mostly changes the middle there.
const BRIGHTNESS: f32 = 0.02;
/// Our slider darkens the corners by 2.2 stops at most.
const CORNERS: f32 = 100.0 / 2.2;

#[derive(Debug, Clone, PartialEq)]
pub struct CaptureOne {
    /// Everything except for crop and orientation.
    edit: EditState,
    /// On the picture as stored, without its orientation.
    crop: Option<CropRect>,
    /// Clockwise, with the quarter turns of the camera.
    rotation: Option<f32>,
    pub rating: u8,
    pub keywords: Vec<String>,
}

/// The newest settings of the photo. Every larger version of Capture One uses a folder of its own.
pub fn path(photo: &Path) -> Option<PathBuf> {
    let folder = photo.parent()?.join(FOLDER);
    let mut name = photo.file_name()?.to_owned();
    name.push(".cos");
    let version = |p: &Path| p.file_name()?.to_str()?.strip_prefix(SETTINGS)?.parse::<u32>().ok();
    let folders = std::fs::read_dir(folder).ok()?.flatten().map(|e| e.path());
    let files = folders.filter_map(|p| Some((version(&p)?, p.join(&name)))).filter(|(_, p)| p.is_file());
    files.max_by_key(|(version, _)| *version).map(|(_, path)| path)
}

/// `None` if the text is something else.
pub fn read(text: &str) -> Option<CaptureOne> {
    let document = Document::parse(text).ok()?;
    let root = document.root_element();
    // The first variant, others are copies with settings of their own.
    let variant = root.children().find(|n| n.has_tag_name("VAR"))?;
    let entry = |parent: Node, name: &str| {
        let fits = |n: &Node| n.has_tag_name("E") && n.attribute("K") == Some(name);
        parent.children().find(fits)?.attribute("V").map(str::to_owned)
    };
    // What has been changed comes before the defaults.
    let get = |name: &str| {
        let part = |tag: &str| variant.children().find(|n| n.has_tag_name(tag)).and_then(|n| entry(n, name));
        part("AL").or_else(|| part("DL"))
    };
    let parse = |v: &str| v.trim().parse::<f32>().ok().filter(|v| v.is_finite());
    let number = |name: &str| get(name).and_then(|v| parse(&v)).unwrap_or(0.0);
    let slider = |name: &str| number(name).clamp(-100.0, 100.0);

    let mut edit = EditState {
        exposure: number("Exposure").clamp(-5.0, 5.0),
        contrast: slider("Contrast") * CONTRAST,
        highlights: (slider("HighlightRecoveryEx") * HIGHLIGHTS).clamp(-100.0, 100.0),
        shadows: (slider("ShadowRecovery") * SHADOWS).clamp(-100.0, 100.0),
        whites: slider("WhiteRecovery"),
        blacks: slider("BlackRecovery"),
        clarity: slider("Clarity"),
        dehaze: slider("DehazeAmount"),
        saturation: slider("Saturation") * SATURATION,
        ..EditState::default()
    };
    edit.exposure += slider("Brightness") * BRIGHTNESS;
    let points = |name: &str| {
        let text = get(name).unwrap_or_default();
        let point = |p: &str| {
            let (x, y) = p.split_once(',')?;
            Some([parse(x)?.clamp(0.0, 1.0), parse(y)?.clamp(0.0, 1.0)])
        };
        let points: Vec<[f32; 2]> = text.split(';').filter_map(point).collect();
        // A straight line changes nothing.
        if points.iter().all(|[x, y]| x == y) { Vec::new() } else { points }
    };
    edit.curves.master = points("GradationCurve");
    edit.curves.red = points("GradationCurveRed");
    edit.curves.green = points("GradationCurveGreen");
    edit.curves.blue = points("GradationCurveBlue");
    // Stops in the corners.
    let corners = get("Vignetting").and_then(|v| parse(v.split('|').next()?)).unwrap_or(0.0);
    edit.vignette.amount = (corners * CORNERS).clamp(-100.0, 100.0);

    let size = ["Width", "Height"].map(|name| entry(root, name).and_then(|v| parse(&v)).filter(|v| *v > 0.0));
    let crop: Vec<f32> = get("Crop").unwrap_or_default().split(';').filter_map(parse).collect();
    let crop = match (size, <[f32; 4]>::try_from(crop)) {
        ([Some(width), Some(height)], Ok([cx, cy, w, h])) => Some((cx, cy, w, h, width, height)),
        _ => None,
    };
    let rotation = get("Rotation").and_then(|v| parse(&v));
    // Width and height are those of the shown picture.
    let upright = rotation.is_some_and(|r| (r / 90.0).round().rem_euclid(2.0) == 1.0);
    let crop = crop.map(|(cx, cy, w, h, width, height)| {
        let (w, h) = if upright { (h, w) } else { (w, h) };
        CropRect { cx: cx / width, cy: cy / height, width: w / width, height: h / height }
    });
    let keyword = |k: &str| k.split('|').next().unwrap_or_default().to_owned();
    Some(CaptureOne {
        edit,
        crop: crop.filter(|c| c.width > 0.01 && c.height > 0.01 && (c.width < 0.999 || c.height < 0.999)),
        rotation,
        rating: number("Basic_Rating").clamp(0.0, 5.0) as u8,
        keywords: get("Content_Keywords").unwrap_or_default().split([',', ';']).map(keyword).collect(),
    })
}

impl CaptureOne {
    /// Turning by exact quarters comes from the camera almost always and is only looked at later.
    pub fn changes_something(&self) -> bool {
        self.crop.is_some()
            || self.rotation.is_some_and(|r| r.rem_euclid(90.0) != 0.0)
            || self.edit != EditState::default()
    }

    /// See [`crate::Foreign::edit`].
    pub fn edit(&self, camera: Option<u16>) -> EditState {
        let mut edit = self.edit.clone();
        let camera = Orientation::from_exif(camera.unwrap_or(1));
        let quarters = self.rotation.map(|r| (r / 90.0).round());
        let wanted = match quarters.map(|q| q.rem_euclid(4.0) as u8) {
            Some(1) => Orientation::from_exif(6),
            Some(2) => Orientation::from_exif(3),
            Some(3) => Orientation::from_exif(8),
            Some(_) => Orientation::from_exif(1),
            None => camera,
        };
        (edit.crop.turns, edit.crop.flip) = difference(camera, wanted);
        edit.crop.angle = self.rotation.zip(quarters).map_or(0.0, |(r, q)| r - q * 90.0);
        edit.crop.rect = self.crop.map(|c| {
            let c = show(c, wanted);
            CropRect { width: c.width.min(1.0), height: c.height.min(1.0), ..c }
        });
        edit
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn file(defaults: &str, changes: &str) -> String {
        let entries = |text: &str| -> String {
            let pairs = text.split_whitespace().filter_map(|p| p.split_once('='));
            pairs.map(|(k, v)| format!("<E K=\"{k}\" V=\"{v}\" />")).collect()
        };
        format!(
            "<?xml version=\"1.0\"?><IMG>{}<VAR Engine=\"1300\"><DL>{}</DL><AL>{}</AL></VAR><VAR><AL>{}</AL></VAR></IMG>",
            entries("Width=7008 Height=4672"),
            entries(defaults),
            entries(changes),
            entries("Exposure=4 Basic_Rating=1")
        )
    }

    #[test]
    fn changes_come_before_defaults() {
        let found = read(&file(
            "Exposure=0 Contrast=0 Basic_Rating=0 GradationCurve=0,0;1,1 Rotation=0",
            "Exposure=0.5 Brightness=10 HighlightRecoveryEx=-90 Basic_Rating=3 Content_Keywords=Instagram||0 Vignetting=-1.1|1|0|1",
        ))
        .unwrap();
        assert_eq!((found.rating, found.keywords.as_slice()), (3, &["Instagram".to_owned()][..]));
        let edit = found.edit(Some(1));
        assert!((edit.exposure - 0.7).abs() < 1e-3 && (edit.vignette.amount + 50.0).abs() < 1e-3);
        assert_eq!((edit.highlights, edit.curves.master.len(), edit.crop.rect), (-100.0, 0, None));

        let untouched =
            file("Exposure=0 Contrast=0 Rotation=270 Vignetting=0|1|0|1 Crop=3504;2336;4672;7008", "");
        assert!(!read(&untouched).unwrap().changes_something());
        assert_eq!(read("<IMG></IMG>"), None);
        assert_eq!(read("broken"), None);
    }

    /// Compared with pictures exported from Capture One 16: the center stays where it is on the
    /// picture as stored, and the rotation contains that of the camera.
    #[test]
    fn frames_lie_where_capture_one_has_them() {
        let crop = |changes: &str, camera| read(&file("", changes)).unwrap().edit(Some(camera)).crop;
        let near = |c: CropRect, w: [f32; 4]| {
            let off = [c.cx - w[0], c.cy - w[1], c.width - w[2], c.height - w[3]];
            assert!(off.iter().all(|v| v.abs() < 1e-3), "{c:?}");
        };
        let turned = crop("Crop=3504;1168;3504;2336 Rotation=2.5", 1);
        assert_eq!((turned.angle, turned.turns), (2.5, 0));
        near(turned.rect.unwrap(), [0.5, 0.25, 0.5, 0.5]);
        // Upright: left on the stored picture is at the bottom.
        let upright = crop("Crop=1752;2336;2336;3504 Rotation=266.5", 8);
        assert_eq!((upright.angle, upright.turns), (-3.5, 0));
        near(upright.rect.unwrap(), [0.5, 0.75, 0.5, 0.5]);
        // Upside down, although the camera did not notice.
        let over = crop("Crop=1752;1168;3504;2336 Rotation=180", 1);
        assert_eq!((over.angle, over.turns), (0.0, 2));
        near(over.rect.unwrap(), [0.75, 0.75, 0.5, 0.5]);
    }

    #[test]
    fn the_newest_version_counts() {
        let dir = tempfile::tempdir().unwrap();
        let photo = dir.path().join("a.ARW");
        assert_eq!(path(&photo), None);
        for version in ["Settings900", "Settings1690", "Settings1670", "Other"] {
            let folder = dir.path().join("CaptureOne").join(version);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("a.ARW.cos"), "").unwrap();
        }
        assert!(path(&photo).unwrap().ends_with("Settings1690/a.ARW.cos"));
    }
}

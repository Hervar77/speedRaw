//! Develop settings of Adobe programs as they are stored in XMP. Both compute differently, so the
//! picture only becomes similar. Masks, retouching and camera profiles are left out.

use rd_core::{CropRect, EditState, KELVIN_RANGE, Orientation, TINT_RANGE, WhiteBalance};
use roxmltree::Document;

use crate::frame::{difference, shown};
use crate::lua::Value;
use crate::xmp::{items, value};

const CRS: &str = "http://ns.adobe.com/camera-raw-settings/1.0/";
const TIFF: &str = "http://ns.adobe.com/tiff/1.0/";

const WEAK: f32 = 0.3;

/// In the order of [`rd_core::Mixer`].
const COLORS: [&str; 8] = ["Red", "Orange", "Yellow", "Green", "Aqua", "Blue", "Purple", "Magenta"];

/// Corners of the frame as fractions of the picture as stored, without its orientation.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Crop {
    left: f32,
    top: f32,
    right: f32,
    bottom: f32,
    angle: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Adobe {
    /// Everything except for the crop.
    edit: EditState,
    crop: Option<Crop>,
    /// EXIF number.
    orientation: Option<u16>,
}

/// `None` if there are no settings, or if the picture already contains them.
pub fn read(text: &str) -> Option<Adobe> {
    let document = Document::parse(text).ok()?;
    let text = |name: &str| value(&document, CRS, name).map(str::trim);
    let yes = |name: &str| text(name).is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1");
    let any = ["Version", "ProcessVersion", "HasSettings", "Exposure2012", "Exposure"];
    if yes("AlreadyApplied") || any.iter().all(|name| text(name).is_none()) {
        return None;
    }
    // Numbers look like "+0.35".
    let number = |name: &str, low: f32, high: f32| {
        text(name)?.parse::<f32>().ok().filter(|v| v.is_finite()).map(|v| v.clamp(low, high))
    };
    let slider = |name: &str| number(name, -100.0, 100.0).unwrap_or(0.0);
    let percent = |name: &str| number(name, 0.0, 100.0);

    let mut edit = EditState::default();
    if text("WhiteBalance") != Some("As Shot")
        && let Some(kelvin) = number("Temperature", *KELVIN_RANGE.start(), *KELVIN_RANGE.end())
    {
        edit.white_balance = Some(WhiteBalance {
            kelvin,
            tint: number("Tint", *TINT_RANGE.start(), *TINT_RANGE.end()).unwrap_or(0.0),
        });
    }
    edit.exposure = number("Exposure2012", -5.0, 5.0).or(number("Exposure", -5.0, 5.0)).unwrap_or(0.0);
    edit.contrast = slider("Contrast2012");
    edit.highlights = slider("Highlights2012");
    // Compared with pictures exported from Lightroom: these two do much less there.
    let shadows = slider("Shadows2012");
    edit.shadows = if shadows < 0.0 { shadows * WEAK } else { shadows };
    edit.whites = slider("Whites2012") * WEAK;
    edit.blacks = slider("Blacks2012");
    edit.texture = slider("Texture");
    edit.clarity = slider("Clarity2012");
    edit.dehaze = slider("Dehaze");
    edit.vibrance = slider("Vibrance");
    edit.saturation = slider("Saturation");

    let curve = |name: &str| {
        let points = items(&document, CRS, name).filter_map(|p| {
            let (x, y) = p.split_once(',')?;
            let part = |v: &str| v.trim().parse::<f32>().ok().map(|v| (v / 255.0).clamp(0.0, 1.0));
            Some([part(x)?, part(y)?])
        });
        let points: Vec<[f32; 2]> = points.collect();
        // A straight line changes nothing.
        if points.iter().all(|[x, y]| x == y) { Vec::new() } else { points }
    };
    edit.curves.master = curve("ToneCurvePV2012");
    edit.curves.red = curve("ToneCurvePV2012Red");
    edit.curves.green = curve("ToneCurvePV2012Green");
    edit.curves.blue = curve("ToneCurvePV2012Blue");

    let gray = yes("ConvertToGrayscale");
    for (i, color) in COLORS.iter().enumerate() {
        if gray {
            edit.mixer.luminance[i] = slider(&format!("GrayMixer{color}"));
        } else {
            edit.mixer.hue[i] = slider(&format!("HueAdjustment{color}"));
            edit.mixer.saturation[i] = slider(&format!("SaturationAdjustment{color}"));
            edit.mixer.luminance[i] = slider(&format!("LuminanceAdjustment{color}"));
        }
    }
    if gray {
        edit.saturation = -100.0;
    }

    let hue = |name: &str| number(name, 0.0, 360.0).unwrap_or(0.0);
    let grading = &mut edit.grading;
    for (range, color, luminance) in [
        (&mut grading.shadows, "SplitToningShadow", "ColorGradeShadowLum"),
        (&mut grading.highlights, "SplitToningHighlight", "ColorGradeHighlightLum"),
    ] {
        range.hue = hue(&format!("{color}Hue"));
        range.saturation = percent(&format!("{color}Saturation")).unwrap_or(0.0);
        range.luminance = slider(luminance);
    }
    for (range, name) in [(&mut grading.midtones, "Midtone"), (&mut grading.global, "Global")] {
        range.hue = hue(&format!("ColorGrade{name}Hue"));
        range.saturation = percent(&format!("ColorGrade{name}Sat")).unwrap_or(0.0);
        range.luminance = slider(&format!("ColorGrade{name}Lum"));
    }
    let ranges = [grading.shadows, grading.midtones, grading.highlights, grading.global];
    if ranges.iter().all(|r| r.saturation == 0.0 && r.luminance == 0.0) {
        // Hue and balance alone change nothing.
        *grading = Default::default();
    } else {
        grading.balance = slider("SplitToningBalance");
        // What it was before there was a slider for it.
        grading.blending = percent("ColorGradeBlending").unwrap_or(100.0);
    }

    // The defaults for raw photos are the same as ours, those stay automatic.
    edit.sharpening.amount = number("Sharpness", 0.0, 150.0).filter(|v| *v != 40.0);
    edit.noise.color = percent("ColorNoiseReduction").filter(|v| *v != 25.0);
    if let Some(radius) = number("SharpenRadius", 0.5, 3.0) {
        edit.sharpening.radius = radius;
    }
    edit.sharpening.masking = percent("SharpenEdgeMasking").unwrap_or(0.0);
    edit.noise.luminance = percent("LuminanceSmoothing").unwrap_or(0.0);
    if edit.noise.luminance > 0.0 {
        edit.noise.detail = percent("LuminanceNoiseReductionDetail").unwrap_or(50.0);
    }
    edit.vignette.amount = slider("PostCropVignetteAmount");
    if edit.vignette.amount != 0.0 {
        edit.vignette.midpoint = percent("PostCropVignetteMidpoint").unwrap_or(50.0);
        edit.vignette.feather = percent("PostCropVignetteFeather").unwrap_or(50.0);
    }
    edit.grain.amount = percent("GrainAmount").unwrap_or(0.0);
    if edit.grain.amount > 0.0 {
        edit.grain.size = percent("GrainSize").unwrap_or(25.0);
    }
    // Without a profile there it stays automatic here, which looks better than distorted lines.
    if yes("LensProfileEnable") {
        edit.lens.enabled = Some(true);
    }
    if yes("AutoLateralCA") {
        edit.lens.fringes = Some(true);
    }
    edit.lens.defringe = number("DefringePurpleAmount", 0.0, 20.0).unwrap_or(0.0) * 5.0;

    let corner = |name: &str| number(name, 0.0, 1.0);
    let crop = (|| {
        Some(Crop {
            left: corner("CropLeft")?,
            top: corner("CropTop")?,
            right: corner("CropRight")?,
            bottom: corner("CropBottom")?,
            angle: number("CropAngle", -45.0, 45.0).unwrap_or(0.0),
        })
    })();
    let all = Crop { left: 0.0, top: 0.0, right: 1.0, bottom: 1.0, angle: 0.0 };
    let orientation = value(&document, TIFF, "Orientation").and_then(|v| v.trim().parse().ok());
    Some(Adobe { edit, crop: crop.filter(|c| yes("HasCrop") && *c != all), orientation })
}

impl Adobe {
    /// Many photos only contain the defaults.
    pub fn changes_something(&self) -> bool {
        self.crop.is_some() || self.edit != EditState::default()
    }

    /// `size` is the one of the photo as the camera wants it to be shown, `camera` its orientation in
    /// the file.
    pub fn edit(&self, size: Option<[u32; 2]>, camera: Option<u16>) -> EditState {
        let mut edit = self.edit.clone();
        let camera = Orientation::from_exif(camera.unwrap_or(1));
        let wanted = self.orientation.map_or(camera, Orientation::from_exif);
        (edit.crop.turns, edit.crop.flip) = difference(camera, wanted);
        let (Some(crop), Some([width, height])) = (self.crop, size.filter(|s| s[0] > 0 && s[1] > 0)) else {
            return edit;
        };
        let (width, height) = (width as f32, height as f32);
        let (width, height) = if camera.transpose { (height, width) } else { (width, height) };

        // The corners lie on the picture, the frame between them is turned.
        let (x, y) = ((crop.right - crop.left) * width, (crop.bottom - crop.top) * height);
        let (sin, cos) = crop.angle.to_radians().sin_cos();
        let (w, h) = ((x * cos + y * sin) / width, (y * cos - x * sin) / height);
        if w < 0.01 || h < 0.01 {
            return edit;
        }
        let [cx, cy] = shown(wanted, [(crop.left + crop.right) / 2.0, (crop.top + crop.bottom) / 2.0]);
        let (w, h) = if wanted.transpose { (h, w) } else { (w, h) };
        let mirrored = wanted.transpose ^ wanted.flip_x ^ wanted.flip_y;
        edit.crop.angle = if mirrored { crop.angle } else { 0.0 - crop.angle };
        edit.crop.rect = Some(CropRect { cx, cy, width: w.min(1.0), height: h.min(1.0) });
        edit
    }
}

/// Scalar settings [`read`] uses, except for those of single colors.
const NAMES: [&str; 54] = [
    "Version",
    "ProcessVersion",
    "AlreadyApplied",
    "WhiteBalance",
    "Temperature",
    "Tint",
    "Exposure2012",
    "Exposure",
    "Contrast2012",
    "Highlights2012",
    "Shadows2012",
    "Whites2012",
    "Blacks2012",
    "Texture",
    "Clarity2012",
    "Dehaze",
    "Vibrance",
    "Saturation",
    "ConvertToGrayscale",
    "SplitToningShadowHue",
    "SplitToningShadowSaturation",
    "SplitToningHighlightHue",
    "SplitToningHighlightSaturation",
    "SplitToningBalance",
    "ColorGradeShadowLum",
    "ColorGradeHighlightLum",
    "ColorGradeMidtoneHue",
    "ColorGradeMidtoneSat",
    "ColorGradeMidtoneLum",
    "ColorGradeGlobalHue",
    "ColorGradeGlobalSat",
    "ColorGradeGlobalLum",
    "ColorGradeBlending",
    "Sharpness",
    "SharpenRadius",
    "SharpenEdgeMasking",
    "ColorNoiseReduction",
    "LuminanceSmoothing",
    "LuminanceNoiseReductionDetail",
    "PostCropVignetteAmount",
    "PostCropVignetteMidpoint",
    "PostCropVignetteFeather",
    "GrainAmount",
    "GrainSize",
    "LensProfileEnable",
    "AutoLateralCA",
    "DefringePurpleAmount",
    "CropLeft",
    "CropTop",
    "CropRight",
    "CropBottom",
    "CropAngle",
    "HasCrop",
    "CameraProfile",
];
const COLOR_NAMES: [&str; 4] = ["HueAdjustment", "SaturationAdjustment", "LuminanceAdjustment", "GrayMixer"];
const CURVES: [&str; 4] =
    ["ToneCurvePV2012", "ToneCurvePV2012Red", "ToneCurvePV2012Green", "ToneCurvePV2012Blue"];

/// Settings as they are in the catalog of Lightroom become part of an XMP text, as if the user had let
/// Lightroom save them there. `None` if one of both is something else.
pub fn add_from_catalog(xmp: &str, settings: &str, orientation: Option<u16>) -> Option<String> {
    let table = crate::lua::assigned(settings, "s")?;
    let colors = COLOR_NAMES.iter().flat_map(|name| COLORS.iter().map(move |color| format!("{name}{color}")));
    let mut values = Vec::new();
    for name in NAMES.iter().map(|n| n.to_string()).chain(colors) {
        let text = match table.get(&name) {
            Some(Value::Text(text)) => text.clone(),
            Some(Value::Number(number)) => number.to_string(),
            Some(Value::Switch(on)) => if *on { "True" } else { "False" }.to_owned(),
            _ => continue,
        };
        values.push((CRS, "crs", name, text));
    }
    // A crop is there if any of these is, the catalog leaves out edges that were not moved.
    let crop =
        [("CropLeft", "0"), ("CropTop", "0"), ("CropRight", "1"), ("CropBottom", "1"), ("CropAngle", "0")];
    if crop.iter().any(|(name, _)| table.get(name).is_some()) {
        for (name, usual) in crop.into_iter().chain([("HasCrop", "True")]) {
            if table.get(name).is_none() {
                values.push((CRS, "crs", name.to_owned(), usual.to_owned()));
            }
        }
    }
    if let Some(orientation) = orientation {
        values.push((TIFF, "tiff", "Orientation".to_owned(), orientation.to_string()));
    }
    let lists = CURVES.iter().filter_map(|name| {
        let numbers: Vec<f32> = table.get(name)?.entries().filter_map(Value::number).collect();
        let points = numbers.as_chunks::<2>().0.iter().map(|[x, y]| format!("{x}, {y}")).collect();
        Some((CRS, "crs", name.to_string(), points))
    });
    crate::xmp::insert(xmp, &values, &lists.collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use rd_core::crop_corners;

    use super::*;

    fn settings(attributes: &str) -> String {
        format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
            <rdf:Description rdf:about="" xmlns:crs="{CRS}" xmlns:tiff="{TIFF}" crs:Version="15.4" {attributes}>
            <crs:ToneCurvePV2012><rdf:Seq><rdf:li>0, 0</rdf:li><rdf:li>51, 102</rdf:li><rdf:li>255, 255</rdf:li></rdf:Seq></crs:ToneCurvePV2012>
            <crs:ToneCurvePV2012Red><rdf:Seq><rdf:li>0, 0</rdf:li><rdf:li>255, 255</rdf:li></rdf:Seq></crs:ToneCurvePV2012Red>
            </rdf:Description></rdf:RDF></x:xmpmeta>"#
        )
    }

    fn edit(attributes: &str) -> EditState {
        read(&settings(attributes)).unwrap().edit(None, None)
    }

    #[test]
    fn sliders_are_translated() {
        let found = edit(
            r#"crs:WhiteBalance="Custom" crs:Temperature="5300" crs:Tint="+12" crs:Exposure2012="+0.35"
            crs:Contrast2012="-10" crs:Highlights2012="-250" crs:Sharpness="40" crs:ColorNoiseReduction="25"
            crs:HueAdjustmentAqua="+7" crs:SplitToningBalance="+20" crs:SplitToningShadowHue="220"
            crs:GrainAmount="30" crs:GrainSize="60" crs:Vibrance="nan""#,
        );
        let mut wanted = EditState {
            white_balance: Some(WhiteBalance { kelvin: 5300.0, tint: 12.0 }),
            exposure: 0.35,
            contrast: -10.0,
            highlights: -100.0,
            ..Default::default()
        };
        wanted.curves.master = vec![[0.0, 0.0], [0.2, 0.4], [1.0, 1.0]];
        wanted.mixer.hue[4] = 7.0;
        wanted.grain.amount = 30.0;
        wanted.grain.size = 60.0;
        assert_eq!(found, wanted);

        assert_eq!(edit(r#"crs:WhiteBalance="As Shot" crs:Temperature="5300""#).white_balance, None);
        let gray = edit(r#"crs:ConvertToGrayscale="True" crs:GrayMixerRed="-20" crs:HueAdjustmentRed="50""#);
        assert_eq!((gray.saturation, gray.mixer.luminance[0], gray.mixer.hue[0]), (-100.0, -20.0, 0.0));
        let toned = edit(r#"crs:SplitToningShadowHue="220" crs:SplitToningShadowSaturation="15""#);
        assert_eq!((toned.grading.shadows.hue, toned.grading.blending), (220.0, 100.0));
    }

    #[test]
    fn exported_pictures_have_no_settings() {
        assert_eq!(read(&settings(r#"crs:AlreadyApplied="True" crs:Exposure2012="+1""#)), None);
        assert_eq!(read(crate::xmp::EMPTY), None);
        assert_eq!(read("<broken"), None);
    }

    /// The frame has to lie in the same place of the stored picture, however it is shown.
    #[test]
    fn crops_stay_where_they_are() {
        let (stored, corners) = ([6000.0, 4000.0], [[0.2, 0.1], [0.7, 0.8]]);
        for camera in 1..=8u16 {
            for wanted in 1..=8u16 {
                for angle in [0.0f32, 6.5, -6.5] {
                    let adobe = read(&settings(&format!(
                        r#"crs:HasCrop="True" crs:CropLeft="0.2" crs:CropTop="0.1" crs:CropRight="0.7"
                        crs:CropBottom="0.8" crs:CropAngle="{angle}" tiff:Orientation="{wanted}""#
                    )));
                    let size =
                        if Orientation::from_exif(camera).transpose { [4000, 6000] } else { [6000, 4000] };
                    let crop = adobe.unwrap().edit(Some(size), Some(camera)).crop;
                    let wanted = Orientation::from_exif(wanted);
                    let size = if wanted.transpose { [4000.0, 6000.0] } else { stored };
                    let found = crop_corners(crop.rect.unwrap(), crop.angle, size);
                    for corner in corners {
                        let [x, y] = shown(wanted, corner);
                        let distance = |p: &[f32; 2]| (p[0] - x * size[0]).hypot(p[1] - y * size[1]);
                        let nearest = found.iter().map(distance).fold(f32::INFINITY, f32::min);
                        assert!(nearest < 1.0, "{camera} {wanted:?} {angle}: {nearest}");
                    }
                }
            }
        }
    }

    #[test]
    fn turning_in_the_other_program_counts() {
        let turned = |camera| {
            let adobe = read(&settings(r#"tiff:Orientation="6""#)).unwrap();
            let crop = adobe.edit(Some([100, 50]), Some(camera)).crop;
            (crop.turns, crop.flip, crop.rect)
        };
        assert_eq!(turned(1), (1, false, None));
        assert_eq!(turned(6), (0, false, None));
        assert_eq!(turned(8), (2, false, None));
    }
}

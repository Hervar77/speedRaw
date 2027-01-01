//! Color spaces a picture can be written in, the profiles that describe them, and how a print looks.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use moxcms::{
    ColorProfile, DataColorSpace, Layout, LocalizableString, ProfileClass, ProfileText, RenderingIntent,
    TransformExecutor, TransformOptions, Xyzd,
};
use rayon::prelude::*;
use rd_core::{EditState, Lut, Mat3, REC2020_TO_SRGB, mat_inverse, mat_mul, mat_vec};
use rd_i18n::tr;
use rd_pipeline::Prepared;

use crate::ExportError;

type Transform<T> = Arc<dyn TransformExecutor<T> + Send + Sync>;
type Rgb = [f32; 3];

/// Steps per axis of the table for a print.
const PROOF_SIZE: usize = 49;
/// Differences in Lab up to this are not marked. Profiles are not more exact than about half of it.
const TOLERANCE: f32 = 5.0;

/// Rounding of Adobe RGB (1998) as it is written in its specification.
const ADOBE_GAMMA: f32 = 563.0 / 256.0;
const PROPHOTO_GAMMA: f32 = 1.8;

#[derive(Debug, Clone, Default, PartialEq)]
pub enum Color {
    /// The only one that looks right everywhere.
    #[default]
    Srgb,
    DisplayP3,
    AdobeRgb,
    /// Needs 16 bits, otherwise soft gradients get steps.
    ProPhoto,
    Own(Arc<OwnProfile>, Intent),
}

/// What happens to colors a print cannot show.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Intent {
    /// They become the closest ones, all others stay as they are.
    #[default]
    Relative,
    /// All colors move closer together, so that the differences between them remain.
    Perceptual,
}

impl Intent {
    fn of_profile(self) -> RenderingIntent {
        match self {
            Self::Relative => RenderingIntent::RelativeColorimetric,
            Self::Perceptual => RenderingIntent::Perceptual,
        }
    }
}

/// An ICC profile from a file.
#[derive(Debug, PartialEq)]
pub struct OwnProfile {
    pub path: PathBuf,
    pub name: String,
    /// Pictures can be written with it. Profiles for printing inks are only for looking.
    pub for_export: bool,
    /// It describes a printer with its paper.
    pub print: bool,
    /// It makes a difference which [`Intent`] is chosen.
    pub has_intents: bool,
    data: Vec<u8>,
}

impl OwnProfile {
    /// Only profiles that photos can be converted to.
    pub fn load(path: &Path) -> Result<Self, String> {
        let data = std::fs::read(path).map_err(|e| e.to_string())?;
        let unusable = || tr("This is not a usable color profile").to_owned();
        let profile = ColorProfile::new_from_slice(&data).map_err(|_| unusable())?;
        if !matches!(profile.color_space, DataColorSpace::Rgb | DataColorSpace::Cmyk) {
            return Err(unusable());
        }
        Target::new(&profile, Intent::Relative).ok_or_else(unusable)?;
        Ok(Self {
            path: path.to_owned(),
            name: name(&profile, path),
            for_export: profile.color_space == DataColorSpace::Rgb,
            print: profile.profile_class == ProfileClass::OutputDevice,
            has_intents: profile.lut_b_to_a_perceptual.is_some(),
            data,
        })
    }

    /// The same for writing pictures.
    pub fn for_export(path: &Path) -> Result<Self, String> {
        let profile = Self::load(path)?;
        if !profile.for_export {
            return Err(tr("Only color profiles for RGB are possible, not for CMYK or gray").into());
        }
        Ok(profile)
    }
}

/// How the profile calls itself, otherwise its file.
fn name(profile: &ColorProfile, path: &Path) -> String {
    let text = match &profile.description {
        Some(ProfileText::PlainString(text)) => text.clone(),
        Some(ProfileText::Localizable(all)) => all.first().map(|t| t.value.clone()).unwrap_or_default(),
        Some(ProfileText::Description(text)) => text.ascii_string.clone(),
        None => String::new(),
    };
    let text = text.trim_matches(|c: char| c.is_whitespace() || c == '\0');
    match text {
        "" => path.file_stem().unwrap_or_default().to_string_lossy().into_owned(),
        text => text.to_owned(),
    }
}

/// Profiles of printers and papers that are installed on this computer, by name.
pub fn installed_print_profiles() -> Vec<(String, PathBuf)> {
    let mut folders: Vec<PathBuf> = Vec::new();
    let home = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }).map(PathBuf::from);
    if cfg!(windows) {
        let system = std::env::var_os("SystemRoot").map_or_else(|| "C:\\Windows".into(), PathBuf::from);
        folders.push(system.join("System32/spool/drivers/color"));
    } else if cfg!(target_os = "macos") {
        folders.extend(["/Library/ColorSync/Profiles", "/Library/Printers"].map(PathBuf::from));
        folders.extend(home.map(|h| h.join("Library/ColorSync/Profiles")));
    } else {
        folders.extend(
            ["/usr/share/color/icc", "/usr/local/share/color/icc", "/var/lib/color/icc"].map(PathBuf::from),
        );
        folders.extend(home.iter().flat_map(|h| [h.join(".local/share/icc"), h.join(".color/icc")]));
    }
    let mut found = Vec::new();
    for folder in folders {
        collect(&folder, 4, &mut found);
    }
    found.sort_by_key(|(name, _)| name.to_lowercase());
    found.dedup_by(|a, b| a.0 == b.0);
    found
}

fn collect(folder: &Path, depth: usize, found: &mut Vec<(String, PathBuf)>) {
    for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            if depth > 0 {
                collect(&path, depth - 1, found);
            }
            continue;
        }
        let known =
            path.extension().is_some_and(|e| e.eq_ignore_ascii_case("icc") || e.eq_ignore_ascii_case("icm"));
        // The kind of device is at the beginning, most files need not be read completely.
        let is_printer = || {
            use std::io::Read;
            let mut head = [0; 20];
            let read = std::fs::File::open(&path).and_then(|mut f| f.read_exact(&mut head));
            read.is_ok() && &head[12..16] == b"prtr" && matches!(&head[16..20], b"RGB " | b"CMYK")
        };
        if known
            && found.len() < 500
            && is_printer()
            && let Ok(data) = std::fs::read(&path)
            && let Ok(profile) = ColorProfile::new_from_slice(&data)
        {
            found.push((name(&profile, &path), path));
        }
    }
}

/// Without integers: on Apple chips they cut off factors above 2, which ProPhoto RGB needs.
pub(crate) fn options(intent: RenderingIntent) -> TransformOptions {
    TransformOptions { rendering_intent: intent, prefer_fixed_point: false, ..Default::default() }
}

/// The way to a device and back to what it shows. In between are linear values of ProPhoto RGB, which
/// has room for everything the program computes.
struct Target {
    to: Transform<f32>,
    from: Transform<f32>,
    channels: usize,
    /// Brightness of the darkest color. Black moves there, so that dark areas do not run together.
    black: f32,
}

impl Target {
    fn new(profile: &ColorProfile, intent: Intent) -> Option<Self> {
        let wide = ColorProfile::new_pro_photo_rgb();
        let cmyk = profile.color_space == DataColorSpace::Cmyk;
        let (channels, layout) = if cmyk { (4, Layout::Rgba) } else { (3, Layout::Rgb) };
        let to =
            wide.create_transform_f32(Layout::Rgb, profile, layout, options(intent.of_profile())).ok()?;
        let back = options(RenderingIntent::RelativeColorimetric);
        let from = profile.create_transform_f32(layout, &wide, Layout::Rgb, back).ok()?;
        let mut target = Self { to, from, channels, black: 0.0 };
        let light = |v: f32| target.seen(&[[v; 3]]).map(|p| brightness(p[0]).clamp(0.0, 0.5));
        let black = light(0.0)?;
        // For the perceptual way, many profiles already take care of it.
        let dark = light(black * 0.5)?;
        if intent == Intent::Relative || dark - black < black * 0.1 {
            target.black = black;
        }
        Some(target)
    }

    /// Makes room for black.
    fn lifted(&self, color: Rgb) -> Rgb {
        color.map(|v| v.clamp(0.0, 1.0) * (1.0 - self.black) + self.black)
    }

    fn seen(&self, colors: &[Rgb]) -> Option<Vec<Rgb>> {
        let curved: Vec<Rgb> = colors.iter().map(|p| p.map(prophoto_curve)).collect();
        let mut device = vec![0.0; colors.len() * self.channels];
        self.to.transform(curved.as_flattened(), &mut device).ok()?;
        device.iter_mut().for_each(|v| *v = v.clamp(0.0, 1.0));
        let mut seen = vec![[0.0; 3]; colors.len()];
        self.from.transform(&device, seen.as_flattened_mut()).ok()?;
        Some(seen.iter().map(|p| p.map(|v| v.max(0.0).powf(PROPHOTO_GAMMA))).collect())
    }
}

fn prophoto_curve(v: f32) -> f32 {
    v.max(0.0).powf(1.0 / PROPHOTO_GAMMA)
}

/// Columns of the matrix from linear values to XYZ under D50.
fn colorants(p: &ColorProfile) -> Mat3 {
    let [r, g, b] = [p.red_colorant, p.green_colorant, p.blue_colorant];
    [[r.x, g.x, b.x], [r.y, g.y, b.y], [r.z, g.z, b.z]].map(|row| row.map(|v| v as f32))
}

/// Of linear ProPhoto RGB.
fn brightness(p: Rgb) -> f32 {
    0.288_04 * p[0] + 0.711_87 * p[1] + 0.000_09 * p[2]
}

const D50: Rgb = [0.964_2, 1.0, 0.824_9];

fn lab(xyz: Rgb) -> Rgb {
    let f = |v: f32| if v > 0.008_856 { v.cbrt() } else { 7.787 * v + 16.0 / 116.0 };
    let [x, y, z]: Rgb = std::array::from_fn(|i| f(xyz[i].max(0.0) / D50[i]));
    [116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z)]
}

/// From linear sRGB to the linear values of another color space. Both are seen under the same white.
fn matrix(to: &ColorProfile) -> Option<Mat3> {
    let m = mat_mul(&mat_inverse(&colorants(to))?, &colorants(&ColorProfile::new_srgb()));
    // The profiles are rounded, but white has to stay white.
    Some(m.map(|row| row.map(|v| v / row.iter().sum::<f32>())))
}

fn srgb_curve(v: f32) -> f32 {
    if v <= 0.003_130_8 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 }
}

fn unusable() -> ExportError {
    ExportError::Color(tr("This is not a usable color profile").into())
}

/// Converts linear sRGB, for own profiles in two steps.
struct Writer {
    wide: Color,
    matrix: Mat3,
    black: f32,
    last: Option<Transform<u16>>,
}

impl Writer {
    fn first(&self, color: Rgb) -> [u16; 3] {
        let curve = |v: f32| match self.wide {
            Color::AdobeRgb => v.powf(1.0 / ADOBE_GAMMA),
            Color::ProPhoto => v.powf(1.0 / PROPHOTO_GAMMA),
            _ => srgb_curve(v),
        };
        let lift = |v: f32| v.clamp(0.0, 1.0) * (1.0 - self.black) + self.black;
        mat_vec(&self.matrix, color).map(|v| stored(curve(lift(v))))
    }

    fn second(&self, pixels: &mut [[u16; 3]]) -> Result<(), ExportError> {
        let Some(transform) = &self.last else { return Ok(()) };
        pixels.par_chunks_mut(1 << 14).try_for_each(|part| {
            let from = part.as_flattened().to_vec();
            transform.transform(&from, part.as_flattened_mut()).map_err(|_| unusable())
        })
    }
}

fn stored(v: f32) -> u16 {
    (v * 65535.0 + 0.5) as u16
}

impl Color {
    pub fn needs_16_bits(&self) -> bool {
        *self == Self::ProPhoto
    }

    fn profile(&self) -> Result<ColorProfile, ExportError> {
        let mut profile = match self {
            Self::Srgb => ColorProfile::new_srgb(),
            Self::DisplayP3 => ColorProfile::new_display_p3(),
            Self::AdobeRgb => ColorProfile::new_adobe_rgb(),
            Self::ProPhoto => ColorProfile::new_pro_photo_rgb(),
            Self::Own(own, _) => {
                let broken = |_| ExportError::Color(tr("This is not a usable color profile").into());
                return ColorProfile::new_from_slice(&own.data).map_err(broken);
            }
        };
        if *self == Self::DisplayP3 {
            // The library notes the primaries of digital cinema there, which have another white.
            profile.cicp = None;
        }
        if *self == Self::AdobeRgb {
            // The name of the original profile is protected.
            let text =
                LocalizableString::new("en".into(), "US".into(), "Compatible with Adobe RGB (1998)".into());
            profile.description = Some(ProfileText::Localizable(vec![text]));
        }
        Ok(profile)
    }

    /// What is embedded into the file.
    pub(crate) fn icc(&self) -> Option<Vec<u8>> {
        match self {
            Self::Own(own, _) => Some(own.data.clone()),
            _ => self.profile().ok()?.encode().ok(),
        }
    }

    /// The developed picture in this color space. `None` for sRGB, which the pipeline writes itself.
    pub(crate) fn render(
        &self,
        prepared: &Prepared,
        edit: &EditState,
    ) -> Result<Option<Vec<[u16; 3]>>, ExportError> {
        if *self == Self::Srgb {
            return Ok(None);
        }
        let writer = self.writer()?;
        let mut pixels = prepared.render_wide(edit, |p| writer.first(p)).ok_or_else(unusable)?;
        writer.second(&mut pixels)?;
        Ok(Some(pixels))
    }

    /// Converts single colors of sRGB, 0 to 1.
    pub(crate) fn convert(&self, colors: &[Rgb]) -> Result<Vec<[u16; 3]>, ExportError> {
        if *self == Self::Srgb {
            return Ok(colors.iter().map(|p| p.map(|v| stored(v.clamp(0.0, 1.0)))).collect());
        }
        let writer = self.writer()?;
        let linear = |v: f32| if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) };
        let mut pixels: Vec<[u16; 3]> = colors.iter().map(|p| writer.first(p.map(linear))).collect();
        writer.second(&mut pixels)?;
        Ok(pixels)
    }

    fn writer(&self) -> Result<Writer, ExportError> {
        let wide = match self {
            Self::Own(..) => Self::ProPhoto,
            other => other.clone(),
        };
        let matrix = matrix(&wide.profile()?).ok_or_else(unusable)?;
        let mut writer = Writer { wide, matrix, black: 0.0, last: None };
        // Own profiles get the same as on the screen in the proof.
        if let Self::Own(_, intent) = self {
            let (from, to) = (ColorProfile::new_pro_photo_rgb(), self.profile()?);
            writer.black = Target::new(&to, *intent).ok_or_else(unusable)?.black;
            let options = options(intent.of_profile());
            let last = from.create_transform_16bit(Layout::Rgb, &to, Layout::Rgb, options);
            writer.last = Some(last.map_err(|_| unusable())?);
        }
        Ok(writer)
    }

    /// Whether it describes a printer with its paper.
    pub fn is_print(&self) -> bool {
        matches!(self, Self::Own(own, _) if own.print)
    }

    /// Table for showing how the picture looks in this color space or on this paper, see
    /// [`rd_pipeline::Proof`]. `paper`: also show the tone of the paper and how weak black is there.
    /// `monitor` converts sRGB to the colors of the monitor.
    pub fn proof(&self, paper: bool, monitor: Option<&Lut>) -> Option<Lut> {
        let profile = self.profile().ok()?;
        let intent = if let Self::Own(_, intent) = self { *intent } else { Intent::Relative };
        let target = Target::new(&profile, intent)?;
        // What can be printed does not depend on how the rest is treated.
        let exact = match intent {
            Intent::Relative => None,
            Intent::Perceptual => Some(Target::new(&profile, Intent::Relative)?),
        };
        let wide = ColorProfile::new_pro_photo_rgb();
        let to_xyz = colorants(&wide);
        let xyz_to_srgb = mat_inverse(&colorants(&ColorProfile::new_srgb()))?;
        let to_srgb = mat_mul(&xyz_to_srgb, &to_xyz);
        let from_grid = mat_mul(&matrix(&wide)?, &REC2020_TO_SRGB);
        let white = profile.media_white_point.filter(|_| paper && self.is_print());
        let white = white.map(|Xyzd { x, y, z }| {
            let media = [x, y, z].map(|v| v as f32);
            let scale: Rgb = std::array::from_fn(|i| (media[i] / D50[i]).clamp(0.0, 1.0));
            scale
        });
        let black = target.seen(&[target.lifted([0.0; 3])]).map(|p| brightness(p[0]))?;

        let n = PROOF_SIZE;
        let step = |i: usize| {
            let v = i as f32 / (n - 1) as f32;
            if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
        };
        let planes: Option<Vec<Vec<[f32; 4]>>> = (0..n)
            .into_par_iter()
            .map(|b| {
                let colors = (0..n * n).map(|i| [step(i % n), step(i / n), step(b)]);
                let colors: Vec<Rgb> = colors.map(|p| mat_vec(&from_grid, p)).collect();
                let lifted = |t: &Target| -> Vec<Rgb> { colors.iter().map(|p| t.lifted(*p)).collect() };
                let wanted = lifted(exact.as_ref().unwrap_or(&target));
                let seen = target.seen(&lifted(&target))?;
                let closest = exact.as_ref().map(|t| t.seen(&wanted));
                let closest = match &closest {
                    Some(found) => found.as_ref()?,
                    None => &seen,
                };
                let show = |i: usize| {
                    let (a, b) = (lab(mat_vec(&to_xyz, wanted[i])), lab(mat_vec(&to_xyz, closest[i])));
                    let distance = (0..3).map(|c| (a[c] - b[c]).powi(2)).sum::<f32>().sqrt();
                    let light = match white {
                        Some(white) => {
                            let xyz = mat_vec(&to_xyz, seen[i]);
                            let xyz = std::array::from_fn(|c| xyz[c] * white[c]);
                            mat_vec(&xyz_to_srgb, xyz)
                        }
                        // Paper as white as the monitor, and its black as dark as there.
                        None => mat_vec(&to_srgb, seen[i].map(|v| (v - black) / (1.0 - black))),
                    };
                    // Values outside stay in the table, otherwise colors next to them would be wrong.
                    let color: Rgb = light.map(|v| srgb_curve(v.abs()).copysign(v));
                    let inside = color.map(|v| v.clamp(0.0, 1.0));
                    let shown = monitor.map_or(inside, |m| m.apply(inside));
                    let [r, g, b] = std::array::from_fn(|c| shown[c] + color[c] - inside[c]);
                    [r, g, b, distance / TOLERANCE]
                };
                Some((0..n * n).map(show).collect())
            })
            .collect();
        Lut::with_fourth(n, planes?.concat())
    }
}

#[cfg(test)]
mod tests {
    use rd_core::SRGB_TO_REC2020;

    use super::*;

    fn decode(v: f32) -> f32 {
        if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    }

    fn look(table: &Lut, color: Rgb) -> [f32; 4] {
        table.look_up(mat_vec(&SRGB_TO_REC2020, color.map(decode)).map(|v| srgb_curve(v.clamp(0.0, 1.0))))
    }

    fn difference(a: Rgb, b: Rgb) -> f32 {
        let to_xyz = colorants(&ColorProfile::new_srgb());
        let [a, b] = [a, b].map(|c| lab(mat_vec(&to_xyz, c.map(|v| decode(v.clamp(0.0, 1.0))))));
        (0..3).map(|c| (a[c] - b[c]).powi(2)).sum::<f32>().sqrt()
    }

    /// Colors that a larger color space has look the same in its proof, and nothing is marked.
    #[test]
    fn a_proof_changes_only_what_it_has_to() {
        let colors =
            || (0..1331).map(|i| [i % 11, i / 11 % 11, i / 121].map(|v| (v as f32 * 0.099).min(1.0)));
        for color in [Color::Srgb, Color::DisplayP3, Color::AdobeRgb] {
            let table = color.proof(true, None).unwrap();
            let all = colors().map(|c| (c, look(&table, c)));
            let mut differences: Vec<f32> = all.map(|(c, [r, g, b, _])| difference(c, [r, g, b])).collect();
            differences.sort_by(f32::total_cmp);
            let mean = differences.iter().sum::<f32>() / differences.len() as f32;
            assert!(mean < 0.5 && differences[1300] < 2.0, "{color:?}: {mean} {}", differences[1300]);
            assert!(colors().all(|c| look(&table, c)[3] < 1.0), "{color:?}");
        }
        // Strong colors of Rec.2020 are not part of sRGB.
        let table = Color::Srgb.proof(false, None).unwrap();
        assert!(table.look_up([0.0, 1.0, 0.0])[3] > 1.0 && table.look_up([0.5; 3])[3] < 0.5);
    }
}

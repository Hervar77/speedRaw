//! Presets that ship with the program, all designed independently.

use rd_core::{CurvePoints, EditState, Grading, Grain, Mixer, NoiseEdit, Parts, Sharpening, Tint, Vignette};
use rd_i18n::mark;

use crate::Preset;

/// So that no list gets too long.
pub struct Group {
    /// To be translated.
    pub name: &'static str,
    pub presets: Vec<Preset>,
}

pub fn built_in() -> Vec<Preset> {
    groups().into_iter().flat_map(|g| g.presets).collect()
}

pub fn groups() -> Vec<Group> {
    vec![
        Group { name: mark("Basics"), presets: basics() },
        Group { name: mark("Mood and correction"), presets: mood() },
        Group { name: mark("Black and white"), presets: black_and_white() },
        Group { name: mark("Color film"), presets: color_film() },
        Group { name: mark("Slide film"), presets: slide_film() },
        Group { name: mark("Old prints"), presets: old_prints() },
    ]
}

const LOOK: Parts = Parts { light: true, curve: true, color: true, effects: true, ..Parts::NONE };
/// Brightness and contrast of film are in the curve, so exposure and the like stay as the user has
/// set them.
const FILM: Parts = Parts { light: false, ..LOOK };

fn make(name: &str, parts: Parts, edit: EditState) -> Preset {
    Preset { name: name.into(), parts, edit }
}

fn plain() -> EditState {
    EditState::default()
}

fn tint(hue: f32, saturation: f32) -> Tint {
    Tint { hue, saturation, luminance: 0.0 }
}

fn grain(amount: f32, size: f32) -> Grain {
    Grain { amount, size }
}

/// Output for black, a quarter, half, three quarters and white.
fn curve([black, dark, middle, bright, white]: [f32; 5]) -> CurvePoints {
    vec![[0.0, black], [0.25, dark], [0.5, middle], [0.75, bright], [1.0, white]]
}

/// Red, orange, yellow, green, aqua, blue, purple, magenta.
fn mixer(hue: [f32; 8], saturation: [f32; 8], luminance: [f32; 8]) -> Mixer {
    Mixer { hue, saturation, luminance }
}

fn film(tones: [f32; 5], mixer: Mixer, change: impl FnOnce(&mut EditState)) -> EditState {
    let mut edit = EditState { mixer, ..plain() };
    edit.curves.master = curve(tones);
    change(&mut edit);
    edit
}

fn basics() -> Vec<Preset> {
    let mut landscape = EditState {
        clarity: 20.0,
        texture: 20.0,
        dehaze: 12.0,
        vibrance: 25.0,
        highlights: -30.0,
        shadows: 20.0,
        ..plain()
    };
    landscape.mixer.luminance[5] = -20.0;
    landscape.mixer.saturation[3] = 10.0;
    let mut matte = EditState { contrast: -10.0, vibrance: -10.0, ..plain() };
    matte.curves.master = vec![[0.0, 0.08], [0.25, 0.24], [0.75, 0.77], [1.0, 0.96]];
    matte.grading =
        Grading { shadows: tint(240.0, 12.0), highlights: tint(75.0, 10.0), ..Grading::default() };
    let vivid = EditState { contrast: 20.0, vibrance: 35.0, clarity: 12.0, ..plain() };
    let soft = EditState { contrast: -15.0, highlights: -25.0, shadows: 25.0, clarity: -10.0, ..plain() };
    let portrait = EditState {
        texture: -25.0,
        clarity: -10.0,
        shadows: 15.0,
        highlights: -15.0,
        vibrance: 8.0,
        ..plain()
    };
    vec![
        make(mark("Vivid"), LOOK, vivid),
        make(mark("Soft"), LOOK, soft),
        make(mark("Landscape"), LOOK, landscape),
        make(mark("Portrait"), LOOK, portrait),
        make(mark("Matte"), LOOK, matte),
    ]
}

fn mood() -> Vec<Preset> {
    let color = Parts { color: true, ..Parts::NONE };
    let warm = Grading { midtones: tint(65.0, 15.0), highlights: tint(80.0, 30.0), ..Grading::default() };
    let cool = Grading { shadows: tint(245.0, 35.0), ..Grading::default() };
    vec![
        make(mark("Warm light"), color, EditState { grading: warm, vibrance: 10.0, ..plain() }),
        make(mark("Cool shadows"), color, EditState { grading: cool, ..plain() }),
        make(
            mark("Dark corners"),
            Parts { effects: true, ..Parts::NONE },
            EditState { vignette: Vignette { amount: -35.0, ..Vignette::default() }, ..plain() },
        ),
        make(
            mark("High ISO"),
            Parts { detail: true, ..Parts::NONE },
            EditState {
                noise: NoiseEdit { luminance: 45.0, detail: 50.0, color: Some(40.0), ai: None },
                sharpening: Sharpening { amount: Some(40.0), masking: 30.0, ..Sharpening::default() },
                ..plain()
            },
        ),
    ]
}

/// The luminance of the colors stands for the sensitivity of the film to them.
fn black_and_white() -> Vec<Preset> {
    let gray = |tones, luminance, grain| {
        film(tones, mixer([0.0; 8], [0.0; 8], luminance), |e| (e.saturation, e.grain) = (-100.0, grain))
    };
    let mut digital = EditState { saturation: -100.0, contrast: 12.0, ..plain() };
    digital.mixer.luminance = [10.0, 15.0, 10.0, -5.0, -10.0, -25.0, 0.0, 0.0];
    let mut strong = EditState {
        saturation: -100.0,
        contrast: 35.0,
        clarity: 30.0,
        blacks: -20.0,
        whites: 15.0,
        grain: grain(25.0, 30.0),
        ..plain()
    };
    strong.mixer.luminance = [25.0, 20.0, 15.0, -20.0, -30.0, -60.0, -20.0, 0.0];
    let fine = gray(
        [0.0, 0.22, 0.5, 0.78, 1.0],
        [-5.0, 5.0, 10.0, 5.0, -5.0, -15.0, -10.0, -5.0],
        grain(10.0, 10.0),
    );
    let reportage = gray(
        [0.02, 0.19, 0.5, 0.81, 0.99],
        [10.0, 12.0, 8.0, -5.0, -12.0, -20.0, -5.0, 5.0],
        grain(38.0, 35.0),
    );
    let gentle =
        gray([0.05, 0.27, 0.53, 0.77, 0.97], [5.0, 10.0, 8.0, 0.0, -5.0, -10.0, 0.0, 5.0], grain(28.0, 30.0));
    let fast = gray(
        [0.04, 0.17, 0.52, 0.86, 1.0],
        [15.0, 15.0, 8.0, -8.0, -12.0, -15.0, 0.0, 10.0],
        grain(70.0, 60.0),
    );
    // Blind to red, bright skies.
    let early = gray(
        [0.03, 0.2, 0.5, 0.8, 0.98],
        [-60.0, -35.0, -10.0, 10.0, 25.0, 40.0, 15.0, -30.0],
        grain(30.0, 40.0),
    );
    vec![
        make(mark("Black and white, neutral"), LOOK, digital),
        make(mark("Black and white, strong"), LOOK, strong),
        make(mark("Fine grain"), FILM, fine),
        make(mark("Reportage"), FILM, reportage),
        make(mark("Soft gray tones"), FILM, gentle),
        make(mark("Highly sensitive, coarse grain"), FILM, fast),
        make(mark("Early film, blind to red"), FILM, early),
    ]
}

/// Negative film: soft bright areas, open shadows.
fn color_film() -> Vec<Preset> {
    let soft_portrait = film(
        [0.035, 0.27, 0.54, 0.78, 0.97],
        mixer(
            [4.0, 3.0, -8.0, 10.0, 0.0, -6.0, 0.0, 0.0],
            [-8.0, -6.0, -18.0, -28.0, -15.0, -15.0, -10.0, -8.0],
            [6.0, 8.0, 5.0, 6.0, 5.0, 4.0, 0.0, 0.0],
        ),
        |e| {
            e.grading.highlights = tint(75.0, 9.0);
            e.grading.shadows = tint(200.0, 5.0);
            e.grain = grain(12.0, 20.0);
        },
    );
    let warm_portrait = film(
        [0.03, 0.25, 0.54, 0.8, 0.98],
        mixer(
            [6.0, 5.0, -10.0, 8.0, 0.0, -8.0, 0.0, 0.0],
            [0.0, 4.0, -8.0, -20.0, -10.0, -10.0, -8.0, 0.0],
            [4.0, 8.0, 5.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        ),
        |e| {
            e.grading.midtones = tint(65.0, 9.0);
            e.grading.highlights = tint(80.0, 16.0);
            e.grading.shadows = tint(170.0, 6.0);
            e.grain = grain(20.0, 28.0);
        },
    );
    let golden = film(
        [0.04, 0.23, 0.52, 0.8, 0.97],
        mixer(
            [5.0, 6.0, -12.0, -10.0, 5.0, -5.0, 0.0, 0.0],
            [12.0, 12.0, 15.0, -5.0, -10.0, -8.0, 0.0, 5.0],
            [0.0, 4.0, 4.0, -4.0, 0.0, -6.0, 0.0, 0.0],
        ),
        |e| {
            e.grading.midtones = tint(75.0, 14.0);
            e.grading.highlights = tint(85.0, 22.0);
            e.grading.shadows = tint(45.0, 8.0);
            e.grain = grain(26.0, 32.0);
        },
    );
    let green = film(
        [0.03, 0.22, 0.51, 0.8, 0.97],
        mixer(
            [0.0, 0.0, 8.0, 12.0, 8.0, 0.0, 0.0, 0.0],
            [8.0, -4.0, -4.0, 10.0, 8.0, 5.0, 0.0, 6.0],
            [0.0, 2.0, 0.0, -4.0, 0.0, -4.0, 0.0, 0.0],
        ),
        |e| {
            e.grading.shadows = tint(165.0, 16.0);
            e.grading.midtones = tint(160.0, 6.0);
            e.grading.highlights = tint(350.0, 5.0);
            e.grain = grain(28.0, 32.0);
        },
    );
    let vivid = film(
        [0.01, 0.2, 0.51, 0.82, 1.0],
        mixer(
            [2.0, 0.0, -4.0, 4.0, 2.0, -6.0, 0.0, 0.0],
            [22.0, 10.0, 14.0, 14.0, 18.0, 22.0, 10.0, 12.0],
            [-6.0, 0.0, 0.0, -6.0, -6.0, -12.0, -4.0, -4.0],
        ),
        |e| {
            e.grading.highlights = tint(70.0, 6.0);
            e.grain = grain(8.0, 15.0);
        },
    );
    // Balanced for lamps, so daylight turns blue.
    let night = film(
        [0.04, 0.23, 0.5, 0.79, 0.97],
        mixer(
            [6.0, 4.0, -4.0, 15.0, 6.0, -10.0, 0.0, 0.0],
            [12.0, 8.0, -4.0, -12.0, 10.0, 8.0, 0.0, 8.0],
            [2.0, 4.0, 0.0, -4.0, 0.0, 0.0, 0.0, 0.0],
        ),
        |e| {
            e.grading.shadows = tint(205.0, 28.0);
            e.grading.midtones = tint(220.0, 14.0);
            e.grading.highlights = tint(55.0, 12.0);
            e.grain = grain(34.0, 35.0);
        },
    );
    vec![
        make(mark("Portrait film, gentle"), FILM, soft_portrait),
        make(mark("Portrait film, warm"), FILM, warm_portrait),
        make(mark("Holiday film, golden"), FILM, golden),
        make(mark("Everyday film, greenish"), FILM, green),
        make(mark("Vivid color film"), FILM, vivid),
        make(mark("Cinema film for the night"), FILM, night),
    ]
}

/// More contrast than negative film, deep shadows and hardly any grain.
fn slide_film() -> Vec<Preset> {
    let brilliant = film(
        [0.0, 0.16, 0.49, 0.84, 1.0],
        mixer(
            [0.0, -2.0, 4.0, 4.0, 2.0, -6.0, 2.0, 0.0],
            [26.0, 14.0, 22.0, 30.0, 24.0, 30.0, 20.0, 24.0],
            [-8.0, 0.0, 2.0, -10.0, -8.0, -16.0, -6.0, -4.0],
        ),
        |e| {
            e.grading.shadows = tint(285.0, 6.0);
            e.grain = grain(6.0, 10.0);
        },
    );
    let natural = film(
        [0.0, 0.2, 0.5, 0.81, 1.0],
        mixer(
            [0.0, 0.0, 0.0, 3.0, 2.0, 0.0, 0.0, 0.0],
            [8.0, 4.0, 6.0, 8.0, 10.0, 12.0, 4.0, 6.0],
            [0.0, 2.0, 0.0, -4.0, -4.0, -6.0, 0.0, 0.0],
        ),
        |e| {
            e.grading.shadows = tint(245.0, 5.0);
            e.grain = grain(6.0, 12.0);
        },
    );
    let gentle = film(
        [0.01, 0.23, 0.53, 0.81, 1.0],
        mixer(
            [2.0, 2.0, 0.0, 3.0, 0.0, 0.0, 0.0, 0.0],
            [2.0, -4.0, 2.0, 4.0, 4.0, 6.0, 0.0, 2.0],
            [4.0, 8.0, 4.0, 0.0, 0.0, 0.0, 0.0, 0.0],
        ),
        |e| {
            e.grading.highlights = tint(60.0, 5.0);
            e.grain = grain(6.0, 12.0);
        },
    );
    let historic = film(
        [0.01, 0.17, 0.49, 0.8, 0.97],
        mixer(
            [-4.0, 0.0, -8.0, 8.0, 8.0, -6.0, 0.0, 0.0],
            [24.0, 6.0, 8.0, -16.0, -10.0, 2.0, -8.0, 4.0],
            [-8.0, -2.0, 2.0, -12.0, -10.0, -16.0, -8.0, -4.0],
        ),
        |e| {
            e.grading.highlights = tint(85.0, 14.0);
            e.grading.midtones = tint(50.0, 6.0);
            e.grading.shadows = tint(30.0, 6.0);
            e.grain = grain(12.0, 18.0);
        },
    );
    vec![
        make(mark("Slide film, brilliant"), FILM, brilliant),
        make(mark("Slide film, natural"), FILM, natural),
        make(mark("Slide film, gentle"), FILM, gentle),
        make(mark("Slide film, historic"), FILM, historic),
    ]
}

fn old_prints() -> Vec<Preset> {
    let mut faded = film(
        [0.13, 0.32, 0.55, 0.76, 0.92],
        mixer(
            [6.0, 4.0, -6.0, -12.0, 0.0, 0.0, 0.0, 0.0],
            [-8.0, -10.0, -10.0, -35.0, -35.0, -40.0, -25.0, -10.0],
            [0.0; 8],
        ),
        |e| {
            e.grading.highlights = tint(80.0, 24.0);
            e.grading.shadows = tint(20.0, 16.0);
            e.grain = grain(22.0, 40.0);
        },
    );
    faded.curves.blue = vec![[0.0, 0.03], [1.0, 0.94]];
    let instant = film(
        [0.09, 0.25, 0.54, 0.8, 0.94],
        mixer(
            [4.0, 4.0, -4.0, 14.0, 10.0, -12.0, 0.0, 0.0],
            [-6.0, -4.0, -12.0, -22.0, -8.0, -14.0, -12.0, -6.0],
            [2.0, 6.0, 4.0, 0.0, 0.0, 4.0, 0.0, 0.0],
        ),
        |e| {
            e.grading.shadows = tint(195.0, 24.0);
            e.grading.highlights = tint(75.0, 16.0);
            e.clarity = -10.0;
            e.vignette = Vignette { amount: -18.0, midpoint: 40.0, feather: 70.0 };
            e.grain = grain(14.0, 35.0);
        },
    );
    // Slide film in the bath for negatives.
    let mut crossed = film([0.0, 0.17, 0.52, 0.87, 1.0], Mixer::default(), |e| {
        e.vibrance = 12.0;
        e.grain = grain(24.0, 30.0);
    });
    crossed.curves.red = curve([0.0, 0.2, 0.52, 0.83, 1.0]);
    crossed.curves.green = curve([0.0, 0.24, 0.54, 0.82, 1.0]);
    crossed.curves.blue = curve([0.12, 0.3, 0.48, 0.68, 0.88]);
    vec![
        make(mark("Faded print"), FILM, faded),
        make(mark("Instant picture"), FILM, instant),
        make(mark("Cross-developed"), FILM, crossed),
    ]
}

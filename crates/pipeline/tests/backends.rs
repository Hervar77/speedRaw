use std::sync::OnceLock;

use rd_core::{
    Cfa, ColorInfo, Combine, CropEdit, CropRect, Curves, EditState, Geometry, Grading, Grain, LensEdit,
    LocalAdjust, Mask, MaskPart, Mixer, NoiseEdit, Orientation, PhotoInfo, Pixels, Rect, SRGB_TO_REC2020,
    Shape, Sharpening, SourceImage, Spot, SpotMode, Stroke, Tint, ToneMap, Vignette, WarpGrid, WhiteBalance,
    XYZ_TO_SRGB,
};
use rd_pipeline::{BackendChoice, Engine, Overlay, Picture, Rgba8Image};

const WB: [f32; 3] = [2.0, 1.0, 1.6];
const XTRANS: [u8; 36] = [
    1, 1, 0, 1, 1, 2, 1, 1, 2, 1, 1, 0, 2, 0, 1, 0, 2, 1, 1, 1, 2, 1, 1, 0, 1, 1, 0, 1, 1, 2, 0, 2, 1, 2, 0,
    1,
];

fn image(
    width: usize,
    height: usize,
    cfa: Option<Cfa>,
    scene: impl Fn(usize, usize) -> [f32; 3],
) -> SourceImage {
    let coords = (0..height).flat_map(|y| (0..width).map(move |x| (x, y)));
    let pixels = match cfa {
        Some(cfa) => Pixels::Mosaic {
            cfa,
            data: coords
                .map(|(x, y)| {
                    let c = cfa.color(x, y);
                    (scene(x, y)[c] / WB[c]).min(1.0)
                })
                .collect(),
        },
        None => Pixels::Rgb(coords.map(|(x, y)| std::array::from_fn(|c| scene(x, y)[c] / WB[c])).collect()),
    };
    SourceImage {
        width,
        height,
        pixels,
        white_balance: WB,
        to_working: SRGB_TO_REC2020,
        xyz_to_camera: XYZ_TO_SRGB,
        crop: Rect { x: 0, y: 0, width, height },
        orientation: Orientation::default(),
        needs_base_curve: true,
        info: PhotoInfo::default(),
        fringes: Default::default(),
        noise: Default::default(),
    }
}

fn develop(engine: &Engine, image: &SourceImage, max_edge: Option<u32>, edit: &EditState) -> Rgba8Image {
    engine.prepare(image, &Geometry::plain(image), &edit.spots, max_edge).unwrap().render(edit).unwrap()
}

/// GPU, a software driver on machines without a card. Mandatory in CI (`RD_REQUIRE_GPU`).
fn gpu() -> Option<&'static Engine> {
    static GPU: OnceLock<Option<Engine>> = OnceLock::new();
    GPU.get_or_init(|| match Engine::new(BackendChoice::Gpu) {
        Ok(engine) => {
            eprintln!("GPU test on {}", engine.name());
            Some(engine)
        }
        Err(e) if std::env::var_os("RD_REQUIRE_GPU").is_some() => panic!("{e}"),
        Err(e) => {
            eprintln!("GPU comparison skipped: {e}");
            None
        }
    })
    .as_ref()
}

fn detailed(x: usize, y: usize) -> [f32; 3] {
    let (x, y) = (x as f32, y as f32);
    let wave = |a: f32, b: f32| 0.45 + 0.4 * (x * a + y * b).sin();
    [wave(0.31, 0.07), wave(0.05, 0.43), wave(0.9, 0.6) * 1.4]
}

#[test]
fn gpu_matches_cpu() {
    let Some(gpu) = gpu() else { return };
    let cpu = Engine::cpu();
    let edits = [
        EditState::default(),
        EditState {
            exposure: 1.3,
            contrast: 45.0,
            white_balance: Some(WhiteBalance { kelvin: 8200.0, tint: 25.0 }),
            saturation: 35.0,
            highlights: -80.0,
            shadows: 60.0,
            ..Default::default()
        },
        EditState {
            texture: 60.0,
            clarity: 70.0,
            dehaze: 55.0,
            mixer: Mixer {
                hue: [40.0, -30.0, 20.0, 60.0, -50.0, 10.0, 80.0, -90.0],
                saturation: [50.0, -50.0, 30.0, -80.0, 100.0, 20.0, -20.0, 0.0],
                luminance: [-40.0, 20.0, 60.0, -20.0, 0.0, 50.0, -60.0, 30.0],
            },
            grading: Grading {
                shadows: Tint { hue: 250.0, saturation: 60.0, luminance: 10.0 },
                highlights: Tint { hue: 70.0, saturation: 40.0, luminance: -20.0 },
                balance: 20.0,
                ..Default::default()
            },
            vignette: Vignette { amount: -60.0, ..Default::default() },
            grain: Grain { amount: 50.0, size: 40.0 },
            ..Default::default()
        },
        EditState {
            dehaze: -40.0,
            clarity: -50.0,
            texture: -60.0,
            sharpening: Sharpening { amount: Some(120.0), radius: 1.8, masking: 40.0 },
            noise: NoiseEdit { luminance: 60.0, detail: 20.0, color: Some(70.0), ai: None },
            lens: LensEdit { defringe: 80.0, ..Default::default() },
            ..Default::default()
        },
        masked(),
        EditState { tone_map: ToneMap::Linear, contrast: 20.0, ..Default::default() },
        EditState { tone_map: ToneMap::Aces, exposure: 1.5, saturation: 30.0, ..Default::default() },
        EditState { tone_map: ToneMap::Agx, exposure: -0.5, highlights: 60.0, ..Default::default() },
        EditState {
            exposure: -1.0,
            contrast: -60.0,
            white_balance: Some(WhiteBalance { kelvin: 3800.0, tint: -30.0 }),
            vibrance: 70.0,
            whites: 30.0,
            blacks: -20.0,
            highlights: 50.0,
            shadows: -50.0,
            curves: Curves {
                master: vec![[0.0, 0.05], [0.3, 0.2], [0.7, 0.85], [1.0, 1.0]],
                blue: vec![[0.0, 0.1], [1.0, 0.9]],
                ..Default::default()
            },
            ..Default::default()
        },
    ];
    for cfa in
        [Some(Cfa::rggb()), Some(Cfa::new(&[1, 2, 0, 1]).unwrap()), Some(Cfa::new(&XTRANS).unwrap()), None]
    {
        for (orientation, max_edge) in [(1, None), (6, Some(100)), (7, Some(77)), (3, None), (8, Some(131))] {
            let mut source = image(197, 143, cfa, detailed);
            source.crop = Rect { x: 5, y: 3, width: 180, height: 131 };
            source.orientation = Orientation::from_exif(orientation);
            for edit in &edits {
                let a = develop(gpu, &source, max_edge, edit);
                let b = develop(&cpu, &source, max_edge, edit);
                assert_eq!((a.width, a.height), (b.width, b.height));
                let diffs = || a.data.iter().zip(&b.data).map(|(a, b)| a.abs_diff(*b));
                let max = diffs().max().unwrap();
                // The GPU stores intermediate pictures with 16 bits. At the limits of the color
                // space this rounding can be amplified for single values, as well as at the
                // thresholds of the detail stage, hence at most 1 in 2,000.
                let outliers = diffs().filter(|d| *d > 2).count();
                assert!(
                    max <= 6 && outliers * 2_000 <= a.data.len(),
                    "deviation {max}, {outliers} outliers with {cfa:?}, orientation {orientation}, {edit:?}"
                );
            }
        }
    }
}

#[test]
fn flat_colors_survive_demosaicing() {
    let color = [0.3, 0.2, 0.1];
    let edit = EditState::default();
    let want = develop(&Engine::cpu(), &image(32, 32, None, |_, _| color), None, &edit);
    for cfa in [Cfa::rggb(), Cfa::new(&[2, 1, 1, 0]).unwrap(), Cfa::new(&XTRANS).unwrap()] {
        let got = develop(&Engine::cpu(), &image(32, 32, Some(cfa), |_, _| color), None, &edit);
        let max = got.data.iter().zip(&want.data).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
        assert!(max <= 1, "{cfa:?}: {max}");
    }
}

#[test]
fn neutral_white_and_black_stay_neutral() {
    let source = image(288, 192, Some(Cfa::rggb()), |x, _| [[0.0; 3], [0.2; 3], [5.0; 3]][x / 96]);
    let out = develop(&Engine::cpu(), &source, None, &EditState::default());
    let pixel = |x: usize| &out.data[(96 * 288 + x) * 4..][..3];
    assert_eq!(pixel(48), [0, 0, 0]);
    let gray = pixel(144);
    assert!(gray[0].abs_diff(gray[1]) <= 1 && gray[2].abs_diff(gray[1]) <= 1, "{gray:?}");
    assert!((100..200).contains(&gray[1]), "{gray:?}");
    assert_eq!(pixel(240), [255, 255, 255]);
}

/// Black, gray and white stay as they are, strong bright colors do not.
#[test]
fn tone_mapping_changes_only_what_it_should() {
    let source = image(300, 60, None, |x, _| [[0.0; 3], [0.125; 3], [1.0; 3], [0.9, 0.1, 0.02]][x / 75]);
    let look = |tone_map, exposure| {
        let out =
            develop(&Engine::cpu(), &source, None, &EditState { tone_map, exposure, ..Default::default() });
        [37, 112, 187, 262].map(|x: usize| <[u8; 3]>::try_from(&out.data[(30 * 300 + x) * 4..][..3]).unwrap())
    };
    let standard = look(ToneMap::Standard, 0.0);
    for map in [ToneMap::Aces, ToneMap::Agx] {
        let new = look(map, 0.0);
        assert_eq!((new[0], new[2]), ([0; 3], [255; 3]), "{map:?}");
        assert!(new[1].iter().zip(standard[1]).all(|(a, b)| a.abs_diff(b) <= 2), "{map:?} {new:?}");
    }
    let linear = look(ToneMap::Linear, 0.0);
    assert!(linear[1][0] < standard[1][0] && linear[2] == [255; 3], "{linear:?}");
    // Two stops brighter: the base curve turns red into yellow, AgX leads it to white via pink.
    let (hard, soft) = (look(ToneMap::Standard, 2.0)[3], look(ToneMap::Agx, 2.0)[3]);
    assert!(hard[1] > 220 && soft[1] < 200 && soft[2] > hard[2], "{hard:?} {soft:?}");
}

/// Finished pictures must not change without moving a slider.
#[test]
fn rendered_images_pass_through() {
    let mut source = image(16, 16, None, |x, y| [x as f32 / 15.0, y as f32 / 15.0, 0.5]);
    source.needs_base_curve = false;
    let out = develop(&Engine::cpu(), &source, None, &EditState::default());
    let encode = |v: f32| {
        let v = if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
        (v * 255.0).round() as u8
    };
    for (i, p) in out.data.as_chunks::<4>().0.iter().enumerate() {
        let want = [encode((i % 16) as f32 / 15.0), encode((i / 16) as f32 / 15.0), encode(0.5)];
        assert!(p.iter().zip(want).all(|(a, b)| a.abs_diff(b) <= 1), "{p:?} instead of {want:?}");
    }
}

/// Expectations from the EXIF standard: where does the stored top left corner end up?
#[test]
fn orientation_follows_exif() {
    for (exif, corner) in [
        (1, (0, 0)),
        (2, (1, 0)),
        (3, (1, 1)),
        (4, (0, 1)),
        (5, (0, 0)),
        (6, (1, 0)),
        (7, (1, 1)),
        (8, (0, 1)),
    ] {
        let mut source = image(24, 16, None, |x, y| if x < 8 && y < 8 { [0.8; 3] } else { [0.0; 3] });
        source.orientation = Orientation::from_exif(exif);
        let out = develop(&Engine::cpu(), &source, None, &EditState::default());
        assert_eq!((out.width, out.height), if exif >= 5 { (16, 24) } else { (24, 16) }, "{exif}");
        let (x, y) = (corner.0 * (out.width - 1), corner.1 * (out.height - 1));
        assert!(out.data[((y * out.width + x) * 4) as usize] > 100, "EXIF {exif}");
        let bright = out.data.as_chunks::<4>().0.iter().filter(|p| p[0] > 100).count();
        assert_eq!(bright, 64, "EXIF {exif}");
    }
    // Distinguish 5 and 7 (mirrored) from 6 and 8 (rotated): bright stripe at the top edge.
    for (exif, near_start) in [(5, true), (6, true), (7, false), (8, false)] {
        let mut source = image(24, 16, None, |x, y| if y < 4 && x < 12 { [0.8; 3] } else { [0.0; 3] });
        source.orientation = Orientation::from_exif(exif);
        let out = develop(&Engine::cpu(), &source, None, &EditState::default());
        let top = out.data[..16 * 4 * 12].as_chunks::<4>().0.iter().filter(|p| p[0] > 100).count();
        assert_eq!(top == 48, near_start, "EXIF {exif}");
    }
}

#[test]
fn exposure_and_saturation_work() {
    let source = image(16, 16, Some(Cfa::rggb()), |_, _| [0.2, 0.1, 0.05]);
    let render = |edit| develop(&Engine::cpu(), &source, None, &edit).data[..3].to_vec();
    let base = render(EditState::default());
    let bright = render(EditState { exposure: 1.0, ..Default::default() });
    assert!(base.iter().zip(&bright).all(|(a, b)| a < b));
    let gray = render(EditState { saturation: -100.0, ..Default::default() });
    assert!(gray[0].abs_diff(gray[1]) <= 1 && gray[1].abs_diff(gray[2]) <= 1, "{gray:?}");
    let shot = ColorInfo::new(&source).as_shot();
    let white_balance = Some(WhiteBalance { kelvin: shot.kelvin * 1.4, ..shot });
    let warm = render(EditState { white_balance, ..Default::default() });
    assert!(warm[0] > base[0] && warm[2] < base[2]);
}

/// The region for zooming must exactly match that part of the whole picture.
#[test]
fn region_equals_part_of_full_image() {
    let source = image(120, 90, Some(Cfa::rggb()), detailed);
    let edit = EditState {
        exposure: 0.5,
        shadows: 40.0,
        texture: 50.0,
        noise: NoiseEdit { luminance: 40.0, ..Default::default() },
        vignette: Vignette { amount: -50.0, ..Default::default() },
        grain: Grain { amount: 30.0, ..Default::default() },
        ..Default::default()
    };
    let region = Rect { x: 37, y: 11, width: 50, height: 41 };
    let cpu = Engine::cpu();
    for engine in [Some(&cpu), gpu()].into_iter().flatten() {
        let prepared = engine.prepare(&source, &Geometry::plain(&source), &[], None).unwrap();
        let full = prepared.render(&edit).unwrap();
        let part = prepared.render_region(&edit, region).unwrap();
        assert_eq!((part.width, part.height), (50, 41));
        for y in 0..region.height {
            let start = ((region.y + y) * 120 + region.x) * 4;
            assert_eq!(part.data[y * 200..][..200], full.data[start..][..200], "row {y}, {}", engine.name());
        }
        assert!(prepared.render_region(&edit, Rect { x: 100, ..region }).is_err());
    }
}

/// Rotation, crop and lens grid: both backends agree, also when shrunk.
#[test]
fn geometry_matches_on_both_backends() {
    let Some(gpu) = gpu() else { return };
    let mut source = image(400, 300, Some(Cfa::rggb()), |x, y| {
        let (x, y) = (x as f32, y as f32);
        std::array::from_fn(|c| 0.4 + 0.3 * (x * 0.11 + y * 0.05 + c as f32).sin())
    });
    source.crop = Rect { x: 6, y: 4, width: 388, height: 292 };
    let step = 32.0;
    let (columns, rows) = (14, 11);
    let nodes = (0..rows * columns)
        .map(|i| {
            let (x, y) = ((i % columns) as f32 * step, (i / columns) as f32 * step);
            let r2 = ((x - 194.0).powi(2) + (y - 146.0).powi(2)) / 60_000.0;
            let at = |k: f32| [194.0 + (x - 194.0) * (0.9 + k * r2), 146.0 + (y - 146.0) * (0.9 + k * r2)];
            let (r, g, b) = (at(0.041), at(0.04), at(0.039));
            [r[0], r[1], g[0], g[1], b[0], b[1], 1.0 + 0.3 * r2, 0.0]
        })
        .collect();
    let warp = std::sync::Arc::new(WarpGrid { step, columns, rows, nodes });
    let rect = CropRect { cx: 0.45, cy: 0.55, width: 0.6, height: 0.5 };
    for (exif, crop) in [
        (1, CropEdit { angle: 7.5, rect: Some(rect), ..Default::default() }),
        (6, CropEdit { angle: -3.0, turns: 1, flip: true, ..Default::default() }),
        (8, CropEdit { turns: 3, rect: Some(rect), ..Default::default() }),
        (1, CropEdit { vertical: -60.0, horizontal: 25.0, angle: 2.0, ..Default::default() }),
        (6, CropEdit { vertical: 45.0, rect: Some(rect), ..Default::default() }),
    ] {
        source.orientation = Orientation::from_exif(exif);
        for warp in [None, Some(warp.clone())] {
            let backdrop = Geometry::backdrop(&source, &crop, warp.clone());
            let geometry = Geometry::new(&source, &crop, warp);
            for (geometry, max_edge) in [(&geometry, None), (&geometry, Some(90)), (&backdrop, Some(250))] {
                let render = |engine: &Engine| {
                    engine
                        .prepare(&source, geometry, &[], max_edge)
                        .unwrap()
                        .render(&EditState::default())
                        .unwrap()
                };
                let (a, b) = (render(gpu), render(&Engine::cpu()));
                assert_eq!((a.width, a.height), (b.width, b.height));
                let max = a.data.iter().zip(&b.data).map(|(a, b)| a.abs_diff(*b)).max().unwrap();
                assert!(max <= 2, "deviation {max} with EXIF {exif}, {crop:?}, {max_edge:?}");
            }
        }
    }
}

/// The crop must show the right place, also after turning and mirroring.
#[test]
fn crop_and_turns_show_the_right_place() {
    // Bright spot in the bottom right quarter.
    let source = image(80, 40, None, |x, y| if x >= 60 && y >= 30 { [0.8; 3] } else { [0.0; 3] });
    let mut crop = CropEdit {
        rect: Some(CropRect { cx: 0.875, cy: 0.875, width: 0.25, height: 0.25 }),
        ..Default::default()
    };
    let bright = |crop: &CropEdit| {
        let prepared =
            Engine::cpu().prepare(&source, &Geometry::new(&source, crop, None), &[], None).unwrap();
        let out = prepared.render(&EditState::default()).unwrap();
        let count = out.data.as_chunks::<4>().0.iter().filter(|p| p[0] > 100).count();
        (out.width, out.height, count)
    };
    assert_eq!(bright(&crop), (20, 10, 200));
    crop.rotate(true);
    assert_eq!(bright(&crop), (10, 20, 200));
    crop.mirror();
    assert_eq!(bright(&crop), (10, 20, 200));
    crop.rotate(true);
    assert_eq!(bright(&crop), (20, 10, 200));
    crop.rotate(false);
    crop.rotate(false);
    assert_eq!(bright(&crop), (20, 10, 200));
}

#[test]
fn highlights_and_shadows_act_on_their_range() {
    // Dark area on the left, bright one on the right.
    let source = image(200, 100, Some(Cfa::rggb()), |x, _| if x < 100 { [0.01; 3] } else { [0.6; 3] });
    let prepared = Engine::cpu().prepare(&source, &Geometry::plain(&source), &[], None).unwrap();
    let levels = |edit: EditState| {
        let out = prepared.render(&edit).unwrap();
        [40, 160].map(|x| i32::from(out.data[(50 * 200 + x) * 4 + 1]))
    };
    let base = levels(EditState::default());
    let shadows = levels(EditState { shadows: 100.0, ..Default::default() });
    assert!(shadows[0] > base[0] + 20 && (shadows[1] - base[1]).abs() <= 1, "{base:?} {shadows:?}");
    let highlights = levels(EditState { highlights: -100.0, ..Default::default() });
    assert!(highlights[1] < base[1] - 20 && (highlights[0] - base[0]).abs() <= 1, "{base:?} {highlights:?}");
}

#[test]
fn clipped_highlights_stay_white_with_any_white_balance() {
    let source = image(32, 32, Some(Cfa::rggb()), |_, _| [5.0; 3]);
    for kelvin in [3000.0, 12000.0] {
        let white_balance = Some(WhiteBalance { kelvin, tint: 40.0 });
        let out = develop(&Engine::cpu(), &source, None, &EditState { white_balance, ..Default::default() });
        assert_eq!(out.data[..3], [255; 3]);
    }
}

/// The eyedropper turns a colored area gray.
#[test]
fn picked_color_becomes_neutral() {
    let source = image(64, 64, Some(Cfa::rggb()), |_, _| [0.3, 0.2, 0.12]);
    let prepared = Engine::cpu().prepare(&source, &Geometry::plain(&source), &[], None).unwrap();
    let white_balance = Some(prepared.color().from_neutral(prepared.camera_color(0.5, 0.5)));
    let out = prepared.render(&EditState { white_balance, ..Default::default() }).unwrap();
    let p = &out.data[(32 * 64 + 32) * 4..][..3];
    assert!(p[0].abs_diff(p[1]) <= 3 && p[2].abs_diff(p[1]) <= 3, "{p:?}");
}

/// A trapezoid, as it appears when looking up, becomes rectangular again.
#[test]
fn perspective_makes_converging_lines_parallel() {
    // Vertical stripes converging towards the top.
    let source = image(600, 400, None, |x, y| {
        let squeeze = 0.8 + 0.2 * y as f32 / 400.0;
        let position = (x as f32 + 0.5 - 300.0) / squeeze;
        if (position / 60.0).floor() as i32 % 2 == 0 { [0.7; 3] } else { [0.05; 3] }
    });
    // How far the edge near x moves between top and bottom.
    let slant = |vertical: f32| {
        let crop = CropEdit { vertical, ..Default::default() };
        let geometry = Geometry::new(&source, &crop, None);
        let out = Engine::cpu()
            .prepare(&source, &geometry, &[], None)
            .unwrap()
            .render(&EditState::default())
            .unwrap();
        let edge = |y: u32| {
            let row = |x: u32| i32::from(out.data[((y * out.width + x) * 4) as usize]);
            let start = out.width * 3 / 4;
            (start..out.width - 1).find(|x| (row(*x) - 128) * (row(x + 1) - 128) <= 0).unwrap() as i32
        };
        (edge(out.height / 10) - edge(out.height * 9 / 10)).abs()
    };
    let best = (-60..=0).map(|v| slant(v as f32)).min().unwrap();
    assert!(slant(0.0) > 10 && best <= 1, "before {}, after {best}", slant(0.0));
}

/// Sensor image with noise as for high ISO.
fn noisy(size: usize, slope: f32, floor: f32, scene: impl Fn(usize, usize) -> [f32; 3]) -> SourceImage {
    let mut source = image(size, size, Some(Cfa::rggb()), scene);
    let mut random = 12345u32;
    let mut uniform = || {
        random ^= random << 13;
        random ^= random >> 17;
        random ^= random << 5;
        (random as f32 / u32::MAX as f32).max(1e-7)
    };
    let Pixels::Mosaic { data, .. } = &mut source.pixels else { unreachable!() };
    for v in data {
        let normal = (-2.0 * uniform().ln()).sqrt() * (std::f32::consts::TAU * uniform()).cos();
        *v += normal * (slope * v.max(0.0) + floor).sqrt();
    }
    source
}

/// Deviation of brightness and color in a square of the finished picture.
fn spread(image: &Rgba8Image, x0: usize, y0: usize, size: usize) -> (f32, f32) {
    let (mut luma, mut chroma) = (Vec::new(), Vec::new());
    for y in y0..y0 + size {
        for x in x0..x0 + size {
            let p = &image.data[(y * image.width as usize + x) * 4..][..3];
            let [r, g, b] = [0, 1, 2].map(|c| f32::from(p[c]));
            luma.push(0.3 * r + 0.6 * g + 0.1 * b);
            chroma.push(r - b);
        }
    }
    let deviation = |v: &[f32]| {
        let mean = v.iter().sum::<f32>() / v.len() as f32;
        (v.iter().map(|x| (x - mean).powi(2)).sum::<f32>() / v.len() as f32).sqrt()
    };
    (deviation(&luma), deviation(&chroma))
}

#[test]
fn noise_reduction_smooths_areas_and_keeps_edges() {
    // Dark area on the left, bright one on the right with a hard edge in the middle.
    let source = noisy(640, 3e-3, 2e-5, |x, _| if x < 320 { [0.05; 3] } else { [0.35; 3] });
    let render = |luminance: f32, color: f32| {
        let noise = NoiseEdit { luminance, color: Some(color), ..Default::default() };
        let sharpening = Sharpening { amount: Some(0.0), ..Default::default() };
        develop(&Engine::cpu(), &source, None, &EditState { noise, sharpening, ..Default::default() })
    };
    let (raw, color, both) = (render(0.0, 0.0), render(0.0, 50.0), render(60.0, 50.0));
    for x in [80, 420] {
        let [a, b, c] = [&raw, &color, &both].map(|i| spread(i, x, 200, 120));
        assert!(b.1 < a.1 * 0.35, "color noise {a:?} {b:?}");
        assert!(b.0 > a.0 * 0.7, "luminance stays without its slider {a:?} {b:?}");
        assert!(c.0 < a.0 * 0.4, "luminance noise {a:?} {c:?}");
    }
    // The edge stays sharp: most of the step lies on a few pixels.
    let at = |x: usize| {
        let rows = 100..540;
        let n = rows.len() as f32;
        rows.map(|y| f32::from(both.data[(y * 640 + x) * 4 + 1])).sum::<f32>() / n
    };
    let (step, whole) = (at(322) - at(317), at(400) - at(240));
    assert!(step > whole * 0.85, "{step} of {whole}");
}

#[test]
fn sharpening_acts_on_edges_not_on_noise() {
    let source = noisy(512, 1e-3, 1e-5, |x, _| if x / 32 % 2 == 0 { [0.12; 3] } else { [0.3; 3] });
    let render = |amount: f32| {
        let sharpening = Sharpening { amount: Some(amount), ..Default::default() };
        let noise = NoiseEdit { color: Some(0.0), ..Default::default() };
        develop(&Engine::cpu(), &source, None, &EditState { sharpening, noise, ..Default::default() })
    };
    let (soft, sharp) = (render(0.0), render(100.0));
    let mean = |image: &Rgba8Image, x: usize| {
        (100..400).map(|y| f32::from(image.data[(y * 512 + x) * 4 + 1])).sum::<f32>() / 300.0
    };
    let step = |image: &Rgba8Image| mean(image, 256 + 33) - mean(image, 256 + 30);
    assert!(step(&sharp) > step(&soft) * 1.05, "{} {}", step(&soft), step(&sharp));
    let (a, b) = (spread(&soft, 262, 200, 20).0, spread(&sharp, 262, 200, 20).0);
    assert!(b < a * 1.9, "noise {a} becomes {b}");
}

#[test]
fn mixer_changes_only_its_color() {
    let colors = [[0.5, 0.08, 0.06], [0.08, 0.35, 0.1], [0.06, 0.12, 0.5], [0.2; 3]];
    let mut source = image(128, 32, None, |x, _| colors[x / 32].map(|v| v));
    source.needs_base_curve = false;
    let mut edit = EditState::default();
    edit.mixer.saturation[5] = -100.0;
    let render = |edit: &EditState| develop(&Engine::cpu(), &source, None, edit);
    let (before, after) = (render(&EditState::default()), render(&edit));
    let pixel = |i: &Rgba8Image, n: usize| -> [i32; 3] {
        std::array::from_fn(|c| i32::from(i.data[(16 * 128 + n * 32 + 16) * 4 + c]))
    };
    for n in [0, 1, 3] {
        let (a, b) = (pixel(&before, n), pixel(&after, n));
        assert!(a.iter().zip(b).all(|(a, b)| (a - b).abs() <= 2), "color {n}: {a:?} {b:?}");
    }
    let blue = pixel(&after, 2);
    assert!(blue.iter().max().unwrap() - blue.iter().min().unwrap() < 25, "{blue:?}");
}

#[test]
fn dehaze_restores_contrast() {
    // A scene with black and colors behind a uniform veil.
    let clear = |x: usize, y: usize| {
        [[0.02, 0.02, 0.02], [0.3, 0.05, 0.04], [0.05, 0.2, 0.05]][(x / 40 + y / 40) % 3]
    };
    let source =
        image(480, 360, None, |x, y| if y < 40 { [0.8; 3] } else { clear(x, y).map(|v| v * 0.5 + 0.4) });
    let range = |dehaze: f32| {
        let out = develop(&Engine::cpu(), &source, None, &EditState { dehaze, ..Default::default() });
        let mut values: Vec<u8> = out.data[480 * 4 * 100..].as_chunks::<4>().0.iter().map(|p| p[1]).collect();
        values.sort_unstable();
        i32::from(values[values.len() * 95 / 100]) - i32::from(values[values.len() / 20])
    };
    assert!(range(80.0) > range(0.0) * 3 / 2, "{} {}", range(0.0), range(80.0));
    assert!(range(-80.0) < range(0.0));
}

/// Purple disappears next to hard edges, a purple area stays purple.
#[test]
fn defringe_spares_purple_areas() {
    let purple = [0.3, 0.12, 0.35];
    let mut source = image(256, 64, None, |x, _| match x {
        0..60 => [0.9; 3],
        60..63 => purple,
        63..128 => [0.03; 3],
        _ => purple,
    });
    source.needs_base_curve = false;
    let render = |defringe: f32| {
        let lens = LensEdit { defringe, ..Default::default() };
        develop(&Engine::cpu(), &source, None, &EditState { lens, ..Default::default() })
    };
    let (before, after) = (render(0.0), render(100.0));
    let excess = |i: &Rgba8Image, x: usize| {
        let p = &i.data[(32 * 256 + x) * 4..][..3];
        i32::from(p[0].min(p[2])) - i32::from(p[1])
    };
    assert!(excess(&after, 61) * 4 < excess(&before, 61), "{} {}", excess(&before, 61), excess(&after, 61));
    assert!((excess(&after, 200) - excess(&before, 200)).abs() <= 1);
}

fn part(combine: Combine, shape: Shape) -> MaskPart {
    MaskPart { combine, inverted: false, shape }
}

fn stroke(points: &[[f32; 2]], radius: f32) -> Stroke {
    Stroke { erase: false, radius, feather: 60.0, flow: 80.0, points: points.to_vec() }
}

/// Contains every kind of mask, every combination and every slider.
fn masked() -> EditState {
    let brush = Shape::Brush {
        strokes: vec![
            stroke(&[[0.2, 0.2], [0.5, 0.4], [0.7, 0.2]], 0.12),
            Stroke { erase: true, ..stroke(&[[0.45, 0.35]], 0.06) },
        ],
    };
    let radial = Shape::Radial { center: [0.6, 0.4], radius: [0.35, 0.2], angle: 30.0, feather: 50.0 };
    // Found by a model: a soft ramp from left to right.
    let found = {
        use base64::Engine;
        let ramp = image::GrayImage::from_fn(90, 60, |x, y| image::Luma([(x * 2 + y) as u8]));
        let mut file = std::io::Cursor::new(Vec::new());
        ramp.write_to(&mut file, image::ImageFormat::Png).unwrap();
        let text = base64::engine::general_purpose::STANDARD.encode(file.into_inner());
        Shape::Picture { of: rd_core::Motif::Object, mask: rd_core::MaskPicture(text.into()) }
    };
    let masks = vec![
        Mask {
            parts: vec![
                part(Combine::Add, Shape::Linear { from: [0.1, 0.1], to: [0.8, 0.5] }),
                part(Combine::Subtract, brush),
            ],
            adjust: LocalAdjust {
                exposure: 1.2,
                contrast: 30.0,
                highlights: -60.0,
                shadows: 50.0,
                temperature: 60.0,
                texture: 70.0,
                noise: 50.0,
                ..Default::default()
            },
            ..Default::default()
        },
        Mask {
            inverted: true,
            amount: 150.0,
            parts: vec![
                part(Combine::Add, radial),
                part(Combine::Intersect, Shape::Luminance { low: 30.0, high: 75.0, feather: 25.0 }),
                part(Combine::Subtract, found.clone()),
            ],
            adjust: LocalAdjust {
                whites: 30.0,
                blacks: -20.0,
                clarity: 50.0,
                dehaze: 30.0,
                tint: -40.0,
                saturation: -50.0,
                sharpness: 60.0,
                ..Default::default()
            },
            ..Default::default()
        },
        Mask {
            parts: vec![MaskPart {
                inverted: true,
                ..part(Combine::Add, Shape::Color { sample: [0.1, 0.05], range: 50.0 })
            }],
            adjust: LocalAdjust {
                color_hue: 200.0,
                color_strength: 70.0,
                dehaze: -40.0,
                ..Default::default()
            },
            ..Default::default()
        },
    ];
    let spot = |mode, points: &[[f32; 2]], offset| Spot {
        mode,
        points: points.to_vec(),
        radius: 0.05,
        feather: 40.0,
        opacity: 90.0,
        offset,
        fill: None,
    };
    let spots = vec![
        spot(SpotMode::Heal, &[[0.3, 0.3]], [0.2, 0.1]),
        spot(SpotMode::Clone, &[[0.6, 0.5], [0.8, 0.55]], [-0.3, -0.1]),
    ];
    EditState { masks, spots, exposure: 0.2, ..Default::default() }
}

fn only(shape: Shape, adjust: LocalAdjust) -> EditState {
    let mask = Mask { parts: vec![part(Combine::Add, shape)], adjust, ..Default::default() };
    EditState { masks: vec![mask], ..Default::default() }
}

fn green(image: &Rgba8Image, x: usize, y: usize) -> i32 {
    i32::from(image.data[(y * image.width as usize + x) * 4 + 1])
}

/// A mask stays with the subject even if the photo is rotated, mirrored or cropped.
#[test]
fn masks_stick_to_the_photo() {
    let mut source = image(400, 300, None, |_, _| [0.2; 3]);
    source.needs_base_curve = false;
    let brighter = LocalAdjust { exposure: 1.5, ..Default::default() };
    let dot = Shape::Brush { strokes: vec![Stroke { flow: 100.0, ..stroke(&[[0.25, 0.25]], 0.05) }] };
    let mut edit = only(dot, brighter);
    // Center of the spot in pixels, measured by brightness.
    let center = |edit: &EditState| {
        let geometry = Geometry::new(&source, &edit.crop, None);
        let out = Engine::cpu().prepare(&source, &geometry, &[], None).unwrap().render(edit).unwrap();
        let (w, h) = (out.width as usize, out.height as usize);
        let base = green(&out, w - 1, h - 1).min(green(&out, 0, 0));
        let (mut sum, mut n) = ([0.0; 2], 0.0);
        for y in 0..h {
            for x in 0..w {
                let v = (green(&out, x, y) - base) as f32;
                (sum[0], sum[1], n) = (sum[0] + v * x as f32, sum[1] + v * y as f32, n + v);
            }
        }
        let expected = geometry.from_photo([0.25, 0.25]).unwrap();
        let found = [sum[0] / n + 0.5, sum[1] / n + 0.5];
        let off = (found[0] - expected[0] * w as f32).hypot(found[1] - expected[1] * h as f32);
        assert!(off < 1.0, "{found:?} instead of {expected:?} in {w}x{h}");
    };
    center(&edit);
    edit.crop.rotate(true);
    center(&edit);
    edit.crop.mirror();
    edit.crop.angle = 8.0;
    center(&edit);
    edit.crop.rect = Some(CropRect { cx: 0.6, cy: 0.4, width: 0.7, height: 0.6 });
    center(&edit);
}

#[test]
fn ranges_select_by_brightness_and_color() {
    let colors = [[0.02; 3], [0.7; 3], [0.5, 0.06, 0.05], [0.05, 0.1, 0.5]];
    let mut source = image(256, 64, None, |x, _| colors[x / 64]);
    source.needs_base_curve = false;
    let prepared = Engine::cpu().prepare(&source, &Geometry::plain(&source), &[], None).unwrap();
    let plain = prepared.render(&EditState::default()).unwrap();
    let darker = LocalAdjust { exposure: -1.0, ..Default::default() };
    let changed = |shape: Shape| {
        let out = prepared.render(&only(shape, darker)).unwrap();
        [32, 96, 160, 224].map(|x| green(&plain, x, 32) - green(&out, x, 32) > 5)
    };
    let bright = Shape::Luminance { low: 70.0, high: 100.0, feather: 5.0 };
    assert_eq!(changed(bright), [false, true, false, false]);
    let sample = prepared.color_sample(160.0 / 256.0, 0.5);
    assert_eq!(changed(Shape::Color { sample, range: 40.0 }), [false, false, true, false]);
}

/// Two strokes darken more than one, erasing takes it back. Nothing changes outside.
#[test]
fn strokes_build_up_and_erase() {
    let source = image(300, 200, None, |_, _| [0.3; 3]);
    let prepared = Engine::cpu().prepare(&source, &Geometry::plain(&source), &[], None).unwrap();
    let line = Stroke { flow: 50.0, ..stroke(&[[0.2, 0.3], [0.8, 0.3]], 0.1) };
    let erase = Stroke { erase: true, flow: 100.0, ..line.clone() };
    let at = |strokes: Vec<Stroke>, x, y| {
        let edit = only(Shape::Brush { strokes }, LocalAdjust { exposure: -2.0, ..Default::default() });
        green(&prepared.render(&edit).unwrap(), x, y)
    };
    let none = at(vec![], 150, 90);
    let one = at(vec![line.clone()], 150, 90);
    let two = at(vec![line.clone(); 2], 150, 90);
    assert!(none > one + 10 && one > two + 10, "{none} {one} {two}");
    assert_eq!(at(vec![line.clone(), line.clone(), erase], 150, 90), none);
    assert_eq!(at(vec![line; 2], 150, 180), none);
}

#[test]
fn previews_show_every_mask() {
    let source = image(400, 200, None, |_, _| [0.2; 3]);
    let mut edit = only(Shape::Linear { from: [0.4, 0.0], to: [0.6, 0.0] }, LocalAdjust::default());
    edit.masks[0].enabled = false;
    edit.masks.push(Mask { inverted: true, ..edit.masks[0].clone() });
    edit.masks.push(Mask::default());
    let prepared = Engine::cpu().prepare(&source, &Geometry::plain(&source), &[], None).unwrap();
    let previews = prepared.mask_previews(&edit, 80);
    assert_eq!((previews.len(), previews[0].width, previews[0].height), (3, 80, 40));
    let ends = |i: usize| [green(&previews[i], 2, 20), green(&previews[i], 77, 20)];
    assert_eq!([ends(0), ends(1), ends(2)], [[255, 0], [0, 255], [0, 0]]);
}

/// The overlay shows the selected mask even if it does not change anything yet.
#[test]
fn overlay_shows_the_chosen_mask() {
    let source = image(200, 100, None, |_, _| [0.2; 3]);
    let shape = Shape::Linear { from: [0.4, 0.0], to: [0.6, 0.0] };
    let edit = only(shape, LocalAdjust::default());
    for engine in [Some(&Engine::cpu()), gpu()].into_iter().flatten() {
        let prepared = engine.prepare(&source, &Geometry::plain(&source), &[], None).unwrap();
        assert_eq!(prepared.render(&edit).unwrap(), prepared.render(&EditState::default()).unwrap());
        let red = |shown| match prepared
            .picture(&edit, prepared.full(), &Overlay { mask: shown, monitor: None, ..Default::default() })
            .unwrap()
        {
            rd_pipeline::Picture::Cpu(i) => Some([10, 190].map(|x| i32::from(i.data[(50 * 200 + x) * 4]))),
            rd_pipeline::Picture::Gpu(_) => None,
        };
        if let (Some(plain), Some(shown)) = (red(None), red(Some(0))) {
            assert!(shown[0] > plain[0] + 40 && shown[1] == plain[1], "{plain:?} {shown:?}");
        }
    }
}

/// A spot on a gradient disappears, the gradient stays. Without the repair everything is as before.
#[test]
fn healing_removes_a_spot_and_can_be_undone() {
    let scene = |x: usize, y: usize| {
        let ramp = 0.1 + 0.4 * x as f32 / 600.0;
        let far = (x as f32 - 300.0).hypot(y as f32 - 200.0);
        if far < 14.0 { [0.02; 3] } else { [ramp, ramp * 0.9, ramp * 0.7] }
    };
    let clean = |x: usize, _| {
        let ramp = 0.1 + 0.4 * x as f32 / 600.0;
        [ramp, ramp * 0.9, ramp * 0.7]
    };
    let source = image(600, 400, None, scene);
    let wanted = develop(&Engine::cpu(), &image(600, 400, None, clean), None, &EditState::default());
    for engine in [Some(&Engine::cpu()), gpu()].into_iter().flatten() {
        let mut base = engine.load(&source).unwrap();
        let geometry = Geometry::plain(&source);
        let render = |base: &rd_pipeline::Base| {
            base.align(&source, &geometry, None).unwrap().render(&EditState::default()).unwrap()
        };
        let before = render(&base);
        let (points, radius) = (vec![[0.5, 1.0 / 3.0]], 0.035);
        let mut spot = Spot {
            mode: SpotMode::Heal,
            points,
            radius,
            feather: 20.0,
            opacity: 100.0,
            offset: [0.0; 2],
            fill: None,
        };
        spot.offset = base.find_source(&source, &spot).unwrap();
        assert!(spot.offset[0].hypot(spot.offset[1]) > radius * 2.0);
        base.retouch(&source, std::slice::from_ref(&spot)).unwrap();
        let healed = render(&base);
        for (x, y) in [(300, 200), (295, 208), (309, 195)] {
            let (a, b) = (green(&healed, x, y), green(&wanted, x, y));
            assert!((a - b).abs() <= 3, "{x},{y}: {a} instead of {b}");
        }
        // Moving the source replaces only this one repair, removing restores everything.
        base.retouch(&source, &[spot.clone(), Spot { offset: [0.2, 0.0], ..spot }]).unwrap();
        base.retouch(&source, &[]).unwrap();
        assert_eq!(render(&base), before);
    }
}

/// The table for the monitor must give the same colors on both backends.
#[test]
fn monitor_table_matches_on_both_backends() {
    let Some(gpu) = gpu() else { return };
    let source = image(96, 64, None, detailed);
    let size = 9;
    let values = (0..size * size * size)
        .map(|i| [i % size, i / size % size, i / size / size].map(|v| v as f32 / (size - 1) as f32))
        .map(|[r, g, b]| [(r * 0.8 + g * 0.2).powf(1.2), g * 0.9, 1.0 - b * 0.7])
        .collect();
    let monitor = Some(std::sync::Arc::new(rd_core::Lut::new(size, values).unwrap()));
    let edit = EditState::default();
    let mut shown = Vec::new();
    for engine in [&Engine::cpu(), gpu] {
        let prepared = engine.prepare(&source, &Geometry::plain(&source), &[], None).unwrap();
        let overlay = Overlay { mask: None, monitor: monitor.clone(), ..Default::default() };
        shown.push(match prepared.picture(&edit, prepared.full(), &overlay).unwrap() {
            Picture::Cpu(image) => image,
            Picture::Gpu(texture) => prepared.read_back(&texture).unwrap(),
        });
        // Exports never contain it.
        assert_ne!(prepared.render(&edit).unwrap(), shown[shown.len() - 1]);
    }
    let worst = shown[0].data.iter().zip(&shown[1].data).map(|(a, b)| a.abs_diff(*b)).max();
    assert!(worst.unwrap() <= 2, "{worst:?}");
}

/// A print must look the same on both backends, and colors outside of sRGB have to reach its table.
#[test]
fn proofs_match_on_both_backends() {
    let source = image(96, 64, None, detailed);
    let size = 17;
    let at = |i: usize| [i % size, i / size % size, i / size / size].map(|v| v as f32 / (size - 1) as f32);
    // What the table gets, and as distance how far red and blue are apart.
    let plain = (0..size * size * size).map(at).map(|[r, g, b]| [r, g, b, 4.0 * (r - b).abs()]).collect();
    let table = std::sync::Arc::new(rd_core::Lut::with_fourth(size, plain).unwrap());
    let edit = EditState {
        saturation: 60.0,
        grading: Grading {
            shadows: Tint { hue: 250.0, saturation: 40.0, luminance: 0.0 },
            ..Default::default()
        },
        grain: Grain { amount: 30.0, size: 40.0 },
        ..Default::default()
    };
    for mark in [false, true] {
        let mut shown = Vec::new();
        for engine in [Some(&Engine::cpu()), gpu()].into_iter().flatten() {
            let prepared = engine.prepare(&source, &Geometry::plain(&source), &[], None).unwrap();
            let proof = Some(rd_pipeline::Proof { table: table.clone(), mark });
            let overlay = Overlay { proof, ..Default::default() };
            shown.push(match prepared.picture(&edit, prepared.full(), &overlay).unwrap() {
                Picture::Cpu(image) => image,
                Picture::Gpu(texture) => prepared.read_back(&texture).unwrap(),
            });
        }
        let marked = shown[0].data.as_chunks::<4>().0.iter().filter(|p| p[..3] == [255, 0, 217]).count();
        assert_eq!(marked > 50, mark, "{marked}");
        if let [cpu, gpu] = &shown[..] {
            // Right at the limit a pixel may be marked on only one of them.
            let pixels = cpu.data.as_chunks::<4>().0.iter().zip(gpu.data.as_chunks::<4>().0);
            let off = pixels.filter(|(a, b)| a.iter().zip(*b).any(|(a, b)| a.abs_diff(*b) > 2)).count();
            assert!(off <= if mark { 20 } else { 0 }, "{off}");
        }
        if !mark {
            // In sRGB, nothing would be stronger than its own primaries, which are paler in Rec.2020.
            let strongest = |p: &[u8; 4]| p[..3].iter().max().unwrap() - p[..3].iter().min().unwrap();
            assert!(shown[0].data.as_chunks::<4>().0.iter().map(strongest).max().unwrap() > 120);
        }
    }
}

#[test]
fn clipping_is_marked_on_both_backends() {
    let colors = [[0.0; 3], [0.2; 3], [6.0; 3]];
    let source = image(288, 64, None, |x, _| colors[x / 96]);
    let clipping = rd_pipeline::Clipping { shadows: true, highlights: true };
    for engine in [Some(&Engine::cpu()), gpu()].into_iter().flatten() {
        let prepared = engine.prepare(&source, &Geometry::plain(&source), &[], None).unwrap();
        let overlay = Overlay { clipping, ..Default::default() };
        let shown = match prepared.picture(&EditState::default(), prepared.full(), &overlay).unwrap() {
            Picture::Cpu(image) => image,
            Picture::Gpu(texture) => prepared.read_back(&texture).unwrap(),
        };
        let pixel = |x: usize| <[u8; 3]>::try_from(&shown.data[(32 * 288 + x) * 4..][..3]).unwrap();
        assert!(pixel(48)[2] > 200 && pixel(48)[0] < 60, "{:?}", pixel(48));
        assert!(pixel(144)[0].abs_diff(pixel(144)[2]) < 3, "{:?}", pixel(144));
        assert!(pixel(240)[0] > 200 && pixel(240)[2] < 60, "{:?}", pixel(240));
    }
}

/// Automatic values bring dark, bright and flat photos close together, and are stable.
#[test]
fn automatic_light_balances_the_brightness() {
    let mean = |image: &Rgba8Image| {
        image.data.as_chunks::<4>().0.iter().map(|p| f32::from(p[1])).sum::<f32>()
            / (image.data.len() / 4) as f32
            / 255.0
    };
    // A gradient with some structure, in different brightness.
    let scene = |gain: f32| {
        image(300, 200, None, move |x, y| {
            let v = gain * (0.02 + 0.6 * (x as f32 / 300.0).powi(2) + 0.05 * ((y / 20) % 2) as f32);
            [v, v * 0.95, v * 0.9]
        })
    };
    let results = [0.12, 0.5, 1.6].map(|gain| {
        let source = scene(gain);
        let prepared = Engine::cpu().prepare(&source, &Geometry::plain(&source), &[], None).unwrap();
        let light = prepared.auto_light(&EditState::default());
        // Values set before do not matter.
        let mut edit = EditState { exposure: 2.0, blacks: -50.0, ..Default::default() };
        assert_eq!(prepared.auto_light(&edit), light);
        let before = mean(&prepared.thumbnail(&EditState::default()));
        light.apply(&mut edit);
        (light.exposure, before, mean(&prepared.thumbnail(&edit)))
    });
    let [(dark, dark_before, dark_after), (_, _, normal), (bright, _, bright_after)] = results;
    assert!(dark > 0.8 && bright < 0.0, "{results:?}");
    assert!(dark_after > dark_before * 1.5 && dark_after < normal + 0.05, "{results:?}");
    assert!((bright_after - normal).abs() < 0.2, "{results:?}");
}

#[test]
fn automatic_white_balance_removes_a_cast() {
    // Gray areas of different brightness and some strong colors, in warm light.
    let light = [1.1, 1.0, 0.8];
    let tint = move |c: [f32; 3]| std::array::from_fn(|i| c[i] * light[i]);
    let source = image(240, 160, None, |x, y| {
        let v = 0.1 + 0.4 * (y as f32 / 160.0);
        tint(if x < 170 { [v; 3] } else { [v, v * 0.15, v * 0.1] })
    });
    let prepared = Engine::cpu().prepare(&source, &Geometry::plain(&source), &[], None).unwrap();
    let edit = EditState { white_balance: prepared.auto_white_balance(), ..Default::default() };
    let shown = prepared.thumbnail(&edit);
    let p = &shown.data[(80 * shown.width as usize + 60) * 4..][..3];
    let cast = |p: &[u8]| p[0].abs_diff(p[1]).max(p[2].abs_diff(p[1]));
    let plain = prepared.thumbnail(&EditState::default());
    let old = &plain.data[(80 * shown.width as usize + 60) * 4..][..3];
    // A little of the mood remains on purpose.
    assert!(cast(p) * 2 < cast(old), "{old:?} {p:?}");

    // Nothing gray at all.
    let red = image(120, 80, None, |_, _| [0.5, 0.05, 0.04]);
    let prepared = Engine::cpu().prepare(&red, &Geometry::plain(&red), &[], None).unwrap();
    assert_eq!(prepared.auto_white_balance(), None);
}

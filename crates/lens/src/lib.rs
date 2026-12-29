//! Lens correction with the database and methods of Lensfun.
//!
//! Lensfun only computes a coarse grid. The pipeline has to apply it, on GPU or CPU.

mod fringes;

use std::sync::{Arc, LazyLock};

use lensfun::{Camera, Database, Lens, Modifier};
use lrc_core::{EditState, Geometry, PhotoInfo, SourceImage, WarpGrid};

/// Distance of the grid nodes in pixels. The error in between is far below 0.1 pixels.
const STEP: usize = 32;

static DATABASE: LazyLock<Option<Database>> = LazyLock::new(|| Database::load_bundled().ok());

/// Name of the detected lens profile.
pub fn detect(info: &PhotoInfo) -> Option<String> {
    find(info, None).map(|(_, lens)| lens.model.clone())
}

/// All profiles that fit the camera, alphabetically. All of them for an unknown camera.
pub fn profiles(info: &PhotoInfo) -> Vec<String> {
    let Some(database) = &*DATABASE else { return Vec::new() };
    let mut names: Vec<String> =
        database.find_lenses(camera(database, info), "").iter().map(|l| l.model.clone()).collect();
    names.sort_by_key(|n| n.to_lowercase());
    names.dedup();
    names
}

/// Whether the correction is turned on for this picture.
pub fn is_enabled(image: &SourceImage, edit: &EditState) -> bool {
    edit.lens.enabled.unwrap_or(image.needs_base_curve)
}

/// Whether color fringes are removed. Independent of the lens profile.
pub fn removes_fringes(image: &SourceImage, edit: &EditState) -> bool {
    edit.lens.fringes.unwrap_or(image.needs_base_curve)
}

/// Crop, rotation, perspective and lens correction of a picture according to the sliders.
pub fn geometry(image: &SourceImage, edit: &EditState) -> Geometry {
    Geometry::new(image, &edit.crop, warp(image, edit).map(Arc::new))
}

/// Like [`geometry`], but the whole picture without frame and fine rotation.
pub fn backdrop(image: &SourceImage, edit: &EditState) -> Geometry {
    Geometry::backdrop(image, &edit.crop, warp(image, edit).map(Arc::new))
}

/// How much smaller the sensor of the camera is than full frame, if Lensfun knows it.
pub fn crop_factor(info: &PhotoInfo) -> Option<f32> {
    camera(DATABASE.as_ref()?, info).map(|c| c.crop_factor)
}

fn camera<'a>(database: &'a Database, info: &PhotoInfo) -> Option<&'a Camera> {
    // The cleaned-up name is missing for some models, such as "EOS R6m2" instead of "EOS R6 Mark II".
    // DNG files only contain the cleaned-up one, so it is shortened the same way.
    let short = [(" Mark III", "m3"), (" Mark II", "m2"), (" Mark IV", "m4")]
        .into_iter()
        .find_map(|(long, short)| info.model.strip_suffix(long).map(|m| format!("{m}{short}")));
    [Some(&info.exif_model), Some(&info.model), short.as_ref()]
        .into_iter()
        .flatten()
        .filter(|model| !model.is_empty())
        .find_map(|model| database.find_cameras(Some(&info.make), model).into_iter().next())
}

fn find(info: &PhotoInfo, chosen: Option<&str>) -> Option<(f32, &'static Lens)> {
    let database = DATABASE.as_ref()?;
    let camera = camera(database, info);
    let crop = camera.map(|c| c.crop_factor);
    if let Some(name) = chosen {
        let lens = database.find_lenses(camera, "").into_iter().find(|l| l.model == name)?;
        return Some((crop.unwrap_or(lens.crop_factor), lens));
    }
    let name = info.lens.as_deref().unwrap_or("").trim();
    let found = database.find_lenses(Some(camera?), name);
    match (name.is_empty(), found.as_slice()) {
        // Without a lens name only for a fixed lens, otherwise it would be a guess.
        (true, [lens]) | (false, [lens, ..]) => Some((crop?, lens)),
        _ => None,
    }
}

fn warp(image: &SourceImage, edit: &EditState) -> Option<WarpGrid> {
    let (width, height) = (image.crop.width, image.crop.height);
    let fringes = removes_fringes(image, edit);
    // Measured in the photo is more precise than any profile and works without one.
    let measured = fringes.then(|| *image.fringes.get_or_init(|| fringes::measure(image))).flatten();

    let profile = image.info.focal_length.and_then(|focal| {
        let (crop_factor, lens) = find(&image.info, edit.lens.profile.as_deref())?;
        // `reverse = false` corrects, `true` would imitate the errors of the lens. The examples in
        // the library's documentation claim the opposite, the source code is unambiguous.
        let modifier = Modifier::new(lens, focal, crop_factor, width as u32, height as u32, false);
        Some((modifier, lens))
    });
    let (mut distorts, mut shifts, mut shades) = (false, false, false);
    let modifier = profile.map(|(mut modifier, lens)| {
        if is_enabled(image, edit) {
            distorts = modifier.enable_distortion_correction(lens);
            // The distance is rarely recorded, 1000 m corresponds to "infinity".
            shades =
                image.info.aperture.is_some_and(|a| modifier.enable_vignetting_correction(lens, a, 1000.0));
        }
        shifts = fringes && measured.is_none() && modifier.enable_tca_correction(lens);
        modifier
    });
    if !distorts && !shifts && !shades && measured.is_none() {
        return None;
    }

    let percent = |v: f32| if v.is_finite() { v.clamp(0.0, 200.0) / 100.0 } else { 1.0 };
    let (distortion, vignetting) = (percent(edit.lens.distortion), percent(edit.lens.vignetting));
    let center = [width as f32 / 2.0, height as f32 / 2.0];
    // Lensfun counts from the center of the first pixel, the pipeline from its corner.
    let undistort = |x: f32, y: f32| {
        let mut p = [x - 0.5, y - 0.5];
        if let Some(modifier) = modifier.as_ref().filter(|_| distorts) {
            modifier.apply_geometry_distortion(x - 0.5, y - 0.5, 1, 1, &mut p);
        }
        [x + (p[0] + 0.5 - x) * distortion, y + (p[1] + 0.5 - y) * distortion]
    };

    // Enlarge so far that no position outside the sensor image is needed.
    let fits = |scale: f32| {
        (0..=64).all(|i| {
            let t = i as f32 / 64.0;
            let (w, h) = (width as f32, height as f32);
            [[t * w, 0.0], [t * w, h], [0.0, t * h], [w, t * h]].into_iter().all(|[x, y]| {
                let p = undistort(center[0] + (x - center[0]) / scale, center[1] + (y - center[1]) / scale);
                p[0] >= -0.5 && p[1] >= -0.5 && p[0] <= w + 0.5 && p[1] <= h + 0.5
            })
        })
    };
    let (mut low, mut high) = (0.8, 2.0);
    for _ in 0..16 {
        let middle = (low + high) / 2.0;
        if fits(middle) { high = middle } else { low = middle }
    }
    let scale = if distorts { high } else { 1.0 };
    let half_diagonal = center[0].hypot(center[1]);

    let (columns, rows) = (width.div_ceil(STEP) + 1, height.div_ceil(STEP) + 1);
    let mut nodes = Vec::with_capacity(columns * rows);
    for row in 0..rows {
        for column in 0..columns {
            let at = |i: usize, c: f32| c + ((i * STEP) as f32 - c) / scale;
            let [x, y] = undistort(at(column, center[0]), at(row, center[1]));
            let mut rgb = [x, y, x, y, x, y];
            let mut light = [1.0f32];
            if let Some(modifier) = &modifier {
                if shifts && modifier.apply_subpixel_distortion(x - 0.5, y - 0.5, 1, 1, &mut rgb) {
                    rgb = rgb.map(|v| v + 0.5);
                }
                if shades {
                    modifier.apply_color_modification_f32(&mut light, x - 0.5, y - 0.5, 1, 1, 1);
                }
            }
            if let Some(shift) = measured {
                let (dx, dy) = ((x - center[0]) / half_diagonal, (y - center[1]) / half_diagonal);
                // `r * (a + b * r²)` outward, the radius is already contained in dx and dy.
                let outward = |[a, b]: [f32; 2]| a + b * (dx * dx + dy * dy);
                let (red, blue) = (outward(shift.red), outward(shift.blue));
                rgb = [x + dx * red, y + dy * red, x, y, x + dx * blue, y + dy * blue];
            }
            let gain = (1.0 + (light[0] - 1.0) * vignetting).clamp(0.1, 8.0);
            nodes.push([rgb[0], rgb[1], rgb[2], rgb[3], rgb[4], rgb[5], gain, 0.0]);
        }
    }
    if nodes.iter().flatten().any(|v| !v.is_finite()) {
        return None;
    }
    Some(WarpGrid { step: STEP as f32, columns, rows, nodes })
}

#[cfg(test)]
mod tests {
    use lrc_core::{Orientation, Pixels, Rect, SRGB_TO_REC2020, XYZ_TO_SRGB};

    use super::*;

    fn info(make: &str, model: &str, exif_model: &str, lens: Option<&str>) -> PhotoInfo {
        PhotoInfo {
            make: make.into(),
            model: model.into(),
            exif_model: exif_model.into(),
            lens: lens.map(Into::into),
            aperture: Some(2.8),
            focal_length: Some(9.0),
            ..Default::default()
        }
    }

    fn image(info: PhotoInfo) -> SourceImage {
        SourceImage {
            width: 5496,
            height: 3672,
            // Without pixels there is nothing to measure, then the profile counts.
            pixels: Pixels::Rgb(Vec::new()),
            white_balance: [1.0; 3],
            to_working: SRGB_TO_REC2020,
            xyz_to_camera: XYZ_TO_SRGB,
            crop: Rect { x: 12, y: 12, width: 5472, height: 3648 },
            orientation: Orientation::default(),
            needs_base_curve: true,
            info,
            fringes: Default::default(),
            noise: Default::default(),
        }
    }

    #[test]
    fn finds_lenses_of_known_cameras() {
        for (info, lens) in [
            (info("Sony", "DSC-RX100M7A", "DSC-RX100M7A", None), "DSC-RX100 VI & compatibles"),
            (info("Sony", "ILCE-6500", "ILCE-6500", Some("FE 70-200mm F4 G OSS")), "FE 70-200mm f/4 G OSS"),
            (
                info("Canon", "EOS R6 Mark II", "Canon EOS R6m2", Some("RF 24-240mm F4-6.3 IS USM")),
                "Canon RF 24-240mm F4-6.3 IS USM",
            ),
            // As written in a DNG.
            (
                info("Canon", "EOS R6 Mark II", "EOS R6 Mark II", Some("RF 24-240mm F4-6.3 IS USM")),
                "Canon RF 24-240mm F4-6.3 IS USM",
            ),
            (
                info("Canon", "EOS 70D", "Canon EOS 70D", Some("EF-S 17-55mm f/2.8 IS USM")),
                "Canon EF-S 17-55mm f/2.8 IS USM",
            ),
        ] {
            assert_eq!(detect(&info).as_deref(), Some(lens));
            assert!(profiles(&info).iter().any(|p| p == lens));
        }
        // Interchangeable lens without a name: do not guess.
        assert_eq!(detect(&info("Sony", "ILCE-6500", "ILCE-6500", None)), None);
        assert_eq!(detect(&info("Unknown", "X", "X", Some("Y"))), None);
    }

    /// Screen and sensor must match in both directions, otherwise masks and repairs are misplaced.
    #[test]
    fn positions_survive_the_round_trip() {
        let image = image(info("Sony", "DSC-RX100M7A", "DSC-RX100M7A", None));
        let mut edit = EditState::default();
        for step in 0..4 {
            let geometry = geometry(&image, &edit);
            for uv in [[0.1, 0.2], [0.5, 0.5], [0.93, 0.88]] {
                for back in [
                    geometry.from_photo(geometry.to_photo(uv)).unwrap(),
                    geometry.from_sensor(geometry.to_sensor(uv)).unwrap(),
                ] {
                    let off = (back[0] - uv[0]).hypot(back[1] - uv[1]);
                    assert!(off < 1e-4, "{step}: {uv:?} {back:?}");
                }
            }
            let [x, y] = geometry.to_sensor([0.5, 0.5]);
            assert!(x > 0.0 && x < 1.0 && y > 0.0 && y < 1.0);
            match step {
                0 => edit.crop.rotate(true),
                1 => edit.crop.mirror(),
                _ => (edit.crop.angle, edit.crop.vertical) = (7.0, 40.0),
            }
        }
    }

    #[test]
    fn grid_stays_inside_the_sensor() {
        let image = image(info("Sony", "DSC-RX100M7A", "DSC-RX100M7A", None));
        let edit = EditState::default();
        let grid = warp(&image, &edit).unwrap();
        // Green at all border nodes inside the picture, the center stays in the center.
        for (i, n) in grid.nodes.iter().enumerate() {
            let (column, row) = (i % grid.columns, i / grid.columns);
            if column * STEP <= 5472 && row * STEP <= 3648 {
                assert!(n[2] > -2.0 && n[2] < 5474.0 && n[3] > -2.0 && n[3] < 3650.0, "{n:?}");
            }
        }
        let middle = grid.nodes[57 * grid.columns + 85];
        assert!((middle[2] - 2720.0).abs() < 8.0 && (middle[3] - 1824.0).abs() < 8.0, "{middle:?}");
        // Corners are brightened more than the center.
        assert!(grid.nodes[0][6] > middle[6]);

        let mut off = edit.clone();
        off.lens.enabled = Some(false);
        off.lens.fringes = Some(false);
        assert!(geometry(&image, &off).warp.is_none());
    }

    #[test]
    fn coarse_grid_is_accurate() {
        let image = image(info("Sony", "DSC-RX100M7A", "DSC-RX100M7A", None));
        let grid = warp(&image, &EditState::default()).unwrap();
        // Midpoint between two nodes against the node of a grid twice as coarse.
        for row in 0..grid.rows {
            for column in (1..grid.columns - 1).step_by(2) {
                let at = |c: usize| grid.nodes[row * grid.columns + c];
                let (a, b, exact) = (at(column - 1), at(column + 1), at(column));
                for i in 0..6 {
                    // At half the step the error is a quarter of that.
                    assert!(((a[i] + b[i]) / 2.0 - exact[i]).abs() / 4.0 < 0.1);
                }
            }
        }
    }
}

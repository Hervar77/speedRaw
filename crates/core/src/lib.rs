//! Shared data types: image data before development and edit parameters. Knows neither UI nor GPU
//! nor file formats.

mod color;
pub mod curve;
mod edit;
mod geometry;
mod local;
mod lut;
mod mix;
pub mod oklab;
mod source;

pub use color::{ColorInfo, KELVIN_RANGE, TINT_RANGE};
pub use edit::{
    AiNoise, CropEdit, CropRect, CurvePoints, Curves, DenoiseModel, EditState, Grading, Grain, LensEdit,
    Mixer, NoiseEdit, PROCESS_VERSION, Parts, Sharpening, Tint, ToneMap, Vignette, WhiteBalance,
};
pub use geometry::{
    Geometry, Plane, WarpGrid, best_crop, crop_corners, crop_fits, fit_crop, oriented_size, project,
};
pub use local::{
    Combine, Fill, LocalAdjust, MAX_MASKS, Mask, MaskPart, MaskPicture, Motif, Point, Shape, Spot, SpotMode,
    Stroke, distance_to_path, distance_to_segment,
};
pub use lut::Lut;
pub use mix::MAX_STRENGTH;
pub use source::{
    Cfa, DETAIL_LEVELS, FringeShift, NoiseProfile, Orientation, PhotoInfo, Pixels, Rect, ShotDetails,
    SourceError, SourceImage,
};

/// Name of the program as shown to the user. The installers in `packaging/` repeat it.
pub const APP_NAME: &str = "RawDeveloper";
/// Shown in the program. The installer for Windows repeats the name.
pub const COPYRIGHT: &str = "Copyright © 2026-2027 by Tobias Frie";
/// Folder name for settings, catalog and cache. Also identifies the window to the desktop.
pub const APP_FOLDER: &str = "raw-developer";

/// XYZ (D65) to linear Rec.2020, the working color space.
pub const XYZ_TO_REC2020: Mat3 = [
    [1.716_651_2, -0.355_670_8, -0.253_366_3],
    [-0.666_684_4, 1.616_481_2, 0.015_768_5],
    [0.017_639_9, -0.042_770_6, 0.942_103_1],
];

/// Linear Rec.2020 to XYZ (D65).
pub const REC2020_TO_XYZ: Mat3 = [
    [0.636_958_05, 0.144_616_9, 0.168_880_98],
    [0.262_700_2, 0.677_998_07, 0.059_301_715],
    [0.0, 0.028_072_693, 1.060_985_1],
];

/// Linear sRGB to linear Rec.2020.
pub const SRGB_TO_REC2020: Mat3 = [
    [0.627_403_9, 0.329_283, 0.043_313_1],
    [0.069_097_3, 0.919_540_4, 0.011_362_3],
    [0.016_391_4, 0.088_013_3, 0.895_595_3],
];

/// Linear Rec.2020 to linear sRGB.
pub const REC2020_TO_SRGB: Mat3 = [
    [1.660_491, -0.587_641_1, -0.072_849_9],
    [-0.124_550_5, 1.132_899_9, -0.008_349_4],
    [-0.018_150_8, -0.100_578_9, 1.118_729_7],
];

/// XYZ (D65) to linear sRGB.
pub const XYZ_TO_SRGB: Mat3 = [
    [3.240_454_2, -1.537_138_5, -0.498_531_4],
    [-0.969_266, 1.876_010_8, 0.041_556],
    [0.055_643_4, -0.204_025_9, 1.057_225_2],
];

/// 3x3 matrix, row by row.
pub type Mat3 = [[f32; 3]; 3];

pub fn mat_mul(a: &Mat3, b: &Mat3) -> Mat3 {
    std::array::from_fn(|r| std::array::from_fn(|c| (0..3).map(|k| a[r][k] * b[k][c]).sum()))
}

pub fn mat_vec(m: &Mat3, v: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|r| m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2])
}

/// `None` if the matrix cannot be inverted.
pub fn mat_inverse(m: &Mat3) -> Option<Mat3> {
    let m: [[f64; 3]; 3] = m.map(|r| r.map(f64::from));
    let cof = |r: usize, c: usize| {
        let (r1, r2) = ((r + 1) % 3, (r + 2) % 3);
        let (c1, c2) = ((c + 1) % 3, (c + 2) % 3);
        m[r1][c1] * m[r2][c2] - m[r1][c2] * m[r2][c1]
    };
    let det: f64 = (0..3).map(|c| m[0][c] * cof(0, c)).sum();
    if !det.is_finite() || det.abs() < 1e-9 {
        return None;
    }
    Some(std::array::from_fn(|r| std::array::from_fn(|c| (cof(c, r) / det) as f32)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_identity(m: Mat3) {
        for (r, row) in m.iter().enumerate() {
            for (c, v) in row.iter().enumerate() {
                let want = if r == c { 1.0 } else { 0.0 };
                assert!((v - want).abs() < 1e-3, "{m:?}");
            }
        }
    }

    #[test]
    fn color_matrices_are_inverse_pairs() {
        assert_identity(mat_mul(&XYZ_TO_REC2020, &REC2020_TO_XYZ));
        assert_identity(mat_mul(&SRGB_TO_REC2020, &REC2020_TO_SRGB));
    }

    #[test]
    fn inverse_undoes_matrix() {
        let inv = mat_inverse(&REC2020_TO_XYZ).unwrap();
        assert_identity(mat_mul(&inv, &REC2020_TO_XYZ));
        assert!(mat_inverse(&[[1.0, 2.0, 3.0]; 3]).is_none());
    }
}

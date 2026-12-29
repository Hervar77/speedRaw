//! White balance: color temperature and tint to camera gains and back.

use crate::{Mat3, SourceImage, WhiteBalance, mat_inverse, mat_vec};

pub const KELVIN_RANGE: std::ops::RangeInclusive<f32> = 2000.0..=15000.0;
pub const TINT_RANGE: std::ops::RangeInclusive<f32> = -150.0..=150.0;
/// Tint steps per unit of distance in the uv diagram, as in the DNG standard.
const TINT_SCALE: f32 = 3000.0;

/// Chromaticity of a black body in CIE 1960 uv (Krystek's approximation).
fn locus(kelvin: f32) -> [f32; 2] {
    let t = f64::from(kelvin);
    let u = (0.860_117_757 + 1.541_182_54e-4 * t + 1.286_412_12e-7 * t * t)
        / (1.0 + 8.424_202_35e-4 * t + 7.081_451_63e-7 * t * t);
    let v = (0.317_398_726 + 4.228_062_45e-5 * t + 4.204_816_91e-8 * t * t)
        / (1.0 - 2.897_418_16e-5 * t + 1.614_560_53e-7 * t * t);
    [u as f32, v as f32]
}

/// Unit vector across the curve, towards green.
fn across(kelvin: f32) -> [f32; 2] {
    let (a, b) = (locus(kelvin * 0.99), locus(kelvin * 1.01));
    let (du, dv) = (b[0] - a[0], b[1] - a[1]);
    let length = du.hypot(dv);
    [-dv / length, du / length].map(|v| if du < 0.0 { -v } else { v })
}

fn white_to_xyz(wb: WhiteBalance) -> [f32; 3] {
    let (p, n) = (locus(wb.kelvin), across(wb.kelvin));
    // Greenish light needs more magenta.
    let offset = wb.tint / TINT_SCALE;
    let (u, v) = (p[0] + n[0] * offset, p[1] + n[1] * offset);
    // uv -> xy -> XYZ with Y = 1
    let d = 2.0 * u - 8.0 * v + 4.0;
    let (x, y) = (3.0 * u / d, 2.0 * v / d);
    [x / y, 1.0, (1.0 - x - y) / y]
}

fn xyz_to_white(xyz: [f32; 3]) -> WhiteBalance {
    let d = xyz[0] + 15.0 * xyz[1] + 3.0 * xyz[2];
    let (u, v) = (4.0 * xyz[0] / d, 6.0 * xyz[1] / d);
    let distance = |k: f32| {
        let p = locus(k);
        (p[0] - u).hypot(p[1] - v)
    };
    // Coarse search in even mired steps, then refine.
    let (low, high) = (1e6 / KELVIN_RANGE.end(), 1e6 / KELVIN_RANGE.start());
    let at = |i: f32| 1e6 / (low + (high - low) * i / 200.0);
    let best = (0..=200)
        .map(|i| i as f32)
        .min_by(|a, b| distance(at(*a)).total_cmp(&distance(at(*b))))
        .unwrap_or(0.0);
    let (mut a, mut b) = ((best - 1.0).max(0.0), (best + 1.0).min(200.0));
    for _ in 0..30 {
        let (m1, m2) = (a + (b - a) / 3.0, b - (b - a) / 3.0);
        if distance(at(m1)) < distance(at(m2)) { b = m2 } else { a = m1 }
    }
    let kelvin = at((a + b) / 2.0);
    let (p, n) = (locus(kelvin), across(kelvin));
    let offset = (u - p[0]) * n[0] + (v - p[1]) * n[1];
    WhiteBalance { kelvin, tint: (offset * TINT_SCALE).clamp(*TINT_RANGE.start(), *TINT_RANGE.end()) }
}

/// Color properties of a shot, independent of the pixels.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ColorInfo {
    /// See [`SourceImage::to_working`].
    pub to_working: Mat3,
    pub needs_base_curve: bool,
    xyz_to_camera: Mat3,
    as_shot: [f32; 3],
}

impl ColorInfo {
    pub fn new(image: &SourceImage) -> Self {
        Self {
            to_working: image.to_working,
            needs_base_curve: image.needs_base_curve,
            xyz_to_camera: image.xyz_to_camera,
            as_shot: image.white_balance,
        }
    }

    /// White balance of the camera as temperature and tint.
    pub fn as_shot(&self) -> WhiteBalance {
        self.from_neutral([1.0; 3])
    }

    /// White balance that makes a color neutral. `balanced` is camera RGB after the white balance
    /// of the shot.
    pub fn from_neutral(&self, balanced: [f32; 3]) -> WhiteBalance {
        let camera = std::array::from_fn(|c| balanced[c].max(1e-4) / self.as_shot[c]);
        match mat_inverse(&self.xyz_to_camera) {
            Some(inverse) => xyz_to_white(mat_vec(&inverse, camera).map(|v| v.max(1e-4))),
            None => WhiteBalance { kelvin: 6500.0, tint: 0.0 },
        }
    }

    /// Gain per channel in addition to the white balance of the shot, green stays 1.
    pub fn gains(&self, wb: Option<WhiteBalance>) -> [f32; 3] {
        let Some(wb) = wb else { return [1.0; 3] };
        let wb = WhiteBalance {
            kelvin: wb.kelvin.clamp(*KELVIN_RANGE.start(), *KELVIN_RANGE.end()),
            tint: wb.tint.clamp(*TINT_RANGE.start(), *TINT_RANGE.end()),
        };
        let camera = mat_vec(&self.xyz_to_camera, white_to_xyz(wb));
        let gain: [f32; 3] = std::array::from_fn(|c| 1.0 / (camera[c].max(1e-3) * self.as_shot[c]));
        gain.map(|g| (g / gain[1]).clamp(0.05, 20.0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{REC2020_TO_SRGB, SRGB_TO_REC2020, XYZ_TO_REC2020, mat_mul};

    fn info(as_shot: [f32; 3]) -> ColorInfo {
        ColorInfo {
            to_working: SRGB_TO_REC2020,
            needs_base_curve: false,
            xyz_to_camera: mat_mul(&REC2020_TO_SRGB, &XYZ_TO_REC2020),
            as_shot,
        }
    }

    #[test]
    fn srgb_white_is_daylight() {
        let wb = info([1.0; 3]).as_shot();
        assert!((6300.0..6700.0).contains(&wb.kelvin), "{wb:?}");
        assert!((-15.0..15.0).contains(&wb.tint), "{wb:?}");
    }

    #[test]
    fn temperature_and_tint_survive_a_round_trip() {
        let color = info([1.9, 1.0, 1.6]);
        // Below 3000 K greenish light is outside sRGB, the test camera here.
        for kelvin in [3000.0, 4000.0, 5500.0, 9000.0, 14000.0] {
            for tint in [-60.0, 0.0, 35.0] {
                let gains = color.gains(Some(WhiteBalance { kelvin, tint }));
                // What becomes neutral through these gains must yield the same white balance.
                let back = color.from_neutral(gains.map(|g| 1.0 / g));
                assert!((back.kelvin / kelvin - 1.0).abs() < 0.02, "{kelvin}/{tint} -> {back:?}");
                assert!((back.tint - tint).abs() < 2.0, "{kelvin}/{tint} -> {back:?}");
            }
        }
    }

    #[test]
    fn higher_kelvin_is_warmer_and_positive_tint_is_magenta() {
        let color = info([1.0; 3]);
        let gains = |kelvin, tint| color.gains(Some(WhiteBalance { kelvin, tint }));
        let (warm, cool) = (gains(9000.0, 0.0), gains(4000.0, 0.0));
        assert!(warm[0] > cool[0] && warm[2] < cool[2]);
        let (magenta, green) = (gains(6500.0, 50.0), gains(6500.0, -50.0));
        assert!(magenta[0] > green[0] && magenta[2] > green[2]);
    }
}

//! Color management for the screen: finds the profile of the monitor and turns it into a table
//! that converts sRGB to the colors of that monitor.

mod desktop;
mod monitor;
#[cfg(target_os = "linux")]
pub mod window_session;

use moxcms::{ColorProfile, DataColorSpace, Layout, RenderingIntent, TransformOptions};
use rd_core::Lut;

pub use desktop::{WindowButton, window_buttons};
pub use monitor::{is_managed_by_system, profile};

/// Grid points per axis. In between is interpolated, the error stays below one level of 255.
const SIZE: usize = 33;

/// `None` if the profile is unusable or if the monitor shows sRGB unchanged anyway.
pub fn table(icc: &[u8]) -> Option<Lut> {
    let profile = ColorProfile::new_from_slice(icc).ok()?;
    if profile.color_space != DataColorSpace::Rgb {
        return None;
    }
    let level = |i: usize| (i * 65535 / (SIZE - 1)) as u16;
    // Red runs fastest, as in `Lut`.
    let from: Vec<u16> = (0..SIZE * SIZE * SIZE)
        .flat_map(|i| [i % SIZE, i / SIZE % SIZE, i / SIZE / SIZE].map(level))
        .collect();
    let options = TransformOptions {
        rendering_intent: RenderingIntent::RelativeColorimetric,
        // On Apple chips, integers cut off factors above 2.
        prefer_fixed_point: false,
        ..Default::default()
    };
    let mut to = vec![0u16; from.len()];
    ColorProfile::new_srgb()
        .create_transform_16bit(Layout::Rgb, &profile, Layout::Rgb, options)
        .and_then(|t| t.transform(&from, &mut to))
        .ok()?;
    // Less than half a level of 8 bits everywhere is invisible.
    if from.iter().zip(&to).all(|(a, b)| a.abs_diff(*b) < 128) {
        return None;
    }
    let values = to.as_chunks::<3>().0.iter().map(|p| p.map(|v| f32::from(v) / 65535.0)).collect();
    Lut::new(SIZE, values)
}

#[cfg(test)]
mod tests {
    use rd_core::{XYZ_TO_SRGB, mat_inverse, mat_vec};

    use super::*;

    fn decode(v: f32) -> f32 {
        if v <= 0.040_45 { v / 12.92 } else { ((v + 0.055) / 1.055).powf(2.4) }
    }

    /// CIE Lab for white D65.
    fn lab(xyz: [f32; 3]) -> [f32; 3] {
        let f = |v: f32| if v > 0.008_856 { v.cbrt() } else { 7.787 * v + 16.0 / 116.0 };
        let [x, y, z] = [xyz[0] / 0.950_47, xyz[1], xyz[2] / 1.088_83].map(f);
        [116.0 * y - 16.0, 500.0 * (x - y), 200.0 * (y - z)]
    }

    fn difference(a: [f32; 3], b: [f32; 3]) -> f32 {
        let (a, b) = (lab(a), lab(b));
        (0..3).map(|i| (a[i] - b[i]).powi(2)).sum::<f32>().sqrt()
    }

    /// The light a Display P3 monitor emits must be the color that was meant in sRGB.
    #[test]
    fn colors_on_a_wide_gamut_monitor_are_right() {
        let p3_to_xyz = [
            [0.486_570_95, 0.265_667_7, 0.198_217_29],
            [0.228_974_56, 0.691_738_5, 0.079_286_91],
            [0.0, 0.045_113_38, 1.043_944_4],
        ];
        let srgb_to_xyz = mat_inverse(&XYZ_TO_SRGB).unwrap();
        let table = table(&ColorProfile::new_display_p3().encode().unwrap()).unwrap();
        let (mut worst, mut unmanaged) = (0.0f32, 0.0f32);
        for i in 0..729 {
            let color = [i % 9, i / 9 % 9, i / 81].map(|v| (v as f32 + 0.37) / 9.37);
            let wanted = mat_vec(&srgb_to_xyz, color.map(decode));
            let shown = |c: [f32; 3]| mat_vec(&p3_to_xyz, c.map(decode));
            worst = worst.max(difference(shown(table.apply(color)), wanted));
            unmanaged = unmanaged.max(difference(shown(color), wanted));
        }
        // A difference of 1 is just noticeable.
        assert!(worst < 1.0, "{worst}");
        assert!(unmanaged > 5.0, "the test would not notice missing color management: {unmanaged}");
        for v in [0.0, 0.5, 1.0] {
            let gray = table.apply([v; 3]);
            assert!(gray.iter().all(|c| (c - v).abs() < 0.005), "{gray:?}");
        }
    }

    #[test]
    fn srgb_monitors_and_broken_profiles_need_no_table() {
        assert!(table(&ColorProfile::new_srgb().encode().unwrap()).is_none());
        assert!(table(b"not a profile").is_none());
        assert!(table(&ColorProfile::new_gray_with_gamma(2.2).encode().unwrap()).is_none());
    }
}

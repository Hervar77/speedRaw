//! Oklab: a color space in which lightness, chroma and hue can be changed separately without
//! visibly affecting the others.

/// From linear sRGB. Values outside 0 to 1 are allowed.
pub fn from_linear([r, g, b]: [f32; 3]) -> [f32; 3] {
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

/// To linear sRGB.
pub fn to_linear([l, a, b]: [f32; 3]) -> [f32; 3] {
    let cube = |v: f32| v * v * v;
    let x = cube(l + 0.396_337_78 * a + 0.215_803_76 * b);
    let y = cube(l - 0.105_561_346 * a - 0.063_854_17 * b);
    let z = cube(l - 0.089_484_18 * a - 1.291_485_5 * b);
    [
        4.076_741_7 * x - 3.307_711_6 * y + 0.230_969_94 * z,
        -1.268_438 * x + 2.609_757_4 * y - 0.341_319_4 * z,
        -0.004_196_086_3 * x - 0.703_418_6 * y + 1.707_614_7 * z,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_neutral_axis() {
        for color in [[0.2, 0.5, 0.9], [1.0, 0.0, 0.0], [-0.05, 0.3, 1.2], [0.0; 3]] {
            let back = to_linear(from_linear(color));
            assert!(back.iter().zip(color).all(|(a, b)| (a - b).abs() < 1e-3), "{color:?} {back:?}");
        }
        let [l, a, b] = from_linear([0.18; 3]);
        assert!((l - 0.565).abs() < 0.01 && a.abs() < 1e-3 && b.abs() < 1e-3);
    }
}

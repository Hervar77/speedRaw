//! Film-like tone mapping. Corresponds to `filmic` in develop.wgsl.
//!
//! ACES is the fit by Stephen Hill (MIT), AgX by Troy Sobotka in the approximation by Benjamin
//! Wrensch (MIT), with the matrices for Rec.2020 as in three.js (MIT). Both are made for scenes without an upper limit. A sensor has one, so they are
//! scaled: what was clipped becomes white, and middle gray is as bright as with the base curve.

use rd_core::{Mat3, ToneMap};

use crate::params::BASE_CURVE_GAIN;

type Rgb = [f32; 3];

const MID: f32 = 0.18;
/// Exposure range of AgX in stops.
const AGX_RANGE: [f32; 2] = [-12.473_93, 4.026_069];

const ACES_IN: Mat3 = [[0.59719, 0.35458, 0.04823], [0.07600, 0.90834, 0.01566], [0.02840, 0.13383, 0.83777]];
const ACES_OUT: Mat3 =
    [[1.60475, -0.53108, -0.07367], [-0.10208, 1.10813, -0.00605], [-0.00327, -0.07276, 1.07602]];
const AGX_IN: Mat3 = [
    [0.856_627_15, 0.095_121_24, 0.048_251_606],
    [0.137_318_97, 0.761_242, 0.101_439_04],
    [0.111_898_21, 0.076_799_42, 0.811_302_4],
];
const AGX_OUT: Mat3 = [
    [1.127_100_6, -0.110_606_64, -0.016_493_939],
    [-0.141_329_76, 1.157_823_7, -0.016_493_939],
    [-0.141_329_76, -0.110_606_64, 1.251_936_4],
];

fn mul(m: &Mat3, v: Rgb) -> Rgb {
    std::array::from_fn(|r| m[r][0] * v[0] + m[r][1] * v[1] + m[r][2] * v[2])
}

fn aces(v: f32) -> f32 {
    (v * (v + 0.024_578_6) - 0.000_090_537) / (v * (0.983_729 * v + 0.432_951) + 0.238_081)
}

fn agx(v: f32) -> f32 {
    let x = ((v.max(1e-10).log2() - AGX_RANGE[0]) / (AGX_RANGE[1] - AGX_RANGE[0])).clamp(0.0, 1.0);
    let y = ((((15.5 * x - 40.14) * x + 31.96) * x - 6.868) * x + 0.4298) * x + 0.1191;
    (y * x - 0.00232).max(0.0).powf(2.2)
}

fn gray(map: ToneMap, v: f32) -> f32 {
    if map == ToneMap::Aces { aces(v) } else { agx(v) }
}

/// See `DevelopParams::tone_map`. `raw`: brighten like the base curve. `brightest` is the brightest
/// light there can be. Brightening moves it, so that bright areas are compressed instead of being cut
/// off.
pub fn factors(map: ToneMap, raw: bool, brightest: f32) -> [f32; 4] {
    let kind = match map {
        ToneMap::Standard | ToneMap::Linear => return [0.0; 4],
        ToneMap::Aces => 2.0,
        ToneMap::Agx => 3.0,
    };
    // Light that becomes middle gray. With the base curve: where that and its contrast leave it.
    let middle = if raw {
        // Solution of `gain * x * (1 + x / gain) / (1 + gain * x) = MID`.
        let p = BASE_CURVE_GAIN * (1.0 - MID);
        ((p * p + 4.0 * MID).sqrt() - p) / 2.0
    } else {
        MID
    };
    let (mut low, mut high) = (-4.0f32, 5.0f32);
    for _ in 0..24 {
        let stops = (low + high) / 2.0;
        let scale = stops.exp2();
        if gray(map, middle * scale) < MID * gray(map, scale) { low = stops } else { high = stops }
    }
    let scale = low.exp2();
    [kind, scale, 1.0 / gray(map, scale * brightest.max(1.0)), 0.0]
}

/// From and to linear Rec.2020. `to_srgb` and `from_srgb` are only needed for ACES.
pub fn filmic(
    [kind, scale, white, _]: [f32; 4],
    v: Rgb,
    to_srgb: impl Fn(Rgb) -> Rgb,
    from_srgb: impl Fn(Rgb) -> Rgb,
) -> Rgb {
    let v = v.map(|v| v * scale);
    if kind == 2.0 {
        let film = mul(&ACES_IN, to_srgb(v)).map(|v| aces(v.max(0.0)));
        from_srgb(mul(&ACES_OUT, film).map(|v| v * white))
    } else {
        // The way back works on the encoded values.
        let film = mul(&AGX_IN, v).map(|v| agx(v).powf(1.0 / 2.2));
        mul(&AGX_OUT, film).map(|v| v.max(0.0).powf(2.2) * white)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gray_stays_gray_and_white_stays_white() {
        for raw in [true, false] {
            for map in [ToneMap::Aces, ToneMap::Agx] {
                for brightest in [0.5, 1.0, 4.0] {
                    let factors = factors(map, raw, brightest);
                    let at = |v: f32| filmic(factors, [v; 3], |v| v, |v| v);
                    let [r, g, b] = at(brightest.max(1.0));
                    assert!((r - 1.0).abs() < 2e-3 && (g - r).abs() < 2e-3 && (b - r).abs() < 2e-3);
                    let steps: Vec<f32> = (0..100).map(|i| at(i as f32 / 99.0)[1]).collect();
                    assert!(steps[0] < 1e-3 && steps.windows(2).all(|w| w[0] <= w[1]));
                }
                let middle = if raw { 0.125_24 } else { MID };
                let gray = filmic(factors(map, raw, 1.0), [middle; 3], |v| v, |v| v)[1];
                assert!((gray - MID).abs() < 1e-3, "{map:?} {gray}");
            }
        }
    }
}

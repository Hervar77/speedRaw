//! Tone curves as a smooth connection of the points that never overshoots.

/// Lookup table with `N` even steps from 0 to 1. Before the first and after the last point the
/// value stays constant.
pub fn sample<const N: usize>(points: &[[f32; 2]]) -> [f32; N] {
    let position = |i: usize| i as f32 / (N - 1) as f32;
    let mut p: Vec<[f32; 2]> = points
        .iter()
        .filter(|p| p.iter().all(|v| v.is_finite()))
        .map(|p| p.map(|v| v.clamp(0.0, 1.0)))
        .collect();
    p.sort_by(|a, b| a[0].total_cmp(&b[0]));
    p.dedup_by(|a, b| a[0] - b[0] < 1e-4);
    if p.is_empty() {
        return std::array::from_fn(position);
    }
    if p.len() == 1 {
        return [p[0][1]; N];
    }

    // Slopes after Fritsch and Carlson.
    let slope: Vec<f32> = p.windows(2).map(|w| (w[1][1] - w[0][1]) / (w[1][0] - w[0][0])).collect();
    let last = p.len() - 1;
    let mut m: Vec<f32> = (0..p.len())
        .map(|i| match i {
            0 => slope[0],
            i if i == last => slope[last - 1],
            i if slope[i - 1] * slope[i] <= 0.0 => 0.0,
            i => (slope[i - 1] + slope[i]) / 2.0,
        })
        .collect();
    for i in 0..last {
        if slope[i] == 0.0 {
            m[i] = 0.0;
            m[i + 1] = 0.0;
            continue;
        }
        let (a, b) = (m[i] / slope[i], m[i + 1] / slope[i]);
        let r = a.hypot(b);
        if r > 3.0 {
            m[i] = 3.0 / r * a * slope[i];
            m[i + 1] = 3.0 / r * b * slope[i];
        }
    }

    std::array::from_fn(|i| {
        let x = position(i);
        if x <= p[0][0] {
            return p[0][1];
        }
        if x >= p[last][0] {
            return p[last][1];
        }
        let k = p.windows(2).position(|w| x < w[1][0]).unwrap_or(last - 1);
        let h = p[k + 1][0] - p[k][0];
        let t = (x - p[k][0]) / h;
        let (t2, t3) = (t * t, t * t * t);
        let y = (2.0 * t3 - 3.0 * t2 + 1.0) * p[k][1]
            + (t3 - 2.0 * t2 + t) * h * m[k]
            + (3.0 * t2 - 2.0 * t3) * p[k + 1][1]
            + (t3 - t2) * h * m[k + 1];
        y.clamp(0.0, 1.0)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn passes_through_points_without_overshoot() {
        let points = [[0.0, 0.0], [0.25, 0.1], [0.5, 0.8], [1.0, 1.0]];
        let table: [f32; 257] = sample(&points);
        for [x, y] in points {
            assert!((table[(x * 256.0) as usize] - y).abs() < 1e-4);
        }
        assert!(table.windows(2).all(|w| w[1] >= w[0] - 1e-6), "the curve must rise");
    }

    #[test]
    fn empty_and_broken_input() {
        let identity: [f32; 11] = sample(&[]);
        assert!((identity[3] - 0.3).abs() < 1e-6);
        let table: [f32; 11] = sample(&[[f32::NAN, 0.0], [0.5, 2.0], [0.5, 0.1]]);
        assert!(table.iter().all(|v| (0.0..=1.0).contains(v)));
    }
}

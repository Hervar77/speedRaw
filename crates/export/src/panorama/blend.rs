//! Fades photos into each other along their borders. Coarse differences, such as those in the sky, are
//! spread over a wide area, fine details over a narrow one (Burt and Adelson).

/// Each level is half as large.
pub const LEVELS: usize = 6;
/// The size of a picture has to be a multiple of this.
pub const GRID: usize = 1 << LEVELS;

type Four = [f32; 4];

/// Compressed like the eye does it, otherwise the sun would shine across the border.
fn squeeze(v: f32) -> f32 {
    (v + 0.01).max(0.0).sqrt()
}

fn stretch(v: f32) -> f32 {
    v * v.max(0.0) - 0.01
}

fn half(from: &[Four], width: usize, height: usize) -> Vec<Four> {
    const WEIGHTS: [f32; 5] = [0.0625, 0.25, 0.375, 0.25, 0.0625];
    let (w, h) = (width / 2, height / 2);
    let mut rows = vec![[0.0f32; 4]; w * height];
    for y in 0..height {
        for x in 0..w {
            for (k, weight) in WEIGHTS.iter().enumerate() {
                let p = from[y * width + (x * 2 + k).saturating_sub(2).min(width - 1)];
                (0..4).for_each(|c| rows[y * w + x][c] += p[c] * weight);
            }
        }
    }
    let mut out = vec![[0.0f32; 4]; w * h];
    for y in 0..h {
        for (k, weight) in WEIGHTS.iter().enumerate() {
            let row = (y * 2 + k).saturating_sub(2).min(height - 1);
            for x in 0..w {
                (0..4).for_each(|c| out[y * w + x][c] += rows[row * w + x][c] * weight);
            }
        }
    }
    out
}

/// The next larger level, as a smooth picture.
fn double(from: &[[f32; 3]], width: usize, height: usize) -> Vec<[f32; 3]> {
    let (w, h) = (width * 2, height * 2);
    let mut out = vec![[0.0f32; 3]; w * h];
    for y in 0..h {
        for x in 0..w {
            // Pixel 2 * i of the larger level lies on pixel i.
            let (i, j) = (x / 2, y / 2);
            let (i1, j1) = ((i + x % 2).min(width - 1), (j + y % 2).min(height - 1));
            let at = |x: usize, y: usize| &from[y * width + x];
            let (a, b, c, d) = (at(i, j), at(i1, j), at(i, j1), at(i1, j1));
            out[y * w + x] = std::array::from_fn(|k| (a[k] + b[k] + c[k] + d[k]) / 4.0);
        }
    }
    out
}

/// A photo in the area to be blended.
pub struct Layer {
    /// `None` where it shows nothing.
    pub pixels: Vec<Option<[f32; 3]>>,
    /// Where it is to be seen.
    pub chosen: Vec<bool>,
}

/// All layers have the same size, a multiple of [`GRID`].
pub fn blend(layers: &[Layer], width: usize, height: usize) -> Vec<[f32; 3]> {
    let sizes: Vec<(usize, usize)> = (0..=LEVELS).map(|l| (width >> l, height >> l)).collect();
    // Details of each level times weight, and weight.
    let mut sums: Vec<Vec<Four>> = sizes.iter().map(|(w, h)| vec![[0.0; 4]; w * h]).collect();
    for layer in layers {
        // Color times presence, so that empty areas do not darken the edges.
        let mut color: Vec<Four> = layer
            .pixels
            .iter()
            .map(|p| p.map_or([0.0; 4], |p| [squeeze(p[0]), squeeze(p[1]), squeeze(p[2]), 1.0]))
            .collect();
        let mut weight: Vec<Four> =
            layer.chosen.iter().map(|c| [f32::from(u8::from(*c)), 0.0, 0.0, 0.0]).collect();
        let plain = |v: &[Four]| -> Vec<[f32; 3]> {
            v.iter()
                .map(|p| if p[3] > 1e-4 { [p[0] / p[3], p[1] / p[3], p[2] / p[3]] } else { [0.0; 3] })
                .collect()
        };
        for level in 0..=LEVELS {
            let (w, h) = sizes[level];
            let here = plain(&color);
            let (detail, next) = if level == LEVELS {
                (here, None)
            } else {
                let smaller = half(&color, w, h);
                let smooth = double(&plain(&smaller), w / 2, h / 2);
                let detail = here.iter().zip(&smooth).map(|(a, b)| [a[0] - b[0], a[1] - b[1], a[2] - b[2]]);
                (detail.collect(), Some(smaller))
            };
            for ((sum, detail), (weight, color)) in
                sums[level].iter_mut().zip(&detail).zip(weight.iter().zip(&color))
            {
                // Where the photo ends it must not have a say.
                let weight = weight[0] * if color[3] > 0.02 { 1.0 } else { 0.0 };
                (0..3).for_each(|c| sum[c] += detail[c] * weight);
                sum[3] += weight;
            }
            if let Some(next) = next {
                weight = half(&weight, w, h);
                color = next;
            }
        }
    }
    let ready = |sum: &[Four]| -> Vec<[f32; 3]> {
        sum.iter()
            .map(|s| if s[3] > 1e-6 { [s[0] / s[3], s[1] / s[3], s[2] / s[3]] } else { [0.0; 3] })
            .collect()
    };
    let mut out = ready(&sums[LEVELS]);
    for level in (0..LEVELS).rev() {
        let (w, h) = sizes[level + 1];
        let smooth = double(&out, w, h);
        out = ready(&sums[level])
            .iter()
            .zip(&smooth)
            .map(|(a, b)| [a[0] + b[0], a[1] + b[1], a[2] + b[2]])
            .collect();
    }
    out.into_iter().map(|p| p.map(stretch)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_step_becomes_a_soft_transition() {
        let (w, h) = (256, 128);
        let layer = |light: f32, from: usize, to: usize, chosen: std::ops::Range<usize>| Layer {
            pixels: (0..w * h).map(|i| (from..to).contains(&(i % w)).then_some([light; 3])).collect(),
            chosen: (0..w * h).map(|i| chosen.contains(&(i % w))).collect(),
        };
        let alone = blend(&[layer(0.3, 0, w, 0..w)], w, h);
        assert!(alone.iter().all(|p| (p[0] - 0.3).abs() < 1e-4));
        let out = blend(&[layer(0.3, 0, 200, 0..128), layer(0.4, 60, w, 128..w)], w, h);
        let row = &out[60 * w..][..w];
        assert!((row[2][1] - 0.3).abs() < 0.01 && (row[w - 3][1] - 0.4).abs() < 0.01);
        assert!(row.windows(2).all(|p| (p[1][1] - p[0][1]).abs() < 0.006), "there is a visible step");
    }
}

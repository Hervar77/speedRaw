//! Finds straight lines: neighboring pixels with the same edge direction form an area, narrow long
//! areas are lines.

/// Edge directions within a line deviate at most this much (22.5 degrees).
const TOLERANCE: f32 = std::f32::consts::PI / 8.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Line {
    pub from: [f32; 2],
    pub to: [f32; 2],
}

impl Line {
    pub fn length(&self) -> f32 {
        (self.to[0] - self.from[0]).hypot(self.to[1] - self.from[1])
    }
}

/// `gray` has values from 0 to 1. Lines shorter than `min_length` pixels are left out.
pub fn find(gray: &[f32], width: usize, height: usize, min_length: f32) -> Vec<Line> {
    if width < 8 || height < 8 || gray.len() != width * height {
        return Vec::new();
    }
    let smooth = blur(gray, width, height);
    // Direction and strength of the edge per pixel.
    let mut edges = vec![(0.0f32, 0.0f32); width * height];
    for y in 1..height - 1 {
        for x in 1..width - 1 {
            let i = y * width + x;
            let dx = smooth[i + 1] - smooth[i - 1];
            let dy = smooth[i + width] - smooth[i - width];
            edges[i] = (dx.hypot(dy), dy.atan2(dx));
        }
    }
    let threshold = 0.02;
    let mut order: Vec<usize> = (0..edges.len()).filter(|i| edges[*i].0 > threshold).collect();
    // Strong edges first, they provide a reliable direction.
    order.sort_unstable_by(|a, b| edges[*b].0.total_cmp(&edges[*a].0));

    let mut used = vec![false; edges.len()];
    let mut lines = Vec::new();
    let mut region = Vec::new();
    for seed in order {
        if used[seed] {
            continue;
        }
        used[seed] = true;
        region.clear();
        region.push(seed);
        let (mut sin, mut cos) = edges[seed].1.sin_cos();
        let mut next = 0;
        while let Some(&i) = region.get(next) {
            next += 1;
            let direction = sin.atan2(cos);
            // Border pixels have strength 0, so neighbors always exist.
            for n in [
                i - width - 1,
                i - width,
                i - width + 1,
                i - 1,
                i + 1,
                i + width - 1,
                i + width,
                i + width + 1,
            ] {
                let (strength, angle) = edges[n];
                if used[n] || strength <= threshold || difference(angle, direction) > TOLERANCE {
                    continue;
                }
                used[n] = true;
                region.push(n);
                let (s, c) = angle.sin_cos();
                sin += s;
                cos += c;
            }
        }
        lines.extend(line(&region, &edges, width).filter(|l| l.length() >= min_length));
    }
    lines
}

fn difference(a: f32, b: f32) -> f32 {
    let d = (a - b).abs();
    d.min(std::f32::consts::TAU - d)
}

/// Line through an area if it is narrow enough.
fn line(region: &[usize], edges: &[(f32, f32)], width: usize) -> Option<Line> {
    if region.len() < 12 {
        return None;
    }
    let point = |i: usize| [(i % width) as f64 + 0.5, (i / width) as f64 + 0.5];
    let (mut sum, mut mx, mut my) = (0.0, 0.0, 0.0);
    for &i in region {
        let (w, [x, y]) = (f64::from(edges[i].0), point(i));
        sum += w;
        mx += w * x;
        my += w * y;
    }
    (mx, my) = (mx / sum, my / sum);
    let (mut xx, mut xy, mut yy) = (0.0, 0.0, 0.0);
    for &i in region {
        let (w, [x, y]) = (f64::from(edges[i].0), point(i));
        let (dx, dy) = (x - mx, y - my);
        xx += w * dx * dx;
        xy += w * dx * dy;
        yy += w * dy * dy;
    }
    let (sin, cos) = (0.5 * (2.0 * xy).atan2(xx - yy)).sin_cos();
    let (mut low, mut high, mut spread) = (0.0f64, 0.0f64, 0.0f64);
    for &i in region {
        let [x, y] = point(i);
        let (along, across) = ((x - mx) * cos + (y - my) * sin, (y - my) * cos - (x - mx) * sin);
        (low, high) = (low.min(along), high.max(along));
        spread += f64::from(edges[i].0) * across * across;
    }
    let (length, spread) = (high - low, (spread / sum).sqrt());
    // A blurred edge deviates by about 1.4 pixels. Arcs and spots deviate more or have gaps.
    if spread > 1.8f64.max(length * 0.008) || (region.len() as f64) < length * 1.2 {
        return None;
    }
    let end = |t: f64| [(mx + t * cos) as f32, (my + t * sin) as f32];
    Some(Line { from: end(low), to: end(high) })
}

/// 1-2-1 blur in both directions, twice. Suppresses noise.
fn blur(gray: &[f32], width: usize, height: usize) -> Vec<f32> {
    let pass = |src: &[f32], step: usize, position: &dyn Fn(usize) -> (usize, usize)| -> Vec<f32> {
        (0..src.len())
            .map(|i| {
                let (p, count) = position(i);
                let before = if p > 0 { src[i - step] } else { src[i] };
                let after = if p + 1 < count { src[i + step] } else { src[i] };
                (before + 2.0 * src[i] + after) / 4.0
            })
            .collect()
    };
    let mut out = gray.to_vec();
    for _ in 0..2 {
        out = pass(&out, 1, &|i| (i % width, width));
        out = pass(&out, width, &|i| (i / width, height));
    }
    out
}

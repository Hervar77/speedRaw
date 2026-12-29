//! Strokes of brush and repair as a picture.

use lrc_core::{Point, Rect, distance_to_segment};
use rayon::prelude::*;

/// Distance of each pixel from the polyline divided by the radius, at most 1. Everything in pixels.
pub fn field(points: &[Point], radius: f32, area: Rect) -> Vec<f32> {
    let mut out = vec![1.0f32; area.width * area.height];
    let segments: Vec<[Point; 2]> = match points {
        [] => return out,
        [p] => vec![[*p, *p]],
        _ => points.windows(2).map(|s| [s[0], s[1]]).collect(),
    };
    out.par_chunks_mut(area.width.max(1)).enumerate().for_each(|(row, line)| {
        let y = (area.y + row) as f32 + 0.5;
        for [a, b] in &segments {
            if y < a[1].min(b[1]) - radius || y > a[1].max(b[1]) + radius {
                continue;
            }
            let start = area.x as f32 + 0.5;
            let from = ((a[0].min(b[0]) - radius - start).max(0.0) as usize).min(area.width);
            let to = ((a[0].max(b[0]) + radius - start + 1.0).max(0.0) as usize).min(area.width);
            for (x, value) in line.iter_mut().enumerate().take(to).skip(from) {
                *value = value.min(distance_to_segment(*a, *b, [start + x as f32, y]) / radius);
            }
        }
    });
    out
}

/// Opacity from the distance: full inside, fading out at the edge over `feather` (0 to 100).
pub fn falloff(distance: f32, feather: f32) -> f32 {
    let soft = (feather / 100.0).clamp(0.02, 1.0);
    let t = ((distance - (1.0 - soft)) / soft).clamp(0.0, 1.0);
    1.0 - t * t * (3.0 - 2.0 * t)
}

/// Pixel area of a stroke with margin, limited to a picture. `None` if it lies completely outside.
pub fn bounds(points: &[Point], reach: f32, size: [usize; 2]) -> Option<Rect> {
    let range = |axis: usize| {
        let values = points.iter().map(|p| p[axis]);
        let low = values.clone().fold(f32::INFINITY, f32::min) - reach;
        let high = values.fold(f32::NEG_INFINITY, f32::max) + reach;
        let (low, high) = (low.floor().max(0.0), high.ceil().min(size[axis] as f32));
        (low < high).then_some((low as usize, high as usize))
    };
    let ((x, right), (y, bottom)) = (range(0)?, range(1)?);
    Some(Rect { x, y, width: right - x, height: bottom - y })
}

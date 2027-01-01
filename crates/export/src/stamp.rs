//! Visible watermark: a picture with transparency that is laid on the exported photo.

use rayon::prelude::*;

/// Distance from the edge as a share of the short edge.
const MARGIN: f32 = 0.03;

/// A logo, or text that has already been drawn. sRGB.
#[derive(Debug, Clone, PartialEq)]
pub struct Stamp {
    pub size: [usize; 2],
    pub pixels: Vec<[u8; 4]>,
    /// From 0 (left, top) to 2 (right, bottom).
    pub place: [u8; 2],
    /// Width as a share of the photo, 0 to 1. Landscape and portrait photos get the same.
    pub width: f32,
    /// 0 to 1.
    pub opacity: f32,
}

/// Where the watermark lies and how strong it is there.
pub(crate) struct Placed {
    pub at: [usize; 2],
    pub size: [usize; 2],
    /// Colors of sRGB from 0 to 1, and opacity.
    pub pixels: Vec<[f32; 4]>,
}

impl Stamp {
    /// Scaled for a photo of this size.
    pub(crate) fn place(&self, photo: [usize; 2]) -> Option<Placed> {
        let [w, h] = self.size;
        if w == 0 || h == 0 || self.pixels.len() != w * h {
            return None;
        }
        let edges = photo.map(|v| v as f32);
        let margin = (edges[0].min(edges[1]) * MARGIN).round();
        let wanted = (edges[0] * edges[1]).sqrt() * self.width.clamp(0.01, 1.0);
        // It never reaches over the edge.
        let most = [edges[0] - 2.0 * margin, edges[1] - 2.0 * margin];
        let scale = (wanted / w as f32).min(most[0] / w as f32).min(most[1] / h as f32);
        let size = [w, h].map(|v| ((v as f32 * scale).round() as usize).max(1));
        let at = std::array::from_fn(|i| {
            let free = edges[i] - size[i] as f32;
            let start = match self.place[i] {
                0 => margin,
                1 => free / 2.0,
                _ => free - margin,
            };
            start.round().clamp(0.0, free.max(0.0)) as usize
        });
        Some(Placed { at, size, pixels: self.scaled(size) })
    }

    /// Mean of everything a new pixel covers, or between the pixels when enlarging.
    fn scaled(&self, [width, height]: [usize; 2]) -> Vec<[f32; 4]> {
        let [w, h] = self.size;
        let opacity = self.opacity.clamp(0.0, 1.0);
        let spans = |n: usize, from: usize| -> Vec<Vec<(usize, f32)>> {
            let step = from as f32 / n as f32;
            let reach = step.max(1.0);
            (0..n)
                .map(|i| {
                    let middle = (i as f32 + 0.5) * step;
                    let (low, high) = (middle - reach, middle + reach);
                    let near = (low.floor().max(0.0) as usize)..(high.ceil() as usize).min(from);
                    let weigh = |k: usize| (1.0 - (k as f32 + 0.5 - middle).abs() / reach).max(0.0);
                    let mut all: Vec<(usize, f32)> = near.map(|k| (k, weigh(k))).collect();
                    let sum: f32 = all.iter().map(|p| p.1).sum::<f32>().max(1e-6);
                    all.iter_mut().for_each(|p| p.1 /= sum);
                    all
                })
                .collect()
        };
        let (columns, rows) = (spans(width, w), spans(height, h));
        rows.par_iter()
            .flat_map_iter(|row| {
                columns.iter().map(move |column| {
                    let mut sum = [0.0f32; 4];
                    for (y, b) in row {
                        for (x, a) in column {
                            let p = self.pixels[y * w + x].map(|v| f32::from(v) / 255.0);
                            let weight = a * b * p[3];
                            (0..3).for_each(|c| sum[c] += p[c] * weight);
                            sum[3] += weight;
                        }
                    }
                    let strong = sum[3].max(1e-6);
                    [sum[0] / strong, sum[1] / strong, sum[2] / strong, sum[3] * opacity]
                })
            })
            .collect()
    }

    /// For looking at it in advance: on a picture with three bytes per pixel.
    pub fn preview(&self, photo: &mut [[u8; 3]], width: usize) {
        let Some(placed) = self.place([width, photo.len() / width.max(1)]) else { return };
        let colors: Vec<[f32; 3]> =
            placed.pixels.iter().map(|p| [p[0], p[1], p[2]].map(|v| v * 255.0)).collect();
        placed.blend(&colors, photo, width, f32::from, |v| (v + 0.5) as u8);
    }
}

impl Placed {
    /// `colors` are those of the watermark in the units of the photo.
    pub fn blend<T: Copy, const N: usize>(
        &self,
        colors: &[[f32; 3]],
        photo: &mut [[T; N]],
        width: usize,
        from: impl Fn(T) -> f32,
        to: impl Fn(f32) -> T,
    ) {
        for (i, (color, pixel)) in colors.iter().zip(&self.pixels).enumerate() {
            let (x, y) = (self.at[0] + i % self.size[0], self.at[1] + i / self.size[0]);
            let Some(target) = photo.get_mut(y * width + x) else { return };
            for c in 0..3 {
                let old = from(target[c]);
                target[c] = to(old + (color[c] - old) * pixel[3]);
            }
        }
    }
}

impl Placed {
    /// The same on a photo with transparency, everything from 0 to 255.
    pub fn blend_over(&self, colors: &[[f32; 3]], photo: &mut [[f32; 4]], width: usize) {
        for (i, (color, pixel)) in colors.iter().zip(&self.pixels).enumerate() {
            let (x, y) = (self.at[0] + i % self.size[0], self.at[1] + i / self.size[0]);
            let Some(target) = photo.get_mut(y * width + x) else { return };
            let (top, below) = (pixel[3], target[3] / 255.0 * (1.0 - pixel[3]));
            let all = (top + below).max(1e-6);
            for c in 0..3 {
                target[c] = (color[c] * top + target[c] * below) / all;
            }
            target[3] = all.min(1.0) * 255.0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(place: [u8; 2]) -> Stamp {
        Stamp { size: [40, 20], pixels: vec![[255, 255, 255, 255]; 800], place, width: 0.25, opacity: 0.5 }
    }

    #[test]
    fn it_lies_where_it_should() {
        for (place, at) in [([0, 0], [12, 12]), ([2, 2], [466, 327]), ([1, 1], [239, 170])] {
            let placed = stamp(place).place([600, 400]).unwrap();
            assert_eq!(placed.size, [122, 61]);
            assert_eq!(placed.at, at, "{place:?}");
        }
        // Too large for the photo.
        let placed = Stamp { width: 1.0, ..stamp([2, 1]) }.place([100, 1000]).unwrap();
        assert!(placed.at[0] + placed.size[0] <= 97 && placed.size[0] == 94);
    }

    #[test]
    fn it_is_half_transparent() {
        let mut photo = vec![[0u8, 100, 200]; 600 * 400];
        stamp([0, 0]).preview(&mut photo, 600);
        assert_eq!(photo[40 * 600 + 60], [128, 178, 228]);
        assert_eq!(photo[40 * 600 + 300], [0, 100, 200]);
    }
}

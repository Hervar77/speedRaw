//! Steps a DNG file asks for before its values count as light. Adobe programs need them for photos
//! that were made smaller: the values are stored with a curve, and a polynomial straightens it.

use rayon::prelude::*;

/// Numbers of the steps in the DNG specification.
const MAP_TABLE: u32 = 7;
const MAP_POLYNOMIAL: u32 = 8;
const MAX_DEGREE: usize = 8;

enum Curve {
    Table(Vec<f32>),
    Polynomial(Vec<f32>),
}

impl Curve {
    fn at(&self, v: f32) -> f32 {
        let v = v.clamp(0.0, 1.0);
        let out = match self {
            Self::Table(table) => {
                let at = v * 65535.0;
                table[(at.round() as usize).min(table.len() - 1)]
            }
            Self::Polynomial(factors) => factors.iter().rev().fold(0.0, |sum, f| sum * v + f),
        };
        out.clamp(0.0, 1.0)
    }
}

struct Step {
    /// Top, left, bottom, right.
    area: [usize; 4],
    planes: std::ops::Range<usize>,
    /// Every how many rows and columns.
    pitch: [usize; 2],
    curve: Curve,
}

/// Everything in there is big-endian, whatever the file uses.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, count: usize) -> Option<&'a [u8]> {
        let (head, rest) = self.0.split_at_checked(count)?;
        self.0 = rest;
        Some(head)
    }

    fn number(&mut self) -> Option<u32> {
        self.take(4).map(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
    }

    fn size(&mut self) -> Option<usize> {
        self.number().map(|v| v as usize)
    }
}

/// Steps of another kind, such as repairing single pixels, are left out.
fn steps(list: &[u8]) -> Option<Vec<Step>> {
    let mut list = Reader(list);
    let mut steps = Vec::new();
    for _ in 0..list.number()? {
        let kind = list.number()?;
        let (_version, _flags) = (list.number()?, list.number()?);
        let size = list.size()?;
        let mut data = Reader(list.take(size)?);
        if kind != MAP_TABLE && kind != MAP_POLYNOMIAL {
            continue;
        }
        let area = [data.size()?, data.size()?, data.size()?, data.size()?];
        let (plane, planes) = (data.size()?, data.size()?);
        let pitch = [data.size()?.max(1), data.size()?.max(1)];
        let count = data.size()?;
        let curve = if kind == MAP_TABLE {
            let values = data.take(count.checked_mul(2)?)?.as_chunks::<2>().0;
            Curve::Table(values.iter().map(|b| f32::from(u16::from_be_bytes(*b)) / 65535.0).collect())
        } else {
            if count > MAX_DEGREE {
                return None;
            }
            let values = data.take((count + 1) * 8)?.as_chunks::<8>().0;
            Curve::Polynomial(values.iter().map(|b| f64::from_be_bytes(*b) as f32).collect())
        };
        let usable = match &curve {
            Curve::Table(table) => !table.is_empty(),
            Curve::Polynomial(factors) => factors.iter().all(|f| f.is_finite()),
        };
        if usable {
            steps.push(Step { area, planes: plane..plane.saturating_add(planes), pitch, curve });
        }
    }
    Some(steps)
}

/// `data` are values from 0 to 1 with `channels` per pixel.
pub fn apply(list: &[u8], data: &mut [f32], width: usize, channels: usize) {
    if width == 0 || channels == 0 {
        return;
    }
    for step in steps(list).unwrap_or_default() {
        let [top, left, bottom, right] = step.area;
        let right = right.min(width);
        data.par_chunks_mut(width * channels).enumerate().for_each(|(y, line)| {
            if y < top || y >= bottom || !(y - top).is_multiple_of(step.pitch[0]) {
                return;
            }
            for x in (left..right).step_by(step.pitch[1]) {
                for c in step.planes.start..step.planes.end.min(channels) {
                    let value = &mut line[x * channels + c];
                    *value = step.curve.at(*value);
                }
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(kind: u32, plane: u32, rest: &[u8]) -> Vec<u8> {
        let mut data: Vec<u8> =
            [0, 0, 2, 2, plane, 1, 1, 1].iter().flat_map(|v: &u32| v.to_be_bytes()).collect();
        data.extend(rest);
        // Something unknown comes first and has to be skipped.
        let mut out: Vec<u8> = [2, 1, 0, 0, 4, 9].iter().flat_map(|v: &u32| v.to_be_bytes()).collect();
        out.extend([kind, 0, 0, data.len() as u32].iter().flat_map(|v| v.to_be_bytes()));
        out.extend(data);
        out
    }

    #[test]
    fn curves_change_one_channel() {
        let mut square = 2u32.to_be_bytes().to_vec();
        square.extend([0.0f64, 0.0, 1.0].iter().flat_map(|v| v.to_be_bytes()));
        let mut data = vec![0.5; 2 * 2 * 3];
        apply(&list(MAP_POLYNOMIAL, 1, &square), &mut data, 2, 3);
        assert_eq!(data[..6], [0.5, 0.25, 0.5, 0.5, 0.25, 0.5]);

        // A table shorter than all values repeats its last entry.
        let table = [&2u32.to_be_bytes()[..], &[0, 0, 0xff, 0xff]].concat();
        let mut data = vec![0.0, 0.5, 0.0, 0.5];
        apply(&list(MAP_TABLE, 0, &table), &mut data, 2, 1);
        assert_eq!(data, [0.0, 1.0, 0.0, 1.0]);
    }

    #[test]
    fn damaged_lists_change_nothing() {
        let good = list(MAP_POLYNOMIAL, 0, &[0, 0, 0, 1]);
        for length in 0..good.len() {
            let mut data = vec![0.5; 4];
            apply(&good[..length], &mut data, 2, 1);
            assert_eq!(data, [0.5; 4]);
        }
    }
}

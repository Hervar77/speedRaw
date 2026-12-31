//! Finds out in which direction the camera was pointing for every photo.
//!
//! For a panorama the camera only turns. So a photo is described by its rotation, and all of them by
//! one focal length and what is left of the lens distortion.

use rayon::prelude::*;

pub type Vec3 = [f64; 3];
pub type Rotation = [Vec3; 3];

pub const STRAIGHT: Rotation = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

pub fn dot(a: Vec3, b: Vec3) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

pub fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}

pub fn unit(v: Vec3) -> Vec3 {
    let length = dot(v, v).sqrt().max(1e-300);
    v.map(|x| x / length)
}

pub fn apply(m: &Rotation, v: Vec3) -> Vec3 {
    [dot(m[0], v), dot(m[1], v), dot(m[2], v)]
}

pub fn back(m: &Rotation, v: Vec3) -> Vec3 {
    std::array::from_fn(|c| m[0][c] * v[0] + m[1][c] * v[1] + m[2][c] * v[2])
}

pub fn product(a: &Rotation, b: &Rotation) -> Rotation {
    std::array::from_fn(|r| std::array::from_fn(|c| (0..3).map(|k| a[r][k] * b[k][c]).sum()))
}

fn turned(m: &Rotation) -> Rotation {
    std::array::from_fn(|r| std::array::from_fn(|c| m[c][r]))
}

/// Rotation around the axis `v` by its length.
pub fn turn(v: Vec3) -> Rotation {
    let angle = dot(v, v).sqrt();
    if angle < 1e-12 {
        return STRAIGHT;
    }
    let [x, y, z] = v.map(|c| c / angle);
    let (sin, cos) = angle.sin_cos();
    let rest = 1.0 - cos;
    [
        [cos + x * x * rest, x * y * rest - z * sin, x * z * rest + y * sin],
        [y * x * rest + z * sin, cos + y * y * rest, y * z * rest - x * sin],
        [z * x * rest - y * sin, z * y * rest + x * sin, cos + z * z * rest],
    ]
}

/// Shared by all photos. Lengths are fractions of the long edge.
#[derive(Debug, Clone, Copy)]
pub struct Camera {
    pub focal: f64,
    /// `r * (1 + bend * r²)` leads from the photo to where it would be without distortion.
    pub bend: f64,
}

impl Camera {
    /// Direction of a point, seen from the camera. Points count from the middle of the photo.
    pub fn ray(&self, p: [f64; 2]) -> Vec3 {
        let r = 1.0 + self.bend * (p[0] * p[0] + p[1] * p[1]);
        unit([p[0] * r / self.focal, p[1] * r / self.focal, 1.0])
    }

    /// `None` behind the camera.
    pub fn point(&self, v: Vec3) -> Option<[f64; 2]> {
        if v[2] <= 0.02 {
            return None;
        }
        let q = [v[0] / v[2] * self.focal, v[1] / v[2] * self.focal];
        // The way back has no formula, but converges immediately.
        let mut p = q;
        for _ in 0..4 {
            let r = 1.0 + self.bend * (p[0] * p[0] + p[1] * p[1]);
            p = q.map(|v| v / r.max(0.5));
        }
        Some(p)
    }
}

/// Points that show the same thing in the photos `a` and `b`.
#[derive(Debug, Clone)]
pub struct Link {
    pub a: usize,
    pub b: usize,
    pub pairs: Vec<[[f64; 2]; 2]>,
}

/// The rotation that brings the directions `from` onto `to`, from two pairs.
fn from_two(from: [Vec3; 2], to: [Vec3; 2]) -> Option<Rotation> {
    let frame = |[p, q]: [Vec3; 2]| {
        let normal = cross(p, q);
        (dot(normal, normal) > 1e-6).then(|| {
            let (middle, normal) = (unit(std::array::from_fn(|i| p[i] + q[i])), unit(normal));
            [middle, normal, cross(middle, normal)]
        })
    };
    let (f, t) = (frame(from)?, frame(to)?);
    Some(product(&turned(&t), &f))
}

/// Turns the best guess into one that fits all pairs.
fn from_many(pairs: &[(Vec3, Vec3)], mut rotation: Rotation) -> Rotation {
    for _ in 0..10 {
        let (mut m, mut v) = ([[0.0f64; 3]; 3], [0.0f64; 3]);
        for (p, q) in pairs {
            let now = apply(&rotation, *p);
            // A small turn `w` moves `now` by `w x now`.
            let missing: Vec3 = std::array::from_fn(|i| q[i] - now[i]);
            let moment = cross(now, missing);
            for r in 0..3 {
                v[r] += moment[r];
                for c in 0..3 {
                    m[r][c] += f64::from(u8::from(r == c)) - now[r] * now[c];
                }
            }
        }
        let Some(step) = solve(m.iter().map(|r| r.to_vec()).collect(), v.to_vec()) else { break };
        rotation = product(&turn([step[0], step[1], step[2]]), &rotation);
    }
    rotation
}

/// How the second camera is turned compared to the first one, and which pairs agree with that.
/// `tolerance` is a fraction of the long edge.
pub fn compare(camera: &Camera, pairs: &[[[f64; 2]; 2]], tolerance: f64) -> (Rotation, Vec<usize>) {
    let rays: Vec<(Vec3, Vec3)> = pairs.iter().map(|[p, q]| (camera.ray(*p), camera.ray(*q))).collect();
    let limit = tolerance / camera.focal;
    let agreeing = |rotation: &Rotation, limit: f64| -> Vec<usize> {
        (0..rays.len())
            .filter(|i| {
                let (p, q) = rays[*i];
                let now = apply(rotation, p);
                (0..3).map(|k| (now[k] - q[k]).powi(2)).sum::<f64>() < limit * limit
            })
            .collect()
    };
    if rays.len() < 4 {
        return (STRAIGHT, Vec::new());
    }
    // Always the same choice, so that the same photos always give the same picture.
    let choice = |k: u32, salt: u32| {
        let mut x = (k + 1).wrapping_mul(2_654_435_761) ^ salt;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        x as usize % rays.len()
    };
    let best = (0..1500u32)
        .into_par_iter()
        .filter_map(|k| {
            let (i, j) = (choice(k, 0x9E37_79B9), choice(k, 0x1234_5678));
            let rotation = from_two([rays[i].0, rays[j].0], [rays[i].1, rays[j].1])?;
            Some((agreeing(&rotation, limit).len(), std::cmp::Reverse(k), rotation))
        })
        .max_by_key(|b| (b.0, b.1));
    let Some((_, _, mut rotation)) = best else { return (STRAIGHT, Vec::new()) };
    for _ in 0..3 {
        let good: Vec<(Vec3, Vec3)> = agreeing(&rotation, limit).iter().map(|i| rays[*i]).collect();
        rotation = from_many(&good, rotation);
    }
    (rotation, agreeing(&rotation, limit))
}

/// Gauss with pivoting.
pub fn solve(mut m: Vec<Vec<f64>>, mut v: Vec<f64>) -> Option<Vec<f64>> {
    let n = v.len();
    for i in 0..n {
        let pivot = (i..n).max_by(|a, b| m[*a][i].abs().total_cmp(&m[*b][i].abs()))?;
        m.swap(i, pivot);
        v.swap(i, pivot);
        if m[i][i].abs() < 1e-14 {
            return None;
        }
        for k in i + 1..n {
            let f = m[k][i] / m[i][i];
            for j in i..n {
                m[k][j] -= f * m[i][j];
            }
            v[k] -= f * v[i];
        }
    }
    for i in (0..n).rev() {
        let sum: f64 = (i + 1..n).map(|j| m[i][j] * v[j]).sum();
        v[i] = (v[i] - sum) / m[i][i];
    }
    Some(v)
}

/// Improves everything together until all links fit as well as possible. Returns the typical
/// distance that remains, as a fraction of the long edge.
pub fn improve(camera: &mut Camera, rotations: &mut [Rotation], links: &[Link]) -> f64 {
    let n = 2 + 3 * rotations.len();
    let start = *camera;
    let distance = |camera: &Camera, a: &Rotation, b: &Rotation, [p, q]: [[f64; 2]; 2]| -> [f64; 2] {
        let world = back(a, camera.ray(p));
        match camera.point(apply(b, world)) {
            Some(found) => [found[0] - q[0], found[1] - q[1]],
            None => [1.0, 1.0],
        }
    };
    // Whatever is far off has probably moved.
    let soft = 0.0015;
    let cost = |camera: &Camera, rotations: &[Rotation]| -> f64 {
        links
            .iter()
            .flat_map(|l| l.pairs.iter().map(move |p| (l, p)))
            .map(|(l, p)| {
                let e = distance(camera, &rotations[l.a], &rotations[l.b], *p);
                let r2 = (e[0] * e[0] + e[1] * e[1]) / (soft * soft);
                r2 / (1.0 + r2)
            })
            .sum()
    };
    let mut damping = 1e-3;
    let mut now = cost(camera, rotations);
    for _ in 0..60 {
        let empty = || (vec![vec![0.0; n]; n], vec![0.0; n]);
        let (normal, right) = links
            .par_iter()
            .map(|link| {
                let (mut m, mut v) = empty();
                let (a, b) = (&rotations[link.a], &rotations[link.b]);
                let places = [
                    0,
                    1,
                    2 + 3 * link.a,
                    3 + 3 * link.a,
                    4 + 3 * link.a,
                    2 + 3 * link.b,
                    3 + 3 * link.b,
                    4 + 3 * link.b,
                ];
                for pair in &link.pairs {
                    let e = distance(camera, a, b, *pair);
                    let r2 = (e[0] * e[0] + e[1] * e[1]) / (soft * soft);
                    let weight = 1.0 / (1.0 + r2).powi(2);
                    let slope: [[f64; 2]; 8] = std::array::from_fn(|k| {
                        let h = 1e-6;
                        let axis = |i: usize| {
                            let mut v = [0.0; 3];
                            v[i] = h;
                            turn(v)
                        };
                        let moved = match k {
                            0 => distance(&Camera { focal: camera.focal + h, ..*camera }, a, b, *pair),
                            1 => distance(&Camera { bend: camera.bend + h, ..*camera }, a, b, *pair),
                            2..=4 => distance(camera, &product(&axis(k - 2), a), b, *pair),
                            _ => distance(camera, a, &product(&axis(k - 5), b), *pair),
                        };
                        [(moved[0] - e[0]) / h, (moved[1] - e[1]) / h]
                    });
                    for (i, pi) in places.iter().enumerate() {
                        v[*pi] -= weight * (slope[i][0] * e[0] + slope[i][1] * e[1]);
                        for (j, pj) in places.iter().enumerate() {
                            m[*pi][*pj] += weight * (slope[i][0] * slope[j][0] + slope[i][1] * slope[j][1]);
                        }
                    }
                }
                (m, v)
            })
            .reduce(empty, |(mut m, mut v), (n2, v2)| {
                for (row, other) in m.iter_mut().zip(n2) {
                    row.iter_mut().zip(other).for_each(|(a, b)| *a += b);
                }
                v.iter_mut().zip(v2).for_each(|(a, b)| *a += b);
                (m, v)
            });
        let mut m = normal;
        let mut v = right;
        // The capture data is not far off, and few points cannot tell both values apart. Compared to
        // an error of 0.0003 per point: 5 % for the focal length, and 0.05 for the distortion.
        const TRUST: f64 = 4e-5;
        m[0][0] += TRUST;
        v[0] -= TRUST * (camera.focal - start.focal);
        m[1][1] += TRUST;
        v[1] -= TRUST * camera.bend;
        for (i, row) in m.iter_mut().enumerate() {
            // The first photo stays where it is.
            row[i] = row[i] * (1.0 + damping) + if (2..5).contains(&i) { 1e9 } else { 1e-9 };
        }
        let Some(step) = solve(m, v) else { break };
        let camera_new = Camera {
            focal: (camera.focal + step[0]).clamp(start.focal * 0.6, start.focal * 1.6),
            bend: (camera.bend + step[1]).clamp(-0.6, 0.6),
        };
        let new: Vec<Rotation> = rotations
            .iter()
            .enumerate()
            .map(|(i, r)| product(&turn([step[2 + 3 * i], step[3 + 3 * i], step[4 + 3 * i]]), r))
            .collect();
        let then = cost(&camera_new, &new);
        if then < now {
            let gained = now - then;
            (*camera, now) = (camera_new, then);
            rotations.copy_from_slice(&new);
            damping = (damping * 0.3).max(1e-9);
            if gained < now * 1e-7 {
                break;
            }
        } else {
            damping *= 8.0;
            if damping > 1e8 {
                break;
            }
        }
    }
    let mut left: Vec<f64> = links
        .iter()
        .flat_map(|l| l.pairs.iter().map(move |p| (l, p)))
        .map(|(l, p)| {
            let e = distance(camera, &rotations[l.a], &rotations[l.b], *p);
            e[0].hypot(e[1])
        })
        .collect();
    left.sort_by(f64::total_cmp);
    left.get(left.len() / 2).copied().unwrap_or(0.0)
}

/// Turns the whole panorama so that the horizon is level and its middle is straight ahead. Hardly
/// anybody holds a camera slanted on purpose: its horizontal axis is level in most photos.
pub fn level(rotations: &mut [Rotation]) {
    let mut m = [[0.0f64; 3]; 3];
    for r in rotations.iter() {
        for i in 0..3 {
            for j in 0..3 {
                m[i][j] += r[0][i] * r[0][j];
            }
        }
    }
    // Without a turn to the side there is no plane, the cameras know best what is up.
    let mean: Vec3 = std::array::from_fn(|i| rotations.iter().map(|r| r[1][i]).sum());
    let mean = unit(mean);
    let spread = {
        let first = rotations[0][0];
        rotations.iter().map(|r| 1.0 - dot(first, r[0])).fold(0.0, f64::max)
    };
    let mut down = mean;
    if spread > 0.02 {
        // The direction in which these axes extend least, by inverse iteration.
        let shifted: Vec<Vec<f64>> =
            (0..3).map(|i| (0..3).map(|j| m[i][j] + if i == j { 1e-9 } else { 0.0 }).collect()).collect();
        for _ in 0..30 {
            match solve(shifted.clone(), down.to_vec()) {
                Some(v) => down = unit([v[0], v[1], v[2]]),
                None => break,
            }
        }
        if dot(down, mean) < 0.0 {
            down = down.map(|v| -v);
        }
        // Too different from every single photo: rather leave it.
        if dot(down, mean) < 0.8 {
            down = mean;
        }
    }
    let ahead: Vec3 = std::array::from_fn(|i| rotations.iter().map(|r| r[2][i]).sum());
    let side = cross(down, ahead);
    let side = if dot(side, side) < 1e-6 { rotations[0][0] } else { unit(side) };
    let ahead = cross(side, down);
    // Rows are the new axes in the old world.
    let world = [unit(side), down, unit(ahead)];
    for r in rotations.iter_mut() {
        *r = product(r, &turned(&world));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn directions_are_found() {
        let real = Camera { focal: 0.8, bend: 0.03 };
        let turns = [[0.02, -0.5, 0.01], [0.0, 0.0, 0.0], [-0.03, 0.45, -0.02], [0.3, 0.1, 0.0]];
        let real_rotations: Vec<Rotation> = turns.into_iter().map(turn).collect();
        let mut links = Vec::new();
        for (a, b) in [(0, 1), (1, 2), (1, 3), (0, 3), (2, 3)] {
            let mut pairs = Vec::new();
            for i in 0..400 {
                let p = [((i * 37) % 100) as f64 / 100.0 - 0.5, ((i * 53) % 67) as f64 / 100.0 - 0.33];
                let world = back(&real_rotations[a], real.ray(p));
                let Some(q) = real.point(apply(&real_rotations[b], world)) else { continue };
                if q[0].abs() > 0.5 || q[1].abs() > 0.33 {
                    continue;
                }
                // Every sixth is wrong.
                let off = if i % 6 == 0 { 0.2 } else { ((i * 31) % 7) as f64 * 1e-5 };
                pairs.push([p, [q[0] + off, q[1]]]);
            }
            links.push(Link { a, b, pairs });
        }
        let mut camera = Camera { focal: 0.84, bend: 0.0 };
        let mut rotations = vec![STRAIGHT; 4];
        for link in &mut links {
            let (rotation, good) = compare(&camera, &link.pairs, 0.02);
            assert!(good.len() * 10 > link.pairs.len() * 7, "{} of {}", good.len(), link.pairs.len());
            if link.a == 1 {
                rotations[link.b] = rotation;
            } else if link.b == 1 {
                rotations[link.a] = turned(&rotation);
            }
            link.pairs = good.iter().map(|i| link.pairs[*i]).collect();
        }
        let left = improve(&mut camera, &mut rotations, &links);
        assert!(left < 2e-4, "{left}");
        assert!((camera.focal - 0.8).abs() < 0.002 && (camera.bend - 0.03).abs() < 0.01, "{camera:?}");
        let apart = |r: &[Rotation], a: usize, b: usize| dot(r[a][2], r[b][2]);
        assert!((apart(&rotations, 0, 2) - apart(&real_rotations, 0, 2)).abs() < 1e-3);
    }

    #[test]
    fn a_slanted_camera_gives_a_level_horizon() {
        let slanted = turn([0.2, 0.0, 0.15]);
        let mut rotations: Vec<Rotation> =
            [-0.6, -0.2, 0.2, 0.6].map(|a| product(&turn([0.0, a, 0.0]), &slanted)).to_vec();
        level(&mut rotations);
        for r in &rotations {
            assert!(r[0][1].abs() < 1e-6, "{r:?}");
        }
        // The middle is straight ahead.
        assert!(rotations.iter().map(|r| r[2][0]).sum::<f64>().abs() < 1e-6);
    }
}

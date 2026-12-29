//! Where each output pixel lies in the sensor image: rotation, crop, perspective and lens
//! correction in one step, so that the picture is resampled only once.

use std::sync::Arc;

use crate::{CropEdit, CropRect, Mat3, Orientation, Rect, SourceImage, mat_inverse, mat_mul, mat_vec};

/// Largest tilt of the perspective sliders in degrees.
const MAX_TILT: f32 = 30.0;

/// Coarse grid of the lens correction over the visible sensor area.
#[derive(Debug, Clone, PartialEq)]
pub struct WarpGrid {
    /// Distance of the nodes in pixels.
    pub step: f32,
    pub columns: usize,
    pub rows: usize,
    /// Per node: position for red, green and blue (x, y, relative to the region), brightness,
    /// unused.
    pub nodes: Vec<[f32; 8]>,
}

impl WarpGrid {
    /// Entry interpolated between the nodes.
    pub fn at(&self, pos: [f32; 2]) -> [f32; 8] {
        let gx = (pos[0] / self.step).clamp(0.0, (self.columns - 1) as f32);
        let gy = (pos[1] / self.step).clamp(0.0, (self.rows - 1) as f32);
        let (ix, iy) = ((gx as usize).min(self.columns - 2), (gy as usize).min(self.rows - 2));
        let (fx, fy) = (gx - ix as f32, gy - iy as f32);
        let node = |x: usize, y: usize| &self.nodes[y * self.columns + x];
        let (a, b, c, d) = (node(ix, iy), node(ix + 1, iy), node(ix, iy + 1), node(ix + 1, iy + 1));
        std::array::from_fn(|i| {
            let top = a[i] + (b[i] - a[i]) * fx;
            let bottom = c[i] + (d[i] - c[i]) * fx;
            top + (bottom - top) * fy
        })
    }
}

fn shift(x: f32, y: f32) -> Mat3 {
    [[1.0, 0.0, x], [0.0, 1.0, y], [0.0, 0.0, 1.0]]
}

fn scale(x: f32, y: f32) -> Mat3 {
    [[x, 0.0, 0.0], [0.0, y, 0.0], [0.0, 0.0, 1.0]]
}

/// Rotates clockwise (y points down).
fn turn(degrees: f32) -> Mat3 {
    let (sin, cos) = degrees.to_radians().sin_cos();
    [[cos, -sin, 0.0], [sin, cos, 0.0], [0.0, 0.0, 1.0]]
}

/// Rotation around an axis in the image plane that contains both tilts at once. This way the result
/// does not depend on an order and stays the same for quarter turns.
fn tilt_matrix(vertical: f32, horizontal: f32) -> Mat3 {
    let angle = vertical.hypot(horizontal);
    let (x, y) = (vertical / angle, -horizontal / angle);
    let (sin, cos) = angle.sin_cos();
    let rest = 1.0 - cos;
    [
        [cos + x * x * rest, x * y * rest, y * sin],
        [x * y * rest, cos + y * y * rest, -x * sin],
        [-y * sin, x * sin, cos],
    ]
}

/// Maps a point. `None` if it would lie behind the camera.
pub fn project(m: &Mat3, p: [f32; 2]) -> Option<[f32; 2]> {
    let [x, y, w] = mat_vec(m, [p[0], p[1], 1.0]);
    (w > 1e-3).then_some([x / w, y / w])
}

/// The whole picture after perspective correction. The crop lies on it. Coordinates are pixels from
/// the top left corner.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Plane {
    pub size: [f32; 2],
    /// Rectified position to position in the rotated photo.
    pub to_photo: Mat3,
    flat: bool,
}

impl Plane {
    /// `size` is the size of the photo after quarter turns.
    pub fn new(size: [f32; 2], crop: &CropEdit) -> Self {
        let tilt = |v: f32| if v.is_finite() { v.clamp(-100.0, 100.0) / 100.0 * MAX_TILT } else { 0.0 };
        let (vertical, horizontal) = (tilt(crop.vertical), tilt(crop.horizontal));
        let unchanged = Self { size, to_photo: scale(1.0, 1.0), flat: true };
        if vertical == 0.0 && horizontal == 0.0 {
            return unchanged;
        }
        // As if the camera were tilted afterwards. The assumed focal length (long edge, about 36 mm
        // on full frame) only slightly affects the aspect ratio.
        let focal = size[0].max(size[1]);
        let rotation = tilt_matrix(vertical.to_radians(), horizontal.to_radians());
        let half = [size[0] / 2.0 / focal, size[1] / 2.0 / focal];

        // Shift and shrink so that the centers of all edges stay visible.
        let Some(back) = mat_inverse(&rotation) else { return unchanged };
        let edges = [[0.0, -half[1]], [0.0, half[1]], [-half[0], 0.0], [half[0], 0.0]];
        let Some(edges) = edges.map(|p| project(&back, p)).into_iter().collect::<Option<Vec<_>>>() else {
            return unchanged;
        };
        let range = |axis: usize| {
            let values = edges.iter().map(|p| p[axis]);
            (values.clone().fold(f32::INFINITY, f32::min), values.fold(f32::NEG_INFINITY, f32::max))
        };
        let ((left, right), (top, bottom)) = (range(0), range(1));
        let zoom = ((right - left) / (2.0 * half[0])).max((bottom - top) / (2.0 * half[1]));
        let view = mat_mul(&shift((left + right) / 2.0, (top + bottom) / 2.0), &scale(zoom, zoom));

        let center = shift(size[0] / 2.0, size[1] / 2.0);
        let to_camera = mat_mul(&scale(1.0 / focal, 1.0 / focal), &shift(-size[0] / 2.0, -size[1] / 2.0));
        let from_camera = mat_mul(&center, &scale(focal, focal));
        let to_photo = mat_mul(&from_camera, &mat_mul(&rotation, &mat_mul(&view, &to_camera)));
        Self { size, to_photo, flat: false }
    }

    /// Whether the photo covers this position.
    fn covers(&self, p: [f32; 2]) -> bool {
        // Rounding at the edge does not count.
        let slack = self.size[0].max(self.size[1]) * 1e-5;
        project(&self.to_photo, p)
            .is_some_and(|q| (0..2).all(|i| q[i] >= -slack && q[i] <= self.size[i] + slack))
    }
}

/// Corners of the frame rotated by `angle` in pixels of the plane.
pub fn crop_corners(rect: CropRect, angle: f32, size: [f32; 2]) -> [[f32; 2]; 4] {
    // The picture turns clockwise, so the frame in the picture turns the other way.
    let turn = turn(-angle);
    let (w, h) = (rect.width * size[0] / 2.0, rect.height * size[1] / 2.0);
    [[-w, -h], [w, -h], [w, h], [-w, h]].map(|[x, y]| {
        let p = mat_vec(&turn, [x, y, 1.0]);
        [rect.cx * size[0] + p[0], rect.cy * size[1] + p[1]]
    })
}

/// Whether the rotated frame is covered by the photo everywhere. Straight lines stay straight in
/// perspective, so the corners suffice.
pub fn crop_fits(rect: CropRect, angle: f32, plane: &Plane) -> bool {
    crop_corners(rect, angle, plane.size).iter().all(|p| plane.covers(*p))
}

/// Shrinks a frame around its center until it lies completely in the photo.
pub fn fit_crop(rect: CropRect, angle: f32, plane: &Plane) -> CropRect {
    let valid = |v: f32, default: f32| if v.is_finite() { v } else { default };
    let rect = CropRect {
        cx: valid(rect.cx, 0.5).clamp(0.01, 0.99),
        cy: valid(rect.cy, 0.5).clamp(0.01, 0.99),
        width: valid(rect.width, 1.0).clamp(0.01, 1.0),
        height: valid(rect.height, 1.0).clamp(0.01, 1.0),
    };
    if crop_fits(rect, angle, plane) {
        return rect;
    }
    if !plane.covers([rect.cx * plane.size[0], rect.cy * plane.size[1]]) {
        // The perspective pulled the photo away from under the frame.
        return best_crop(angle, plane);
    }
    let scaled = |s: f32| CropRect { width: rect.width * s, height: rect.height * s, ..rect };
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..24 {
        let middle = (low + high) / 2.0;
        if crop_fits(scaled(middle), angle, plane) { low = middle } else { high = middle }
    }
    scaled(low.max(1e-3))
}

/// Largest frame in the photo's aspect ratio if the user has not chosen one.
pub fn best_crop(angle: f32, plane: &Plane) -> CropRect {
    if plane.flat {
        return fit_crop(CropRect::FULL, angle, plane);
    }
    let covered = |cx: f32, cy: f32| plane.covers([cx * plane.size[0], cy * plane.size[1]]);
    let mut best = CropRect { width: 0.0, height: 0.0, ..CropRect::FULL };
    let mut reach = 0.24;
    while reach > 0.002 {
        let middle = best;
        for i in -2..=2 {
            for j in -2..=2 {
                let (cx, cy) = (middle.cx + i as f32 * reach / 2.0, middle.cy + j as f32 * reach / 2.0);
                if (0.02..=0.98).contains(&cx) && (0.02..=0.98).contains(&cy) && covered(cx, cy) {
                    let found = fit_crop(CropRect { cx, cy, ..CropRect::FULL }, angle, plane);
                    if found.width > best.width {
                        best = found;
                    }
                }
            }
        }
        reach /= 2.0;
    }
    if best.width == 0.0 { CropRect { width: 0.01, height: 0.01, ..best } } else { best }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Geometry {
    /// Visible sensor area.
    pub region: Rect,
    /// Frame coordinates (pixels from the frame center) to sensor region.
    from_frame: Mat3,
    /// Size of the frame in pixels.
    size: [f32; 2],
    resampled: bool,
    pub warp: Option<Arc<WarpGrid>>,
}

impl Geometry {
    pub fn new(image: &SourceImage, crop: &CropEdit, warp: Option<Arc<WarpGrid>>) -> Self {
        let plane = Plane::new(oriented(image, crop).1, crop);
        let rect = match crop.rect {
            Some(rect) => fit_crop(rect, crop.angle, &plane),
            None => best_crop(crop.angle, &plane),
        };
        Self::framed(image, crop, warp, &plane, rect, crop.angle)
    }

    /// The whole rectified picture without frame and fine rotation, as a backdrop for cropping.
    /// Positions without photo are black.
    pub fn backdrop(image: &SourceImage, crop: &CropEdit, warp: Option<Arc<WarpGrid>>) -> Self {
        let plane = Plane::new(oriented(image, crop).1, crop);
        Self::framed(image, crop, warp, &plane, CropRect::FULL, 0.0)
    }

    fn framed(
        image: &SourceImage,
        crop: &CropEdit,
        warp: Option<Arc<WarpGrid>>,
        plane: &Plane,
        rect: CropRect,
        angle: f32,
    ) -> Self {
        let angle = if angle.is_finite() { angle.clamp(-45.0, 45.0) } else { 0.0 };
        let (orient, size) = oriented(image, crop);
        let region = image.crop;
        let to_plane = mat_mul(&shift(rect.cx * size[0], rect.cy * size[1]), &turn(-angle));
        let to_region = mat_mul(
            &shift(region.width as f32 / 2.0, region.height as f32 / 2.0),
            &mat_mul(&orient, &shift(-size[0] / 2.0, -size[1] / 2.0)),
        );
        Self {
            region,
            from_frame: mat_mul(&to_region, &mat_mul(&plane.to_photo, &to_plane)),
            size: [(rect.width * size[0]).max(1.0), (rect.height * size[1]).max(1.0)],
            resampled: warp.is_some() || angle != 0.0 || !plane.flat,
            warp,
        }
    }

    /// Whole picture without edits.
    pub fn plain(image: &SourceImage) -> Self {
        Self::new(image, &CropEdit::default(), None)
    }

    /// Size of the output at full resolution.
    pub fn full_size(&self) -> [u32; 2] {
        self.size.map(|v| (v.round() as u32).max(1))
    }

    /// Shrinks so that the long edge is at most `max_edge`. Never enlarges.
    pub fn output_size(&self, max_edge: Option<u32>) -> [u32; 2] {
        let full = self.full_size();
        let long = full[0].max(full[1]);
        let target = max_edge.unwrap_or(long).clamp(1, long);
        full.map(|v| ((f64::from(v) * f64::from(target) / f64::from(long)).round() as u32).clamp(1, v))
    }

    /// Maps output pixels to the sensor region for a given output size.
    pub fn matrix(&self, output: [u32; 2]) -> Mat3 {
        let output = output.map(|v| v as f32);
        let to_frame = mat_mul(
            &scale(self.size[0] / output[0], self.size[1] / output[1]),
            &shift(-output[0] / 2.0, -output[1] / 2.0),
        );
        mat_mul(&self.from_frame, &to_frame)
    }

    /// Long edge of the sensor region, the unit for [`crate::Point`].
    pub fn unit(&self) -> f32 {
        self.region.width.max(self.region.height) as f32
    }

    /// Position in the finished picture (0 to 1) to position in the photo, with lens correction.
    pub fn to_photo(&self, uv: [f32; 2]) -> [f32; 2] {
        let frame = [0, 1].map(|i| (uv[i] - 0.5) * self.size[i]);
        let [x, y, w] = mat_vec(&self.from_frame, [frame[0], frame[1], 1.0]);
        [x, y].map(|v| v / w.max(1e-3) / self.unit())
    }

    pub fn from_photo(&self, p: [f32; 2]) -> Option<[f32; 2]> {
        let frame = project(&mat_inverse(&self.from_frame)?, p.map(|v| v * self.unit()))?;
        Some([0, 1].map(|i| frame[i] / self.size[i] + 0.5))
    }

    /// Like [`Self::to_photo`], but in the photo before lens correction.
    pub fn to_sensor(&self, uv: [f32; 2]) -> [f32; 2] {
        self.distort(self.to_photo(uv))
    }

    pub fn from_sensor(&self, p: [f32; 2]) -> Option<[f32; 2]> {
        let mut q = p;
        for _ in 0..12 {
            let at = self.distort(q);
            q = [q[0] + p[0] - at[0], q[1] + p[1] - at[1]];
        }
        self.from_photo(q)
    }

    fn distort(&self, p: [f32; 2]) -> [f32; 2] {
        let Some(warp) = &self.warp else { return p };
        let pixel = p.map(|v| v * self.unit());
        let node = warp.at(pixel);
        // Outside the grid the displacement of its border applies.
        let edge = [(warp.columns - 1) as f32 * warp.step, (warp.rows - 1) as f32 * warp.step];
        [0, 1].map(|i| (pixel[i] + node[2 + i] - pixel[i].clamp(0.0, edge[i])) / self.unit())
    }

    /// Whether pixels lie between the sensor grid and therefore need interpolation.
    pub fn is_resampled(&self) -> bool {
        self.resampled
    }
}

/// Size of the photo after quarter turns, for example for [`Plane::new`].
pub fn oriented_size(image: &SourceImage, crop: &CropEdit) -> [f32; 2] {
    oriented(image, crop).1
}

/// Turns centered coordinates of the shown picture into those of the sensor region, plus the size.
fn oriented(image: &SourceImage, crop: &CropEdit) -> (Mat3, [f32; 2]) {
    let Orientation { transpose, flip_x, flip_y } = image.orientation;
    let sign = |flip: bool| if flip { -1.0 } else { 1.0 };
    let swap: Mat3 = [[0.0, 1.0, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]];
    let mut orient = scale(sign(flip_x), sign(flip_y));
    if transpose {
        orient = mat_mul(&orient, &swap);
    }
    for _ in 0..crop.turns % 4 {
        orient = mat_mul(&orient, &[[0.0, 1.0, 0.0], [-1.0, 0.0, 0.0], [0.0, 0.0, 1.0]]);
    }
    orient = mat_mul(&orient, &scale(sign(crop.flip), 1.0));
    let (w, h) = (image.crop.width as f32, image.crop.height as f32);
    (orient, if orient[0][0] == 0.0 { [h, w] } else { [w, h] })
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIZE: [f32; 2] = [6000.0, 4000.0];

    fn tilted(vertical: f32, horizontal: f32) -> Plane {
        Plane::new(SIZE, &CropEdit { vertical, horizontal, ..Default::default() })
    }

    #[test]
    fn rotated_crop_shrinks_until_it_fits() {
        let plane = tilted(0.0, 0.0);
        let rect = fit_crop(CropRect::FULL, 10.0, &plane);
        assert!(crop_fits(rect, 10.0, &plane));
        assert!((rect.width - rect.height).abs() < 1e-6 && rect.width < 0.95 && rect.width > 0.6);
        assert_eq!(fit_crop(CropRect::FULL, 0.0, &plane), CropRect::FULL);
        assert_eq!(best_crop(0.0, &plane), CropRect::FULL);
        let broken = CropRect { cx: f32::NAN, cy: 7.0, width: -1.0, height: f32::INFINITY };
        assert!(crop_fits(fit_crop(broken, 3.0, &plane), 3.0, &plane));
    }

    #[test]
    fn perspective_crop_is_filled_and_large() {
        for (vertical, horizontal) in [(40.0, 0.0), (-70.0, 20.0), (0.0, 60.0), (100.0, -100.0)] {
            for angle in [0.0, 5.0] {
                let plane = tilted(vertical, horizontal);
                let rect = best_crop(angle, &plane);
                assert!(crop_fits(rect, angle, &plane));
                let centered = fit_crop(CropRect::FULL, angle, &plane);
                assert!(rect.width >= centered.width - 1e-3 && rect.width > 0.25, "{rect:?}");
            }
        }
    }

    #[test]
    fn negative_vertical_widens_the_top() {
        let plane = tilted(-50.0, 0.0);
        let width = |y: f32| {
            let at = |x: f32| project(&plane.to_photo, [x, y]).unwrap()[0];
            at(4000.0) - at(2000.0)
        };
        // At the top the same width shows less of the photo, so it is stretched.
        assert!(width(500.0) < width(3500.0) * 0.9);
        let right = tilted(0.0, 50.0);
        let height = |x: f32| {
            let at = |y: f32| project(&right.to_photo, [x, y]).unwrap()[1];
            at(2500.0) - at(1500.0)
        };
        assert!(height(5000.0) < height(1000.0) * 0.9);
    }

    #[test]
    fn four_turns_and_two_mirrors_change_nothing() {
        let rect = CropRect { cx: 0.3, cy: 0.6, width: 0.4, height: 0.2 };
        for flip in [false, true] {
            let start =
                CropEdit { flip, angle: 4.0, rect: Some(rect), turns: 1, vertical: 20.0, horizontal: -7.0 };
            let mut crop = start;
            for _ in 0..4 {
                crop.rotate(true);
            }
            crop.mirror();
            crop.mirror();
            crop.rotate(true);
            crop.rotate(false);
            let (a, b) = (crop.rect.unwrap(), rect);
            assert!((a.cx - b.cx).abs() < 1e-5 && (a.cy - b.cy).abs() < 1e-5);
            assert_eq!(CropEdit { rect: None, ..crop }, CropEdit { rect: None, ..start });
        }
    }

    /// Turning and mirroring the finished picture must not change its content.
    #[test]
    fn turning_keeps_perspective_attached_to_the_content() {
        let crop = CropEdit { vertical: 35.0, horizontal: -20.0, ..Default::default() };
        let point = [0.31, 0.22];
        let look = |crop: &CropEdit, size: [f32; 2], p: [f32; 2]| {
            let q = project(&Plane::new(size, crop).to_photo, [p[0] * size[0], p[1] * size[1]]).unwrap();
            [q[0] / size[0], q[1] / size[1]]
        };
        let before = look(&crop, SIZE, point);
        let mut turned = crop;
        turned.rotate(true);
        let after = look(&turned, [SIZE[1], SIZE[0]], [1.0 - point[1], point[0]]);
        assert!((after[0] - (1.0 - before[1])).abs() < 1e-3 && (after[1] - before[0]).abs() < 1e-3);
        let mut mirrored = crop;
        mirrored.mirror();
        let after = look(&mirrored, SIZE, [1.0 - point[0], point[1]]);
        assert!((after[0] - (1.0 - before[0])).abs() < 1e-3 && (after[1] - before[1]).abs() < 1e-3);
    }
}

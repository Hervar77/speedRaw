//! Where the frames of other programs lie on the photo.

use rd_core::{CropRect, Orientation};

/// Position in the stored picture to position in the shown one, both from 0 to 1.
pub fn shown(orientation: Orientation, [x, y]: [f32; 2]) -> [f32; 2] {
    let x = if orientation.flip_x { 1.0 - x } else { x };
    let y = if orientation.flip_y { 1.0 - y } else { y };
    if orientation.transpose { [y, x] } else { [x, y] }
}

/// The other way round.
pub fn stored(orientation: Orientation, [x, y]: [f32; 2]) -> [f32; 2] {
    let [x, y] = if orientation.transpose { [y, x] } else { [x, y] };
    [if orientation.flip_x { 1.0 - x } else { x }, if orientation.flip_y { 1.0 - y } else { y }]
}

/// Quarter turns and mirroring that lead from one orientation to the other.
pub fn difference(from: Orientation, to: Orientation) -> (u8, bool) {
    // Any point off the axes tells all of them apart.
    let point = [0.2, 0.3];
    let (mut at, wanted) = (shown(from, point), shown(to, point));
    let near = |a: [f32; 2], b: [f32; 2]| (a[0] - b[0]).abs() + (a[1] - b[1]).abs() < 1e-3;
    for turns in 0..4 {
        for flip in [false, true] {
            if near(if flip { [1.0 - at[0], at[1]] } else { at }, wanted) {
                return (turns, flip);
            }
        }
        at = [1.0 - at[1], at[0]];
    }
    (0, false)
}

/// Frame on a picture of this size that was turned clockwise around its center. `offset` leads from
/// there to the center of the frame, both in pixels of the turned picture.
pub fn centered(offset: [f32; 2], frame: [f32; 2], angle: f32, [width, height]: [f32; 2]) -> CropRect {
    let (sin, cos) = angle.to_radians().sin_cos();
    let [dx, dy] = offset;
    CropRect {
        cx: (0.5 + (dx * cos + dy * sin) / width).clamp(0.0, 1.0),
        cy: (0.5 + (dy * cos - dx * sin) / height).clamp(0.0, 1.0),
        width: (frame[0] / width).clamp(0.01, 1.0),
        height: (frame[1] / height).clamp(0.01, 1.0),
    }
}

/// Frame given as left, top, width and height of the turned picture including its empty corners.
pub fn on_turned([x, y, w, h]: [f32; 4], angle: f32, size: [f32; 2]) -> CropRect {
    let (sin, cos) = angle.to_radians().sin_cos();
    let outer = [size[0] * cos + size[1] * sin.abs(), size[0] * sin.abs() + size[1] * cos];
    let offset = [(x + w / 2.0 - 0.5) * outer[0], (y + h / 2.0 - 0.5) * outer[1]];
    centered(offset, [w * outer[0], h * outer[1]], angle, size)
}

/// A frame on the stored picture becomes one on the shown picture.
pub fn show(rect: CropRect, orientation: Orientation) -> CropRect {
    let [cx, cy] = shown(orientation, [rect.cx, rect.cy]);
    let (width, height) = match orientation.transpose {
        true => (rect.height, rect.width),
        false => (rect.width, rect.height),
    };
    CropRect { cx, cy, width, height }
}

/// Size of the picture without its orientation.
pub fn stored_size(size: [u32; 2], camera: Orientation) -> [f32; 2] {
    let [width, height] = size.map(|v| v as f32);
    if camera.transpose { [height, width] } else { [width, height] }
}

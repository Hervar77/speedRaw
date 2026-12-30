//! Writes a small uncompressed DNG with known content.

pub const BLACK: u16 = 512;
pub const WHITE: u16 = 15_000;
/// Reciprocals of the white balance: red x2, blue x1.6.
pub const NEUTRAL: [f32; 3] = [0.5, 1.0, 0.625];
/// Baseline exposure in stops.
pub const BASELINE: f32 = 0.5;
/// XYZ to camera (D65), in the order of magnitude of a real camera.
pub const MATRIX: [[f32; 3]; 3] = [[0.7, -0.15, -0.08], [-0.45, 1.25, 0.22], [-0.08, 0.17, 0.6]];

/// `scene(x, y)` delivers white-balanced camera RGB, 0..1. The pattern is RGGB.
#[allow(dead_code)]
pub fn dng(width: u32, height: u32, orientation: u16, scene: impl Fn(u32, u32) -> [f32; 3]) -> Vec<u8> {
    exposed(width, height, orientation, 100, scene)
}

/// Taken with 1/`speed` of a second.
pub fn exposed(
    width: u32,
    height: u32,
    orientation: u16,
    speed: u32,
    scene: impl Fn(u32, u32) -> [f32; 3],
) -> Vec<u8> {
    let mut pixels = Vec::with_capacity((width * height * 2) as usize);
    for y in 0..height {
        for x in 0..width {
            let c = [[0, 1], [1, 2]][(y % 2) as usize][(x % 2) as usize];
            let v = (scene(x, y)[c] * NEUTRAL[c]).clamp(0.0, 1.0);
            let raw = f32::from(BLACK) + v * f32::from(WHITE - BLACK);
            pixels.extend((raw.round() as u16).to_le_bytes());
        }
    }

    let shorts =
        |v: &[u16]| (3u16, v.len() as u32, v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
    let longs =
        |v: &[u32]| (4u16, v.len() as u32, v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
    let bytes = |v: &[u8]| (1u16, v.len() as u32, v.to_vec());
    let ascii = |s: &str| (2u16, s.len() as u32 + 1, [s.as_bytes(), &[0]].concat());
    let ratios = |kind: u16, v: &[f32]| {
        let data = v.iter().flat_map(|v| [(v * 10_000.0).round() as i32, 10_000]).flat_map(i32::to_le_bytes);
        (kind, v.len() as u32, data.collect::<Vec<u8>>())
    };

    // The capture data follows directly after the pixels: one entry, end, and its value.
    let capture = (8 + pixels.len() as u32).next_multiple_of(4);
    // Sorted by tag number, as required by TIFF.
    let entries = [
        (254u16, longs(&[0])),
        (256, longs(&[width])),
        (257, longs(&[height])),
        (258, shorts(&[16])),
        (259, shorts(&[1])),
        (262, shorts(&[32803])),
        (271, ascii("Test camera")),
        (272, ascii("Synthetic 1")),
        (273, longs(&[8])),
        (274, shorts(&[orientation])),
        (277, shorts(&[1])),
        (278, longs(&[height])),
        (279, longs(&[pixels.len() as u32])),
        (284, shorts(&[1])),
        (33421, shorts(&[2, 2])),
        (33422, bytes(&[0, 1, 1, 2])),
        (34665, longs(&[capture])),
        (50706, bytes(&[1, 4, 0, 0])),
        (50708, ascii("Test camera Synthetic 1")),
        (50714, shorts(&[BLACK])),
        (50717, longs(&[u32::from(WHITE)])),
        (50721, ratios(10, MATRIX.as_flattened())),
        (50728, ratios(5, &NEUTRAL)),
        (50730, ratios(10, &[BASELINE])),
        (50778, shorts(&[21])),
    ];

    // Header, pixels, external values, directory.
    let mut out = b"II*\0\0\0\0\0".to_vec();
    out.extend(pixels);
    out.resize(capture as usize, 0);
    out.extend([1u16, 33434, 5].iter().flat_map(|v| v.to_le_bytes()));
    out.extend([1, capture + 18, 0, 1, speed].iter().flat_map(|v: &u32| v.to_le_bytes()));
    let mut dir = (entries.len() as u16).to_le_bytes().to_vec();
    for (tag, (kind, count, mut data)) in entries {
        dir.extend(tag.to_le_bytes());
        dir.extend(kind.to_le_bytes());
        dir.extend(count.to_le_bytes());
        if data.len() <= 4 {
            data.resize(4, 0);
            dir.extend(data);
        } else {
            out.resize(out.len().next_multiple_of(4), 0);
            dir.extend((out.len() as u32).to_le_bytes());
            out.extend(data);
        }
    }
    dir.extend([0; 4]);
    out.resize(out.len().next_multiple_of(4), 0);
    let start = out.len() as u32;
    out[4..8].copy_from_slice(&start.to_le_bytes());
    out.extend(dir);
    out
}

mod support;

use rd_core::{Cfa, Orientation, Pixels, mat_vec};
use rd_raw::{LoadError, load, load_info};

fn temp(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("rd-{}-{name}", std::process::id()))
}

#[test]
fn dng_is_normalized() {
    let path = temp("gray.dng");
    std::fs::write(&path, support::dng(64, 48, 6, |_, _| [0.5; 3])).unwrap();
    let (image, info) = (load(&path), load_info(&path));
    std::fs::remove_file(&path).unwrap();
    let image = image.unwrap();
    assert_eq!(info.unwrap().model, "Synthetic 1");

    assert_eq!((image.width, image.height), (64, 48));
    assert_eq!(image.orientation, Orientation::from_exif(6));
    assert_eq!(image.info.model, "Synthetic 1");
    for (got, want) in image.white_balance.iter().zip([2.0, 1.0, 1.6]) {
        assert!((got - want).abs() < 1e-3, "{:?}", image.white_balance);
    }
    let Pixels::Mosaic { cfa, data } = &image.pixels else { panic!("mosaic expected") };
    assert_eq!(*cfa, Cfa::rggb());
    // Black level, white level and white balance together yield the scene again.
    for y in 0..2 {
        for x in 0..2 {
            let v = data[y * 64 + x] * image.white_balance[cfa.color(x, y)];
            assert!((v - 0.5).abs() < 1e-3, "{v}");
        }
    }
    // Neutral stays neutral, lifted by the baseline exposure from the file.
    let want = 0.5 * support::BASELINE.exp2();
    for v in mat_vec(&image.to_working, [0.5; 3]) {
        assert!((v - want).abs() < 1e-3, "{v} instead of {want}");
    }
}

/// As Adobe programs write it: finished colors of 8 bit, stored with a curve that the file describes.
fn linear_dng(illuminant: u16) -> Vec<u8> {
    let shorts = |v: &[u16]| (3u16, v.len(), v.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<u8>>());
    let long = |v: u32| (4u16, 1, v.to_le_bytes().to_vec());
    let ratios = |v: &[i32]| {
        let data = v.iter().flat_map(|v| [v.to_le_bytes(), 1000i32.to_le_bytes()].concat()).collect();
        (10u16, v.len(), data)
    };
    // The square of each value.
    let area: Vec<u8> = [0u32, 0, 32, 32, 0, 3, 1, 1, 2].iter().flat_map(|v| v.to_be_bytes()).collect();
    let factors: Vec<u8> = [0.0f64, 0.0, 1.0].iter().flat_map(|v| v.to_be_bytes()).collect();
    let steps: Vec<u8> = [1u32, 8, 0x0103_0000, 0, (area.len() + factors.len()) as u32]
        .iter()
        .flat_map(|v| v.to_be_bytes())
        .chain(area)
        .chain(factors)
        .collect();
    let text = |t: &str| (2u16, t.len() + 1, [t.as_bytes(), b"\0"].concat());
    let entries = [
        (254u16, long(0)),
        (256, long(32)),
        (257, long(32)),
        (258, shorts(&[8, 8, 8])),
        (259, shorts(&[1])),
        (262, shorts(&[34892])),
        (271, text("Test")),
        (272, text("Linear")),
        (273, long(0)),
        (277, shorts(&[3])),
        (278, long(32)),
        (279, long(32 * 32 * 3)),
        (50706, (1, 4, vec![1, 4, 0, 0])),
        (50708, text("JPEG")),
        (50717, shorts(&[255, 255, 255])),
        (50721, ratios(&[3134, -1617, -491, -979, 1916, 34, 72, -229, 1405])),
        (50728, ratios(&[1000, 1000, 1000])),
        (50778, shorts(&[illuminant])),
        (51009, (7, steps.len(), steps)),
    ];
    let mut head = [&b"II*\0"[..], &8u32.to_le_bytes(), &(entries.len() as u16).to_le_bytes()].concat();
    let start = head.len() + entries.len() * 12 + 4;
    let picture = (start + entries.iter().map(|e| e.1.2.len().next_multiple_of(4)).sum::<usize>()) as u32;
    let mut rest = Vec::new();
    for (tag, (kind, count, mut data)) in entries {
        if tag == 273 {
            data = picture.to_le_bytes().to_vec();
        }
        head.extend([tag.to_le_bytes(), kind.to_le_bytes()].concat());
        head.extend((count as u32).to_le_bytes());
        let inside = data.len() <= 4;
        data.resize(data.len().next_multiple_of(4), 0);
        if inside {
            head.extend(&data);
            rest.extend([0; 4]);
        } else {
            head.extend(((start + rest.len()) as u32).to_le_bytes());
            rest.extend(&data);
        }
    }
    head.extend([0; 4]);
    head.extend(rest);
    head.resize(picture as usize, 0);
    head.extend([128; 32 * 32 * 3]);
    head
}

#[test]
fn finished_pictures_in_dng_stay_as_they_are() {
    let path = temp("linear.dng");
    let load = |illuminant| {
        std::fs::write(&path, linear_dng(illuminant)).unwrap();
        let image = load(&path);
        std::fs::remove_file(&path).unwrap();
        image.unwrap()
    };
    let (finished, raw) = (load(0), load(21));
    assert!(!finished.needs_base_curve && raw.needs_base_curve);
    let Pixels::Rgb(pixels) = &finished.pixels else { panic!("colors expected") };
    let want = (128.0f32 / 255.0).powi(2);
    assert!(pixels.iter().flatten().all(|v| (v - want).abs() < 1e-3), "{:?} {want}", pixels[0]);
    for v in mat_vec(&finished.to_working, [0.5; 3]) {
        assert!((v - 0.5).abs() < 1e-3, "{v}");
    }
}

#[test]
fn broken_files_are_errors() {
    assert!(matches!(load(&temp("missing.dng")), Err(LoadError::Io(_))));
    let path = temp("broken.cr3");
    std::fs::write(&path, b"this is not a photo").unwrap();
    let result = load(&path);
    std::fs::remove_file(&path).unwrap();
    assert!(matches!(result, Err(LoadError::Raw(_))), "{result:?}");
}

/// Centers of the six patches in the fixtures, in display order.
fn patches(path: &std::path::Path) -> (u32, u32, Vec<[i32; 3]>) {
    let image = rd_raw::load_preview(path).unwrap().unwrap().into_rgb8();
    let (w, h) = image.dimensions();
    let (cw, ch) = if w > h { (w / 3, h / 2) } else { (w / 2, h / 3) };
    let centers = (0..h / ch).flat_map(|y| (0..w / cw).map(move |x| (x * cw + cw / 2, y * ch + ch / 2)));
    (w, h, centers.map(|(x, y)| image.get_pixel(x, y).0.map(i32::from)).collect())
}

fn assert_close(name: &str, got: &[[i32; 3]], want: &[[i32; 3]], tolerance: i32) {
    for (got, want) in got.iter().zip(want) {
        let off = got.iter().zip(want).map(|(a, b)| (a - b).abs()).max().unwrap();
        assert!(off <= tolerance, "{name}: {got:?} instead of {want:?}");
    }
}

const PATCHES: [[i32; 3]; 6] =
    [[200, 40, 40], [40, 180, 60], [40, 60, 200], [230, 210, 60], [128, 128, 128], [20, 20, 20]];

fn fixture(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/data").join(name)
}

#[test]
fn modern_formats_have_the_right_colors() {
    for name in ["patches.heic", "patches.avif", "patches.jxl"] {
        let (w, h, colors) = patches(&fixture(name));
        assert_eq!((w, h, colors.len()), (96, 64, 6), "{name}");
        assert_close(name, &colors, &PATCHES, 5);
        // The full image goes through linear light and must show the same colors.
        let image = load(&fixture(name)).unwrap();
        let Pixels::Rgb(data) = &image.pixels else { panic!("RGB expected") };
        let gray = mat_vec(&image.to_working, data[48 * image.width + 48]);
        assert!(gray.iter().all(|v| (v - 0.216).abs() < 0.01), "{name}: {gray:?}");
    }
}

#[test]
fn avif_rotation_is_applied() {
    // A quarter turn counterclockwise moves the right column to the top.
    let (w, h, colors) = patches(&fixture("rotated.avif"));
    assert_eq!((w, h), (64, 96));
    let turned = [2, 5, 1, 4, 0, 3].map(|i| PATCHES[i]);
    assert_close("rotated.avif", &colors, &turned, 5);
    assert_eq!(load(&fixture("rotated.avif")).unwrap().orientation, Orientation::from_exif(8));
}

/// Reference values come from Little CMS, relative colorimetric.
#[test]
fn embedded_profiles_are_converted() {
    let (_, _, colors) = patches(&fixture("wide_gamut.jpg"));
    let want = [[233, 35, 35], [0, 181, 42], [21, 57, 205], [238, 211, 33], [129, 129, 129], [12, 12, 12]];
    assert_close("wide_gamut.jpg", &colors, &want, 5);
}

/// Whatever is in a file: an error for this photo is fine, a crash is not.
#[test]
fn damaged_files_never_crash() {
    const ROUNDS: usize = if cfg!(debug_assertions) { 60 } else { 600 };
    let mut files: Vec<(String, Vec<u8>)> =
        ["patches.heic", "patches.avif", "patches.jxl", "wide_gamut.jpg", "rotated.avif"]
            .map(|n| (n.to_owned(), std::fs::read(fixture(n)).unwrap()))
            .into();
    files.push(("photo.dng".into(), support::dng(64, 48, 6, |_, _| [0.5; 3])));
    let mut random = 7u32;
    let mut next = |limit: usize| {
        random ^= random << 13;
        random ^= random >> 17;
        random ^= random << 5;
        random as usize % limit
    };
    std::panic::set_hook(Box::new(|_| {}));
    for (name, good) in &files {
        let path = temp(&format!("damaged-{name}"));
        for round in 0..ROUNDS {
            let mut bad = good.clone();
            if round % 3 == 0 {
                bad.truncate(next(good.len()));
            } else {
                for _ in 0..1 + round / 4 {
                    let at = next(bad.len());
                    bad[at] = next(256) as u8;
                }
            }
            std::fs::write(&path, &bad).unwrap();
            let _ = (load(&path), load_info(&path), rd_raw::load_preview(&path));
        }
        std::fs::remove_file(&path).unwrap();
    }
    let _ = std::panic::take_hook();
}

/// The synthetic file is a DNG already, so it is copied. Real cameras are checked by hand.
#[test]
fn dng_conversion_verifies_and_refuses_pictures() {
    let (from, to) = (temp("from.dng"), temp("to.tmp"));
    std::fs::write(&from, support::dng(64, 48, 6, |x, _| [x as f32 / 64.0; 3])).unwrap();
    rd_raw::convert_to_dng(&from, &to).unwrap();
    assert_eq!(std::fs::read(&from).unwrap(), std::fs::read(&to).unwrap());
    assert!(rd_raw::convert_to_dng(&fixture("wide_gamut.jpg"), &to).is_err());
    let details = rd_raw::load_details(&from).unwrap();
    assert_eq!(details.size, Some([48, 64]), "turned by the orientation");
    for path in [from, to] {
        std::fs::remove_file(path).unwrap();
    }
    assert_eq!(rd_raw::load_details(&fixture("patches.heic")).unwrap().size, Some([96, 64]));
    assert_eq!(rd_raw::load_details(&fixture("wide_gamut.jpg")).unwrap().size, Some([96, 64]));
}

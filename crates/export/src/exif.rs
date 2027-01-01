//! Builds a small EXIF block with the capture data. Location data is left out on purpose.

use rd_core::PhotoInfo;

use crate::credits::Credits;

pub enum Value {
    Ascii(String),
    Short(u16),
    Long(u32),
    Rational(u32, u32),
}

/// Entries of the main directory, and of the one with the capture data. Sorted, as TIFF demands.
pub struct Entries {
    pub main: Vec<(u16, Value)>,
    pub details: Vec<(u16, Value)>,
}

/// `srgb`: the picture is in this color space, otherwise only its profile tells.
pub fn entries(info: &PhotoInfo, credits: &Credits, software: &str, srgb: bool) -> Entries {
    let text = |tag: u16, value: &str| (!value.is_empty()).then(|| (tag, Value::Ascii(value.to_owned())));
    let thousandths = |v: f32| Value::Rational((v * 1000.0).round() as u32, 1000);
    let shutter = info
        .shutter_seconds
        .map(|s| if s < 0.3 { Value::Rational(1, (1.0 / s).round() as u32) } else { thousandths(s) });

    let details: Vec<(u16, Value)> = [
        shutter.map(|v| (0x829A, v)),
        info.aperture.map(|v| (0x829D, thousandths(v))),
        info.iso.map(|v| (0x8827, Value::Short(v.min(65535) as u16))),
        info.taken.as_deref().and_then(|v| text(0x9003, v)),
        info.focal_length.map(|v| (0x920A, thousandths(v))),
        Some((0xA001, Value::Short(if srgb { 1 } else { 0xFFFF }))),
        info.lens.as_deref().and_then(|v| text(0xA434, v)),
    ]
    .into_iter()
    .flatten()
    .collect();

    let main: Vec<(u16, Value)> = [
        text(0x010F, &info.make),
        text(0x0110, &info.model),
        // The pixels are already rotated.
        Some((0x0112, Value::Short(1))),
        text(0x0131, software),
        text(0x013B, &credits.author),
        text(0x8298, &credits.copyright),
    ]
    .into_iter()
    .flatten()
    .collect();
    Entries { main, details }
}

/// The block for JPEG and PNG.
pub fn build(entries: Entries) -> Vec<u8> {
    let Entries { mut main, details } = entries;
    main.push((0x8769, Value::Long(0)));

    let mut out = b"II*\0\x08\0\0\0".to_vec();
    let pointer = directory(&mut out, &main);
    let start = out.len() as u32;
    // The last entry points to the second directory.
    out[pointer..pointer + 4].copy_from_slice(&start.to_le_bytes());
    directory(&mut out, &details);
    out
}

/// Appends a directory. Returns the position of the value in the last entry.
fn directory(out: &mut Vec<u8>, entries: &[(u16, Value)]) -> usize {
    out.extend((entries.len() as u16).to_le_bytes());
    let mut data = Vec::new();
    let data_start = out.len() + entries.len() * 12 + 4;
    for (tag, value) in entries {
        let (kind, count, bytes): (u16, u32, Vec<u8>) = match value {
            Value::Ascii(s) => {
                let bytes = [s.as_bytes(), &[0]].concat();
                (2, bytes.len() as u32, bytes)
            }
            Value::Short(v) => (3, 1, v.to_le_bytes().to_vec()),
            Value::Long(v) => (4, 1, v.to_le_bytes().to_vec()),
            Value::Rational(a, b) => (5, 1, [a.to_le_bytes(), b.to_le_bytes()].concat()),
        };
        out.extend(tag.to_le_bytes());
        out.extend(kind.to_le_bytes());
        out.extend(count.to_le_bytes());
        if bytes.len() <= 4 {
            let mut inline = bytes;
            inline.resize(4, 0);
            out.extend(inline);
        } else {
            out.extend(((data_start + data.len()) as u32).to_le_bytes());
            data.extend(bytes);
            // Values start at even addresses.
            data.resize(data.len().next_multiple_of(2), 0);
        }
    }
    let last = out.len() - 4;
    out.extend([0; 4]);
    out.extend(data);
    last
}

//! Capture data of TIFF files, which lies between their pixels. Copies only that into a small block,
//! so that not hundreds of megabytes have to be read.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

const DETAILS: u16 = 0x8769;
const POSITION: u16 = 0x8825;
/// Larger values are pictures or lists of their parts.
const MOST: usize = 1 << 16;
const MOST_ENTRIES: usize = 512;

struct Source {
    file: File,
    little: bool,
}

impl Source {
    fn read(&mut self, at: u32, length: usize) -> Option<Vec<u8>> {
        let mut data = vec![0; length];
        self.file.seek(SeekFrom::Start(at.into())).ok()?;
        self.file.read_exact(&mut data).ok()?;
        Some(data)
    }

    fn short(&self, b: &[u8]) -> u16 {
        let b = [b[0], b[1]];
        if self.little { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) }
    }

    fn long(&self, b: &[u8]) -> u32 {
        let b = [b[0], b[1], b[2], b[3]];
        if self.little { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) }
    }

    fn bytes(&self, v: u32) -> [u8; 4] {
        if self.little { v.to_le_bytes() } else { v.to_be_bytes() }
    }

    /// Copies a directory to the end of `out`. Returns where it begins there.
    fn copy(&mut self, at: u32, first: bool, out: &mut Vec<u8>) -> Option<u32> {
        let head = self.read(at, 2)?;
        let count = usize::from(self.short(&head)).min(MOST_ENTRIES);
        let all = self.read(at.checked_add(2)?, count * 12)?;
        let mut kept: Vec<([u8; 8], u16, Vec<u8>)> = Vec::new();
        for entry in all.as_chunks::<12>().0 {
            let (tag, kind) = (self.short(&entry[..2]), self.short(&entry[2..4]));
            let size = match kind {
                1 | 2 | 6 | 7 => 1,
                3 | 8 => 2,
                4 | 9 | 11 | 13 => 4,
                5 | 10 | 12 => 8,
                _ => continue,
            };
            let length = (self.long(&entry[4..8]) as usize).saturating_mul(size);
            // Where the pixels are means nothing here.
            if length == 0 || length > MOST || matches!(tag, 273 | 279 | 324 | 325 | 330) {
                continue;
            }
            let data = match length {
                ..=4 => entry[8..].to_vec(),
                _ => match self.read(self.long(&entry[8..]), length) {
                    Some(data) => data,
                    None => continue,
                },
            };
            let mut head = [0; 8];
            head.copy_from_slice(&entry[..8]);
            kept.push((head, tag, data));
        }
        out.resize(out.len().next_multiple_of(2), 0);
        let start = out.len();
        let number = kept.len() as u16;
        out.extend(if self.little { number.to_le_bytes() } else { number.to_be_bytes() });
        out.resize(start + 2 + kept.len() * 12 + 4, 0);
        for (i, (head, tag, data)) in kept.into_iter().enumerate() {
            let value = if matches!(tag, DETAILS | POSITION) && first && data.len() == 4 {
                let target = self.long(&data);
                self.copy(target, false, out).map_or([0; 4], |place| self.bytes(place))
            } else if data.len() <= 4 {
                [data[0], data[1], data[2], data[3]]
            } else {
                out.resize(out.len().next_multiple_of(2), 0);
                let place = out.len() as u32;
                out.extend(data);
                self.bytes(place)
            };
            let entry = start + 2 + i * 12;
            out[entry..entry + 8].copy_from_slice(&head);
            out[entry + 8..entry + 12].copy_from_slice(&value);
        }
        Some(start as u32)
    }
}

/// `None` if there is nothing readable.
pub fn read(path: &Path) -> Option<Vec<u8>> {
    let mut head = [0; 8];
    let mut file = File::open(path).ok()?;
    file.read_exact(&mut head).ok()?;
    let mut source = Source { file, little: &head[..2] == b"II" };
    if !matches!(&head[..2], b"II" | b"MM") || source.short(&head[2..4]) != 42 {
        return None;
    }
    let first = source.long(&head[4..]);
    let mut out = head.to_vec();
    let start = source.copy(first, true, &mut out)?;
    let start = source.bytes(start);
    out[4..8].copy_from_slice(&start);
    Some(out)
}

//! XMP inside of photos. Programs write it into finished pictures and DNG files instead of next to
//! them. Only reads as much as needed, because this happens for every photo of a folder.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::Path;

/// Starts the block in JPEG files.
const MARK: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
const MAX: u32 = 16 << 20;
/// Tag of the block in TIFF and DNG files.
const TAG: u16 = 700;

pub fn can_contain(photo: &Path) -> bool {
    let extension = photo.extension().and_then(|e| e.to_str()).unwrap_or_default().to_ascii_lowercase();
    matches!(extension.as_str(), "jpg" | "jpeg" | "tif" | "tiff" | "dng")
}

pub fn read(photo: &Path) -> Option<String> {
    if !can_contain(photo) {
        return None;
    }
    let mut file = File::open(photo).ok()?;
    let mut start = [0; 8];
    file.read_exact(&mut start).ok()?;
    let data = match &start[..2] {
        [0xff, 0xd8] => jpeg(&mut file),
        b"II" | b"MM" => tiff(&mut file, start),
        _ => Ok(None),
    };
    let text = String::from_utf8(data.ok()??).ok()?;
    Some(text.trim_end_matches('\0').to_owned())
}

/// The blocks before the picture follow each other.
fn jpeg(file: &mut File) -> io::Result<Option<Vec<u8>>> {
    let mut at = 2;
    loop {
        file.seek(SeekFrom::Start(at))?;
        let mut head = [0; 4];
        file.read_exact(&mut head)?;
        let length = u16::from_be_bytes([head[2], head[3]]);
        // The picture begins, or this is not a JPEG after all.
        if head[0] != 0xff || head[1] == 0xda || length < 2 {
            return Ok(None);
        }
        let length = usize::from(length) - 2;
        if head[1] == 0xe1 && length > MARK.len() {
            let mut mark = [0; MARK.len()];
            file.read_exact(&mut mark)?;
            if mark == *MARK {
                let mut data = vec![0; length - MARK.len()];
                file.read_exact(&mut data)?;
                return Ok(Some(data));
            }
        }
        at += 4 + length as u64;
    }
}

fn tiff(file: &mut File, start: [u8; 8]) -> io::Result<Option<Vec<u8>>> {
    let little = start[0] == b'I';
    let short = |b: &[u8]| {
        let b = [b[0], b[1]];
        if little { u16::from_le_bytes(b) } else { u16::from_be_bytes(b) }
    };
    let long = |b: &[u8]| {
        let b = [b[0], b[1], b[2], b[3]];
        if little { u32::from_le_bytes(b) } else { u32::from_be_bytes(b) }
    };
    if short(&start[2..]) != 42 {
        return Ok(None);
    }
    file.seek(SeekFrom::Start(long(&start[4..]).into()))?;
    let mut count = [0; 2];
    file.read_exact(&mut count)?;
    let mut entries = vec![0; usize::from(short(&count)) * 12];
    file.read_exact(&mut entries)?;
    for entry in entries.as_chunks::<12>().0 {
        let length = long(&entry[4..]);
        if short(entry) == TAG && length > 4 && length < MAX {
            file.seek(SeekFrom::Start(long(&entry[8..]).into()))?;
            let mut data = vec![0; length as usize];
            file.read_exact(&mut data)?;
            return Ok(Some(data));
        }
    }
    Ok(None)
}

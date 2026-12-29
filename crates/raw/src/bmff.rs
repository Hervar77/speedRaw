//! Reads what the decoder does not deliver from an AVIF file: color profile, rotation and EXIF.
//! Damaged entries are skipped, the decoder checks the picture itself.

#[derive(Debug, Default, PartialEq)]
pub struct Extras {
    pub icc: Option<Vec<u8>>,
    /// Primaries and transfer function as numbers from ITU-T H.273.
    pub cicp: Option<(u16, u16)>,
    /// Counterclockwise quarter turns.
    pub turns: u8,
    /// Mirror afterwards: 0 swaps top and bottom, 1 left and right.
    pub mirror: Option<u8>,
    pub exif: Option<Vec<u8>>,
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let (head, tail) = self.0.split_at_checked(n)?;
        self.0 = tail;
        Some(head)
    }

    /// Number from up to eight bytes, most significant first.
    fn number(&mut self, bytes: usize) -> Option<u64> {
        Some(self.take(bytes)?.iter().fold(0, |v, b| v << 8 | u64::from(*b)))
    }

    /// Next box: kind and content.
    fn next_box(&mut self) -> Option<(&'a [u8], &'a [u8])> {
        let whole = self.0;
        let short = self.number(4)?;
        let kind = self.take(4)?;
        let (size, header) = match short {
            0 => (whole.len() as u64, 8),
            1 => (self.number(8)?, 16),
            size => (size, 8),
        };
        let content = whole.get(header..usize::try_from(size).ok()?)?;
        self.0 = &whole[header + content.len()..];
        Some((kind, content))
    }
}

fn boxes(data: &[u8]) -> impl Iterator<Item = (&[u8], &[u8])> {
    let mut reader = Reader(data);
    std::iter::from_fn(move || reader.next_box())
}

fn find<'a>(data: &'a [u8], kind: &[u8]) -> Option<&'a [u8]> {
    boxes(data).find(|(k, _)| *k == kind).map(|(_, content)| content)
}

pub fn read(file: &[u8]) -> Extras {
    let mut extras = Extras::default();
    // Version and flags precede the content.
    let Some(meta) = find(file, b"meta").and_then(|m| m.get(4..)) else { return extras };
    if let Some(used) = properties(meta) {
        for (kind, content) in used {
            match kind {
                b"colr" => color(content, &mut extras),
                b"irot" => extras.turns = content.first().map_or(0, |v| v & 3),
                b"imir" => extras.mirror = content.first().map(|v| v & 1),
                _ => {}
            }
        }
    }
    extras.exif = exif(file, meta);
    extras
}

fn color(content: &[u8], extras: &mut Extras) {
    let mut r = Reader(content);
    match r.take(4) {
        Some(b"prof" | b"rICC") => extras.icc = Some(r.0.to_vec()),
        Some(b"nclx") => {
            if let (Some(primaries), Some(transfer)) = (r.number(2), r.number(2)) {
                extras.cicp = Some((primaries as u16, transfer as u16));
            }
        }
        _ => {}
    }
}

/// Properties of the primary picture.
fn properties(meta: &[u8]) -> Option<Vec<(&[u8], &[u8])>> {
    let mut primary = Reader(find(meta, b"pitm")?);
    let long = primary.number(4)? >> 24 > 0;
    let primary = primary.number(if long { 4 } else { 2 })?;
    let iprp = find(meta, b"iprp")?;
    let all: Vec<_> = boxes(find(iprp, b"ipco")?).collect();
    let mut used = Vec::new();
    for (_, content) in boxes(iprp).filter(|(kind, _)| *kind == b"ipma") {
        let mut r = Reader(content);
        let head = r.number(4)?;
        let (long_id, long_index) = (head >> 24 > 0, head & 1 == 1);
        for _ in 0..r.number(4)? {
            let id = r.number(if long_id { 4 } else { 2 })?;
            for _ in 0..r.number(1)? {
                let index = if long_index { r.number(2)? & 0x7FFF } else { r.number(1)? & 0x7F };
                // Counting starts at 1.
                let property = (index as usize).checked_sub(1).and_then(|i| all.get(i));
                used.extend(property.filter(|_| id == primary));
            }
        }
    }
    Some(used)
}

fn exif(file: &[u8], meta: &[u8]) -> Option<Vec<u8>> {
    let mut items = Reader(find(meta, b"iinf")?);
    let long = items.number(4)? >> 24 > 0;
    items.number(if long { 4 } else { 2 })?;
    let id = boxes(items.0).filter(|(kind, _)| *kind == b"infe").find_map(|(_, content)| {
        let mut r = Reader(content);
        let version = r.number(4)? >> 24;
        let id = r.number(if version >= 3 { 4 } else { 2 })?;
        r.number(2)?;
        (version >= 2 && r.take(4)? == b"Exif").then_some(id)
    })?;

    let mut r = Reader(find(meta, b"iloc")?);
    let version = r.number(4)? >> 24;
    let sizes = r.number(2)?;
    let [offset, length, base, index] = [12, 8, 4, 0].map(|shift| (sizes >> shift & 15) as usize);
    for _ in 0..r.number(if version < 2 { 2 } else { 4 })? {
        let item = r.number(if version < 2 { 2 } else { 4 })?;
        let method = if version > 0 { r.number(2)? & 15 } else { 0 };
        r.number(2)?;
        let start = r.number(base)?;
        for _ in 0..r.number(2)? {
            if version > 0 {
                r.number(index)?;
            }
            let (from, size) = (start.checked_add(r.number(offset)?)?, r.number(length)?);
            if item == id && method == 0 {
                let from = usize::try_from(from).ok()?;
                let data = file.get(from..from.checked_add(usize::try_from(size).ok()?)?)?;
                // First comes the distance to the actual data.
                let skip = Reader(data).number(4)? as usize;
                return Some(data.get(4usize.checked_add(skip)?..)?.to_vec());
            }
        }
    }
    None
}

//! Everything a file says about its photo, from the EXIF and XMP blocks of raw files and pictures.

use exif::{Context, Exif, In, Reader, Value};
use rd_core::ShotDetails;
use roxmltree::{Document, Node};

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const DC: &str = "http://purl.org/dc/elements/1.1/";
const PHOTOSHOP: &str = "http://ns.adobe.com/photoshop/1.0/";
const IPTC: &str = "http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/";
const XMP: &str = "http://ns.adobe.com/xap/1.0/";

/// Some cameras write these into every photo.
const NO_DESCRIPTION: [&str; 2] = ["SONY DSC", "OLYMPUS DIGITAL CAMERA"];

/// EXIF blocks of a file. Most have a single one, CR3 files spread the entries over several.
pub struct Blocks(Vec<Exif>);

impl Blocks {
    pub fn new(blocks: impl IntoIterator<Item = Vec<u8>>) -> Self {
        Self(blocks.into_iter().filter_map(parse).collect())
    }

    /// By number, because in CR3 files the entries are not where the standard wants them.
    fn field(&self, number: u16) -> Option<&Value> {
        let fits = |f: &&exif::Field| {
            f.tag.number() == number && f.ifd_num == In::PRIMARY && f.tag.context() != Context::Interop
        };
        self.0.iter().find_map(|e| e.fields().find(fits)).map(|f| &f.value)
    }

    pub fn has(&self, number: u16) -> bool {
        self.field(number).is_some()
    }

    fn integer(&self, number: u16) -> Option<u16> {
        self.field(number)?.get_uint(0).and_then(|v| u16::try_from(v).ok())
    }

    fn numbers(&self, number: u16) -> Option<Vec<f64>> {
        Some(match self.field(number)? {
            Value::Rational(v) => v.iter().map(exif::Rational::to_f64).collect(),
            Value::SRational(v) => v.iter().map(exif::SRational::to_f64).collect(),
            _ => return None,
        })
    }

    fn number(&self, number: u16) -> Option<f64> {
        self.numbers(number)?.first().copied().filter(|v| v.is_finite())
    }

    fn positive(&self, number: u16) -> Option<f32> {
        self.number(number).map(|v| v as f32).filter(|v| *v > 0.0)
    }

    fn text(&self, number: u16) -> Option<String> {
        match self.field(number)? {
            Value::Ascii(parts) => clean(parts.first()?),
            _ => None,
        }
    }

    fn degrees(&self, number: u16, direction: u16, negative: &str) -> Option<f64> {
        let v = self.numbers(number).filter(|v| v.len() == 3)?;
        let value = v[0] + v[1] / 60.0 + v[2] / 3600.0;
        Some(if self.text(direction).is_some_and(|d| d.starts_with(negative)) { -value } else { value })
    }

    /// XMP block of TIFF-like files.
    pub fn xmp(&self) -> Option<Vec<u8>> {
        match self.field(700)? {
            Value::Byte(data) | Value::Undefined(data, _) => Some(data.clone()),
            _ => None,
        }
    }

    pub fn orientation(&self) -> Option<u16> {
        self.integer(0x112)
    }
}

/// Damaged entries are left out, the others still count.
fn parse(data: Vec<u8>) -> Option<Exif> {
    let mut reader = Reader::new();
    reader.continue_on_error(true);
    reader.read_raw(data).or_else(|e| e.distill_partial_result(|_| ())).ok()
}

fn clean(text: &[u8]) -> Option<String> {
    let text = String::from_utf8_lossy(text);
    let text = text.trim_matches(|c: char| c.is_whitespace() || c == '\0');
    (!text.is_empty()).then(|| text.to_owned())
}

/// Everything except the size.
pub fn details(exif: &Blocks, xmp: Option<Vec<u8>>) -> ShotDetails {
    let latitude = exif.degrees(2, 1, "S");
    let longitude = exif.degrees(4, 3, "W");
    let below_sea = exif.field(5).and_then(|v| v.get_uint(0)) == Some(1);
    let lens_range = exif.numbers(0xa432).filter(|v| v.len() == 4).map(|v| {
        // 0/0 means unknown.
        [v[0], v[1], v[2], v[3]].map(|v| if v.is_finite() { v as f32 } else { 0.0 })
    });
    let mut details = ShotDetails {
        size: None,
        orientation: exif.orientation(),
        full_frame_focal_length: exif.integer(0xa405).filter(|v| *v > 0).map(f32::from),
        bias: exif.number(0x9204).map(|v| v as f32),
        program: exif.integer(0x8822),
        metering: exif.integer(0x9207),
        flash: exif.integer(0x9209),
        exposure_mode: exif.integer(0xa402),
        white_balance: exif.integer(0xa403),
        light_source: exif.integer(0x9208),
        scene: exif.integer(0xa406),
        color_space: exif.integer(0xa001),
        // Some cameras write the largest possible number for infinity.
        subject_distance: exif.positive(0x9206).filter(|v| *v < 10_000.0),
        digital_zoom: exif.positive(0xa404),
        utc_offset: exif.text(0x9011),
        software: exif.text(0x131),
        serial: exif.text(0xa431),
        lens_range: lens_range.filter(|v| v[0] > 0.0),
        lens_serial: exif.text(0xa435).filter(|s| s.chars().any(|c| c != '0')),
        max_aperture: exif.positive(0x9205).map(|v| 2f32.powf(v / 2.0)),
        artist: exif.text(0x13b),
        owner: exif.text(0xa430),
        copyright: exif.text(0x8298),
        title: None,
        headline: None,
        description: exif.text(0x10e).filter(|t| !NO_DESCRIPTION.contains(&t.as_str())),
        keywords: Vec::new(),
        place: Vec::new(),
        position: latitude.zip(longitude).and_then(|(a, b)| valid_position([a, b])),
        altitude: exif.number(6).map(|v| if below_sea { -v } else { v }),
        direction: exif.number(17).filter(|v| (0.0..=360.0).contains(v)),
    };
    if let Some(xmp) = xmp {
        add_xmp(&mut details, &String::from_utf8_lossy(&xmp));
    }
    details
}

/// Cameras without reception often write zeros or nonsense.
pub fn valid_position([latitude, longitude]: [f64; 2]) -> Option<[f64; 2]> {
    let valid = latitude.abs() <= 90.0 && longitude.abs() <= 180.0 && (latitude, longitude) != (0.0, 0.0);
    valid.then_some([latitude, longitude])
}

/// Title, description and place are only in the XMP block. For the rest it fills the gaps.
fn add_xmp(details: &mut ShotDetails, text: &str) {
    let text = text.trim_matches(|c: char| c.is_whitespace() || c == '\0' || c == '\u{feff}');
    let Ok(document) = Document::parse(text) else { return };
    let all = |namespace, name| values(&document, namespace, name);
    let first = |namespace, name| all(namespace, name).into_iter().next();
    details.title = first(DC, "title");
    details.headline = first(PHOTOSHOP, "Headline");
    details.keywords = all(DC, "subject");
    details.place = [(IPTC, "Location"), (PHOTOSHOP, "City"), (PHOTOSHOP, "State"), (PHOTOSHOP, "Country")]
        .into_iter()
        .filter_map(|(namespace, name)| first(namespace, name))
        .collect();
    let fill = |entry: &mut Option<String>, namespace, name| {
        if entry.is_none() {
            *entry = first(namespace, name);
        }
    };
    fill(&mut details.description, DC, "description");
    fill(&mut details.artist, DC, "creator");
    fill(&mut details.copyright, DC, "rights");
    fill(&mut details.software, XMP, "CreatorTool");
}

/// Values of an entry: attribute, text or list, XMP allows all of them.
fn values(document: &Document, namespace: &str, name: &str) -> Vec<String> {
    let clean = |text: &str| clean(text.as_bytes());
    let descriptions = document.descendants().filter(|n| n.has_tag_name((RDF, "Description")));
    for description in descriptions {
        if let Some(value) = description.attribute((namespace, name)).and_then(clean) {
            return vec![value];
        }
        let Some(element) = description.children().find(|c| c.has_tag_name((namespace, name))) else {
            continue;
        };
        let is_item = |n: &Node| n.has_tag_name((RDF, "li"));
        let items: Vec<_> = element.descendants().filter(is_item).collect();
        let nodes = if items.is_empty() { vec![element] } else { items };
        let found: Vec<String> = nodes.iter().filter_map(|n| n.text().and_then(clean)).collect();
        if !found.is_empty() {
            return found;
        }
    }
    Vec::new()
}

/// EXIF blocks of a CR3 file. They are complete TIFF files in boxes near the start.
pub fn cr3_blocks(data: &[u8]) -> Vec<Vec<u8>> {
    let head = &data[..data.len().min(1 << 20)];
    let block = |name: &[u8]| {
        let at = head.windows(4).position(|w| w == name)?;
        let start = at.checked_sub(4)?;
        let size = u32::from_be_bytes(head[start..at].try_into().ok()?) as usize;
        head.get(at + 4..start.checked_add(size)?).map(<[u8]>::to_vec)
    };
    [b"CMT1", b"CMT2", b"CMT4"].into_iter().filter_map(|name| block(name)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn xmp_fills_gaps_and_understands_all_forms() {
        let text = r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
<rdf:Description xmlns:dc="http://purl.org/dc/elements/1.1/" xmlns:photoshop="http://ns.adobe.com/photoshop/1.0/"
 photoshop:City="Osnabrück"><photoshop:Country>Germany</photoshop:Country>
<dc:title><rdf:Alt><rdf:li xml:lang="x-default">Final</rdf:li></rdf:Alt></dc:title>
<dc:creator><rdf:Seq><rdf:li>Somebody else</rdf:li></rdf:Seq></dc:creator>
<dc:subject><rdf:Bag><rdf:li>Horse</rdf:li><rdf:li> Arena </rdf:li></rdf:Bag></dc:subject>
</rdf:Description></rdf:RDF></x:xmpmeta><?xpacket end="w"?>"#;
        let mut details = ShotDetails { artist: Some("Photographer".into()), ..Default::default() };
        add_xmp(&mut details, text);
        assert_eq!(details.title.as_deref(), Some("Final"));
        assert_eq!(details.artist.as_deref(), Some("Photographer"));
        assert_eq!(details.keywords, ["Horse", "Arena"]);
        assert_eq!(details.place, ["Osnabrück", "Germany"]);
        add_xmp(&mut details, "no xml");
        assert_eq!(details.title.as_deref(), Some("Final"));
    }

    #[test]
    fn broken_boxes_are_ignored() {
        assert!(cr3_blocks(b"CMT1").is_empty());
        assert!(cr3_blocks(b"\xff\xff\xff\xffCMT1abc").is_empty());
        assert_eq!(cr3_blocks(b"\0\0\0\x0aCMT2ab__"), [b"ab"]);
    }
}

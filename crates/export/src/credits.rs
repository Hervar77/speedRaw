//! Who made the photo and what may be done with it, for the exported file.

use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

/// Empty fields are left out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Credits {
    pub author: String,
    /// `{year}` becomes the year in which the photo was taken.
    pub copyright: String,
    pub email: String,
    pub website: String,
    /// What others may do with the photo.
    pub terms: String,
}

impl Credits {
    /// Fills in the year, and what the camera or another program has noted where the user has not.
    pub fn for_photo(&self, photo: &Path, taken: Option<&str>) -> Self {
        let clean = |text: &String| text.trim().to_owned();
        let mut credits = Self {
            author: clean(&self.author),
            copyright: clean(&self.copyright),
            email: clean(&self.email),
            website: clean(&self.website),
            terms: clean(&self.terms),
        };
        if credits.author.is_empty() || credits.copyright.is_empty() {
            let details = rd_raw::load_details(photo).unwrap_or_default();
            let fill = |field: &mut String, found: Option<String>| {
                if field.is_empty() {
                    *field = found.unwrap_or_default().trim().to_owned();
                }
            };
            fill(&mut credits.author, details.artist);
            fill(&mut credits.copyright, details.copyright);
        }
        let year = taken.and_then(|t| t.get(..4)).filter(|y| y.parse::<u16>().is_ok_and(|y| y > 1900));
        let year = year.map_or_else(this_year, str::to_owned);
        credits.copyright = credits.copyright.replace("{year}", &year);
        credits
    }

    /// Everything in the form other programs expect.
    pub(crate) fn xmp(&self, software: &str) -> Vec<u8> {
        let text = |value: &str| value.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;");
        let mut out = String::new();
        let mut add = |value: &str, before: &str, after: &str| {
            if !value.is_empty() {
                out.push_str(&format!("   {before}{}{after}\n", text(value)));
            }
        };
        let language = |tag: &str| {
            (
                format!("<{tag}><rdf:Alt><rdf:li xml:lang=\"x-default\">"),
                format!("</rdf:li></rdf:Alt></{tag}>"),
            )
        };
        add(software, "<xmp:CreatorTool>", "</xmp:CreatorTool>");
        add(&self.author, "<dc:creator><rdf:Seq><rdf:li>", "</rdf:li></rdf:Seq></dc:creator>");
        let (before, after) = language("dc:rights");
        add(&self.copyright, &before, &after);
        if !self.copyright.is_empty() {
            add("True", "<xmpRights:Marked>", "</xmpRights:Marked>");
        }
        let (before, after) = language("xmpRights:UsageTerms");
        add(&self.terms, &before, &after);
        add(&self.website, "<xmpRights:WebStatement>", "</xmpRights:WebStatement>");
        if !self.email.is_empty() || !self.website.is_empty() {
            out.push_str("   <Iptc4xmpCore:CreatorContactInfo rdf:parseType=\"Resource\">\n");
            for (name, value) in [("CiEmailWork", &self.email), ("CiUrlWork", &self.website)] {
                if !value.is_empty() {
                    let value = text(value);
                    out.push_str(&format!("    <Iptc4xmpCore:{name}>{value}</Iptc4xmpCore:{name}>\n"));
                }
            }
            out.push_str("   </Iptc4xmpCore:CreatorContactInfo>\n");
        }
        format!(
            "<?xpacket begin=\"\u{feff}\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\n\
             <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\n\
             \x20<rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\">\n\
             \x20 <rdf:Description rdf:about=\"\" xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
             xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\" xmlns:xmpRights=\"http://ns.adobe.com/xap/1.0/rights/\" \
             xmlns:Iptc4xmpCore=\"http://iptc.org/std/Iptc4xmpCore/1.0/xmlns/\">\n\
             {out}\x20 </rdf:Description>\n </rdf:RDF>\n</x:xmpmeta>\n<?xpacket end=\"w\"?>"
        )
        .into_bytes()
    }
}

fn this_year() -> String {
    let seconds = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    (1970 + seconds / 31_556_952).to_string()
}

/// Adds XMP to a finished JPEG, behind the other blocks with data at its beginning.
pub(crate) fn add_to_jpeg(file: &[u8], xmp: &[u8]) -> Vec<u8> {
    const NAME: &[u8] = b"http://ns.adobe.com/xap/1.0/\0";
    let mut at = 2;
    // JFIF and EXIF have to stay first.
    while file.get(at) == Some(&0xFF) && matches!(file.get(at + 1), Some(0xE0 | 0xE1)) {
        let length = file.get(at + 2..at + 4).map_or(0, |b| usize::from(u16::from_be_bytes([b[0], b[1]])));
        at += 2 + length;
    }
    let length = NAME.len() + xmp.len() + 2;
    let Ok(length) = u16::try_from(length) else { return file.to_vec() };
    if at > file.len() {
        return file.to_vec();
    }
    [&file[..at], &[0xFF, 0xE1], &length.to_be_bytes(), NAME, xmp, &file[at..]].concat()
}

/// Adds XMP to a finished PNG, right behind its header.
pub(crate) fn add_to_png(file: &[u8], xmp: &[u8]) -> Vec<u8> {
    // Signature and header always have the same size.
    const HEADER: usize = 8 + 25;
    if file.len() < HEADER {
        return file.to_vec();
    }
    // Not compressed, no language, no translated name.
    let content = [b"iTXtXML:com.adobe.xmp\0\0\0\0\0", xmp].concat();
    let length = (content.len() as u32 - 4).to_be_bytes();
    [&file[..HEADER], &length, &content, &checksum(&content).to_be_bytes(), &file[HEADER..]].concat()
}

/// CRC-32 as PNG uses it.
fn checksum(data: &[u8]) -> u32 {
    !data.iter().fold(!0u32, |mut crc, byte| {
        crc ^= u32::from(*byte);
        (0..8).for_each(|_| crc = (crc >> 1) ^ (0xEDB8_8320 & (crc & 1).wrapping_neg()));
        crc
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn year_and_missing_fields_are_filled_in() {
        let credits = Credits { copyright: " © {year} A. Name ".into(), ..Default::default() };
        let filled = credits.for_photo(Path::new("missing.jpg"), Some("2019:06:23 07:41:00"));
        assert_eq!(filled.copyright, "© 2019 A. Name");
        assert!(this_year().parse::<u32>().unwrap() >= 2026);
        let text = String::from_utf8(filled.xmp("Test & more")).unwrap();
        assert!(text.contains("© 2019 A. Name") && text.contains("Test &amp; more"));
        assert!(!text.contains("dc:creator") && !text.contains("ContactInfo"));
    }

    #[test]
    fn checksum_is_that_of_png() {
        assert_eq!(checksum(b"IEND"), 0xAE42_6082);
    }
}

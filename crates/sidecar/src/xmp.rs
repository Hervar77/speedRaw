//! Reads and changes individual entries in XMP text. Everything else stays the same character by
//! character.

use std::ops::Range;

use roxmltree::{Document, Node};

use crate::Label;

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const DC: &str = "http://purl.org/dc/elements/1.1/";
const XMP: &str = "http://ns.adobe.com/xap/1.0/";
/// Flags of Adobe programs.
const DYNAMIC_MEDIA: &str = "http://ns.adobe.com/xmp/1.0/DynamicMedia/";
const LIGHTROOM: &str = "http://ns.adobe.com/lightroom/1.0/";
const DIGIKAM: &str = "http://www.digikam.org/ns/1.0/";
const PHOTO_MECHANIC: &str = "http://ns.camerabits.com/photomechanic/1.0/";
const PHOTOSHOP: &str = "http://ns.adobe.com/photoshop/1.0/";
/// Flag that says "none" although another program has set one.
const NO_FLAG: &str = "none";
const DARKTABLE: &str = "http://darktable.sf.net/";
/// Stays the same even after the program is renamed.
const OWN: &str = "urn:x-lrc:edit:1";

pub const EMPTY: &str = r#"<?xpacket begin="" id="W5M0MpCehiHzreSzNTczkc9d"?>
<x:xmpmeta xmlns:x="adobe:ns:meta/">
 <rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#">
  <rdf:Description rdf:about=""/>
 </rdf:RDF>
</x:xmpmeta>
<?xpacket end="w"?>
"#;

pub struct Content {
    pub rating: Option<i32>,
    pub flag: Option<String>,
    pub edit: Option<String>,
    pub snapshots: Option<String>,
    pub label: Label,
    /// `dc:subject`, which other programs read as well.
    pub keywords: Vec<String>,
}

fn descriptions<'a, 'i>(document: &'a Document<'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    document.descendants().filter(|n| n.has_tag_name((RDF, "Description")))
}

/// Value as attribute or as child element, XMP allows both.
pub fn value<'a>(document: &'a Document, namespace: &str, name: &str) -> Option<&'a str> {
    descriptions(document).find_map(|d| {
        d.attribute((namespace, name))
            .or_else(|| d.children().find(|c| c.has_tag_name((namespace, name)))?.text())
    })
}

/// Elements of a list.
pub fn entries<'a, 'i>(
    document: &'a Document<'i>,
    namespace: &str,
    name: &str,
) -> impl Iterator<Item = Node<'a, 'i>> {
    descriptions(document)
        .flat_map(move |d| d.children().filter(move |c| c.has_tag_name((namespace, name))))
        .flat_map(|list| list.descendants().filter(|n| n.has_tag_name((RDF, "li"))))
}

/// Texts of a list.
pub fn items<'a>(document: &'a Document, namespace: &str, name: &str) -> impl Iterator<Item = &'a str> {
    entries(document, namespace, name).filter_map(|li| li.text().map(str::trim)).filter(|t| !t.is_empty())
}

/// Flag set by another program.
fn foreign_flag(document: &Document) -> Option<&'static str> {
    let is = |namespace, name, wanted: &str| {
        value(document, namespace, name).is_some_and(|v| v.trim().eq_ignore_ascii_case(wanted))
    };
    if is(DYNAMIC_MEDIA, "pick", "1") || is(DIGIKAM, "PickLabel", "3") || is(PHOTO_MECHANIC, "Tagged", "true")
    {
        Some("pick")
    } else if is(DYNAMIC_MEDIA, "pick", "-1") || is(DIGIKAM, "PickLabel", "1") {
        Some("reject")
    } else {
        None
    }
}

/// Color label in the way darktable and digiKam store it.
fn foreign_label(document: &Document) -> Label {
    let number = |text: &str| text.trim().parse::<i64>().ok();
    // The first color of darktable is 0, and there may be several.
    if let Some(color) = items(document, DARKTABLE, "colorlabels").find_map(number) {
        return Label::from_number(color + 1);
    }
    match value(document, DIGIKAM, "ColorLabel").and_then(number) {
        Some(1) => Label::Red,
        Some(3) => Label::Yellow,
        Some(4) => Label::Green,
        Some(5) => Label::Blue,
        Some(6) => Label::Purple,
        _ => Label::None,
    }
}

/// Keywords as paths such as `Animals|Horse`, the last part counts.
fn nested(document: &Document) -> Vec<String> {
    let paths = items(document, LIGHTROOM, "hierarchicalSubject").map(|t| (t, '|'));
    let paths = paths.chain(items(document, DIGIKAM, "TagsList").map(|t| (t, '/')));
    paths
        // Notes darktable makes for itself.
        .filter(|(text, _)| !text.starts_with("darktable|"))
        .filter_map(|(text, separator)| text.rsplit(separator).next())
        .map(|t| t.trim().to_owned())
        .collect()
}

/// Kind of files the text was written for, such as `CR3`. Adobe names its files without it.
pub fn written_for(text: &str) -> Option<String> {
    let document = Document::parse(text).ok()?;
    value(&document, PHOTOSHOP, "SidecarForExtension").map(|v| v.trim().to_owned()).filter(|v| !v.is_empty())
}

/// `None` if the text is not XMP.
pub fn read(text: &str) -> Option<Content> {
    let document = Document::parse(text).ok()?;
    descriptions(&document).next()?;
    let owned = |name| value(&document, OWN, name).map(str::to_owned);
    Some(Content {
        // Some programs write "3.0".
        rating: value(&document, XMP, "Rating").and_then(|v| v.trim().parse::<f32>().ok()).map(|v| v as i32),
        flag: owned("Flag").or_else(|| foreign_flag(&document).map(str::to_owned)),
        label: match value(&document, XMP, "Label").map(Label::from_name) {
            Some(label) if label != Label::None => label,
            // Ours are in the entry above, so nothing else counts after saving once.
            _ if value(&document, OWN, "Flag").is_some() => Label::None,
            _ => foreign_label(&document),
        },
        edit: owned("Edit"),
        snapshots: owned("Snapshots"),
        keywords: {
            let plain: Vec<String> = items(&document, DC, "subject").map(str::to_owned).collect();
            // We only write the plain ones. Without any, the others count until we have saved once.
            let ours = value(&document, OWN, "Flag").is_some();
            if plain.is_empty() && !ours { nested(&document) } else { plain }
        },
    })
}

/// Replaces our entries. `None` if the text is not XMP.
pub fn update(text: &str, content: &Content) -> Option<String> {
    let document = Document::parse(text).ok()?;
    let target = descriptions(&document).next()?;

    // Names the user has made up, or the name of the same color in another language, stay.
    let label = value(&document, XMP, "Label");
    let same_label = label.is_none_or(|l| Label::from_name(l) == content.label);
    let new_label = if label.is_some() && same_label { None } else { content.label.name() };

    let mut removed: Vec<Range<usize>> = Vec::new();
    let mut known = vec![(XMP, "Rating"), (OWN, "Flag"), (OWN, "Edit"), (OWN, "Snapshots"), (DC, "subject")];
    if !same_label {
        known.push((XMP, "Label"));
    }
    for description in descriptions(&document) {
        for &(namespace, name) in &known {
            if let Some(a) = description.attribute_node((namespace, name)) {
                // Including the whitespace before it, otherwise the file would grow with every
                // save.
                let range = a.range();
                let start = text[..range.start].trim_end().len();
                removed.push(start..range.end);
            }
            let children = description.children().filter(|c| c.has_tag_name((namespace, name)));
            removed.extend(children.map(|c| {
                let range = c.range();
                text[..range.start].trim_end().len()..range.end
            }));
        }
    }

    let mut added = String::new();
    let xmp = prefix(target, XMP, "xmp", &mut added);
    let own = prefix(target, OWN, "lrc", &mut added);
    let mut attribute = |prefix: &str, name: &str, value: Option<String>| {
        if let Some(value) = value {
            added.push_str(&format!("\n    {prefix}:{name}=\"{}\"", escape(&value)));
        }
    };
    attribute(&xmp, "Rating", content.rating.map(|r| r.to_string()));
    // Otherwise what another program has written would count again.
    let foreign = foreign_flag(&document).is_some()
        || !nested(&document).is_empty()
        || foreign_label(&document) != Label::None;
    attribute(&own, "Flag", content.flag.clone().or_else(|| foreign.then(|| NO_FLAG.to_owned())));
    attribute(&xmp, "Label", new_label.map(str::to_owned));
    attribute(&own, "Edit", content.edit.clone());
    attribute(&own, "Snapshots", content.snapshots.clone());

    let mut list = String::new();
    if !content.keywords.is_empty() {
        let dc = prefix(target, DC, "dc", &mut added);
        let rdf = target.lookup_prefix(RDF).filter(|p| !p.is_empty())?.to_owned();
        list = format!("\n   <{dc}:subject><{rdf}:Bag>");
        for keyword in &content.keywords {
            list.push_str(&format!("<{rdf}:li>{}</{rdf}:li>", escape(keyword)));
        }
        list.push_str(&format!("</{rdf}:Bag></{dc}:subject>"));
    }

    // Insert after the name of the element: `<rdf:Description` + new + rest.
    let start = target.range().start;
    let name = text[start..].find(|c: char| c.is_whitespace() || c == '>' || c == '/')?;
    let insert = start + name;

    // All changes as positions with replacement text, from front to back.
    let mut edits: Vec<(Range<usize>, String)> = removed.into_iter().map(|r| (r, String::new())).collect();
    edits.push((insert..insert, added));
    if !list.is_empty() {
        let end = target.range().end;
        if text[..end].ends_with("/>") {
            // Expand an empty element.
            let full_name = &text[start + 1..insert];
            edits.push((end - 2..end, format!(">{list}\n  </{full_name}>")));
        } else {
            let close = start + text[start..end].rfind("</")?;
            let at = text[..close].trim_end().len();
            edits.push((at..at, list));
        }
    }
    edits.sort_by_key(|(r, _)| (r.start, r.end));
    let mut out = String::with_capacity(text.len() + 512);
    let mut position = 0;
    for (range, replacement) in edits {
        out.push_str(&text[position..range.start.max(position)]);
        out.push_str(&replacement);
        position = range.end.max(position);
    }
    out.push_str(&text[position..]);
    // To be safe: only valid XML leaves this function.
    Document::parse(&out).is_ok().then_some(out)
}

/// Namespace, usual prefix, name and value.
pub type Entry<T> = (&'static str, &'static str, String, T);

/// Adds entries the text does not have yet. `None` if it is not XMP.
pub fn insert(text: &str, values: &[Entry<String>], lists: &[Entry<Vec<String>>]) -> Option<String> {
    let document = Document::parse(text).ok()?;
    let target = descriptions(&document).next()?;
    let mut declared: Vec<(&str, String)> = Vec::new();
    let mut added = String::new();
    let mut name_of = |namespace: &'static str, wish: &str, added: &mut String| {
        if let Some((_, name)) = declared.iter().find(|(n, _)| *n == namespace) {
            return name.clone();
        }
        let name = prefix(target, namespace, wish, added);
        declared.push((namespace, name.clone()));
        name
    };
    for (namespace, wish, name, text) in values {
        if value(&document, namespace, name).is_none() {
            let prefix = name_of(namespace, wish, &mut added);
            added.push_str(&format!("\n    {prefix}:{name}=\"{}\"", escape(text)));
        }
    }
    let rdf = target.lookup_prefix(RDF).filter(|p| !p.is_empty())?.to_owned();
    let mut inside = String::new();
    for (namespace, wish, name, texts) in lists {
        if !texts.is_empty() && entries(&document, namespace, name).next().is_none() {
            let prefix = name_of(namespace, wish, &mut added);
            let texts: String = texts.iter().map(|t| format!("<{rdf}:li>{}</{rdf}:li>", escape(t))).collect();
            inside
                .push_str(&format!("\n   <{prefix}:{name}><{rdf}:Seq>{texts}</{rdf}:Seq></{prefix}:{name}>"));
        }
    }
    let range = target.range();
    let name = text[range.start..].find(|c: char| c.is_whitespace() || c == '>' || c == '/')?;
    let insert = range.start + name;
    let element = &text[range.start + 1..insert];
    let (body, rest) = if text[..range.end].ends_with("/>") {
        let body = &text[insert..range.end - 2];
        if inside.is_empty() {
            (format!("{body}/>"), &text[range.end..])
        } else {
            (format!("{body}>{inside}\n  </{element}>"), &text[range.end..])
        }
    } else {
        let close = range.start + text[range.clone()].rfind("</")?;
        let at = text[..close].trim_end().len();
        (format!("{}{inside}", &text[insert..at]), &text[at..])
    };
    let out = format!("{}{added}{body}{rest}", &text[..insert]);
    Document::parse(&out).is_ok().then_some(out)
}

/// Existing prefix of a namespace, otherwise one is declared.
fn prefix(node: Node, namespace: &str, wish: &str, added: &mut String) -> String {
    if let Some(existing) = node.lookup_prefix(namespace).filter(|p| !p.is_empty()) {
        return existing.to_owned();
    }
    let mut name = wish.to_owned();
    while node.lookup_namespace_uri(Some(&name)).is_some() {
        name.push('x');
    }
    added.push_str(&format!("\n    xmlns:{name}=\"{namespace}\""));
    name
}

fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for c in value.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\n' | '\r' | '\t' => out.push_str(&format!("&#{};", c as u32)),
            c => out.push(c),
        }
    }
    out
}

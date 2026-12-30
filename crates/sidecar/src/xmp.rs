//! Reads and changes individual entries in XMP text. Everything else stays the same character by
//! character.

use std::ops::Range;

use roxmltree::{Document, Node};

const RDF: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";
const DC: &str = "http://purl.org/dc/elements/1.1/";
const XMP: &str = "http://ns.adobe.com/xap/1.0/";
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

#[derive(Default)]
pub struct Content {
    pub rating: Option<i32>,
    pub flag: Option<String>,
    pub edit: Option<String>,
    pub snapshots: Option<String>,
    /// `dc:subject`, which other programs read as well.
    pub keywords: Vec<String>,
    pub recognized: bool,
}

fn descriptions<'a, 'i>(document: &'a Document<'i>) -> impl Iterator<Item = Node<'a, 'i>> {
    document.descendants().filter(|n| n.has_tag_name((RDF, "Description")))
}

/// Value as attribute or as child element, XMP allows both.
fn value<'a>(document: &'a Document, namespace: &str, name: &str) -> Option<&'a str> {
    descriptions(document).find_map(|d| {
        d.attribute((namespace, name))
            .or_else(|| d.children().find(|c| c.has_tag_name((namespace, name)))?.text())
    })
}

/// `None` if the text is not XMP.
pub fn read(text: &str) -> Option<Content> {
    let document = Document::parse(text).ok()?;
    descriptions(&document).next()?;
    let owned = |name| value(&document, OWN, name).map(str::to_owned);
    Some(Content {
        // Some programs write "3.0".
        rating: value(&document, XMP, "Rating").and_then(|v| v.trim().parse::<f32>().ok()).map(|v| v as i32),
        flag: owned("Flag"),
        edit: owned("Edit"),
        snapshots: owned("Snapshots"),
        recognized: owned("Recognized").is_some(),
        keywords: descriptions(&document)
            .flat_map(|d| d.children().filter(|c| c.has_tag_name((DC, "subject"))))
            .flat_map(|s| s.descendants().filter(|n| n.has_tag_name((RDF, "li"))))
            .filter_map(|li| li.text().map(|t| t.trim().to_owned()))
            .filter(|t| !t.is_empty())
            .collect(),
    })
}

/// Replaces our entries. `None` if the text is not XMP.
pub fn update(text: &str, content: &Content) -> Option<String> {
    let document = Document::parse(text).ok()?;
    let target = descriptions(&document).next()?;

    let mut removed: Vec<Range<usize>> = Vec::new();
    let known = [
        (XMP, "Rating"),
        (OWN, "Flag"),
        (OWN, "Edit"),
        (OWN, "Snapshots"),
        (OWN, "Recognized"),
        (DC, "subject"),
    ];
    for description in descriptions(&document) {
        for (namespace, name) in known {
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
    attribute(&own, "Flag", content.flag.clone());
    attribute(&own, "Edit", content.edit.clone());
    attribute(&own, "Snapshots", content.snapshots.clone());
    attribute(&own, "Recognized", content.recognized.then(|| "1".into()));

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

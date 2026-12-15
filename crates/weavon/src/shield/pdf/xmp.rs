//! The text of XMP metadata (ISO 16684-1) and of other XML in a PDF.

use crate::shield::Sink;
use crate::shield::markup::decode_entities;

/// Returns the text nodes, the attribute values and the comments of XMP
/// metadata.
pub(super) fn text(sink: &Sink<'_>, xml: &str) -> String {
    #[cfg(any(feature = "format-html", feature = "format-office"))]
    {
        use weavon_archive::xml::{XmlBudget, XmlElement, XmlLimits, XmlNode, XmlOptions};
        let budget = XmlBudget::new(XmlLimits::from_limits(&sink.options.limits));
        if let Ok(document) =
            budget.parse(xml.trim_start_matches('\u{FEFF}'), XmlOptions::default())
        {
            let mut out = String::new();
            let attributes = |element: &XmlElement, out: &mut String| {
                for (name, value) in &element.attrs {
                    if name.local.as_str() != "about" {
                        out.push_str(value);
                        out.push('\n');
                    }
                }
            };
            attributes(&document.root, &mut out);
            let mut stack: Vec<&XmlNode> = document.root.children.iter().rev().collect();
            while let Some(node) = stack.pop() {
                match node {
                    XmlNode::Text(text) => {
                        out.push_str(text);
                        out.push('\n');
                    }
                    XmlNode::Element(element) => {
                        attributes(element, &mut out);
                        stack.extend(element.children.iter().rev());
                    }
                }
            }
            for comment in xml_comments(xml) {
                out.push_str(comment);
                out.push('\n');
            }
            return out;
        }
    }
    let _ = sink;
    xml_text(xml)
}

fn xml_comments(xml: &str) -> impl Iterator<Item = &str> {
    xml.split("<!--")
        .skip(1)
        .map(|rest| rest.split_once("-->").map_or(rest, |(comment, _)| comment))
}

/// Returns the text between tags, the quoted attribute values except
/// namespace declarations, the comments and the character data sections of
/// XML.
fn xml_text(xml: &str) -> String {
    let mut out = String::new();
    let mut rest = xml;
    while let Some(open) = rest.find('<') {
        out.push_str(&decode_entities(rest.get(..open).unwrap_or("")));
        out.push('\n');
        let after = rest.get(open..).unwrap_or("");
        let section = [("<!--", "-->"), ("<![CDATA[", "]]>")]
            .into_iter()
            .find(|(start, _)| after.starts_with(start));
        if let Some((start, end)) = section {
            let body = after.get(start.len()..).unwrap_or("");
            let (text, next) = body.split_once(end).unwrap_or((body, ""));
            out.push_str(text);
            out.push('\n');
            rest = next;
            continue;
        }
        let bytes = after.as_bytes();
        let mut at = 1;
        let mut segment = 1;
        while let Some(&byte) = bytes.get(at) {
            match byte {
                b'>' => break,
                b'"' | b'\'' => {
                    let close = bytes
                        .get(at + 1..)
                        .and_then(|tail| tail.iter().position(|&other| other == byte))
                        .map_or(bytes.len(), |offset| at + 1 + offset);
                    let name = after.get(segment..at).unwrap_or("").trim();
                    let name = name.strip_suffix('=').unwrap_or(name).trim();
                    let name = name.rsplit(char::is_whitespace).next().unwrap_or(name);
                    if !name.starts_with("xmlns") {
                        out.push_str(&decode_entities(after.get(at + 1..close).unwrap_or("")));
                        out.push('\n');
                    }
                    at = close + 1;
                    segment = at;
                }
                _ => at += 1,
            }
        }
        rest = after.get(at + 1..).unwrap_or("");
    }
    out.push_str(&decode_entities(rest));
    out
}

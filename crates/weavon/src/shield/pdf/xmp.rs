use std::collections::HashSet;

use crate::shield::markup::{self, decode_entities};
use crate::shield::{Sink, Site, TextKind, find, office, rules};

use super::lex::{Object, get};
use super::{Document, MAX_EMBEDDED_DEPTH, check, scan_depth};

pub(super) fn scan_metadata(document: &Document<'_>, sink: &mut Sink<'_>, depth: usize) {
    let mut files: Vec<(u32, &Object)> = Vec::new();
    let mut xfas: Vec<(u32, &Object)> = Vec::new();
    for (number, object, dict) in document.dictionaries() {
        match document.value(dict, "Type").and_then(Object::name) {
            Some("Metadata") if matches!(object, Object::Stream(..)) => {
                let site = super::object_site(number);
                if let Some(data) = document.stream_data(sink, object, &site) {
                    let text = text(sink, &String::from_utf8_lossy(&data));
                    check(sink, rules::PDF_META, &site, &text);
                }
            }
            Some("EmbeddedFile") if matches!(object, Object::Stream(..)) => {
                files.push((number, object));
            }
            _ => {}
        }
        if let Some(raw_xfa) = get(dict, "XFA") {
            collect_xfa(document, sink, number, raw_xfa, &mut xfas);
        }
        let Some(streams) = document.resolve_dict(get(dict, "EF")) else {
            continue;
        };
        for (_, stream) in streams {
            if let Object::Ref(inner) = stream
                && let resolved @ Object::Stream(..) = document.resolve(stream)
            {
                files.push((*inner, resolved));
            }
        }
    }
    let mut seen = HashSet::new();
    for (number, object) in xfas {
        if let Object::Stream(_, start, _) = object
            && seen.insert((number, *start))
        {
            xfa_stream(document, sink, number, object);
        }
    }
    let mut seen_files = HashSet::new();
    for (number, object) in files {
        if let Object::Stream(_, start, _) = object
            && seen_files.insert((number, *start))
        {
            embedded_file(document, sink, number, object, depth);
        }
    }
}

fn collect_xfa<'b>(
    document: &'b Document<'_>,
    sink: &mut Sink<'_>,
    owner: u32,
    raw: &'b Object,
    out: &mut Vec<(u32, &'b Object)>,
) {
    let mut missing = false;
    match document.resolve(raw) {
        stream @ Object::Stream(..) => {
            let num = match raw {
                Object::Ref(n) => *n,
                _ => owner,
            };
            out.push((num, stream));
        }
        Object::Array(items) => {
            for item in items {
                let resolved = document.resolve(item);
                match resolved {
                    Object::Stream(..) => {
                        let num = match item {
                            Object::Ref(n) => *n,
                            _ => owner,
                        };
                        out.push((num, resolved));
                    }
                    Object::String(_) => {}
                    _ => missing = true,
                }
            }
        }
        _ => missing = true,
    }
    if missing {
        sink.incomplete(
            &super::object_site(owner),
            "The PDF has an XFA form stream that the scan could not read.".to_owned(),
        );
    }
}

fn xfa_stream(document: &Document<'_>, sink: &mut Sink<'_>, number: u32, object: &Object) {
    let site = Site {
        hidden_part: Some(rules::PDF_META),
        ..super::object_site(number)
    };
    let Some(data) = document.stream_data(sink, object, &site) else {
        return;
    };
    let text = std::str::from_utf8(&data)
        .ok()
        .filter(|text| !text.contains('\0'));
    match text {
        Some(text) => markup::scan(sink, text, TextKind::Html, &site),
        None => sink.incomplete(
            &site,
            "The PDF has an XFA form stream that is not UTF-8 text, so the scan could not read it."
                .to_owned(),
        ),
    }
}

fn embedded_file(
    document: &Document<'_>,
    sink: &mut Sink<'_>,
    number: u32,
    object: &Object,
    depth: usize,
) {
    let site = super::object_site(number);
    let Some(data) = document.stream_data(sink, object, &site) else {
        return;
    };
    if find(data.get(..1024).unwrap_or(&data), b"%PDF-").is_some() {
        if depth < MAX_EMBEDDED_DEPTH {
            scan_depth(sink, &data, depth + 1, None);
        } else {
            sink.incomplete(
                &site,
                "The PDF embeds another PDF deeper than the limit, so the scan did not read it."
                    .to_owned(),
            );
        }
        return;
    }
    if data.starts_with(b"PK\x03\x04") || data.starts_with(b"PK\x05\x06") {
        if depth < MAX_EMBEDDED_DEPTH {
            office::scan(sink, &data);
        } else {
            sink.incomplete(
                &site,
                "The PDF embeds an archive deeper than the limit, so the scan did not read it."
                    .to_owned(),
            );
        }
        return;
    }
    let text = std::str::from_utf8(&data)
        .ok()
        .filter(|text| !text.contains('\0'));
    match text {
        Some(text) => {
            let kind = markup::sniff(text);
            let hidden_site = Site {
                hidden_part: Some(rules::PDF_META),
                ..site
            };
            markup::scan(sink, text, kind, &hidden_site);
        }
        None => sink.incomplete(
            &site,
            crate::shield::Message::UnreadAttachment.text().to_owned(),
        ),
    }
}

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
            for rest in xml.split("<!--").skip(1) {
                out.push_str(rest.split_once("-->").map_or(rest, |(comment, _)| comment));
                out.push('\n');
            }
            return out;
        }
    }
    let _ = sink;
    xml_text(xml)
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

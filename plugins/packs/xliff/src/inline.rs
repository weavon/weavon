use std::collections::BTreeMap;

use weavon_archive::xml::{XmlElement, XmlNode};
use weavon_ast::Inline;
use weavon_plugin_kit::doc::{push_words, trim_end};

use crate::page::code;

pub(crate) type OriginalData<'e> = BTreeMap<&'e str, String>;

pub(crate) fn attr<'e>(element: &'e XmlElement, name: &str) -> &'e str {
    element.attr_unqualified(name).unwrap_or_default()
}

pub(crate) fn segment(element: &XmlElement, data: &OriginalData<'_>) -> Vec<Inline> {
    let mut inlines = Vec::new();
    push_content(&mut inlines, element, data);
    trim_end(&mut inlines);
    inlines
}

fn push_content(out: &mut Vec<Inline>, element: &XmlElement, data: &OriginalData<'_>) {
    for child in &element.children {
        match child {
            XmlNode::Text(text) => push_words(out, text),
            XmlNode::Element(child) => push_element(out, child, data),
        }
    }
}

fn push_element(out: &mut Vec<Inline>, element: &XmlElement, data: &OriginalData<'_>) {
    match element.name.local.as_str() {
        "g" | "pc" => push_pair(out, element, data),
        "x" | "bx" | "ex" | "ph" | "sc" | "ec" | "bpt" | "ept" | "it" | "ut" => {
            if matches!(format(element), "lb" | "xlf:lb") {
                out.push(Inline::LineBreak);
            } else {
                out.push(placeholder(element, data));
            }
        }
        "cp" => {
            let hex = attr(element, "hex");
            let character = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32);
            match character.filter(|c| !c.is_control()) {
                Some(character) => push_words(out, character.encode_utf8(&mut [0; 4])),
                None => out.push(code(&format!("U+{hex}"))),
            }
        }
        _ => push_content(out, element, data),
    }
}

/// The name of the format of an element, for example `bold` in XLIFF 1.2 or
/// `xlf:b` in XLIFF 2.
fn format(element: &XmlElement) -> &str {
    match attr(element, "subType") {
        "" => attr(element, "ctype"),
        format => format,
    }
}

fn push_pair(out: &mut Vec<Inline>, element: &XmlElement, data: &OriginalData<'_>) {
    let wrap = match format(element) {
        "bold" | "xlf:b" => Inline::Strong,
        "italic" | "xlf:i" => Inline::Emph,
        "underlined" | "xlf:u" => Inline::Underline,
        _ => {
            let id = attr(element, "id");
            let end = match pair_code(element, data, ["dataRefEnd", "dispEnd", "equivEnd"]) {
                Some(end) => end,
                None => code(&format!("{{/{id}}}")),
            };
            let start = pair_code(element, data, ["dataRefStart", "dispStart", "equivStart"]);
            out.push(start.unwrap_or_else(|| code(&format!("{{{id}}}"))));
            push_content(out, element, data);
            out.push(end);
            return;
        }
    };
    let mut content = Vec::new();
    push_content(&mut content, element, data);
    let has_space = matches!(content.last(), Some(Inline::Space));
    trim_end(&mut content);
    if element.all_text().starts_with(char::is_whitespace)
        && !matches!(out.last(), None | Some(Inline::Space))
    {
        out.push(Inline::Space);
    }
    if !content.is_empty() {
        out.push(wrap(content));
    }
    if has_space {
        out.push(Inline::Space);
    }
}

fn pair_code(element: &XmlElement, data: &OriginalData<'_>, names: [&str; 3]) -> Option<Inline> {
    let [reference, display, plain] = names.map(|name| attr(element, name));
    let original = data.get(reference).map_or("", String::as_str);
    let mut texts = [original, display, plain].into_iter();
    texts.find(|text| !text.is_empty()).map(code)
}

fn placeholder(element: &XmlElement, data: &OriginalData<'_>) -> Inline {
    let native = element.all_text();
    let reference = attr(element, "dataRef");
    let original = data.get(reference).map_or("", String::as_str);
    let texts = [
        original,
        native.trim(),
        attr(element, "disp"),
        attr(element, "equiv-text"),
        attr(element, "equiv"),
    ];
    match texts.into_iter().find(|text| !text.is_empty()) {
        Some(text) => code(text),
        None => {
            // TMX numbers its placeholders with `x`, or `i` for a pair.
            let mut ids = ["id", "startRef", "x", "i"].into_iter();
            let id = ids.find_map(|name| element.attr_unqualified(name));
            code(&format!("{{{}}}", id.unwrap_or_default()))
        }
    }
}

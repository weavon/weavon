use std::collections::BTreeMap;

use weavon_archive::xml::{XmlElement, XmlNode};
use weavon_ast::Inline;
use weavon_plugin_kit::doc::{code, concat, push_words, trim_end};
use weavon_plugin_kit::text::trim;
use weavon_plugin_kit::work::{can_find_name, push};
use weavon_plugin_kit::xml::{self, all_text};
use weavon_plugin_sdk::fueled;

/// The texts of the element `originalData` of a unit, by their identifiers.
#[derive(Default)]
pub(crate) struct OriginalData<'e>(BTreeMap<&'e str, String>);

impl<'e> OriginalData<'e> {
    /// Reads the data while the run has fuel.
    pub(crate) fn read(data: impl Iterator<Item = &'e XmlElement>) -> Self {
        let data = data.map(|data| (attr(data, "id"), data));
        let data = data.take_while(|(id, _)| can_find_name(id.len()));
        let mut texts = BTreeMap::new();
        texts.extend(data.map(|(id, data)| (id, all_text(data).into())));
        OriginalData(texts)
    }

    fn get(&self, id: &str) -> &str {
        let text = can_find_name(id.len()).then(|| self.0.get(id));
        text.flatten().map_or("", String::as_str)
    }
}

pub(crate) fn attr<'e>(element: &'e XmlElement, name: &str) -> &'e str {
    xml::attr(element, name).unwrap_or_default()
}

pub(crate) fn segment(element: &XmlElement, data: &OriginalData<'_>) -> Vec<Inline> {
    let mut inlines = Vec::new();
    push_content(&mut inlines, element, data);
    trim_end(&mut inlines);
    inlines
}

/// Adds `inline` to `out`. A failure stops the run, so no caller has to know it.
fn add(out: &mut Vec<Inline>, inline: Inline) {
    let _ = push(out, inline);
}

fn push_content(out: &mut Vec<Inline>, element: &XmlElement, data: &OriginalData<'_>) {
    for child in fueled(&element.children) {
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
                add(out, Inline::LineBreak);
            } else {
                add(out, placeholder(element, data));
            }
        }
        "cp" => {
            let hex = attr(element, "hex");
            let character = u32::from_str_radix(hex, 16).ok().and_then(char::from_u32);
            match character.filter(|c| !c.is_control()) {
                Some(character) => push_words(out, character.encode_utf8(&mut [0; 4])),
                None => add(out, code(&concat(&["U+", hex]))),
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
                None => code(&concat(&["{/", id, "}"])),
            };
            let start = pair_code(element, data, ["dataRefStart", "dispStart", "equivStart"]);
            add(out, start.unwrap_or_else(|| code(&concat(&["{", id, "}"]))));
            push_content(out, element, data);
            add(out, end);
            return;
        }
    };
    let mut content = Vec::new();
    push_content(&mut content, element, data);
    let has_space = matches!(content.last(), Some(Inline::Space));
    trim_end(&mut content);
    if first_char(element).is_some_and(char::is_whitespace)
        && !matches!(out.last(), None | Some(Inline::Space))
    {
        add(out, Inline::Space);
    }
    if !content.is_empty() {
        add(out, wrap(content));
    }
    if has_space {
        add(out, Inline::Space);
    }
}

/// The first character of the text in `element`.
fn first_char(element: &XmlElement) -> Option<char> {
    fueled(&element.children).find_map(|child| match child {
        XmlNode::Text(text) => text.chars().next(),
        XmlNode::Element(child) => first_char(child),
    })
}

fn pair_code(element: &XmlElement, data: &OriginalData<'_>, names: [&str; 3]) -> Option<Inline> {
    let [reference, display, plain] = names.map(|name| attr(element, name));
    let mut texts = [data.get(reference), display, plain].into_iter();
    texts.find(|text| !text.is_empty()).map(code)
}

fn placeholder(element: &XmlElement, data: &OriginalData<'_>) -> Inline {
    let native = all_text(element);
    let reference = attr(element, "dataRef");
    let texts = [
        data.get(reference),
        trim(&native),
        attr(element, "disp"),
        attr(element, "equiv-text"),
        attr(element, "equiv"),
    ];
    match texts.into_iter().find(|text| !text.is_empty()) {
        Some(text) => code(text),
        None => {
            // TMX numbers its placeholders with `x`, or `i` for a pair.
            let mut ids = ["id", "startRef", "x", "i"].into_iter();
            let id = ids.find_map(|name| xml::attr(element, name));
            code(&concat(&["{", id.unwrap_or_default(), "}"]))
        }
    }
}

use weavon_ast::Attr;
use weavon_ast::slicing::EditExt as _;
use weavon_layout::{self as layout, Doc};

pub(super) fn block_attr(attr: &Attr) -> Doc {
    match brace_body(attr, "") {
        Some(body) => layout::hang(1, layout::literal("{"), body),
        None => layout::empty(),
    }
}

pub(super) fn attributes(attr: &Attr, title: &str) -> Doc {
    brace_body(attr, title).map_or_else(layout::empty, |body| layout::literal("{") + body)
}

fn brace_body(attr: &Attr, title: &str) -> Option<Doc> {
    let mut parts = attribute_parts(attr);
    if !title.is_empty() {
        parts.insert_at(
            0,
            weavon_data::concat3("title=\"", &escape_attribute(title), "\""),
        );
    }
    if parts.is_empty() {
        return None;
    }
    Some(layout::hsep(parts.into_iter().map(layout::literal)) + layout::literal("}"))
}

/// The attributes of a section heading. The identifier of the section and the
/// attributes of the heading take priority.
pub(super) fn section_attr(section: &Attr, heading: &Attr) -> Attr {
    let mut merged = section.clone();
    if merged.id.is_empty() {
        merged.id = heading.id.clone();
    }
    merged.attributes.retain(|(key, _)| {
        key != "wrapper" && !heading.attributes.iter().any(|(other, _)| other == key)
    });
    merged.attributes.extend(heading.attributes.iter().cloned());
    merged.classes = heading.classes.clone();
    for class in &section.classes {
        if class != "section" && !merged.classes.contains(class) {
            merged.classes.push(class.clone());
        }
    }
    merged
}

fn attribute_parts(attr: &Attr) -> Vec<String> {
    let mut parts = Vec::new();
    if !attr.id.is_empty() {
        parts.push(weavon_data::concat2("#", &attr.id));
    }
    parts.extend(
        attr.classes
            .iter()
            .map(|class| weavon_data::concat2(".", class)),
    );
    parts.extend(
        attr.attributes
            .iter()
            .map(|(k, v)| weavon_data::concat4(k, "=\"", &escape_attribute(v), "\"")),
    );
    parts
}

fn escape_attribute(text: &str) -> String {
    let mut result = String::new();
    for c in text.chars() {
        if matches!(c, '\\' | '"' | ':') {
            result.push('\\');
        }
        result.push(c);
    }
    result
}

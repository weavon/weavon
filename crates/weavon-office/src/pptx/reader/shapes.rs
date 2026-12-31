use crate::chart_table::paragraph_text;
use crate::gather::Gather as _;
use crate::package::{A, P};
use weavon_archive::xml::XmlElement;
use weavon_ast::{Alignment, Inline};

pub(super) fn body_words(body: &XmlElement) -> Vec<Inline> {
    let text = body
        .children_ns(A, "p")
        .map(paragraph_text)
        .gather()
        .join(" ");
    weavon_core::shared::ascii_words_to_inlines(&text)
}

pub(super) fn cell_alignment(body: &XmlElement) -> Alignment {
    let alignment = |paragraph: &XmlElement| match paragraph
        .child(A, "pPr")
        .and_then(|props| props.attr_unqualified("algn"))
    {
        Some("l") => Alignment::AlignLeft,
        Some("ctr") => Alignment::AlignCenter,
        Some("r") => Alignment::AlignRight,
        _ => Alignment::AlignDefault,
    };
    let mut paragraphs = body.children_ns(A, "p");
    let first = paragraphs.next().map_or(Alignment::AlignDefault, alignment);
    if first != Alignment::AlignDefault && paragraphs.all(|para| alignment(para) == first) {
        first
    } else {
        Alignment::AlignDefault
    }
}

pub(super) fn cell_span(cell: &XmlElement, name: &str, limit: usize) -> i64 {
    let limit = i64::try_from(limit).unwrap_or(i64::MAX).max(1);
    cell.attr_unqualified(name)
        .and_then(weavon_data::parse_i64)
        .unwrap_or(1)
        .clamp(1, limit)
}

pub(super) fn placeholder(shape: &XmlElement) -> Option<&XmlElement> {
    let properties = weavon_ast::match_name! { shape.name.local.as_str(),
        "sp" => "nvSpPr",
        "pic" => "nvPicPr",
        "graphicFrame" => "nvGraphicFramePr",
        _ => return None,
    };
    shape.child(P, properties)?.child(P, "nvPr")?.child(P, "ph")
}

pub(super) fn body_slot(shape: &XmlElement) -> Option<&str> {
    let ph = placeholder(shape)?;
    match ph.attr_unqualified("type") {
        Some("body" | "obj" | "pic" | "tbl") => Some(ph.attr_unqualified("idx").unwrap_or("0")),
        None => ph.attr_unqualified("idx"),
        _ => None,
    }
}

/// Returns `true` for a body placeholder: its paragraphs inherit the bullets
/// of the layout.
pub(super) fn is_body_placeholder(shape: &XmlElement) -> bool {
    placeholder(shape)
        .is_some_and(|ph| matches!(ph.attr_unqualified("type"), None | Some("body" | "obj")))
}

/// Returns `true` for a placeholder that is not part of the content of the
/// slide. Pandoc reads the text of a header, footer and date.
pub(super) fn is_auxiliary_placeholder(shape: &XmlElement, native: bool) -> bool {
    match placeholder(shape).and_then(|ph| ph.attr_unqualified("type")) {
        Some("sldNum") => true,
        Some("ftr" | "hdr" | "dt") => native,
        _ => false,
    }
}

pub(super) fn is_title(shape: &XmlElement) -> bool {
    matches!(
        shape
            .child(P, "nvSpPr")
            .and_then(|props| props.child(P, "nvPr"))
            .and_then(|props| props.child(P, "ph"))
            .and_then(|ph| ph.attr_unqualified("type")),
        Some("title" | "ctrTitle")
    )
}

#[cold]
#[inline(never)]
pub(super) fn notes_slide_has_text(root: &XmlElement) -> bool {
    root.child(P, "cSld")
        .and_then(|slide| slide.child(P, "spTree"))
        .is_some_and(|tree| {
            tree.children_ns(P, "sp")
                .filter(|shape| {
                    placeholder(shape).and_then(|ph| ph.attr_unqualified("type")) == Some("body")
                })
                .filter_map(|shape| shape.child(P, "txBody"))
                .any(|body| !body.all_text().trim().is_empty())
        })
}

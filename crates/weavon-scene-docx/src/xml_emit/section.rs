//! Writes the page setup of a section.

use super::format::vertical;
use super::package::PartKind;
use super::story::Reference;
use crate::model::{ColumnLayout, GridKind, SectionProps, SectionStart, VerticalAlign};
use crate::xml_write::{Attr, XmlWriter};

/// Writes `w:sectPr`. The page size and each margin are always in it. Word fills
/// in the ones that a file leaves out, but filing systems refuse such a file.
pub(super) fn properties(xml: &mut XmlWriter, props: &SectionProps, references: &[Reference]) {
    xml.start("w:sectPr", &[]);
    for reference in references {
        let element = match reference.kind {
            PartKind::Footer => "w:footerReference",
            _ => "w:headerReference",
        };
        xml.empty(
            element,
            &[
                ("w:type", Attr::Str(reference.page)),
                ("r:id", Attr::Str(&reference.id)),
            ],
        );
    }
    let start = match props.start {
        SectionStart::NextPage => "nextPage",
        SectionStart::Continuous => "continuous",
        SectionStart::EvenPage => "evenPage",
        SectionStart::OddPage => "oddPage",
        SectionStart::NextColumn => "nextColumn",
    };
    xml.value("w:type", Attr::Str(start));
    let page = props.page;
    let orientation = if page.is_landscape() {
        "landscape"
    } else {
        "portrait"
    };
    xml.empty(
        "w:pgSz",
        &[
            ("w:w", Attr::Uint(u64::from(page.width().get()))),
            ("w:h", Attr::Uint(u64::from(page.height().get()))),
            ("w:orient", Attr::Str(orientation)),
        ],
    );
    let margins = props.margins.on(page);
    xml.empty(
        "w:pgMar",
        &[
            ("w:top", Attr::Int(i64::from(margins.top.get()))),
            ("w:right", Attr::Uint(u64::from(margins.right.get()))),
            ("w:bottom", Attr::Int(i64::from(margins.bottom.get()))),
            ("w:left", Attr::Uint(u64::from(margins.left.get()))),
            ("w:header", Attr::Uint(u64::from(margins.header.get()))),
            ("w:footer", Attr::Uint(u64::from(margins.footer.get()))),
            ("w:gutter", Attr::Uint(u64::from(margins.gutter.get()))),
        ],
    );
    let numbers = props.page_numbers;
    let format = numbers.format.map(|format| format.name());
    if format.is_some() || numbers.start.is_some() {
        xml.open_tag("w:pgNumType");
        if let Some(format) = format {
            xml.attr("w:fmt", Attr::Str(format));
        }
        if let Some(start) = numbers.start {
            xml.attr("w:start", Attr::Uint(u64::from(start)));
        }
        xml.close_empty();
    }
    columns(xml, props);
    if props.vertical_align != VerticalAlign::Top {
        xml.value("w:vAlign", Attr::Str(vertical(props.vertical_align)));
    }
    let own_first = props.headers.first.is_some() || props.footers.first.is_some();
    if props.title_page || own_first {
        xml.empty("w:titlePg", &[]);
    }
    if let Some(grid) = props.grid {
        let kind = match grid.kind {
            GridKind::None => "default",
            GridKind::Lines => "lines",
            GridKind::LinesAndChars => "linesAndChars",
            GridKind::SnapToChars => "snapToChars",
        };
        xml.empty(
            "w:docGrid",
            &[
                ("w:type", Attr::Str(kind)),
                ("w:linePitch", Attr::Uint(u64::from(grid.line_pitch.get()))),
                ("w:charSpace", Attr::Int(i64::from(grid.char_space))),
            ],
        );
    }
    xml.end();
}

/// The largest number of text columns of Word.
const MAX_COLUMNS: usize = crate::model::MAX_TEXT_COLUMNS as usize;

fn columns(xml: &mut XmlWriter, props: &SectionProps) {
    let separator = u64::from(props.columns.separator);
    match &props.columns.layout {
        ColumnLayout::Widths(columns) if !columns.is_empty() => {
            let count = columns.len().min(MAX_COLUMNS) as u64;
            xml.start(
                "w:cols",
                &[
                    ("w:num", Attr::Uint(count)),
                    ("w:sep", Attr::Uint(separator)),
                    ("w:equalWidth", Attr::Uint(0)),
                ],
            );
            for column in columns.iter().take(MAX_COLUMNS) {
                xml.empty(
                    "w:col",
                    &[
                        ("w:w", Attr::Uint(u64::from(column.width.get().max(1)))),
                        ("w:space", Attr::Uint(u64::from(column.gap.get()))),
                    ],
                );
            }
            xml.end();
        }
        ColumnLayout::Widths(_) => xml.empty("w:cols", &[("w:space", Attr::Uint(720))]),
        ColumnLayout::Equal { count, gap } => {
            let count = usize::from((*count).max(1)).min(MAX_COLUMNS) as u64;
            xml.empty(
                "w:cols",
                &[
                    ("w:num", Attr::Uint(count)),
                    ("w:sep", Attr::Uint(separator)),
                    ("w:space", Attr::Uint(u64::from(gap.get()))),
                ],
            );
        }
    }
}

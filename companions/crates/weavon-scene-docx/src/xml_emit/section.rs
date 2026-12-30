//! Writes the page setup of a section.

use super::format::vertical;
use super::package::PartKind;
use super::story::Reference;
use crate::model::{ColumnLayout, GridKind, SectionProps, SectionStart, VerticalAlign};
use crate::xml_write::XmlWriter;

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
            &[("w:type", &reference.page), ("r:id", &reference.id)],
        );
    }
    let start = match props.start {
        SectionStart::NextPage => "nextPage",
        SectionStart::Continuous => "continuous",
        SectionStart::EvenPage => "evenPage",
        SectionStart::OddPage => "oddPage",
        SectionStart::NextColumn => "nextColumn",
    };
    xml.value("w:type", &start);
    let page = props.page;
    let orientation = if page.is_landscape() {
        "landscape"
    } else {
        "portrait"
    };
    xml.empty(
        "w:pgSz",
        &[
            ("w:w", &page.width()),
            ("w:h", &page.height()),
            ("w:orient", &orientation),
        ],
    );
    let margins = props.margins.on(page);
    xml.empty(
        "w:pgMar",
        &[
            ("w:top", &margins.top),
            ("w:right", &margins.right),
            ("w:bottom", &margins.bottom),
            ("w:left", &margins.left),
            ("w:header", &margins.header),
            ("w:footer", &margins.footer),
            ("w:gutter", &margins.gutter),
        ],
    );
    let numbers = props.page_numbers;
    let format = numbers.format.map(|format| format.name());
    match (&format, &numbers.start) {
        (Some(format), Some(start)) => {
            xml.empty("w:pgNumType", &[("w:fmt", format), ("w:start", start)]);
        }
        (Some(format), None) => xml.empty("w:pgNumType", &[("w:fmt", format)]),
        (None, Some(start)) => xml.empty("w:pgNumType", &[("w:start", start)]),
        (None, None) => {}
    }
    columns(xml, props);
    if props.vertical_align != VerticalAlign::Top {
        xml.value("w:vAlign", &vertical(props.vertical_align));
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
                ("w:type", &kind),
                ("w:linePitch", &grid.line_pitch),
                ("w:charSpace", &grid.char_space),
            ],
        );
    }
    xml.end();
}

/// The largest number of text columns of Word.
const MAX_COLUMNS: usize = crate::model::MAX_TEXT_COLUMNS as usize;

fn columns(xml: &mut XmlWriter, props: &SectionProps) {
    let separator = u8::from(props.columns.separator);
    match &props.columns.layout {
        ColumnLayout::Widths(columns) if !columns.is_empty() => {
            let count = columns.len().min(MAX_COLUMNS);
            xml.start(
                "w:cols",
                &[
                    ("w:num", &count),
                    ("w:sep", &separator),
                    ("w:equalWidth", &0),
                ],
            );
            for column in columns.iter().take(MAX_COLUMNS) {
                xml.empty(
                    "w:col",
                    &[
                        ("w:w", &column.width.get().max(1)),
                        ("w:space", &column.gap),
                    ],
                );
            }
            xml.end();
        }
        ColumnLayout::Widths(_) => xml.empty("w:cols", &[("w:space", &720)]),
        ColumnLayout::Equal { count, gap } => {
            let count = usize::from((*count).max(1)).min(MAX_COLUMNS);
            xml.empty(
                "w:cols",
                &[("w:num", &count), ("w:sep", &separator), ("w:space", gap)],
            );
        }
    }
}

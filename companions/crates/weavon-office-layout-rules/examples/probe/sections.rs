//! The requests for page areas, columns, headers, section starts and page borders.

use weavon_office_layout_rules::sections_headers::{
    BorderOffset, ColumnSpec, Columns, GutterSide, HeaderKind, HeaderSet, PageArea, PageBorder,
    PageBorders, PageSetup, SectionStart, header_kind, resolve_header,
    section_page_with_facing_pages,
};
use weavon_office_layout_rules::units::Twips;

use super::args::int;

fn edges(area: PageArea) -> String {
    let edges = [area.left, area.top, area.right, area.bottom];
    edges.map(|edge| edge.0.to_string()).join("\t")
}

/// `area width height left right top bottom header footer gutter side mirrored even
/// header-height footer-height`.
pub(crate) fn area(fields: &[&str]) -> String {
    let length = |index| Twips(int(fields.get(index)));
    let setup = PageSetup {
        width: length(1),
        height: length(2),
        left: length(3),
        right: length(4),
        top: length(5),
        bottom: length(6),
        header: length(7),
        footer: length(8),
        gutter: length(9),
        gutter_side: match fields.get(10) {
            Some(&"right") => GutterSide::Right,
            Some(&"top") => GutterSide::Top,
            _ => GutterSide::Left,
        },
        mirrored: int(fields.get(11)) == 1,
    };
    edges(setup.body(int(fields.get(12)) == 1, length(13), length(14)))
}

/// `columns width right-to-left count space widths`. The widths are `width:space` for columns
/// with their own widths. The answer has `left:width` for each column.
pub(crate) fn columns(fields: &[&str]) -> String {
    let own: Vec<ColumnSpec> = fields
        .get(5)
        .into_iter()
        .flat_map(|text| text.split(','))
        .filter_map(|item| item.split_once(':'))
        .map(|(width, space)| ColumnSpec {
            width: Twips(int(Some(&width))),
            space: Twips(int(Some(&space))),
        })
        .collect();
    let columns = if own.is_empty() {
        Columns::Equal {
            count: u16::try_from(int(fields.get(3))).map_or(1, usize::from),
            space: Twips(int(fields.get(4))),
        }
    } else {
        Columns::Own(&own)
    };
    let width = Twips(int(fields.get(1)));
    let places: Vec<String> = (0..columns.count())
        .filter_map(|index| columns.column(index, width, int(fields.get(2)) == 1))
        .map(|column| format!("{}:{}", column.left.0, column.width.0))
        .collect();
    places.join("\t")
}

/// `header title-page even-and-odd first-page number section`, then for each section the names of
/// its own headers as `first,even,default`, with an empty name for a kind that it does not have.
/// The answer has the kind and the name of the header, or `-`.
pub(crate) fn header(fields: &[&str]) -> String {
    let flag = |index| int(fields.get(index)) == 1;
    let sets: Vec<HeaderSet<&str>> = fields
        .iter()
        .skip(6)
        .map(|names| {
            let mut names = names
                .split(',')
                .map(|name| Some(name).filter(|name| !name.is_empty()));
            let mut next = || names.next().flatten();
            HeaderSet {
                first: next(),
                even: next(),
                default: next(),
            }
        })
        .collect();
    let kind = header_kind(flag(1), flag(2), flag(3), int(fields.get(4)));
    let section = usize::try_from(int(fields.get(5))).unwrap_or(0);
    let name = match kind {
        HeaderKind::First => "first",
        HeaderKind::Even => "even",
        HeaderKind::Default => "default",
    };
    format!(
        "{name}\t{}",
        resolve_header(&sets, section, kind).unwrap_or("-")
    )
}

/// `section start last-page restart same-size facing`. The answer has the page number, and 1 for an
/// empty page before the section and for a section on the page before.
pub(crate) fn section(fields: &[&str]) -> String {
    let start = match fields.get(1).copied() {
        Some("continuous") => SectionStart::Continuous,
        Some("evenPage") => SectionStart::EvenPage,
        Some("oddPage") => SectionStart::OddPage,
        Some("nextColumn") => SectionStart::NextColumn,
        _ => SectionStart::NextPage,
    };
    let restart = fields.get(3).and_then(|text| text.parse().ok());
    let page = section_page_with_facing_pages(
        start,
        int(fields.get(2)),
        restart,
        int(fields.get(4)) == 1,
        int(fields.get(5)) == 1,
    );
    format!(
        "{}\t{}\t{}",
        page.number,
        i32::from(page.blank_before),
        i32::from(page.same_page)
    )
}

/// `borders page|text width height left top right bottom` and the four lines as `width:space`,
/// or `-`, in the order left, top, right, bottom.
pub(crate) fn borders(fields: &[&str]) -> String {
    let length = |index| Twips(int(fields.get(index)));
    let line = |index: usize| {
        let (width, space) = fields.get(index)?.split_once(':')?;
        Some(PageBorder {
            width: int(Some(&width)),
            space: int(Some(&space)),
        })
    };
    let borders = PageBorders {
        offset: if fields.get(1) == Some(&"page") {
            BorderOffset::Page
        } else {
            BorderOffset::Text
        },
        left: line(8),
        top: line(9),
        right: line(10),
        bottom: line(11),
    };
    let text = PageArea {
        left: length(4),
        top: length(5),
        right: length(6),
        bottom: length(7),
    };
    edges(borders.outer_edges(length(2), length(3), text))
}

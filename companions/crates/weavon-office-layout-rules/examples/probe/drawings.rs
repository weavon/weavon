//! The requests for the place of a drawing and for the text beside drawings.

use weavon_office_layout_rules::drawing_wrap::wrap::{
    Exclusion, Interval, LEAST_WIDTH, Wrap, WrapSide, free_parts,
};
use weavon_office_layout_rules::drawing_wrap::{
    Align, Anchor, Anchored, Distances, HorizontalBase, Page, Position, Rect, Size, VerticalBase,
};
use weavon_office_layout_rules::units::Emu;

use super::args::{compat_mode, int};

fn numbers(field: Option<&&str>) -> Vec<Emu> {
    field
        .into_iter()
        .flat_map(|text| text.split(','))
        .map(|text| Emu(text.parse().unwrap_or(0)))
        .collect()
}

fn at(list: &[Emu], index: usize) -> Emu {
    list.get(index).copied().unwrap_or_default()
}

/// `offset:n`, `percent:n` or `align:name`.
fn position(field: Option<&&str>) -> Position {
    let (kind, value) = field
        .and_then(|text| text.split_once(':'))
        .unwrap_or(("offset", "0"));
    let number = value.parse().unwrap_or(0);
    match kind {
        "percent" => Position::Percent(number),
        "align" => Position::Align(match value {
            "center" => Align::Center,
            "right" | "bottom" => Align::End,
            "inside" => Align::Inside,
            "outside" => Align::Outside,
            _ => Align::Start,
        }),
        _ => Position::Offset(Emu(number)),
    }
}

fn wrapping(field: Option<&&str>) -> Wrap {
    match field.copied() {
        Some("tight") => Wrap::Tight,
        Some("through") => Wrap::Through,
        Some("topAndBottom") => Wrap::TopAndBottom,
        Some("square") => Wrap::Square,
        _ => Wrap::None { behind: false },
    }
}

/// `drawing mode page anchor size horizontal-base horizontal-place vertical-base vertical-place
/// wrap even`. The page is `width,height,left,top,right,bottom`, and the anchor
/// `column,column width,character,paragraph top,line top,line height`.
pub(crate) fn drawing(fields: &[&str]) -> String {
    let page = numbers(fields.get(2));
    let anchor = numbers(fields.get(3));
    let size = numbers(fields.get(4));
    let drawing = Anchored {
        size: Size {
            width: at(&size, 0),
            height: at(&size, 1),
        },
        horizontal: (
            match fields.get(5).copied() {
                Some("page") => HorizontalBase::Page,
                Some("margin") => HorizontalBase::Margin,
                Some("character") => HorizontalBase::Character,
                Some("leftMargin") => HorizontalBase::LeftMargin,
                Some("rightMargin") => HorizontalBase::RightMargin,
                Some("insideMargin") => HorizontalBase::InsideMargin,
                Some("outsideMargin") => HorizontalBase::OutsideMargin,
                _ => HorizontalBase::Column,
            },
            position(fields.get(6)),
        ),
        vertical: (
            match fields.get(7).copied() {
                Some("page") => VerticalBase::Page,
                Some("margin") => VerticalBase::Margin,
                Some("line") => VerticalBase::Line,
                Some("topMargin") => VerticalBase::TopMargin,
                Some("bottomMargin") => VerticalBase::BottomMargin,
                Some("insideMargin") => VerticalBase::InsideMargin,
                Some("outsideMargin") => VerticalBase::OutsideMargin,
                _ => VerticalBase::Paragraph,
            },
            position(fields.get(8)),
        ),
        wrap: wrapping(fields.get(9)),
        distances: Distances::default(),
    };
    let rect = drawing.place(
        compat_mode(fields.get(1)),
        &Page {
            size: Size {
                width: at(&page, 0),
                height: at(&page, 1),
            },
            text: Rect {
                left: at(&page, 2),
                top: at(&page, 3),
                right: at(&page, 4),
                bottom: at(&page, 5),
            },
            even: int(fields.get(10)) == 1,
        },
        &Anchor {
            column_left: at(&anchor, 0),
            column_width: at(&anchor, 1),
            character: at(&anchor, 2),
            paragraph_top: at(&anchor, 3),
            line_top: at(&anchor, 4),
            line_height: at(&anchor, 5),
        },
    );
    format!("{}\t{}", rect.left.0, rect.top.0)
}

/// `wrap top bottom left right`, then `object box distances wrap side polygon` lines up to an
/// `end` line. The answer has the free parts of the line as `left:right`.
pub(crate) fn wrap<'a>(fields: &[&str], lines: &mut impl Iterator<Item = &'a str>) -> String {
    let objects: Vec<Vec<&str>> = lines
        .take_while(|line| *line != "end")
        .map(|line| line.split('\t').collect())
        .collect();
    let polygons: Vec<Vec<(i64, i64)>> = objects
        .iter()
        .map(|f| {
            let points = f.get(5).copied().unwrap_or_default().split(' ');
            points
                .filter_map(|point| point.split_once(','))
                .map(|(x, y)| (int(Some(&x)), int(Some(&y))))
                .collect()
        })
        .collect();
    let exclusions: Vec<Exclusion> = objects
        .iter()
        .zip(&polygons)
        .map(|(f, polygon)| {
            let (area, around) = (numbers(f.get(1)), numbers(f.get(2)));
            Exclusion {
                area: Rect {
                    left: at(&area, 0),
                    top: at(&area, 1),
                    right: at(&area, 2),
                    bottom: at(&area, 3),
                },
                wrap: wrapping(f.get(3)),
                side: match f.get(4).copied() {
                    Some("left") => WrapSide::Left,
                    Some("right") => WrapSide::Right,
                    Some("largest") => WrapSide::Largest,
                    _ => WrapSide::Both,
                },
                distances: Distances {
                    top: at(&around, 0),
                    bottom: at(&around, 1),
                    left: at(&around, 2),
                    right: at(&around, 3),
                },
                polygon,
            }
        })
        .collect();
    let column = Interval {
        left: Emu(int(fields.get(3))),
        right: Emu(int(fields.get(4))),
    };
    let mut free = Vec::new();
    let (top, bottom) = (Emu(int(fields.get(1))), Emu(int(fields.get(2))));
    free_parts(top, bottom, column, &exclusions, LEAST_WIDTH, &mut free);
    let parts: Vec<String> = free
        .iter()
        .map(|part| format!("{}:{}", part.left.0, part.right.0))
        .collect();
    parts.join("\t")
}

//! The table styles that a deck can use without a definition.

use crate::color::{ColorSource, ColorTransform, SchemeColor, ThemeColor};
use crate::geometry::Emu;
use crate::source::{FillSource, Fonts, LineSource, RunSource, Sides, TablePartStyle, TableStyle};
use crate::units::Percent;

/// The style that PowerPoint gives to a new table, "Medium Style 2", in its
/// seven colours.
const MEDIUM_STYLE_2: [(&str, SchemeColor); 7] = [
    (
        "{073A0DAA-6AF3-43AB-8588-CEC1D06C72B9}",
        SchemeColor::Theme(ThemeColor::Dark1),
    ),
    (
        "{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}",
        SchemeColor::Mapped(ThemeColor::Accent1),
    ),
    (
        "{21E4AEA4-8DFA-4A89-87EB-49C32662AFE0}",
        SchemeColor::Mapped(ThemeColor::Accent2),
    ),
    (
        "{F5AB1C69-6EDB-4FF4-983F-18BD219EF322}",
        SchemeColor::Mapped(ThemeColor::Accent3),
    ),
    (
        "{00A15C55-8517-42AA-B614-E9B94910E393}",
        SchemeColor::Mapped(ThemeColor::Accent4),
    ),
    (
        "{7DF18680-E054-41AD-8BC1-D1AEF772440D}",
        SchemeColor::Mapped(ThemeColor::Accent5),
    ),
    (
        "{93296810-A885-4BE3-A3E7-6D5BEEA58F35}",
        SchemeColor::Mapped(ThemeColor::Accent6),
    ),
];

const NO_STYLE_NO_GRID: &str = "{2D5ABB26-0587-4C30-8999-92F81FD0307C}";
const NO_STYLE_TABLE_GRID: &str = "{5940675A-B579-460E-94D1-54222C63F5DA}";

/// The style with an identifier, or `None` for an identifier that this crate
/// does not know.
pub(super) fn built_in(id: &str) -> Option<TableStyle> {
    let style = if id.eq_ignore_ascii_case(NO_STYLE_NO_GRID) {
        TableStyle::default()
    } else if id.eq_ignore_ascii_case(NO_STYLE_TABLE_GRID) {
        TableStyle {
            whole: grid(text(TEXT, false), TEXT),
            ..TableStyle::default()
        }
    } else {
        let mut styles = MEDIUM_STYLE_2.into_iter();
        medium_style_2(styles.find(|(known, _)| id.eq_ignore_ascii_case(known))?.1)
    };
    Some(TableStyle {
        id: id.to_owned(),
        ..style
    })
}

const TEXT: SchemeColor = SchemeColor::Mapped(ThemeColor::Dark1);
const DARK: SchemeColor = SchemeColor::Theme(ThemeColor::Dark1);
const LIGHT: SchemeColor = SchemeColor::Theme(ThemeColor::Light1);

fn medium_style_2(accent: SchemeColor) -> TableStyle {
    let tinted = |tint: i32| {
        let color = ColorSource::scheme(accent);
        Some(FillSource::Solid(
            color.with(ColorTransform::Tint(Percent::new(tint))),
        ))
    };
    let band = TablePartStyle {
        fill: tinted(40_000),
        ..TablePartStyle::default()
    };
    let strong = TablePartStyle {
        text: text(LIGHT, true),
        fill: Some(FillSource::Solid(ColorSource::scheme(accent))),
        ..TablePartStyle::default()
    };
    let with_line = |lines| TablePartStyle {
        lines,
        ..strong.clone()
    };
    let thick = Some(line(LIGHT, 38_100));
    TableStyle {
        whole: TablePartStyle {
            fill: tinted(20_000),
            ..grid(text(DARK, false), LIGHT)
        },
        band1_rows: band.clone(),
        band1_columns: band,
        first_column: strong.clone(),
        last_column: strong.clone(),
        first_row: with_line(Sides {
            bottom: thick.clone(),
            ..Sides::default()
        }),
        last_row: with_line(Sides {
            top: thick,
            ..Sides::default()
        }),
        ..TableStyle::default()
    }
}

fn grid(text: RunSource, color: SchemeColor) -> TablePartStyle {
    let thin = Some(line(color, 12_700));
    TablePartStyle {
        text,
        lines: Sides {
            left: thin.clone(),
            top: thin.clone(),
            right: thin.clone(),
            bottom: thin.clone(),
        },
        inside_h: thin.clone(),
        inside_v: thin,
        ..TablePartStyle::default()
    }
}

fn line(color: SchemeColor, width: i64) -> LineSource {
    LineSource {
        width: Some(Emu::saturating(width)),
        fill: Some(FillSource::Solid(ColorSource::scheme(color))),
        ..LineSource::default()
    }
}

fn text(color: SchemeColor, is_bold: bool) -> RunSource {
    RunSource {
        bold: is_bold.then_some(true),
        color: Some(ColorSource::scheme(color)),
        fonts: Fonts {
            latin: Some("+mn-lt".to_owned()),
            east_asian: Some("+mn-ea".to_owned()),
            complex: Some("+mn-cs".to_owned()),
        },
        ..RunSource::default()
    }
}

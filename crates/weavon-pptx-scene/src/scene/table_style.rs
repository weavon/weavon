//! The table styles that a deck can use without a definition.

use crate::color::{ColorSource, ColorTransform, SchemeColor, ThemeColor};
use crate::geometry::Emu;
use crate::source::{FillSource, Fonts, LineSource, RunSource, TablePartStyle, TableStyle};
use crate::units::Percent;

const MEDIUM_STYLE_2_IDS: &str = concat!(
    "{073A0DAA-6AF3-43AB-8588-CEC1D06C72B9}\n",
    "{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}\n",
    "{21E4AEA4-8DFA-4A89-87EB-49C32662AFE0}\n",
    "{F5AB1C69-6EDB-4FF4-983F-18BD219EF322}\n",
    "{00A15C55-8517-42AA-B614-E9B94910E393}\n",
    "{7DF18680-E054-41AD-8BC1-D1AEF772440D}\n",
    "{93296810-A885-4BE3-A3E7-6D5BEEA58F35}",
);

const MEDIUM_STYLE_2_COLORS: [SchemeColor; 7] = [
    SchemeColor::Theme(ThemeColor::Dark1),
    SchemeColor::Mapped(ThemeColor::Accent1),
    SchemeColor::Mapped(ThemeColor::Accent2),
    SchemeColor::Mapped(ThemeColor::Accent3),
    SchemeColor::Mapped(ThemeColor::Accent4),
    SchemeColor::Mapped(ThemeColor::Accent5),
    SchemeColor::Mapped(ThemeColor::Accent6),
];

const NO_STYLE_NO_GRID: &str = "{2D5ABB26-0587-4C30-8999-92F81FD0307C}";
const NO_STYLE_TABLE_GRID: &str = "{5940675A-B579-460E-94D1-54222C63F5DA}";

#[inline(never)]
fn empty_part() -> TablePartStyle {
    TablePartStyle::default()
}

#[inline(never)]
fn empty_style() -> Box<TableStyle> {
    Box::new(TableStyle {
        id: String::new(),
        whole: empty_part(),
        band1_rows: empty_part(),
        band2_rows: empty_part(),
        band1_columns: empty_part(),
        band2_columns: empty_part(),
        first_row: empty_part(),
        last_row: empty_part(),
        first_column: empty_part(),
        last_column: empty_part(),
    })
}

/// The style with an identifier, or `None` for an identifier that this crate
/// does not know.
#[inline(never)]
pub(super) fn built_in(id: &str) -> Option<Box<TableStyle>> {
    let mut style = if id.eq_ignore_ascii_case(NO_STYLE_NO_GRID) {
        empty_style()
    } else if id.eq_ignore_ascii_case(NO_STYLE_TABLE_GRID) {
        let mut style = empty_style();
        set_grid(&mut style.whole, TEXT, TEXT);
        style
    } else {
        let mut accent = None;
        for (index, known) in MEDIUM_STYLE_2_IDS.split('\n').enumerate() {
            if id.eq_ignore_ascii_case(known) {
                accent = MEDIUM_STYLE_2_COLORS.get(index).copied();
                break;
            }
        }
        medium_style_2(accent?)
    };
    style.id = id.to_owned();
    Some(style)
}

const TEXT: SchemeColor = SchemeColor::Mapped(ThemeColor::Dark1);
const DARK: SchemeColor = SchemeColor::Theme(ThemeColor::Dark1);
const LIGHT: SchemeColor = SchemeColor::Theme(ThemeColor::Light1);

#[inline(never)]
fn medium_style_2(accent: SchemeColor) -> Box<TableStyle> {
    let mut style = empty_style();
    set_grid(&mut style.whole, DARK, LIGHT);
    set_tinted_fill(&mut style.whole, accent, 20_000);
    set_tinted_fill(&mut style.band1_rows, accent, 40_000);
    set_tinted_fill(&mut style.band1_columns, accent, 40_000);
    set_strong(&mut style.first_column, accent);
    set_strong(&mut style.last_column, accent);
    set_strong(&mut style.first_row, accent);
    style.first_row.lines.bottom = Some(line(LIGHT, 38_100));
    set_strong(&mut style.last_row, accent);
    style.last_row.lines.top = Some(line(LIGHT, 38_100));
    style
}

#[inline(never)]
fn set_tinted_fill(part: &mut TablePartStyle, accent: SchemeColor, tint: i32) {
    part.fill = Some(FillSource::Solid(
        ColorSource::scheme(accent).with(ColorTransform::Tint(Percent::new(tint))),
    ));
}

#[inline(never)]
fn set_strong(part: &mut TablePartStyle, accent: SchemeColor) {
    part.text = text(LIGHT, true);
    part.fill = Some(FillSource::Solid(ColorSource::scheme(accent)));
}

#[inline(never)]
fn set_grid(part: &mut TablePartStyle, text_color: SchemeColor, line_color: SchemeColor) {
    part.text = text(text_color, false);
    for slot in [
        &mut part.lines.left,
        &mut part.lines.top,
        &mut part.lines.right,
        &mut part.lines.bottom,
        &mut part.inside_h,
        &mut part.inside_v,
    ] {
        *slot = Some(line(line_color, 12_700));
    }
}

#[inline(never)]
fn line(color: SchemeColor, width: i64) -> LineSource {
    LineSource {
        width: Some(Emu::saturating(width)),
        fill: Some(FillSource::Solid(ColorSource::scheme(color))),
        ..LineSource::default()
    }
}

#[inline(never)]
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

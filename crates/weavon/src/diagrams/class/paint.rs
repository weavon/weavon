//! The paint of a class box and its members.

use super::{FONT_SIZE, MEMBER_FONT};
use crate::diagrams::style::Style;
use crate::diagrams::svg::{Svg, TextPaint, text_width};

/// Draws the underline of a member that ends in `$`.
pub(super) fn underline(svg: &mut Svg, x: f64, y: f64, text: &str) {
    let scale = MEMBER_FONT / FONT_SIZE;
    let width = text_width(text) * scale;
    svg.line(
        (x, y + MEMBER_FONT * 0.6),
        (x + width, y + MEMBER_FONT * 0.6),
        false,
    );
}

/// The text paint of one class part: the style wins over the default.
pub(super) fn text_paint<'a>(
    style: &'a Style,
    fill: Option<&'a str>,
    font_size: Option<f64>,
    bold: bool,
    italic: bool,
) -> TextPaint<'a> {
    TextPaint {
        fill: style.color.as_deref().or(fill),
        font_size: style
            .font_size
            .as_deref()
            .and_then(|size| size.parse().ok())
            .or(font_size),
        bold: bold || weight_is_bold(style.font_weight.as_deref()),
        italic: italic || style.font_style.as_deref() == Some("italic"),
        opacity: style.opacity.as_deref(),
    }
}

/// Whether a `font-weight` value asks for a bold face.
fn weight_is_bold(weight: Option<&str>) -> bool {
    weight.is_some_and(|weight| {
        weight == "bold" || weight.parse::<u32>().is_ok_and(|value| value >= 600)
    })
}

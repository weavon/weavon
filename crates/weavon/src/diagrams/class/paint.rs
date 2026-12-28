//! The paint of a class box and its members.

use super::{
    ANN_FONT, ClassBox, ClassMember, ClassMetrics, FONT_SIZE, LINE_HEIGHT, MEMBER_FONT, PAD_X,
    PAD_Y, ROW_H,
};
use crate::diagrams::style::{Property, Style};
use crate::diagrams::svg::{Anchor, Paint, Stroke, Svg, TextPaint, text_width};
use crate::diagrams::theme::Theme;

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
        fill: style.get(Property::Color).or(fill),
        font_size: style
            .get(Property::FontSize)
            .and_then(|size| size.parse().ok())
            .or(font_size),
        bold: bold || weight_is_bold(style.get(Property::FontWeight)),
        italic: italic || style.get(Property::FontStyle) == Some("italic"),
        opacity: style.get(Property::Opacity),
        ..TextPaint::default()
    }
}

/// Whether a `font-weight` value asks for a bold face.
fn weight_is_bold(weight: Option<&str>) -> bool {
    weight.is_some_and(|weight| {
        weight == "bold" || weight.parse::<u32>().is_ok_and(|value| value >= 600)
    })
}

/// Draws one class box with the style of its `style` statement.
pub(super) fn draw_class_box(
    svg: &mut Svg,
    cls: &ClassBox,
    (cx, cy): (f64, f64),
    m: &ClassMetrics,
    style: &Style,
    neo: Option<(&'static str, &'static str)>,
    theme: &Theme,
) {
    let left = cx - m.width / 2.0;
    let top = cy - m.height / 2.0;
    let (outer_fill, header_fill, neo_stroke) = match neo {
        Some((fill, stroke)) => (fill, fill, Some(stroke)),
        None => (theme.background, theme.node_fill, None),
    };
    let fill = style.get(Property::Fill).unwrap_or(header_fill);
    let background = style.get(Property::Fill).unwrap_or(outer_fill);
    let paint = Paint {
        stroke: style.get(Property::Stroke).or(neo_stroke),
        stroke_width: style.get(Property::StrokeWidth),
        dasharray: style.get(Property::Dasharray),
        opacity: style.get(Property::Opacity),
    };
    svg.rect_painted(left, top, m.width, m.height, 4.0, background, paint, false);
    svg.rect_painted(left, top, m.width, m.header_h, 4.0, fill, paint, false);
    let divider = |svg: &mut Svg, y: f64| {
        if style.get(Property::Stroke).is_none()
            && style.get(Property::StrokeWidth).is_none()
            && style.get(Property::Dasharray).is_none()
            && style.get(Property::Opacity).is_none()
        {
            match neo_stroke {
                Some(stroke) => svg.line_styled((left, y), (left + m.width, y), stroke, false),
                None => svg.line((left, y), (left + m.width, y), false),
            }
        } else {
            svg.polyline_painted(
                &[(left, y), (left + m.width, y)],
                paint,
                Stroke::Solid,
                None,
                None,
            );
        }
    };
    if !cls.fields.is_empty() || !cls.methods.is_empty() {
        divider(svg, top + m.header_h);
    }

    if let Some(ann) = &cls.annotation {
        let ann_text = weavon_ast::join_text!("«", ann, "»");
        svg.text_painted(
            cx,
            top + PAD_Y / 2.0 + LINE_HEIGHT * 0.45,
            std::slice::from_ref(&ann_text),
            Anchor::Middle,
            text_paint(style, Some(theme.muted), Some(ANN_FONT), false, true),
        );
        svg.text_painted(
            cx,
            top + PAD_Y / 2.0 + LINE_HEIGHT * 1.4,
            std::slice::from_ref(&cls.label),
            Anchor::Middle,
            text_paint(style, None, None, true, false),
        );
    } else {
        svg.text_painted(
            cx,
            top + m.header_h / 2.0,
            std::slice::from_ref(&cls.label),
            Anchor::Middle,
            text_paint(style, None, None, true, false),
        );
    }

    let mut cursor_y = top + m.header_h;
    let draw_members = |svg: &mut Svg, members: &[ClassMember], cursor_y: f64| {
        for (i, member) in members.iter().enumerate() {
            let y = cursor_y + PAD_Y / 2.0 + (i as f64 + 0.5) * ROW_H;
            svg.text_painted(
                left + PAD_X,
                y,
                std::slice::from_ref(&member.text),
                Anchor::Start,
                text_paint(
                    style,
                    Some(theme.ink),
                    Some(MEMBER_FONT),
                    false,
                    member.italic,
                ),
            );
            if member.underline {
                underline(svg, left + PAD_X, y, &member.text);
            }
        }
    };
    if !cls.fields.is_empty() {
        draw_members(svg, &cls.fields, cursor_y);
        cursor_y += m.fields_h;
        if !cls.methods.is_empty() {
            divider(svg, cursor_y);
        }
    }
    if !cls.methods.is_empty() {
        draw_members(svg, &cls.methods, cursor_y);
    }
}

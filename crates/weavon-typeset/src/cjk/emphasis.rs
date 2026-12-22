use super::super::display::{
    DisplayList, DrawOp, PaintOp, Path, Pen, Point, Segment, Shape, Symbol, WritingMode,
};
use super::*;
use weavon_ast::slicing::SliceExt as _;

/// Shape of a CJK emphasis mark (`text-emphasis-style`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum EmphasisShape {
    Dot,
    Circle,
    DoubleCircle,
    Triangle,
    Sesame,
    Char(char),
}

/// Fill style of a CJK emphasis mark (`filled` or `open`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum EmphasisFill {
    #[default]
    Filled,
    Open,
}

/// Vertical placement of emphasis marks in horizontal text (`over` or `under`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum EmphasisPosition {
    #[default]
    Over,
    Under,
}

/// Resolved emphasis mark specification on a text run.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EmphasisStyle {
    pub(crate) shape: EmphasisShape,
    pub(crate) fill: EmphasisFill,
    pub(crate) position: EmphasisPosition,
    pub(crate) color: Option<Rgb>,
}

impl EmphasisStyle {
    /// Encodes this emphasis style into two `u64` words for [`super::layout::RunStyle`] interning.
    pub(crate) fn key_words(opt: Option<Self>) -> [u64; 4] {
        let Some(e) = opt else {
            return [0; 4];
        };
        let (shape_tag, ch) = match e.shape {
            EmphasisShape::Dot => (1u64, 0u64),
            EmphasisShape::Circle => (2, 0),
            EmphasisShape::DoubleCircle => (3, 0),
            EmphasisShape::Triangle => (4, 0),
            EmphasisShape::Sesame => (5, 0),
            EmphasisShape::Char(c) => (6, u64::from(u32::from(c))),
        };
        let fill_bit = u64::from(e.fill == EmphasisFill::Open);
        let pos_bit = u64::from(e.position == EmphasisPosition::Under);
        let has_col = u64::from(e.color.is_some());
        let header = shape_tag | (fill_bit << 4) | (pos_bit << 5) | (has_col << 6) | (ch << 8);
        match e.color {
            Some([r, g, b]) => [header, r.to_bits(), g.to_bits(), b.to_bits()],
            None => [header, 0, 0, 0],
        }
    }
}

/// Parses `text-emphasis-style` (returns `Some(None)` for explicit `none`,
/// `Some(Some((shape, fill)))` for a valid mark, or `None` if invalid).
pub(crate) fn parse_emphasis_style(value: &str) -> Option<Option<(EmphasisShape, EmphasisFill)>> {
    let trimmed = value.trim();
    if trimmed.eq_ignore_ascii_case("none") {
        return Some(None);
    }
    if ((trimmed.starts_with('"') && trimmed.ends_with('"'))
        || (trimmed.starts_with('\'') && trimmed.ends_with('\'')))
        && trimmed.len() >= 2
    {
        let inner = trimmed.at(1..trimmed.len() - 1);
        let ch = inner.chars().next()?;
        return Some(Some((EmphasisShape::Char(ch), EmphasisFill::Filled)));
    }
    let mut fill: Option<EmphasisFill> = None;
    let mut shape: Option<EmphasisShape> = None;
    for tok in trimmed.split_whitespace() {
        weavon_ast::match_name! { tok.to_ascii_lowercase().as_str(),
            "filled" => fill = Some(EmphasisFill::Filled),
            "open" => fill = Some(EmphasisFill::Open),
            "dot" => shape = Some(EmphasisShape::Dot),
            "circle" => shape = Some(EmphasisShape::Circle),
            "double-circle" => shape = Some(EmphasisShape::DoubleCircle),
            "triangle" => shape = Some(EmphasisShape::Triangle),
            "sesame" => shape = Some(EmphasisShape::Sesame),
            _ => return None,
        }
    }
    if fill.is_none() && shape.is_none() {
        return None;
    }
    Some(Some((
        shape.unwrap_or(EmphasisShape::Circle),
        fill.unwrap_or(EmphasisFill::Filled),
    )))
}

/// Parses `text-emphasis-position` (`over` / `under`, ignoring optional vertical `right`/`left`).
pub(crate) fn parse_emphasis_position(value: &str) -> Option<EmphasisPosition> {
    let mut pos = None;
    for tok in value.split_whitespace() {
        weavon_ast::match_name! { tok.to_ascii_lowercase().as_str(),
            "over" => pos = Some(EmphasisPosition::Over),
            "under" => pos = Some(EmphasisPosition::Under),
            "right" | "left" => {},
            _ => return None,
        }
    }
    pos
}

/// Returns `true` when `c` should receive a CJK emphasis mark (CSS Text
/// Decoration §3.1: skip whitespace, control characters, and punctuation).
pub(super) fn receives_emphasis_mark(c: char) -> bool {
    if c.is_whitespace() || c.is_control() {
        return false;
    }
    !matches!(
        classify_char(c),
        CjkClass::OpenPunct
            | CjkClass::ClosePunct
            | CjkClass::Stop
            | CjkClass::Comma
            | CjkClass::ColonSemi
            | CjkClass::MiddleDot
            | CjkClass::Dividing
    ) && !c.is_ascii_punctuation()
}

impl EmphasisStyle {
    /// Returns the height of the marks outside the text, in em.
    pub(crate) fn room(&self) -> f64 {
        match (self.shape, self.position) {
            (EmphasisShape::Char(_), _) => 0.5,
            (_, EmphasisPosition::Over) => 0.28,
            (_, EmphasisPosition::Under) => 0.34,
        }
    }
}

/// Draws CJK emphasis marks (`text-emphasis`) for each eligible character in
/// `text` starting at `(x, baseline)`.
#[expect(
    clippy::too_many_arguments,
    reason = "emphasis mark drawing needs full run geometry and font state"
)]
pub(crate) fn draw_emphasis_marks(
    out: &mut DisplayList,
    text: &str,
    emphasis: &EmphasisStyle,
    x: f64,
    baseline: f64,
    size: f64,
    tz: f64,
    default_color: Rgb,
    font: Font,
    fonts: &mut Fonts,
) {
    let color = emphasis.color.unwrap_or(default_color);
    let tz_scale = tz / 100.0;
    let mark_y = match emphasis.position {
        EmphasisPosition::Over => baseline + size * 0.99,
        EmphasisPosition::Under => baseline - size * 0.28,
    };
    let radius = match emphasis.shape {
        EmphasisShape::Dot => size * 0.095,
        EmphasisShape::Circle | EmphasisShape::DoubleCircle => size * 0.145,
        EmphasisShape::Triangle => size * 0.155,
        EmphasisShape::Sesame => size * 0.145,
        EmphasisShape::Char(_) => size * 0.5,
    };
    let stroke_w = (size * 0.045).max(0.35);
    let vertical = out.canvas().mode != WritingMode::HorizontalTb;

    let mut cx = x;
    let mut buf = [0u8; 4];
    for c in text.chars() {
        let s = c.encode_utf8(&mut buf);
        let cw = fonts.measure(s, font) * size * tz_scale;
        if receives_emphasis_mark(c) && cw > 0.01 {
            let mid_x = cx + cw * 0.5;
            let filled = emphasis.fill == EmphasisFill::Filled;
            // A mark stands upright on the paper.
            let at = |right: f64, up: f64| {
                Point::from(if vertical {
                    (mid_x - up, mark_y + right)
                } else {
                    (mid_x + right, mark_y + up)
                })
            };
            let circle = |radius| Segment::circle(&at, (0.0, 0.0), radius);
            match emphasis.shape {
                EmphasisShape::Dot | EmphasisShape::Circle => {
                    draw_mark(out, circle(radius), filled, stroke_w, color);
                }
                EmphasisShape::DoubleCircle => {
                    draw_mark(out, circle(radius), false, stroke_w * 0.85, color);
                    draw_mark(out, circle(radius * 0.52), filled, stroke_w * 0.75, color);
                }
                EmphasisShape::Triangle => {
                    draw_mark(out, triangle(&at, radius), filled, stroke_w, color);
                }
                EmphasisShape::Sesame => {
                    draw_mark(out, sesame(&at, radius), filled, stroke_w, color);
                }
                EmphasisShape::Char(mark_ch) => {
                    let mut mbuf = [0u8; 4];
                    let ms = mark_ch.encode_utf8(&mut mbuf);
                    let mark_size = size * 0.5;
                    let mw = fonts.measure(ms, font) * mark_size;
                    let draw_y = match emphasis.position {
                        EmphasisPosition::Over => baseline + size * 0.92,
                        EmphasisPosition::Under => baseline - size * 0.52,
                    };
                    let start = (mid_x - mw * 0.5, draw_y);
                    let dir = Direction::Ltr;
                    let mark =
                        fonts.text_object(ms, font, mark_size, color, start, dir, 1.0, false);
                    if let Some(mut mark) = mark {
                        if vertical {
                            mark = fonts.turned(mark, 1.0, false);
                        }
                        fonts.draw(out, mark);
                    }
                }
            }
        }
        cx += cw;
    }
}

fn draw_mark(
    out: &mut DisplayList,
    segments: Vec<Segment>,
    filled: bool,
    stroke_w: f64,
    color: Rgb,
) {
    let (pen, paint) = if filled {
        (Pen::fill(color), PaintOp::Fill)
    } else {
        (Pen::stroke(color, stroke_w), PaintOp::CloseStroke)
    };
    out.push(DrawOp::Symbol(Symbol {
        actual: None,
        paths: vec![Path {
            pen,
            shape: Shape::Segments(segments),
            paint,
        }],
        glyph: None,
    }));
}

fn triangle(at: &dyn Fn(f64, f64) -> Point, rad: f64) -> Vec<Segment> {
    let half_w = rad * 0.95;
    vec![
        Segment::Move(at(0.0, rad * 0.95)),
        Segment::Line(at(-half_w, -rad * 0.70)),
        Segment::Line(at(half_w, -rad * 0.70)),
        Segment::Close,
    ]
}

fn sesame(at: &dyn Fn(f64, f64) -> Point, rad: f64) -> Vec<Segment> {
    let dx = rad * 0.55;
    let dy = rad * 1.10;
    vec![
        Segment::Move(at(dx * 0.6, dy)),
        Segment::Curve(
            at(-dx * 0.3, dy * 0.3),
            at(-dx, -dy * 0.5),
            at(-dx * 0.45, -dy),
        ),
        Segment::Curve(
            at(dx * 0.45, -dy * 0.7),
            at(dx * 0.95, dy * 0.2),
            at(dx * 0.6, dy),
        ),
        Segment::Close,
    ]
}

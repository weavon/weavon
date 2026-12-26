//! The laid-out boxes, their drawing primitives, and the SVG writer.
//!
//! Layout works in em. The writer gives the SVG user unit the size of
//! 1/1000 em, so each coordinate is a whole number.

use super::metrics::MathFont;
use crate::render::Unsupported;
use weavon_ast::slicing::SliceExt as _;

/// One drawing segment of a [`MathItem::Path`], in em units (Y grows downward).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum MathPathSeg {
    /// Starts a new subpath at `(x, y)`.
    MoveTo(f64, f64),
    /// Draws a straight line to `(x, y)`.
    LineTo(f64, f64),
    /// Draws a quadratic Bézier curve with control point `(x1, y1)` to `(x, y)`.
    QuadTo(f64, f64, f64, f64),
    /// Draws a cubic Bézier curve with control points `(x1, y1)` and `(x2, y2)` to `(x, y)`.
    CubicTo(f64, f64, f64, f64, f64, f64),
    /// Closes the current subpath.
    Close,
}

/// One positioned primitive in a laid-out [`DisplayList`].
///
/// Coordinates are in em units relative to the formula origin `(0, 0)` on the
/// main baseline, with X growing rightward and Y growing downward.
#[derive(Clone, Debug, PartialEq)]
pub enum MathItem {
    /// A positioned glyph run whose left edge is `x` and baseline is `y`.
    Glyph {
        /// Horizontal left origin of the glyph run, in em units.
        x: f64,
        /// Vertical baseline position, in em units (Y grows downward).
        y: f64,
        /// Font size in em units (`1.0` for base text/display size).
        size: f64,
        /// Vertical stretch factor (`1.0` normally; `> 1.0` for stretched glyph delimiters).
        stretch_y: f64,
        /// Math font style.
        font: MathFont,
        /// Unicode text of the glyph run.
        text: String,
    },
    /// A filled axis-aligned rectangle (fraction bar, overline, vertical bar).
    Rule {
        /// Left edge X coordinate, in em units.
        x: f64,
        /// Top edge Y coordinate, in em units (Y grows downward).
        y: f64,
        /// Rule width, in em units.
        width: f64,
        /// Rule height, in em units.
        height: f64,
    },
    /// A vector path (radicals, extensible fences, wide accents, boxes, dots/rings).
    ///
    /// When `stroke_width` is `Some(w)`, the path is stroked with width `w` in em
    /// units; when `None`, the path is filled (for example accent dots).
    Path {
        /// Horizontal translation offset, in em units.
        x: f64,
        /// Vertical translation offset, in em units.
        y: f64,
        /// Horizontal scale factor (`1.0` when unscaled).
        scale_x: f64,
        /// Vertical scale factor (`1.0` when unscaled).
        scale_y: f64,
        /// Path segments in em units.
        segs: Vec<MathPathSeg>,
        /// Optional stroke width in em units (`None` indicates a filled path).
        stroke_width: Option<f64>,
    },
}

/// A flat, positioned math display list in em units with baseline at `y = 0`.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct DisplayList {
    /// Total advance width of the formula, in em units.
    pub width: f64,
    /// Extent above the baseline (`y < 0`), in em units.
    pub ascent: f64,
    /// Extent below the baseline (`y > 0`), in em units.
    pub descent: f64,
    /// Positioned glyphs, rules, and vector paths.
    pub items: Vec<MathItem>,
}

/// Converts a circle into four closed cubic Bézier segments.
fn circle_path(cx: f64, cy: f64, r: f64) -> Vec<MathPathSeg> {
    let r = r.max(0.0);
    let k = 0.552_284_749_830_793_6 * r;
    vec![
        MathPathSeg::MoveTo(cx + r, cy),
        MathPathSeg::CubicTo(cx + r, cy + k, cx + k, cy + r, cx, cy + r),
        MathPathSeg::CubicTo(cx - k, cy + r, cx - r, cy + k, cx - r, cy),
        MathPathSeg::CubicTo(cx - r, cy - k, cx - k, cy - r, cx, cy - r),
        MathPathSeg::CubicTo(cx + k, cy - r, cx + r, cy - k, cx + r, cy),
        MathPathSeg::Close,
    ]
}

/// Converts a laid-out [`LayoutBox`] into a public [`DisplayList`].
pub(super) fn to_display_list(formula: &LayoutBox) -> DisplayList {
    let finite = |v: f64| if v.is_finite() { v.max(0.0) } else { 0.0 };
    let mut items = Vec::with_capacity(formula.elems.len());
    for elem in &formula.elems {
        match elem {
            Elem::Text {
                x,
                y,
                width,
                size,
                stretch,
                math_font,
                text,
                ..
            } => items.push(MathItem::Glyph {
                x: *x - *width / 2.0,
                y: *y,
                size: *size,
                stretch_y: *stretch,
                font: *math_font,
                text: text.clone(),
            }),
            Elem::Line {
                x1,
                y1,
                x2,
                y2,
                stroke,
            } => {
                if (y1 - y2).abs() <= 1e-9 {
                    items.push(MathItem::Rule {
                        x: x1.min(*x2),
                        y: *y1 - *stroke / 2.0,
                        width: (x2 - x1).abs(),
                        height: *stroke,
                    });
                } else if (x1 - x2).abs() <= 1e-9 {
                    items.push(MathItem::Rule {
                        x: *x1 - *stroke / 2.0,
                        y: y1.min(*y2),
                        width: *stroke,
                        height: (y2 - y1).abs(),
                    });
                } else {
                    items.push(MathItem::Path {
                        x: 0.0,
                        y: 0.0,
                        scale_x: 1.0,
                        scale_y: 1.0,
                        segs: vec![MathPathSeg::MoveTo(*x1, *y1), MathPathSeg::LineTo(*x2, *y2)],
                        stroke_width: Some(*stroke),
                    });
                }
            }
            Elem::Path { segs, stroke } => {
                let converted = segs
                    .iter()
                    .map(|seg| match *seg {
                        Seg::Move(x, y) => MathPathSeg::MoveTo(x, y),
                        Seg::Line(x, y) => MathPathSeg::LineTo(x, y),
                        Seg::Quad(x1, y1, x, y) => MathPathSeg::QuadTo(x1, y1, x, y),
                        Seg::Cubic(x1, y1, x2, y2, x, y) => {
                            MathPathSeg::CubicTo(x1, y1, x2, y2, x, y)
                        }
                    })
                    .collect();
                items.push(MathItem::Path {
                    x: 0.0,
                    y: 0.0,
                    scale_x: 1.0,
                    scale_y: 1.0,
                    segs: converted,
                    stroke_width: Some(*stroke),
                });
            }
            Elem::Rect {
                x,
                y,
                width,
                height,
                stroke,
            } => {
                let w = width.max(0.0);
                let h = height.max(0.0);
                items.push(MathItem::Path {
                    x: 0.0,
                    y: 0.0,
                    scale_x: 1.0,
                    scale_y: 1.0,
                    segs: vec![
                        MathPathSeg::MoveTo(*x, *y),
                        MathPathSeg::LineTo(*x + w, *y),
                        MathPathSeg::LineTo(*x + w, *y + h),
                        MathPathSeg::LineTo(*x, *y + h),
                        MathPathSeg::Close,
                    ],
                    stroke_width: Some(*stroke),
                });
            }
            Elem::Dot { cx, cy, r } => items.push(MathItem::Path {
                x: 0.0,
                y: 0.0,
                scale_x: 1.0,
                scale_y: 1.0,
                segs: circle_path(*cx, *cy, *r),
                stroke_width: None,
            }),
            Elem::Ring { cx, cy, r, stroke } => items.push(MathItem::Path {
                x: 0.0,
                y: 0.0,
                scale_x: 1.0,
                scale_y: 1.0,
                segs: circle_path(*cx, *cy, *r),
                stroke_width: Some(*stroke),
            }),
        }
    }
    DisplayList {
        width: finite(formula.width),
        ascent: finite(formula.ascent),
        descent: finite(formula.descent),
        items,
    }
}

/// The font family of a glyph run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum Family {
    /// The math font stack of the root element.
    #[default]
    Serif,
    Sans,
    Mono,
}

/// The font of a glyph run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Font {
    pub(super) italic: bool,
    pub(super) bold: bool,
    pub(super) family: Family,
}

/// One segment of a stroked path.
#[derive(Clone, Copy, Debug)]
pub(super) enum Seg {
    Move(f64, f64),
    Line(f64, f64),
    Cubic(f64, f64, f64, f64, f64, f64),
    Quad(f64, f64, f64, f64),
}

impl Seg {
    fn map(&mut self, f: impl Fn(f64, f64) -> (f64, f64)) {
        let pair = |x: &mut f64, y: &mut f64| (*x, *y) = f(*x, *y);
        match self {
            Seg::Move(x, y) | Seg::Line(x, y) => pair(x, y),
            Seg::Quad(x1, y1, x, y) => {
                pair(x1, y1);
                pair(x, y);
            }
            Seg::Cubic(x1, y1, x2, y2, x, y) => {
                pair(x1, y1);
                pair(x2, y2);
                pair(x, y);
            }
        }
    }
}

/// One SVG primitive. `y` grows downward and the baseline of the box is
/// `y = 0`.
#[derive(Clone, Debug)]
pub(super) enum Elem {
    /// A glyph run centred on `x`, with its baseline on `y`. `stretch`
    /// scales the run vertically about the baseline.
    Text {
        x: f64,
        y: f64,
        width: f64,
        size: f64,
        stretch: f64,
        font: Font,
        math_font: MathFont,
        text: String,
    },
    Line {
        x1: f64,
        y1: f64,
        x2: f64,
        y2: f64,
        stroke: f64,
    },
    Path {
        segs: Vec<Seg>,
        stroke: f64,
    },
    Rect {
        x: f64,
        y: f64,
        width: f64,
        height: f64,
        stroke: f64,
    },
    /// A filled circle.
    Dot {
        cx: f64,
        cy: f64,
        r: f64,
    },
    /// A stroked circle.
    Ring {
        cx: f64,
        cy: f64,
        r: f64,
        stroke: f64,
    },
}

impl Elem {
    pub(super) fn shift(&mut self, dx: f64, dy: f64) {
        match self {
            Elem::Text { x, y, .. }
            | Elem::Rect { x, y, .. }
            | Elem::Dot { cx: x, cy: y, .. }
            | Elem::Ring { cx: x, cy: y, .. } => {
                *x += dx;
                *y += dy;
            }
            Elem::Line { x1, y1, x2, y2, .. } => {
                *x1 += dx;
                *y1 += dy;
                *x2 += dx;
                *y2 += dy;
            }
            Elem::Path { segs, .. } => {
                for seg in segs {
                    seg.map(|x, y| (x + dx, y + dy));
                }
            }
        }
    }

    /// Mirrors the primitive about the baseline. A shape uses it to turn an
    /// over mark into an under mark. A glyph run keeps its position.
    fn flip(&mut self) {
        match self {
            Elem::Text { .. } => {}
            Elem::Rect { y, height, .. } => *y = -*y - *height,
            Elem::Dot { cy, .. } | Elem::Ring { cy, .. } => *cy = -*cy,
            Elem::Line { y1, y2, .. } => {
                *y1 = -*y1;
                *y2 = -*y2;
            }
            Elem::Path { segs, .. } => {
                for seg in segs {
                    seg.map(|x, y| (x, -y));
                }
            }
        }
    }
}

/// A laid-out expression: an advance width, the extent above the baseline,
/// the extent below it, and the primitives.
#[derive(Clone, Debug, Default)]
pub(super) struct LayoutBox {
    pub(super) width: f64,
    pub(super) ascent: f64,
    pub(super) descent: f64,
    pub(super) elems: Vec<Elem>,
}

impl LayoutBox {
    /// An empty box with an advance width.
    pub(super) fn space(width: f64) -> Self {
        LayoutBox {
            width,
            ..LayoutBox::default()
        }
    }

    /// Moves the primitives of `other` into this box at the offset. The
    /// caller sets the dimensions.
    pub(super) fn put(&mut self, mut other: LayoutBox, dx: f64, dy: f64) {
        for elem in &mut other.elems {
            elem.shift(dx, dy);
        }
        self.elems.append(&mut other.elems);
    }

    /// Mirrors the box about the baseline.
    pub(super) fn flip(mut self) -> Self {
        for elem in &mut self.elems {
            elem.flip();
        }
        std::mem::swap(&mut self.ascent, &mut self.descent);
        self
    }
}

/// The padding around the formula, in em.
const PAD: f64 = 0.05;
/// The largest SVG text that the writer gives.
pub(super) const MAX_BYTES: usize = 512 * 1024;
const FONTS: &str =
    "'STIX Two Math','Cambria Math','Latin Modern Math',Georgia,'Times New Roman',serif";

/// Converts em to whole user units. A value that is not finite becomes 0.
fn unit(em: f64) -> i64 {
    if em.is_finite() {
        // The clamp keeps the cast exact.
        (em * 1000.0).round().clamp(-1e12, 1e12) as i64
    } else {
        0
    }
}

/// Writes user units as em with at most 3 decimals and no `-0`.
fn em_text(units: i64) -> String {
    let abs = units.unsigned_abs();
    let (whole, frac) = (abs / 1000, abs % 1000);
    let mut text = if units < 0 {
        "-".to_string()
    } else {
        String::new()
    };
    text.push_str(&whole.to_string());
    if frac != 0 {
        let digits = format!("{frac:03}");
        text.push('.');
        text.push_str(digits.trim_end_matches('0'));
    }
    text
}

/// Appends `text` with each XML special character as a reference. A
/// character that XML 1.0 forbids becomes U+FFFD. In an attribute, white
/// space other than the space is a reference, so it keeps its value.
pub(super) fn escape(text: &str, attribute: bool, out: &mut String) {
    let mut start = 0;
    for (end, c) in text.char_indices() {
        let reference = match c {
            '&' => "&amp;",
            '<' => "&lt;",
            '>' => "&gt;",
            '"' => "&quot;",
            '\'' => "&#39;",
            '\t' if attribute => "&#9;",
            '\n' if attribute => "&#10;",
            '\r' if attribute => "&#13;",
            '\t' | '\n' | '\r' => continue,
            '\0'..='\u{1f}' | '\u{fffe}' | '\u{ffff}' => "\u{fffd}",
            _ => continue,
        };
        out.push_str(text.at(start..end));
        out.push_str(reference);
        start = end + c.len_utf8();
    }
    out.push_str(text.at(start..));
}

struct Writer {
    out: String,
    dx: f64,
    dy: f64,
}

impl Writer {
    fn num(&mut self, em: f64) {
        self.out.push_str(&unit(em).to_string());
    }

    fn attr(&mut self, name: &str, em: f64) {
        self.out.push(' ');
        self.out.push_str(name);
        self.out.push_str("=\"");
        self.num(em);
        self.out.push('"');
    }

    fn point(&mut self, x: f64, y: f64) {
        self.num(x + self.dx);
        self.out.push(' ');
        self.num(y + self.dy);
    }

    fn elem(&mut self, elem: &Elem) {
        let (dx, dy) = (self.dx, self.dy);
        match elem {
            Elem::Text {
                x,
                y,
                size,
                stretch,
                font,
                text,
                ..
            } => {
                self.out.push_str("<text");
                if (stretch - 1.0).abs() > 1e-6 {
                    self.out.push_str(" transform=\"translate(");
                    self.point(*x, *y);
                    self.out.push_str(") scale(1 ");
                    let k = unit(*stretch);
                    self.out.push_str(&em_text(k.max(1)));
                    self.out.push_str(")\"");
                } else {
                    self.attr("x", x + dx);
                    self.attr("y", y + dy);
                }
                if unit(*size) != 1000 {
                    self.attr("font-size", *size);
                }
                if font.italic {
                    self.out.push_str(" font-style=\"italic\"");
                }
                if font.bold {
                    self.out.push_str(" font-weight=\"bold\"");
                }
                match font.family {
                    Family::Serif => {}
                    Family::Sans => self.out.push_str(" font-family=\"sans-serif\""),
                    Family::Mono => self.out.push_str(" font-family=\"monospace\""),
                }
                if super::layout::first_strong_is_rtl(text) {
                    self.out.push_str(" direction=\"rtl\"");
                }
                self.out.push('>');
                for c in text.chars() {
                    // A space keeps its width: SVG collapses plain spaces.
                    match c {
                        ' ' | '\t' | '\n' | '\r' => self.out.push('\u{a0}'),
                        c => escape(c.encode_utf8(&mut [0; 4]), false, &mut self.out),
                    }
                }
                self.out.push_str("</text>");
            }
            Elem::Line {
                x1,
                y1,
                x2,
                y2,
                stroke,
            } => {
                self.out.push_str("<line");
                self.attr("x1", x1 + dx);
                self.attr("y1", y1 + dy);
                self.attr("x2", x2 + dx);
                self.attr("y2", y2 + dy);
                self.attr("stroke-width", *stroke);
                self.out.push_str("/>");
            }
            Elem::Path { segs, stroke } => {
                self.out.push_str("<path d=\"");
                for seg in segs {
                    match *seg {
                        Seg::Move(x, y) => {
                            self.out.push('M');
                            self.point(x, y);
                        }
                        Seg::Line(x, y) => {
                            self.out.push('L');
                            self.point(x, y);
                        }
                        Seg::Quad(x1, y1, x, y) => {
                            self.out.push('Q');
                            self.point(x1, y1);
                            self.out.push(' ');
                            self.point(x, y);
                        }
                        Seg::Cubic(x1, y1, x2, y2, x, y) => {
                            self.out.push('C');
                            self.point(x1, y1);
                            self.out.push(' ');
                            self.point(x2, y2);
                            self.out.push(' ');
                            self.point(x, y);
                        }
                    }
                }
                self.out.push_str("\" fill=\"none\"");
                self.attr("stroke-width", *stroke);
                self.out.push_str("/>");
            }
            Elem::Rect {
                x,
                y,
                width,
                height,
                stroke,
            } => {
                self.out.push_str("<rect");
                self.attr("x", x + dx);
                self.attr("y", y + dy);
                self.attr("width", width.max(0.0));
                self.attr("height", height.max(0.0));
                self.out.push_str(" fill=\"none\"");
                self.attr("stroke-width", *stroke);
                self.out.push_str("/>");
            }
            Elem::Dot { cx, cy, r } => {
                self.out.push_str("<circle");
                self.attr("cx", cx + dx);
                self.attr("cy", cy + dy);
                self.attr("r", r.max(0.0));
                self.out.push_str("/>");
            }
            Elem::Ring { cx, cy, r, stroke } => {
                self.out.push_str("<circle");
                self.attr("cx", cx + dx);
                self.attr("cy", cy + dy);
                self.attr("r", r.max(0.0));
                self.out.push_str(" fill=\"none\"");
                self.attr("stroke-width", *stroke);
                self.out.push_str("/>");
            }
        }
    }
}

/// Writes the root `<svg>` element for a laid-out formula. The TeX source
/// goes into the element two times, so a source longer than half of
/// [`MAX_BYTES`] fails before any escaping.
pub(super) fn write(formula: &LayoutBox, display: bool, tex: &str) -> Result<String, Unsupported> {
    if tex.len() > MAX_BYTES / 2 {
        return Err(Unsupported);
    }
    let finite = |v: f64| if v.is_finite() { v.max(0.0) } else { 0.0 };
    let ascent = finite(formula.ascent);
    let descent = finite(formula.descent);
    let width = unit(finite(formula.width) + 2.0 * PAD);
    let height = unit(ascent + descent + 2.0 * PAD);
    let align = -unit(descent + PAD);
    let mut w = Writer {
        out: String::with_capacity(256 + 64 * formula.elems.len()),
        dx: PAD,
        dy: ascent + PAD,
    };
    w.out
        .push_str("<svg xmlns=\"http://www.w3.org/2000/svg\" class=\"math ");
    w.out.push_str(if display { "display" } else { "inline" });
    w.out.push_str("\" role=\"img\" aria-label=\"");
    escape(tex, true, &mut w.out);
    if w.out.len() > MAX_BYTES {
        return Err(Unsupported);
    }
    w.out.push_str("\" width=\"");
    w.out.push_str(&em_text(width));
    w.out.push_str("em\" height=\"");
    w.out.push_str(&em_text(height));
    w.out.push_str("em\" viewBox=\"0 0 ");
    w.out.push_str(&width.to_string());
    w.out.push(' ');
    w.out.push_str(&height.to_string());
    w.out.push_str("\" style=\"vertical-align:");
    w.out.push_str(&em_text(align));
    w.out.push_str(
        "em;overflow:visible\" fill=\"currentColor\" stroke=\"currentColor\" \
         stroke-width=\"0\" stroke-linejoin=\"round\"><title>",
    );
    escape(tex, false, &mut w.out);
    if w.out.len() > MAX_BYTES {
        return Err(Unsupported);
    }
    // The font attributes go on a group: on the root element, a font size
    // would also change the size of the em in its own `width` and `height`.
    w.out.push_str("</title><g font-family=\"");
    w.out.push_str(FONTS);
    w.out
        .push_str("\" font-size=\"1000\" text-anchor=\"middle\">");
    for elem in &formula.elems {
        w.elem(elem);
        if w.out.len() > MAX_BYTES {
            return Err(Unsupported);
        }
    }
    w.out.push_str("</g></svg>");
    if w.out.len() > MAX_BYTES {
        return Err(Unsupported);
    }
    Ok(w.out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn em_text_is_compact() {
        assert_eq!(em_text(0), "0");
        assert_eq!(em_text(1000), "1");
        assert_eq!(em_text(1250), "1.25");
        assert_eq!(em_text(-5), "-0.005");
        assert_eq!(em_text(-1000), "-1");
        assert_eq!(unit(-0.0001), 0);
        assert_eq!(unit(f64::NAN), 0);
        assert_eq!(unit(f64::INFINITY), 0);
    }

    #[test]
    fn escape_removes_markup_and_illegal_characters() {
        let mut out = String::new();
        escape("<a href=\"x\">&'\u{1}\n", true, &mut out);
        assert_eq!(out, "&lt;a href=&quot;x&quot;&gt;&amp;&#39;\u{fffd}&#10;");
    }

    #[test]
    fn long_sources_fail_before_the_output_grows_past_the_limit() {
        let formula = LayoutBox::default();
        assert!(write(&formula, false, "<&x").is_ok());
        let too_long = "<".repeat(MAX_BYTES / 2 + 1);
        assert!(write(&formula, false, &too_long).is_err());
        // Each `<` becomes `&lt;`, so this source passes the length check
        // but fails after the first escape.
        let expands = "<".repeat(MAX_BYTES / 2);
        assert!(write(&formula, true, &expands).is_err());
        let ampersands = "&".repeat(MAX_BYTES / 8 + 1);
        assert!(write(&formula, true, &ampersands).is_err());
    }
}

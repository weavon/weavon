//! `weavon_math::layout_tex_with_tags` lays out each formula with the glyph
//! metrics of the embedded fonts. A formula that does not lay out falls back to
//! a plain text form: symbol commands become characters, `\frac{a}{b}` becomes
//! `a/b`, and style commands keep only their argument.

use std::borrow::Cow;
use weavon_ast::MathType;
use weavon_ast::slicing::SliceExt as _;

use weavon_font::{Direction, reorder_bidi};
use weavon_math::layout::{GlyphMetrics, MathFont, MathItem, MathMetrics, MathPathSeg};

use super::display::{Cap, DisplayList, DrawOp, Join, PaintOp, Path, Pen, Segment, Shape, Symbol};
use super::font::{Font, Fonts, Rgb};
use crate::layout::has_rtl;

mod glyphs;
mod open_type;
mod plain_text;
mod symbols;
mod tree;

use open_type::{Engine, Ink, Item};
pub(crate) use plain_text::tex_to_text;

#[cfg(test)]
std::thread_local! {
    pub(super) static OT_BIDI_INSPECTIONS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// A formula that is ready to draw. The lengths are in em.
#[derive(Debug)]
pub(crate) struct MathList {
    pub(crate) width: f64,
    pub(crate) ascent: f64,
    pub(crate) descent: f64,
    /// The text of each `\tag`. The items do not show the tags.
    pub(crate) tags: Vec<String>,
    items: Items,
}

#[derive(Debug)]
enum Items {
    Body(Vec<MathItem>),
    OpenType(Vec<Item>),
}

/// Lays out TeX math, normalizing `\mathbf` so
/// bold identifiers render in upright bold roman (`Font::BOLD`) rather than
/// bold-italic while preserving `\mathbfit`, `\boldsymbol`, and `\bm`.
pub(crate) fn layout_tex(
    tex: &str,
    display: bool,
    max_depth: usize,
    fonts: &Fonts,
) -> Result<MathList, weavon_math::MathError> {
    let normalized = normalize_mathbf(tex);
    let metrics = FaceMetrics(fonts);
    let (list, tags) =
        weavon_math::layout_tex_with_tags(&normalized, display, max_depth, &metrics)?;
    let mut list = MathList {
        width: list.width,
        ascent: list.ascent,
        descent: list.descent,
        tags,
        items: Items::Body(list.items),
    };
    if let Some(engine) = Engine::new(fonts) {
        let kind = if display {
            MathType::DisplayMath
        } else {
            MathType::InlineMath
        };
        let mathml = weavon_math::to_mathml(kind, &normalized, max_depth)?;
        let formula = tree::parse(&mathml).and_then(|tree| engine.formula(&tree, display));
        if let Some(formula) = formula {
            list = MathList {
                width: formula.width,
                ascent: formula.ascent,
                descent: formula.descent,
                items: Items::OpenType(formula.items),
                ..list
            };
        }
    }
    Ok(list)
}

fn normalize_mathbf(tex: &str) -> Cow<'_, str> {
    if !tex.contains(r"\mathbf") {
        return Cow::Borrowed(tex);
    }
    let bytes = tex.as_bytes();
    let mut out = String::with_capacity(tex.len());
    let mut i = 0usize;
    let mut changed = false;
    while i < bytes.len() {
        if bytes[i] == b'\\'
            && bytes.get(i + 1..i + 7) == Some(b"mathbf")
            && !bytes.get(i + 7).is_some_and(u8::is_ascii_alphabetic)
        {
            let mut j = i + 7;
            while bytes.get(j).is_some_and(u8::is_ascii_whitespace) {
                j += 1;
            }
            if bytes.get(j) == Some(&b'{') {
                let (inner, after_len) = balanced_braces(tex.at(j..));
                if !inner.is_empty()
                    && inner
                        .chars()
                        .all(|c| c.is_ascii_alphanumeric() || c.is_ascii_whitespace())
                {
                    out.push_str(r"\textbf{");
                    out.push_str(inner);
                    out.push('}');
                    i = j + after_len;
                    changed = true;
                    continue;
                }
            } else if let Some(&ch) = bytes.get(j)
                && ch.is_ascii_alphanumeric()
            {
                out.push_str(r"\textbf{");
                out.push(char::from(ch));
                out.push('}');
                i = j + 1;
                changed = true;
                continue;
            }
        }
        let ch = tex.at(i..).chars().next().unwrap_or(' ');
        out.push(ch);
        i += ch.len_utf8();
    }
    if changed {
        Cow::Owned(out)
    } else {
        Cow::Borrowed(tex)
    }
}

fn balanced_braces(s: &str) -> (&str, usize) {
    let mut depth = 0usize;
    let mut escaped = false;
    for (idx, c) in s.char_indices() {
        match c {
            _ if escaped => escaped = false,
            '\\' => escaped = true,
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return (s.get(1..idx).unwrap_or(""), idx + 1);
                }
            }
            _ => {}
        }
    }
    (s.get(1..).unwrap_or(""), s.len())
}

/// The glyph metrics of the embedded fonts for the math layout.
pub(crate) struct FaceMetrics<'a>(pub(crate) &'a Fonts);

impl MathMetrics for FaceMetrics<'_> {
    fn measure(&self, font: MathFont, text: &str, size_em: f64) -> GlyphMetrics {
        let style = font_for(font);
        if let Some((w, a, d)) = single_vector_symbol_metrics(self.0, text, style) {
            return GlyphMetrics {
                width: w * size_em,
                ascent: a * size_em,
                descent: d * size_em,
            };
        }
        let (text, _) = plain_math(self.0, text, style);
        if has_rtl(&text) {
            let (mut width, mut ascent, mut descent) = (0.0_f64, 0.0_f64, 0.0_f64);
            for run in reorder_bidi(&text, None) {
                let sub = text.at(run.range);
                let part = self.0.extent_with_dir(sub, style, run.direction);
                width += part.width;
                ascent = ascent.max(part.ascent);
                descent = descent.max(part.descent);
            }
            return GlyphMetrics {
                width: width * size_em,
                ascent: ascent * size_em,
                descent: descent * size_em,
            };
        }
        let extent = self.0.extent(&text, style);
        GlyphMetrics {
            width: extent.width * size_em,
            ascent: extent.ascent * size_em,
            descent: extent.descent * size_em,
        }
    }
}

/// Returns the text style of a math font.
fn font_for(font: MathFont) -> Font {
    match font {
        MathFont::Italic => Font::OBLIQUE,
        MathFont::Bold => Font::BOLD,
        MathFont::BoldItalic => Font::BOLD_OBLIQUE,
        MathFont::Mono => Font::MONO,
        MathFont::Roman
        | MathFont::Sans
        | MathFont::Script
        | MathFont::Fraktur
        | MathFont::DoubleStruck => Font::REGULAR,
    }
}

/// Replaces each mathematical alphanumeric or operator character that no font
/// has with a visually matching fallback that the font chain covers, for
/// example `\u{211D}` with `R` and `\u{22C5}` (`\cdot`) with `\u{00B7}` (`·`).
fn plain_math<'t>(
    fonts: &Fonts,
    text: &'t str,
    font: Font,
) -> (Cow<'t, str>, Option<(char, char)>) {
    if text.chars().all(|c| c.is_ascii() || fonts.covers(c, font)) {
        return (Cow::Borrowed(text), None);
    }
    let mut out = String::with_capacity(text.len());
    let mut alphabet = None;
    for c in text.chars() {
        if fonts.covers(c, font) {
            out.push(c);
        } else if let Some(letter) = plain_letter(c).filter(|&l| fonts.covers(l, font)) {
            out.push(letter);
            alphabet.get_or_insert((c, letter));
        } else if let Some(fallback) =
            symbol_fallback(c).filter(|s| s.chars().all(|f| fonts.covers(f, font)))
        {
            out.push_str(fallback);
        } else {
            out.push(c);
        }
    }
    (Cow::Owned(out), alphabet)
}

/// Returns a visually faithful fallback string for a math symbol that the
/// bundled core fonts lack, used only when the active font chain does not
/// cover the original code point.
fn symbol_fallback(c: char) -> Option<&'static str> {
    Some(match c {
        // Centered dot operators (`\cdot`, `\centerdot`).
        '\u{22C5}' | '\u{2B1D}' => "\u{00B7}",
        // Midline ellipsis (`\cdots`, `\dotsb`, `\dotsi`, `\dotsm`).
        '\u{22EF}' => "\u{00B7}\u{00B7}\u{00B7}",
        // Tilde operator (`\sim`).
        '\u{223C}' => "~",
        // Divides (`\mid`).
        '\u{2223}' => "|",
        // Parallel (`\parallel`).
        '\u{2225}' => "\u{2016}",
        // Set minus (`\setminus`).
        '\u{2216}' => "\\",
        // Asterisk and star operators (`\ast`, `\star`).
        '\u{2217}' | '\u{22C6}' => "*",
        // Ring operator (`\circ`).
        '\u{2218}' => "\u{25E6}",
        // Triple and quadruple primes (`'''`, `''''`).
        '\u{2034}' => "\u{2032}\u{2032}\u{2032}",
        '\u{2057}' => "\u{2032}\u{2032}\u{2032}\u{2032}",
        // Medium mathematical space (`\medspace`).
        '\u{205F}' => "\u{2005}",
        // Black medium square (`\blacksquare`).
        '\u{25FC}' => "\u{25A0}",
        // Vertical / diagonal / double-stroke / misc symbol text fallbacks.
        '\u{2261}' => "\u{2261}",
        '\u{2248}' => "\u{2248}",
        _ => return None,
    })
}

fn single_vector_symbol_metrics(fonts: &Fonts, text: &str, style: Font) -> Option<(f64, f64, f64)> {
    let mut chars = text.chars();
    let c = chars.next()?;
    if chars.next().is_some() || fonts.covers(c, style) {
        return None;
    }
    vector_symbol_metrics(c)
}

fn vector_symbol_metrics(c: char) -> Option<(f64, f64, f64)> {
    Some(match c {
        '\u{2208}' | '\u{2209}' | '\u{220B}' => (0.62, 0.64, 0.04),
        '\u{2207}' => (0.70, 0.68, 0.02),
        '\u{2205}' => (0.68, 0.68, 0.02),
        '\u{2200}' | '\u{2203}' | '\u{2204}' => (0.66, 0.68, 0.02),
        '\u{222A}' | '\u{2227}' | '\u{2228}' => (0.64, 0.60, 0.02),
        '\u{2282}' | '\u{2283}' | '\u{2286}' | '\u{2287}' => (0.64, 0.60, 0.04),
        '\u{2295}' | '\u{2296}' | '\u{2297}' | '\u{2299}' => (0.72, 0.62, 0.04),
        '\u{22A5}' | '\u{27C2}' | '\u{22A4}' | '\u{22A2}' | '\u{22A3}' | '\u{22A8}' => {
            (0.68, 0.66, 0.02)
        }
        '\u{2220}' => (0.68, 0.62, 0.02),
        '\u{221D}' => (0.74, 0.56, 0.02),
        '\u{2245}' | '\u{2243}' => (0.68, 0.62, 0.02),
        '\u{21D2}' | '\u{21D0}' | '\u{21D4}' | '\u{21A6}' => (0.86, 0.58, 0.02),
        '\u{27E8}' | '\u{2329}' | '\u{27E9}' | '\u{232A}' => (0.38, 0.72, 0.14),
        '\u{2308}' | '\u{2309}' | '\u{230A}' | '\u{230B}' => (0.42, 0.72, 0.14),
        '\u{2234}' | '\u{2235}' => (0.62, 0.56, 0.02),
        '\u{22EE}' | '\u{22F1}' => (0.44, 0.66, 0.02),
        _ => return None,
    })
}

const OP_M: i16 = 10_001;
const OP_L: i16 = 10_002;
const OP_C: i16 = 10_003;
const OP_H: i16 = 10_004;
const OP_S: i16 = 10_005;
const OP_CIRC: i16 = 10_006;
const OP_DOT: i16 = 10_007;
const OP_CARC: i16 = 10_008;
const OP_SEG: i16 = 10_009; // Move(x0,y0) Line(x1,y1) Stroke

fn vector_symbol_ops(c: char) -> Option<&'static [i16]> {
    Some(match c {
        '\u{2208}' => &[OP_CARC, 520, 100, 60, 560, OP_SEG, 110, 310, 500, 310],
        '\u{2209}' => &[
            OP_CARC, 520, 100, 60, 560, OP_SEG, 110, 310, 500, 310, OP_SEG, 460, 640, 140, -20,
        ],
        '\u{220B}' => &[OP_CARC, 100, 520, 60, 560, OP_SEG, 120, 310, 510, 310],
        '\u{2207}' => &[OP_M, 80, 640, OP_L, 620, 640, OP_L, 350, 40, OP_H, OP_S],
        '\u{2205}' => &[OP_CIRC, 340, 340, 220, OP_SEG, 540, 640, 140, 40],
        '\u{2200}' => &[
            OP_M, 80, 640, OP_L, 330, 40, OP_L, 580, 640, OP_S, OP_SEG, 180, 360, 480, 360,
        ],
        '\u{2203}' => &[
            OP_M, 120, 640, OP_L, 540, 640, OP_L, 540, 40, OP_L, 120, 40, OP_S, OP_SEG, 160, 340,
            540, 340,
        ],
        '\u{2204}' => &[
            OP_M, 120, 640, OP_L, 540, 640, OP_L, 540, 40, OP_L, 120, 40, OP_S, OP_SEG, 160, 340,
            540, 340, OP_SEG, 480, 680, 160, 0,
        ],
        '\u{222A}' => &[
            OP_M, 100, 560, OP_L, 100, 240, OP_C, 100, 80, 200, 40, 320, 40, OP_C, 440, 40, 540,
            80, 540, 240, OP_L, 540, 560, OP_S,
        ],
        '\u{2227}' => &[OP_M, 100, 60, OP_L, 320, 560, OP_L, 540, 60, OP_S],
        '\u{2228}' => &[OP_M, 100, 560, OP_L, 320, 60, OP_L, 540, 560, OP_S],
        '\u{2282}' => &[OP_CARC, 540, 100, 80, 540],
        '\u{2283}' => &[OP_CARC, 100, 540, 80, 540],
        '\u{2286}' => &[OP_CARC, 540, 100, 140, 560, OP_SEG, 100, 20, 540, 20],
        '\u{2287}' => &[OP_CARC, 100, 540, 140, 560, OP_SEG, 100, 20, 540, 20],
        '\u{2295}' => &[
            OP_CIRC, 360, 320, 250, OP_SEG, 120, 320, 600, 320, OP_SEG, 360, 80, 360, 560,
        ],
        '\u{2296}' => &[OP_CIRC, 360, 320, 250, OP_SEG, 120, 320, 600, 320],
        '\u{2297}' => &[
            OP_CIRC, 360, 320, 250, OP_SEG, 190, 150, 530, 490, OP_SEG, 190, 490, 530, 150,
        ],
        '\u{2299}' => &[OP_CIRC, 360, 320, 250, OP_DOT, 360, 320, 55],
        '\u{22A5}' | '\u{27C2}' => &[OP_SEG, 80, 40, 600, 40, OP_SEG, 340, 40, 340, 620],
        '\u{22A4}' => &[OP_SEG, 80, 620, 600, 620, OP_SEG, 340, 40, 340, 620],
        '\u{22A2}' => &[OP_SEG, 140, 40, 140, 620, OP_SEG, 140, 330, 560, 330],
        '\u{22A3}' => &[OP_SEG, 540, 40, 540, 620, OP_SEG, 120, 330, 540, 330],
        '\u{22A8}' => &[
            OP_SEG, 120, 40, 120, 620, OP_SEG, 120, 440, 560, 440, OP_SEG, 120, 220, 560, 220,
        ],
        '\u{2220}' => &[OP_M, 560, 580, OP_L, 100, 40, OP_L, 580, 40, OP_S],
        '\u{221D}' => &[
            OP_M, 640, 480, OP_C, 500, 480, 420, 120, 240, 120, OP_C, 120, 120, 80, 220, 80, 300,
            OP_C, 80, 380, 120, 480, 240, 480, OP_C, 420, 480, 500, 120, 640, 120, OP_S,
        ],
        '\u{2245}' => &[
            OP_M, 100, 460, OP_C, 240, 640, 440, 320, 580, 500, OP_S, OP_SEG, 100, 280, 580, 280,
            OP_SEG, 100, 120, 580, 120,
        ],
        '\u{2243}' => &[
            OP_M, 100, 380, OP_C, 240, 560, 440, 240, 580, 420, OP_S, OP_SEG, 100, 160, 580, 160,
        ],
        '\u{21D2}' => &[
            OP_SEG, 80, 390, 680, 390, OP_SEG, 80, 210, 680, 210, OP_M, 560, 520, OP_L, 780, 300,
            OP_L, 560, 80, OP_S,
        ],
        '\u{21D0}' => &[
            OP_SEG, 180, 390, 780, 390, OP_SEG, 180, 210, 780, 210, OP_M, 300, 520, OP_L, 80, 300,
            OP_L, 300, 80, OP_S,
        ],
        '\u{21D4}' => &[
            OP_SEG, 180, 390, 680, 390, OP_SEG, 180, 210, 680, 210, OP_M, 300, 520, OP_L, 80, 300,
            OP_L, 300, 80, OP_S, OP_M, 560, 520, OP_L, 780, 300, OP_L, 560, 80, OP_S,
        ],
        '\u{21A6}' => &[
            OP_SEG, 100, 160, 100, 440, OP_SEG, 100, 300, 760, 300, OP_M, 600, 460, OP_L, 780, 300,
            OP_L, 600, 140, OP_S,
        ],
        '\u{27E8}' | '\u{2329}' => &[OP_M, 300, 700, OP_L, 80, 290, OP_L, 300, -120, OP_S],
        '\u{27E9}' | '\u{232A}' => &[OP_M, 80, 700, OP_L, 300, 290, OP_L, 80, -120, OP_S],
        '\u{2308}' => &[OP_M, 340, 680, OP_L, 120, 680, OP_L, 120, -100, OP_S],
        '\u{2309}' => &[OP_M, 80, 680, OP_L, 300, 680, OP_L, 300, -100, OP_S],
        '\u{230A}' => &[OP_M, 120, 680, OP_L, 120, -100, OP_L, 340, -100, OP_S],
        '\u{230B}' => &[OP_M, 300, 680, OP_L, 300, -100, OP_L, 80, -100, OP_S],
        '\u{2234}' => &[
            OP_DOT, 310, 480, 60, OP_DOT, 140, 140, 60, OP_DOT, 480, 140, 60,
        ],
        '\u{2235}' => &[
            OP_DOT, 140, 480, 60, OP_DOT, 480, 480, 60, OP_DOT, 310, 140, 60,
        ],
        '\u{22EE}' => &[
            OP_DOT, 220, 560, 55, OP_DOT, 220, 320, 55, OP_DOT, 220, 80, 55,
        ],
        '\u{22F1}' => &[
            OP_DOT, 80, 560, 55, OP_DOT, 220, 320, 55, OP_DOT, 360, 80, 55,
        ],
        _ => return None,
    })
}

fn draw_vector_symbol(
    fonts: &mut Fonts,
    out: &mut DisplayList,
    c: char,
    (ox, oy): (f64, f64),
    size: f64,
    color: Rgb,
    artifact: bool,
) -> bool {
    let Some(ops) = vector_symbol_ops(c) else {
        return false;
    };
    let mut pen = Pen {
        fill: Some(color),
        ..Pen::stroke(color, (size * 0.068).max(0.35))
    }
    .with_ends(Cap::Round, Join::Round);
    let mut paths = Vec::new();
    let mut paint = |segments: &mut Vec<Segment>, paint: PaintOp| {
        paths.push(Path {
            pen: std::mem::take(&mut pen),
            shape: Shape::Segments(std::mem::take(segments)),
            paint,
        });
    };
    let at = |u: f64, v: f64| (ox + u * size, oy + v * size).into();
    let mut segments = Vec::new();
    let mut i = 0;
    // Divide by exact 1000.0 (not `* 0.001`) so IEEE 754 single rounding
    // reproduces exact decimal literals like `0.35_f64` with zero drift.
    let u = |idx: usize| f64::from(ops.copy_at(idx)) / 1000.0;
    while i < ops.len() {
        match ops[i] {
            OP_M => {
                segments.push(Segment::Move(at(u(i + 1), u(i + 2))));
                i += 3;
            }
            OP_L => {
                segments.push(Segment::Line(at(u(i + 1), u(i + 2))));
                i += 3;
            }
            OP_C => {
                segments.push(Segment::Curve(
                    at(u(i + 1), u(i + 2)),
                    at(u(i + 3), u(i + 4)),
                    at(u(i + 5), u(i + 6)),
                ));
                i += 7;
            }
            OP_H => {
                segments.push(Segment::Close);
                i += 1;
            }
            OP_S => {
                paint(&mut segments, PaintOp::Stroke);
                i += 1;
            }
            OP_SEG => {
                segments.push(Segment::Move(at(u(i + 1), u(i + 2))));
                segments.push(Segment::Line(at(u(i + 3), u(i + 4))));
                paint(&mut segments, PaintOp::Stroke);
                i += 5;
            }
            op @ (OP_CIRC | OP_DOT) => {
                let center = (u(i + 1), u(i + 2));
                segments.extend(Segment::circle(&at, center, u(i + 3)));
                let ink = if op == OP_CIRC {
                    PaintOp::Stroke
                } else {
                    PaintOp::Fill
                };
                paint(&mut segments, ink);
                i += 4;
            }
            OP_CARC => {
                let (x_open, x_back, y_bot, y_top) = (u(i + 1), u(i + 2), u(i + 3), u(i + 4));
                let ym = 0.5 * (y_bot + y_top);
                let ry = 0.5 * (y_top - y_bot);
                let x_mid = x_back + (x_open - x_back) * 0.48;
                segments.extend([
                    Segment::Move(at(x_open, y_top)),
                    Segment::Line(at(x_mid, y_top)),
                    Segment::Curve(
                        at(x_back, y_top),
                        at(x_back, ym + ry * 0.55),
                        at(x_back, ym),
                    ),
                    Segment::Curve(
                        at(x_back, ym - ry * 0.55),
                        at(x_back, y_bot),
                        at(x_mid, y_bot),
                    ),
                    Segment::Line(at(x_open, y_bot)),
                ]);
                paint(&mut segments, PaintOp::Stroke);
                i += 5;
            }
            _ => break,
        }
    }
    let mut glyph = None;
    if !artifact {
        let width = vector_symbol_metrics(c).map_or(0.0, |(width, ..)| width * size);
        glyph = fonts.hidden_glyph(size, width, (ox, oy));
        out.push(DrawOp::BeginActual(c.to_string()));
    }
    out.push(DrawOp::Symbol(Symbol {
        actual: None,
        paths,
        glyph,
    }));
    if !artifact {
        out.push(DrawOp::End);
    }
    true
}

fn plain_letter(c: char) -> Option<char> {
    const LETTERS: &[u8; 52] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz";
    let code = u32::from(c);
    match code {
        0x1D400..=0x1D6A3 => Some(char::from(LETTERS[((code - 0x1D400) % 52) as usize])),
        0x1D7CE..=0x1D7FF => char::from_digit((code - 0x1D7CE) % 10, 10),
        _ => {
            let letter = match c {
                '\u{2102}' | '\u{212D}' => 'C',
                '\u{210B}' | '\u{210C}' | '\u{210D}' => 'H',
                '\u{2110}' | '\u{2111}' => 'I',
                '\u{2112}' => 'L',
                '\u{2115}' => 'N',
                '\u{2119}' => 'P',
                '\u{211A}' => 'Q',
                '\u{211B}' | '\u{211C}' | '\u{211D}' => 'R',
                '\u{2124}' | '\u{2128}' => 'Z',
                '\u{212C}' => 'B',
                '\u{2130}' => 'E',
                '\u{2131}' => 'F',
                '\u{2133}' => 'M',
                '\u{210A}' => 'g',
                '\u{210E}' => 'h',
                '\u{212F}' => 'e',
                '\u{2134}' => 'o',
                _ => return None,
            };
            Some(letter)
        }
    }
}

/// Draws text in the fonts of the body. Returns the first letter of a math
/// alphabet that these fonts do not have, with its plain letter.
#[expect(
    clippy::too_many_arguments,
    reason = "one text object needs each value"
)]
fn draw_text(
    fonts: &mut Fonts,
    out: &mut DisplayList,
    text: &str,
    font: MathFont,
    size: f64,
    color: Rgb,
    at: (f64, f64),
    stretch: f64,
    artifact: bool,
) -> Option<(char, char)> {
    let style = font_for(font);
    let mut chars = text.chars();
    if let (Some(c), None) = (chars.next(), chars.next())
        && !fonts.covers(c, style)
        && draw_vector_symbol(fonts, out, c, at, size, color, artifact)
    {
        return None;
    }
    let (rendered, fallback) = plain_math(fonts, text, style);
    if !has_rtl(&rendered) {
        let dir = Direction::Ltr;
        if !artifact && rendered.as_ref() != text {
            fonts.show_with_actual(out, &rendered, text, style, size, color, at, dir, stretch);
        } else {
            fonts.show(out, &rendered, style, size, color, at, dir, stretch);
        }
        return fallback;
    }
    let runs = reorder_bidi(&rendered, None);
    let mut x = at.0;
    for run in &runs {
        let sub = rendered.at(run.range.clone());
        if !artifact && rendered.as_ref() != text && runs.len() == 1 {
            fonts.show_with_actual(
                out,
                sub,
                text,
                style,
                size,
                color,
                (x, at.1),
                run.direction,
                stretch,
            );
        } else {
            fonts.show(
                out,
                sub,
                style,
                size,
                color,
                (x, at.1),
                run.direction,
                stretch,
            );
        }
        x += fonts.measure_with_dir(sub, style, run.direction) * size;
    }
    fallback
}

/// One em is `size` points. When `artifact` is `false`, any substituted
/// fallback glyph preserves the original Unicode text in `/ActualText`.
#[inline(never)]
pub(crate) fn draw(
    list: &MathList,
    fonts: &mut Fonts,
    out: &mut DisplayList,
    (x, baseline): (f64, f64),
    size: f64,
    color: Rgb,
    artifact: bool,
) -> Option<(char, char)> {
    let mut alphabet = None;
    let at = |px: f64, py: f64| (x + px * size, baseline - py * size);
    let items = match &list.items {
        Items::Body(items) => items,
        Items::OpenType(items) => {
            for item in items {
                let at = |dx: f64, dy: f64| at(item.x + dx, -(item.y + dy));
                let fallback = draw_item(&item.ink, fonts, out, &at, size, color, artifact);
                alphabet = alphabet.or(fallback);
            }
            return alphabet;
        }
    };
    for item in items {
        match item {
            MathItem::Glyph {
                x: gx,
                y: gy,
                size: glyph_size,
                stretch_y,
                font,
                text,
            } => {
                let stretch = if stretch_y.is_finite() && *stretch_y > 0.0 {
                    *stretch_y
                } else {
                    1.0
                };
                let fallback = draw_text(
                    fonts,
                    out,
                    text,
                    *font,
                    glyph_size * size,
                    color,
                    at(*gx, *gy),
                    stretch,
                    artifact,
                );
                alphabet = alphabet.or(fallback);
            }
            MathItem::Rule {
                x: rx,
                y: ry,
                width,
                height,
            } => {
                let (left, top) = at(*rx, *ry);
                let rect = [left, top - height * size, width * size, height * size];
                out.push(DrawOp::Path(Path {
                    pen: Pen::fill(color),
                    shape: Shape::Rect(rect.into()),
                    paint: PaintOp::Fill,
                }));
            }
            MathItem::Path {
                x: px,
                y: py,
                scale_x,
                scale_y,
                segs,
                stroke_width,
            } => {
                let point = |sx: f64, sy: f64| at(px + sx * scale_x, py + sy * scale_y).into();
                let mut current = (0.0, 0.0);
                let segments = segs
                    .iter()
                    .map(|seg| match *seg {
                        MathPathSeg::MoveTo(sx, sy) => {
                            current = (sx, sy);
                            Segment::Move(point(sx, sy))
                        }
                        MathPathSeg::LineTo(sx, sy) => {
                            current = (sx, sy);
                            Segment::Line(point(sx, sy))
                        }
                        MathPathSeg::QuadTo(cx, cy, sx, sy) => {
                            // A quadratic curve is a cubic curve with control
                            // points two thirds of the way to the control point.
                            let (ox, oy) = std::mem::replace(&mut current, (sx, sy));
                            Segment::Curve(
                                point(ox + 2.0 / 3.0 * (cx - ox), oy + 2.0 / 3.0 * (cy - oy)),
                                point(sx + 2.0 / 3.0 * (cx - sx), sy + 2.0 / 3.0 * (cy - sy)),
                                point(sx, sy),
                            )
                        }
                        MathPathSeg::CubicTo(x1, y1, x2, y2, sx, sy) => {
                            current = (sx, sy);
                            Segment::Curve(point(x1, y1), point(x2, y2), point(sx, sy))
                        }
                        MathPathSeg::Close => Segment::Close,
                    })
                    .collect();
                let (pen, paint) = match stroke_width {
                    Some(width) => (
                        Pen::stroke(color, width * size).with_ends(Cap::Round, Join::Round),
                        PaintOp::Stroke,
                    ),
                    None => (Pen::fill(color), PaintOp::Fill),
                };
                out.push(DrawOp::Path(Path {
                    pen,
                    shape: Shape::Segments(segments),
                    paint,
                }));
            }
        }
    }
    alphabet
}

/// `at` gives the position in points of a distance in em from the origin of the
/// piece.
fn draw_item(
    ink: &Ink,
    fonts: &mut Fonts,
    out: &mut DisplayList,
    at: &dyn Fn(f64, f64) -> (f64, f64),
    em: f64,
    color: Rgb,
    artifact: bool,
) -> Option<(char, char)> {
    match ink {
        Ink::Text { size, text } => {
            let font = MathFont::Roman;
            return draw_text(
                fonts,
                out,
                text,
                font,
                size * em,
                color,
                at(0.0, 0.0),
                1.0,
                artifact,
            );
        }
        Ink::Glyphs { size, glyphs } => {
            if let Some(mut object) = fonts.math_object(glyphs, size * em, color, at(0.0, 0.0)) {
                if artifact {
                    object.actual = None;
                }
                fonts.draw(out, object);
            }
        }
        Ink::Assembly {
            size,
            symbol,
            parts,
        } => {
            if !artifact {
                out.push(DrawOp::BeginActual(symbol.to_string()));
            }
            for &(x, y, glyph) in parts {
                let part = fonts.math_object(&[(glyph, *symbol)], size * em, color, at(x, y));
                if let Some(mut object) = part {
                    object.actual = None;
                    fonts.draw(out, object);
                }
            }
            if !artifact {
                out.push(DrawOp::End);
            }
        }
        Ink::Rule { width, height } => {
            let (x, y) = at(0.0, 0.0);
            out.push(DrawOp::Path(Path {
                pen: Pen::fill(color),
                shape: Shape::Rect([x, y, width * em, height * em].into()),
                paint: PaintOp::Fill,
            }));
        }
        Ink::Line { to, width } => {
            let (x, _) = *to;
            let line = [at(0.0, 0.0), at(x, to.1)].map(Into::into);
            let [from, to] = line;
            out.push(DrawOp::Path(Path {
                pen: Pen::stroke(color, width * em),
                shape: Shape::Segments(vec![Segment::Move(from), Segment::Line(to)]),
                paint: PaintOp::Stroke,
            }));
        }
    }
    None
}

#[cfg(test)]
mod embedded_math;
#[cfg(test)]
pub(crate) mod fixture;
#[cfg(test)]
mod tests;

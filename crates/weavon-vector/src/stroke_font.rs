//! Compact built-in vector stroke fallback font for printable ASCII.
//!
//! Used when no external [`crate::raster::GlyphOutliner`] or
//! [`crate::pdf::PdfTextEmitter`] handles a [`TextItem`]. Each glyph is encoded
//! on a 4×8 integer grid (`y = 0` cap top, `y = 2` x-height, `y = 6` baseline,
//! `y = 8` descender) as 1 byte per vertex (`0x80` marks `MoveTo`).

use crate::scene::{PathSeg, TextItem};

const fn mv(x: u8, y: u8) -> u8 {
    0x80 | ((x & 0x07) << 4) | (y & 0x0F)
}

const fn ln(x: u8, y: u8) -> u8 {
    ((x & 0x07) << 4) | (y & 0x0F)
}

const UNKNOWN_GLYPH: &[u8] = &[mv(0, 0), ln(4, 0), ln(4, 6), ln(0, 6), ln(0, 0)];

/// Stroke table indexed by ASCII `ch as usize - 0x20` (`0x20..=0x7E`).
const ASCII_GLYPHS: [&[u8]; 95] = [
    &[],                                       // ' '
    &[mv(2, 0), ln(2, 4), mv(2, 5), ln(2, 6)], // '!'
    &[mv(1, 0), ln(1, 2), mv(3, 0), ln(3, 2)], // '"'
    &[
        mv(1, 1),
        ln(1, 5),
        mv(3, 1),
        ln(3, 5),
        mv(0, 2),
        ln(4, 2),
        mv(0, 4),
        ln(4, 4),
    ], // '#'
    &[
        mv(4, 1),
        ln(1, 1),
        ln(0, 2),
        ln(1, 3),
        ln(3, 3),
        ln(4, 4),
        ln(3, 5),
        ln(0, 5),
        mv(2, 0),
        ln(2, 6),
    ], // '$'
    &[
        mv(0, 1),
        ln(1, 1),
        ln(1, 2),
        ln(0, 2),
        ln(0, 1),
        mv(4, 0),
        ln(0, 6),
        mv(3, 4),
        ln(4, 4),
        ln(4, 5),
        ln(3, 5),
        ln(3, 4),
    ], // '%'
    &[
        mv(4, 6),
        ln(1, 2),
        ln(1, 1),
        ln(2, 0),
        ln(3, 1),
        ln(3, 2),
        ln(0, 4),
        ln(0, 5),
        ln(1, 6),
        ln(3, 6),
        ln(4, 4),
    ], // '&'
    &[mv(2, 0), ln(2, 2)],                     // '\''
    &[mv(3, 0), ln(1, 2), ln(1, 4), ln(3, 6)], // '('
    &[mv(1, 0), ln(3, 2), ln(3, 4), ln(1, 6)], // ')'
    &[mv(2, 1), ln(2, 5), mv(0, 2), ln(4, 4), mv(4, 2), ln(0, 4)], // '*'
    &[mv(2, 1), ln(2, 5), mv(0, 3), ln(4, 3)], // '+'
    &[mv(2, 5), ln(2, 6), ln(1, 7)],           // ','
    &[mv(0, 3), ln(4, 3)],                     // '-'
    &[mv(2, 5), ln(2, 6)],                     // '.'
    &[mv(0, 6), ln(4, 0)],                     // '/'
    &[
        mv(1, 0),
        ln(3, 0),
        ln(4, 1),
        ln(4, 5),
        ln(3, 6),
        ln(1, 6),
        ln(0, 5),
        ln(0, 1),
        ln(1, 0),
        mv(0, 5),
        ln(4, 1),
    ], // '0'
    &[mv(1, 1), ln(2, 0), ln(2, 6), mv(1, 6), ln(3, 6)], // '1'
    &[
        mv(0, 1),
        ln(1, 0),
        ln(3, 0),
        ln(4, 1),
        ln(4, 2),
        ln(0, 6),
        ln(4, 6),
    ], // '2'
    &[
        mv(0, 1),
        ln(1, 0),
        ln(3, 0),
        ln(4, 1),
        ln(4, 2),
        ln(2, 3),
        ln(4, 4),
        ln(4, 5),
        ln(3, 6),
        ln(1, 6),
        ln(0, 5),
    ], // '3'
    &[mv(3, 6), ln(3, 0), ln(0, 4), ln(4, 4)], // '4'
    &[
        mv(4, 0),
        ln(0, 0),
        ln(0, 3),
        ln(3, 3),
        ln(4, 4),
        ln(4, 5),
        ln(3, 6),
        ln(1, 6),
        ln(0, 5),
    ], // '5'
    &[
        mv(3, 0),
        ln(1, 0),
        ln(0, 2),
        ln(0, 5),
        ln(1, 6),
        ln(3, 6),
        ln(4, 5),
        ln(4, 4),
        ln(3, 3),
        ln(0, 3),
    ], // '6'
    &[mv(0, 0), ln(4, 0), ln(1, 6)],           // '7'
    &[
        mv(1, 3),
        ln(0, 2),
        ln(0, 1),
        ln(1, 0),
        ln(3, 0),
        ln(4, 1),
        ln(4, 2),
        ln(3, 3),
        ln(1, 3),
        ln(0, 4),
        ln(0, 5),
        ln(1, 6),
        ln(3, 6),
        ln(4, 5),
        ln(4, 4),
        ln(3, 3),
    ], // '8'
    &[
        mv(4, 3),
        ln(1, 3),
        ln(0, 2),
        ln(0, 1),
        ln(1, 0),
        ln(3, 0),
        ln(4, 1),
        ln(4, 4),
        ln(3, 6),
        ln(1, 6),
    ], // '9'
    &[mv(2, 2), ln(2, 3), mv(2, 5), ln(2, 6)], // ':'
    &[mv(2, 2), ln(2, 3), mv(2, 5), ln(2, 6), ln(1, 7)], // ';'
    &[mv(4, 1), ln(0, 3), ln(4, 5)],           // '<'
    &[mv(0, 2), ln(4, 2), mv(0, 4), ln(4, 4)], // '='
    &[mv(0, 1), ln(4, 3), ln(0, 5)],           // '>'
    &[
        mv(0, 1),
        ln(1, 0),
        ln(3, 0),
        ln(4, 1),
        ln(4, 2),
        ln(2, 3),
        ln(2, 4),
        mv(2, 5),
        ln(2, 6),
    ], // '?'
    &[
        mv(3, 4),
        ln(2, 4),
        ln(1, 3),
        ln(2, 2),
        ln(3, 2),
        ln(3, 4),
        ln(4, 4),
        ln(4, 1),
        ln(3, 0),
        ln(1, 0),
        ln(0, 1),
        ln(0, 5),
        ln(1, 6),
        ln(4, 6),
    ], // '@'
    &[mv(0, 6), ln(2, 0), ln(4, 6), mv(1, 4), ln(3, 4)], // 'A'
    &[
        mv(0, 6),
        ln(0, 0),
        ln(3, 0),
        ln(4, 1),
        ln(4, 2),
        ln(3, 3),
        ln(0, 3),
        mv(3, 3),
        ln(4, 4),
        ln(4, 5),
        ln(3, 6),
        ln(0, 6),
    ], // 'B'
    &[
        mv(4, 1),
        ln(3, 0),
        ln(1, 0),
        ln(0, 1),
        ln(0, 5),
        ln(1, 6),
        ln(3, 6),
        ln(4, 5),
    ], // 'C'
    &[
        mv(0, 6),
        ln(0, 0),
        ln(3, 0),
        ln(4, 1),
        ln(4, 5),
        ln(3, 6),
        ln(0, 6),
    ], // 'D'
    &[mv(4, 0), ln(0, 0), ln(0, 6), ln(4, 6), mv(0, 3), ln(3, 3)], // 'E'
    &[mv(4, 0), ln(0, 0), ln(0, 6), mv(0, 3), ln(3, 3)], // 'F'
    &[
        mv(4, 1),
        ln(3, 0),
        ln(1, 0),
        ln(0, 1),
        ln(0, 5),
        ln(1, 6),
        ln(3, 6),
        ln(4, 5),
        ln(4, 3),
        ln(2, 3),
    ], // 'G'
    &[mv(0, 0), ln(0, 6), mv(4, 0), ln(4, 6), mv(0, 3), ln(4, 3)], // 'H'
    &[mv(1, 0), ln(3, 0), mv(2, 0), ln(2, 6), mv(1, 6), ln(3, 6)], // 'I'
    &[mv(4, 0), ln(4, 5), ln(3, 6), ln(1, 6), ln(0, 5)], // 'J'
    &[mv(0, 0), ln(0, 6), mv(4, 0), ln(0, 3), ln(4, 6)], // 'K'
    &[mv(0, 0), ln(0, 6), ln(4, 6)],           // 'L'
    &[mv(0, 6), ln(0, 0), ln(2, 3), ln(4, 0), ln(4, 6)], // 'M'
    &[mv(0, 6), ln(0, 0), ln(4, 6), ln(4, 0)], // 'N'
    &[
        mv(1, 0),
        ln(3, 0),
        ln(4, 1),
        ln(4, 5),
        ln(3, 6),
        ln(1, 6),
        ln(0, 5),
        ln(0, 1),
        ln(1, 0),
    ], // 'O'
    &[
        mv(0, 6),
        ln(0, 0),
        ln(3, 0),
        ln(4, 1),
        ln(4, 2),
        ln(3, 3),
        ln(0, 3),
    ], // 'P'
    &[
        mv(1, 0),
        ln(3, 0),
        ln(4, 1),
        ln(4, 5),
        ln(3, 6),
        ln(1, 6),
        ln(0, 5),
        ln(0, 1),
        ln(1, 0),
        mv(2, 4),
        ln(4, 6),
    ], // 'Q'
    &[
        mv(0, 6),
        ln(0, 0),
        ln(3, 0),
        ln(4, 1),
        ln(4, 2),
        ln(3, 3),
        ln(0, 3),
        mv(2, 3),
        ln(4, 6),
    ], // 'R'
    &[
        mv(4, 1),
        ln(3, 0),
        ln(1, 0),
        ln(0, 1),
        ln(0, 2),
        ln(1, 3),
        ln(3, 3),
        ln(4, 4),
        ln(4, 5),
        ln(3, 6),
        ln(1, 6),
        ln(0, 5),
    ], // 'S'
    &[mv(0, 0), ln(4, 0), mv(2, 0), ln(2, 6)], // 'T'
    &[mv(0, 0), ln(0, 5), ln(1, 6), ln(3, 6), ln(4, 5), ln(4, 0)], // 'U'
    &[mv(0, 0), ln(2, 6), ln(4, 0)],           // 'V'
    &[mv(0, 0), ln(1, 6), ln(2, 3), ln(3, 6), ln(4, 0)], // 'W'
    &[mv(0, 0), ln(4, 6), mv(4, 0), ln(0, 6)], // 'X'
    &[mv(0, 0), ln(2, 3), ln(4, 0), mv(2, 3), ln(2, 6)], // 'Y'
    &[mv(0, 0), ln(4, 0), ln(0, 6), ln(4, 6)], // 'Z'
    &[mv(3, 0), ln(1, 0), ln(1, 6), ln(3, 6)], // '['
    &[mv(0, 0), ln(4, 6)],                     // '\\'
    &[mv(1, 0), ln(3, 0), ln(3, 6), ln(1, 6)], // ']'
    &[mv(0, 2), ln(2, 0), ln(4, 2)],           // '^'
    &[mv(0, 7), ln(4, 7)],                     // '_'
    &[mv(1, 0), ln(2, 1)],                     // '`'
    &[
        mv(1, 2),
        ln(3, 2),
        ln(4, 3),
        ln(4, 6),
        mv(4, 4),
        ln(1, 4),
        ln(0, 5),
        ln(1, 6),
        ln(3, 6),
        ln(4, 5),
    ], // 'a'
    &[
        mv(0, 0),
        ln(0, 6),
        ln(3, 6),
        ln(4, 5),
        ln(4, 3),
        ln(3, 2),
        ln(0, 2),
    ], // 'b'
    &[
        mv(4, 3),
        ln(3, 2),
        ln(1, 2),
        ln(0, 3),
        ln(0, 5),
        ln(1, 6),
        ln(3, 6),
        ln(4, 5),
    ], // 'c'
    &[
        mv(4, 0),
        ln(4, 6),
        ln(1, 6),
        ln(0, 5),
        ln(0, 3),
        ln(1, 2),
        ln(4, 2),
    ], // 'd'
    &[
        mv(0, 4),
        ln(4, 4),
        ln(4, 3),
        ln(3, 2),
        ln(1, 2),
        ln(0, 3),
        ln(0, 5),
        ln(1, 6),
        ln(4, 6),
    ], // 'e'
    &[mv(4, 0), ln(2, 0), ln(1, 1), ln(1, 6), mv(0, 3), ln(3, 3)], // 'f'
    &[
        mv(4, 2),
        ln(1, 2),
        ln(0, 3),
        ln(0, 5),
        ln(1, 6),
        ln(4, 6),
        mv(4, 2),
        ln(4, 7),
        ln(3, 8),
        ln(1, 8),
    ], // 'g'
    &[
        mv(0, 0),
        ln(0, 6),
        mv(0, 3),
        ln(1, 2),
        ln(3, 2),
        ln(4, 3),
        ln(4, 6),
    ], // 'h'
    &[mv(2, 0), ln(2, 1), mv(2, 2), ln(2, 6)], // 'i'
    &[mv(3, 0), ln(3, 1), mv(3, 2), ln(3, 7), ln(2, 8), ln(1, 8)], // 'j'
    &[mv(0, 0), ln(0, 6), mv(4, 2), ln(0, 4), ln(4, 6)], // 'k'
    &[mv(2, 0), ln(2, 6)],                     // 'l'
    &[
        mv(0, 6),
        ln(0, 2),
        ln(1, 2),
        ln(2, 3),
        ln(2, 6),
        mv(2, 3),
        ln(3, 2),
        ln(4, 3),
        ln(4, 6),
    ], // 'm'
    &[
        mv(0, 6),
        ln(0, 2),
        mv(0, 3),
        ln(1, 2),
        ln(3, 2),
        ln(4, 3),
        ln(4, 6),
    ], // 'n'
    &[
        mv(1, 2),
        ln(3, 2),
        ln(4, 3),
        ln(4, 5),
        ln(3, 6),
        ln(1, 6),
        ln(0, 5),
        ln(0, 3),
        ln(1, 2),
    ], // 'o'
    &[
        mv(0, 8),
        ln(0, 2),
        ln(3, 2),
        ln(4, 3),
        ln(4, 5),
        ln(3, 6),
        ln(0, 6),
    ], // 'p'
    &[
        mv(4, 8),
        ln(4, 2),
        ln(1, 2),
        ln(0, 3),
        ln(0, 5),
        ln(1, 6),
        ln(4, 6),
    ], // 'q'
    &[mv(0, 6), ln(0, 2), mv(0, 3), ln(1, 2), ln(3, 2), ln(4, 3)], // 'r'
    &[
        mv(4, 2),
        ln(1, 2),
        ln(0, 3),
        ln(1, 4),
        ln(3, 4),
        ln(4, 5),
        ln(3, 6),
        ln(0, 6),
    ], // 's'
    &[mv(1, 0), ln(1, 5), ln(2, 6), ln(4, 6), mv(0, 2), ln(3, 2)], // 't'
    &[
        mv(0, 2),
        ln(0, 5),
        ln(1, 6),
        ln(3, 6),
        ln(4, 5),
        mv(4, 2),
        ln(4, 6),
    ], // 'u'
    &[mv(0, 2), ln(2, 6), ln(4, 2)],           // 'v'
    &[mv(0, 2), ln(1, 6), ln(2, 4), ln(3, 6), ln(4, 2)], // 'w'
    &[mv(0, 2), ln(4, 6), mv(4, 2), ln(0, 6)], // 'x'
    &[mv(0, 2), ln(2, 6), mv(4, 2), ln(1, 8)], // 'y'
    &[mv(0, 2), ln(4, 2), ln(0, 6), ln(4, 6)], // 'z'
    &[
        mv(3, 0),
        ln(2, 1),
        ln(2, 2),
        ln(1, 3),
        ln(2, 4),
        ln(2, 5),
        ln(3, 6),
    ], // '{'
    &[mv(2, 0), ln(2, 6)],                     // '|'
    &[
        mv(1, 0),
        ln(2, 1),
        ln(2, 2),
        ln(3, 3),
        ln(2, 4),
        ln(2, 5),
        ln(1, 6),
    ], // '}'
    &[mv(0, 3), ln(1, 2), ln(3, 4), ln(4, 3)], // '~'
];

const STROKE_BYTES: usize = {
    let mut total = 0;
    let mut glyph = 0;
    while glyph < ASCII_GLYPHS.len() {
        total += ASCII_GLYPHS[glyph].len();
        glyph += 1;
    }
    total
};

/// The strokes of all glyphs in one list, which needs no pointer for a glyph.
struct Strokes {
    /// The start of each glyph in `bytes`, and the end of the last glyph.
    starts: [u16; ASCII_GLYPHS.len() + 1],
    bytes: [u8; STROKE_BYTES],
}

static STROKES: Strokes = {
    let mut strokes = Strokes {
        starts: [0; ASCII_GLYPHS.len() + 1],
        bytes: [0; STROKE_BYTES],
    };
    let mut end = 0;
    let mut glyph = 0;
    while glyph < ASCII_GLYPHS.len() {
        let mut i = 0;
        while i < ASCII_GLYPHS[glyph].len() {
            strokes.bytes[end] = ASCII_GLYPHS[glyph][i];
            end += 1;
            i += 1;
        }
        glyph += 1;
        strokes.starts[glyph] = end as u16;
    }
    strokes
};

fn ascii_strokes(ch: char) -> &'static [u8] {
    let glyph = (ch as usize).wrapping_sub(0x20);
    match STROKES.starts.get(glyph..).and_then(<[_]>::first_chunk) {
        Some(&[start, end]) => &STROKES.bytes[usize::from(start)..usize::from(end)],
        None => UNKNOWN_GLYPH,
    }
}

fn char_advance(ch: char) -> f64 {
    match ch {
        'i' | 'l' | 'I' | '1' | '.' | ',' | ':' | ';' | '\'' | '!' | '|' => 0.42,
        ' ' => 0.38,
        'm' | 'w' | 'M' | 'W' => 0.72,
        _ => 0.58,
    }
}

/// Returns the approximate fallback stroke-font advance width of `text` at `font_size`.
pub(crate) fn fallback_text_advance(text: &str, font_size: f64) -> f64 {
    let size = if font_size.is_finite() && font_size > 0.0 {
        font_size
    } else {
        16.0
    };
    text.chars().map(char_advance).sum::<f64>() * size
}

/// Converts a single positioned text run at `(start_x, baseline_y)` into stroked
/// [`PathSeg`] geometry.
pub(crate) fn fallback_run_paths(
    text: &str,
    start_x: f64,
    baseline_y: f64,
    font_size: f64,
    bold: bool,
    italic: bool,
) -> (Vec<PathSeg>, f64) {
    let size = if font_size.is_finite() && font_size > 0.0 {
        font_size
    } else {
        16.0
    };
    let unit_y = size * 0.72 / 6.0;
    let base_y = baseline_y - 6.0 * unit_y;
    let italic_shear = if italic { 0.22 } else { 0.0 };

    let mut segs = Vec::new();
    let mut pen_x = start_x;
    for ch in text.chars() {
        let adv = char_advance(ch) * size;
        let glyph_w = adv * 0.76;
        let unit_x = glyph_w / 4.0;
        let strokes = ascii_strokes(ch);
        for &cmd in strokes {
            let is_move = (cmd & 0x80) != 0;
            let gx = f64::from((cmd >> 4) & 0x07);
            let gy = f64::from(cmd & 0x0F);
            let px = pen_x + gx * unit_x + (6.0 - gy) * unit_y * italic_shear;
            let py = base_y + gy * unit_y;
            if is_move {
                segs.push(PathSeg::MoveTo(px, py));
            } else {
                segs.push(PathSeg::LineTo(px, py));
            }
        }
        pen_x += adv;
    }
    let stroke_w = size * if bold { 0.105 } else { 0.072 };
    (segs, stroke_w)
}

/// Converts a [`TextItem`] into stroked [`PathSeg`] geometry in the text item's
/// local coordinate space (before `item.transform`).
pub(crate) fn fallback_text_paths(item: &TextItem) -> (Vec<PathSeg>, f64) {
    let total_adv = fallback_text_advance(&item.text, item.font_size);
    let start_x = item.anchor.start_x(item.x, total_adv);
    fallback_run_paths(
        &item.text,
        start_x,
        item.y,
        item.font_size,
        item.bold,
        item.italic,
    )
}

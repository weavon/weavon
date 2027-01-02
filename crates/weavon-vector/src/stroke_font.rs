//! Compact built-in vector stroke fallback font for printable ASCII.
//!
//! Used when no external [`crate::raster::GlyphOutliner`] or
//! [`crate::pdf::PdfTextEmitter`] handles a [`TextItem`]. Each glyph is encoded
//! on a 4×8 integer grid (`y = 0` cap top, `y = 2` x-height, `y = 6` baseline,
//! `y = 8` descender) as 1 byte per vertex (`0x80` marks `MoveTo`).

use crate::scene::{PathSeg, TextItem};

/// The strokes of `0x20..=0x7E`, and at the end the box of any other character.
/// A point is its `x` and its `y`. A hyphen joins two points with a line.
const GLYPHS: [&str; 96] = [
    "",                                                // space
    "20-24 25-26",                                     // !
    "10-12 30-32",                                     // "
    "11-15 31-35 02-42 04-44",                         // #
    "41-11-02-13-33-44-35-05 20-26",                   // $
    "01-11-12-02-01 40-06 34-44-45-35-34",             // %
    "46-12-11-20-31-32-04-05-16-36-44",                // &
    "20-22",                                           // '
    "30-12-14-36",                                     // (
    "10-32-34-16",                                     // )
    "21-25 02-44 42-04",                               // *
    "21-25 03-43",                                     // +
    "25-26-17",                                        // ,
    "03-43",                                           // -
    "25-26",                                           // .
    "06-40",                                           // /
    "10-30-41-45-36-16-05-01-10 05-41",                // 0
    "11-20-26 16-36",                                  // 1
    "01-10-30-41-42-06-46",                            // 2
    "01-10-30-41-42-23-44-45-36-16-05",                // 3
    "36-30-04-44",                                     // 4
    "40-00-03-33-44-45-36-16-05",                      // 5
    "30-10-02-05-16-36-45-44-33-03",                   // 6
    "00-40-16",                                        // 7
    "13-02-01-10-30-41-42-33-13-04-05-16-36-45-44-33", // 8
    "43-13-02-01-10-30-41-44-36-16",                   // 9
    "22-23 25-26",                                     // :
    "22-23 25-26-17",                                  // ;
    "41-03-45",                                        // <
    "02-42 04-44",                                     // =
    "01-43-05",                                        // >
    "01-10-30-41-42-23-24 25-26",                      // ?
    "34-24-13-22-32-34-44-41-30-10-01-05-16-46",       // @
    "06-20-46 14-34",                                  // A
    "06-00-30-41-42-33-03 33-44-45-36-06",             // B
    "41-30-10-01-05-16-36-45",                         // C
    "06-00-30-41-45-36-06",                            // D
    "40-00-06-46 03-33",                               // E
    "40-00-06 03-33",                                  // F
    "41-30-10-01-05-16-36-45-43-23",                   // G
    "00-06 40-46 03-43",                               // H
    "10-30 20-26 16-36",                               // I
    "40-45-36-16-05",                                  // J
    "00-06 40-03-46",                                  // K
    "00-06-46",                                        // L
    "06-00-23-40-46",                                  // M
    "06-00-46-40",                                     // N
    "10-30-41-45-36-16-05-01-10",                      // O
    "06-00-30-41-42-33-03",                            // P
    "10-30-41-45-36-16-05-01-10 24-46",                // Q
    "06-00-30-41-42-33-03 23-46",                      // R
    "41-30-10-01-02-13-33-44-45-36-16-05",             // S
    "00-40 20-26",                                     // T
    "00-05-16-36-45-40",                               // U
    "00-26-40",                                        // V
    "00-16-23-36-40",                                  // W
    "00-46 40-06",                                     // X
    "00-23-40 23-26",                                  // Y
    "00-40-06-46",                                     // Z
    "30-10-16-36",                                     // [
    "00-46",                                           // \
    "10-30-36-16",                                     // ]
    "02-20-42",                                        // ^
    "07-47",                                           // _
    "10-21",                                           // `
    "12-32-43-46 44-14-05-16-36-45",                   // a
    "00-06-36-45-43-32-02",                            // b
    "43-32-12-03-05-16-36-45",                         // c
    "40-46-16-05-03-12-42",                            // d
    "04-44-43-32-12-03-05-16-46",                      // e
    "40-20-11-16 03-33",                               // f
    "42-12-03-05-16-46 42-47-38-18",                   // g
    "00-06 03-12-32-43-46",                            // h
    "20-21 22-26",                                     // i
    "30-31 32-37-28-18",                               // j
    "00-06 42-04-46",                                  // k
    "20-26",                                           // l
    "06-02-12-23-26 23-32-43-46",                      // m
    "06-02 03-12-32-43-46",                            // n
    "12-32-43-45-36-16-05-03-12",                      // o
    "08-02-32-43-45-36-06",                            // p
    "48-42-12-03-05-16-46",                            // q
    "06-02 03-12-32-43",                               // r
    "42-12-03-14-34-45-36-06",                         // s
    "10-15-26-46 02-32",                               // t
    "02-05-16-36-45 42-46",                            // u
    "02-26-42",                                        // v
    "02-16-24-36-42",                                  // w
    "02-46 42-06",                                     // x
    "02-26 42-18",                                     // y
    "02-42-06-46",                                     // z
    "30-21-22-13-24-25-36",                            // {
    "20-26",                                           // |
    "10-21-22-33-24-25-16",                            // }
    "03-12-34-43",                                     // ~
    "00-40-46-06-00",                                  // any other character
];

const STROKE_BYTES: usize = {
    let (mut total, mut glyph) = (0, 0);
    while glyph < GLYPHS.len() {
        total += GLYPHS[glyph].len().div_ceil(3);
        glyph += 1;
    }
    total
};

struct Strokes {
    offsets: [u16; GLYPHS.len() + 1],
    bytes: [u8; STROKE_BYTES],
}

static STROKES: Strokes = {
    let mut strokes = Strokes {
        offsets: [0; GLYPHS.len() + 1],
        bytes: [0; STROKE_BYTES],
    };
    let (mut end, mut glyph) = (0, 0);
    while glyph < GLYPHS.len() {
        let text = GLYPHS[glyph].as_bytes();
        let mut at = 0;
        while at < text.len() {
            let starts_stroke = at == 0 || text[at - 1] == b' ';
            let (x, y) = (text[at] - b'0', text[at + 1] - b'0');
            strokes.bytes[end] = ((starts_stroke as u8) << 7) | (x << 4) | y;
            end += 1;
            at += 3;
        }
        glyph += 1;
        strokes.offsets[glyph] = end as u16;
    }
    strokes
};

fn strokes_of(ch: char) -> &'static [u8] {
    let glyph = (ch as usize).wrapping_sub(0x20).min(GLYPHS.len() - 1);
    let [start, end] = [glyph, glyph + 1].map(|at| usize::from(STROKES.offsets[at]));
    &STROKES.bytes[start..end]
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
        for &cmd in strokes_of(ch) {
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

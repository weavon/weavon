use super::line_run::LinePart;
use super::*;

/// Returns `true` for a character of a script that goes from right to left.
pub fn is_rtl(c: char) -> bool {
    matches!(u32::from(c), 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF | 0x10800..=0x10FFF | 0x1E800..=0x1EFFF)
}

pub(crate) fn has_rtl(text: &str) -> bool {
    !text.is_ascii() && text.chars().any(is_rtl)
}

pub(super) fn pieces_have_rtl(pieces: &[Piece]) -> bool {
    (pieces.iter()).any(|piece| matches!(piece, Piece::Text(text, _) if has_rtl(text)))
}

/// Computes the base direction of a paragraph once from `explicit` (document,
/// CSS, or enclosing `Div`/`Span` `dir`) or else from the first strong
/// character of the full paragraph text (UAX #9 rules P2 and P3).
pub(super) fn paragraph_base_direction(pieces: &[Piece], explicit: Option<Direction>) -> Direction {
    if let Some(dir) = explicit {
        return dir;
    }
    if !pieces_have_rtl(pieces) {
        return Direction::Ltr;
    }
    let mut full = String::new();
    for piece in pieces {
        match piece {
            Piece::Text(t, _) => full.push_str(t),
            Piece::Space(_) => full.push(' '),
            _ => {}
        }
    }
    paragraph_direction(&full)
}

/// Extracts an explicit `dir="rtl"` / `dir="ltr"` or inline CSS `direction`
/// from an element's attributes.
pub(super) fn attr_direction(attr: &Attr) -> Option<Direction> {
    let mut found = None;
    for (key, value) in &attr.attributes {
        if key.eq_ignore_ascii_case("dir") {
            found = css::parse_direction(value).or(found);
        } else if key.eq_ignore_ascii_case("style") {
            let mut rule = BoxRule::default();
            let decls = css::declarations(value);
            css::parse_box_declarations(&decls, &mut rule);
            found = rule.direction.or(found);
        }
    }
    found
}

/// Returns the first-strong direction of a list's items.
pub(super) fn list_blocks_direction(items: &[Vec<Block>]) -> Direction {
    let mut text = String::new();
    for item in items {
        let s = stringify_blocks(item);
        if !s.trim().is_empty() {
            text.push_str(&s);
            if text.chars().any(|c| c.is_alphabetic() || is_rtl(c)) {
                break;
            }
        }
    }
    paragraph_direction(&text)
}

/// Returns the parts of a line in visual order. A line for which
/// [`Line::needs_bidi`] is `false` keeps its order.
pub(super) fn visual_order(line: &Line, rtl: bool) -> Vec<LinePart> {
    if !rtl {
        return line
            .segs
            .iter()
            .enumerate()
            .map(|(index, seg)| LinePart {
                seg: index,
                text: 0..seg.text.len(),
                dir: Direction::Ltr,
            })
            .collect();
    }
    let mut text = String::new();
    let mut spans = Vec::with_capacity(line.segs.len());
    for seg in &line.segs {
        let start = text.len();
        if seg.boxed.is_some() {
            text.push('\u{FFFC}');
        } else {
            text.push_str(&seg.text);
        }
        spans.push(start..text.len());
    }
    let mut out = Vec::new();
    for run in reorder_bidi(&text, Some(line.base_dir)) {
        let mut parts = Vec::new();
        for (index, (seg, span)) in line.segs.iter().zip(&spans).enumerate() {
            let from = span.start.max(run.range.start);
            let to = span.end.min(run.range.end);
            if from >= to {
                continue;
            }
            let range = if seg.boxed.is_some() {
                0..0
            } else {
                from - span.start..to - span.start
            };
            parts.push(LinePart {
                seg: index,
                text: range,
                dir: run.direction,
            });
        }
        if run.direction == Direction::Rtl {
            parts.reverse();
        }
        out.extend(parts);
    }
    out
}

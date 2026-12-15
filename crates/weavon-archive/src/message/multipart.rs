use std::ops::Range;

use super::headers::line_at;

pub(super) struct Split {
    pub(super) parts: Vec<Range<usize>>,
    pub(super) closed: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Delimiter {
    Open,
    Close,
}

fn delimiter(line: &[u8], boundary: &[u8]) -> Option<Delimiter> {
    let rest = line.strip_prefix(b"--")?.strip_prefix(boundary)?;
    let padding = |bytes: &[u8]| bytes.iter().all(|&byte| byte == b' ' || byte == b'\t');
    match rest.strip_prefix(b"--") {
        Some(after) if padding(after) => Some(Delimiter::Close),
        _ if padding(rest) => Some(Delimiter::Open),
        _ => None,
    }
}

/// The line break before a delimiter belongs to the delimiter (RFC 2046
/// section 5.1.1).
pub(super) fn split(body: &[u8], boundary: &[u8], max_parts: usize) -> Option<Split> {
    let mut parts = Vec::new();
    let mut open: Option<usize> = None;
    let mut position = 0;
    let mut previous_break = 0;
    while position < body.len() {
        let (line, next) = line_at(body, position);
        if let Some(kind) = delimiter(line, boundary) {
            if let Some(start) = open {
                parts.push(start..previous_break.max(start));
            }
            if kind == Delimiter::Close || parts.len() > max_parts {
                let closed = kind == Delimiter::Close;
                return Some(Split { parts, closed });
            }
            open = Some(next);
        }
        previous_break = position + line.len();
        position = next;
    }
    let start = open?;
    parts.push(start..body.len());
    Some(Split {
        parts,
        closed: false,
    })
}

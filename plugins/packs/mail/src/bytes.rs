//! Searches in the bytes of a message. Each search finds nothing more when the run has no
//! more fuel.

use weavon_plugin_kit::text::find_byte;
use weavon_plugin_sdk::{fueled, proceed};

/// The place of the first line at or after `from` that starts with `byte`.
pub(crate) fn find_line(bytes: &[u8], byte: u8, mut from: usize) -> Option<usize> {
    while proceed(0) {
        let at = from + find_byte(bytes.get(from..)?, byte)?;
        if at == 0 || bytes.get(at - 1) == Some(&b'\n') {
            return Some(at);
        }
        from = at + find_byte(bytes.get(at..)?, b'\n')? + 1;
    }
    None
}

/// The lines of `bytes` with their line breaks.
pub(crate) fn lines(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    let mut rest = bytes;
    fueled(std::iter::from_fn(move || {
        let end = find_byte(rest, b'\n').map_or(rest.len(), |at| at + 1);
        let (line, after) = rest.split_at(end);
        rest = after;
        (!line.is_empty()).then_some(line)
    }))
}

/// `bytes` without the line break at their end.
pub(crate) fn trim_break(bytes: &[u8]) -> &[u8] {
    let bytes = bytes.strip_suffix(b"\n").unwrap_or(bytes);
    bytes.strip_suffix(b"\r").unwrap_or(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_starts_after_a_line_break() {
        let text = b"-a\n b-\n-c\nd";
        assert_eq!(find_line(text, b'-', 0), Some(0));
        assert_eq!(find_line(text, b'-', 1), Some(7));
        assert_eq!(find_line(text, b'-', 8), None);
        let parts: Vec<&[u8]> = lines(text).collect();
        assert_eq!(parts, [&b"-a\n"[..], b" b-\n", b"-c\n", b"d"]);
    }
}

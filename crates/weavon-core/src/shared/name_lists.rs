//! Sorted lists of names, which the first use inflates.

use std::cmp::Ordering;
use std::sync::OnceLock;

/// The position of the HTML5 attributes in the text of `build.rs`.
pub(super) const HTML5_ATTRIBUTES: usize = 0;
/// The position of the URI schemes in the text of `build.rs`.
pub(super) const SCHEMES: usize = 1;

/// Returns a list with one name on each line.
pub(super) fn names(list: usize) -> &'static str {
    static LISTS: OnceLock<String> = OnceLock::new();
    LISTS
        .get_or_init(|| {
            crate::lzma_decompress_prefix(
                include_bytes!(concat!(env!("OUT_DIR"), "/names.lzma")),
                usize::MAX,
            )
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .unwrap_or_default()
        })
        .split('\0')
        .nth(list)
        .unwrap_or_default()
}

pub(super) fn has_name(list: usize, name: &str) -> bool {
    let mut lines = names(list).as_bytes();
    while !lines.is_empty() {
        let (before, after) = lines.split_at(lines.len() / 2);
        let start = before.iter().rposition(|&byte| byte == b'\n');
        let end = after.iter().position(|&byte| byte == b'\n');
        let start = start.map_or(0, |at| at + 1);
        let end = end.map_or(lines.len(), |at| before.len() + at);
        lines = match lines.get(start..end).cmp(&Some(name.as_bytes())) {
            Ordering::Equal => return true,
            Ordering::Less => lines.get(end + 1..).unwrap_or_default(),
            Ordering::Greater => lines.get(..start.saturating_sub(1)).unwrap_or_default(),
        };
    }
    false
}

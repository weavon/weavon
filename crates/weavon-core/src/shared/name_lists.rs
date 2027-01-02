//! Sorted lists of names and CSS colors, which the first use inflates.

use std::cmp::Ordering;
use std::sync::OnceLock;

/// The position of the HTML5 attributes in the text of `build.rs`.
pub(super) const HTML5_ATTRIBUTES: usize = 0;
/// The position of the URI schemes in the text of `build.rs`.
pub(super) const SCHEMES: usize = 1;
/// The position of the Markdown fence highlight language names in `build.rs`.
pub(super) const CODE_LANGUAGES: usize = 2;

const NAMES_TEXT_LEN: usize = include!(concat!(env!("OUT_DIR"), "/names.len"));

struct Bundle {
    lists: Vec<&'static str>,
    colors: &'static [u8],
}

fn bundle() -> &'static Bundle {
    static DATA: OnceLock<Bundle> = OnceLock::new();
    DATA.get_or_init(|| {
        let data = include_bytes!(concat!(env!("OUT_DIR"), "/names.zlib"));
        let data = weavon_data::inflate_zlib(data).unwrap_or_default().leak();
        let (names, colors) = data.split_at_checked(NAMES_TEXT_LEN).unwrap_or_default();
        let names = std::str::from_utf8(names).unwrap_or_default();
        Bundle {
            lists: names.split('\0').collect(),
            colors: colors.get(1..).unwrap_or_default(),
        }
    })
}

pub(super) fn css_colors() -> &'static [u8] {
    bundle().colors
}

/// Returns a list with one name on each line.
pub(super) fn names(list: usize) -> &'static str {
    bundle().lists.get(list).copied().unwrap_or_default()
}

#[cfg_attr(weavon_dist, optimize(speed))]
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

//! The fuel of character names such as `&alpha;`.

use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use weavon_core::shared::named_entity;
use weavon_plugin_sdk::proceed;

/// The measured fuel to make the table of all names. The first name that is not
/// in `NAMES_WITH_NO_TABLE` needs it.
pub const UNITS_PER_TABLE: u64 = 14_600_000;
const NAMES_WITH_NO_TABLE: [&str; 38] = [
    "amp", "apos", "bull", "cent", "copy", "darr", "deg", "divide", "eacute", "euro", "gt", "harr",
    "hellip", "laquo", "larr", "ldquo", "lsquo", "lt", "mdash", "middot", "minus", "nbsp", "ndash",
    "para", "plusmn", "pound", "quot", "raquo", "rarr", "rdquo", "reg", "rsquo", "sect", "shy",
    "times", "trade", "uarr", "yen",
];
/// The longest name with its semicolon.
pub const MAX_LEN: usize = 32;

/// The run made the table.
static HAS_TABLE: AtomicBool = AtomicBool::new(false);

/// Tells whether the search for `name`, which has no semicolon, can make the table. The
/// library can also make it for a text that is not a name, such as `=`.
pub(crate) fn can_make_table(name: &str) -> bool {
    !name.is_empty() && name.len() < MAX_LEN && NAMES_WITH_NO_TABLE.binary_search(&name).is_err()
}

/// The name with its semicolon at the start of the bytes after `&`, when it is only in the
/// table.
fn name_in_table(after: &[u8]) -> Option<&str> {
    let start = after.get(..MAX_LEN).unwrap_or(after);
    let end = start
        .iter()
        .position(|byte| !byte.is_ascii_alphanumeric())?;
    let name = start.get(..=end).filter(|name| name.ends_with(b";"))?;
    let name = std::str::from_utf8(name).ok()?;
    name.strip_suffix(';')
        .is_some_and(can_make_table)
        .then_some(name)
}

/// Tells whether the bytes after `&` start with a name that needs the table.
pub fn needs_table(after: &[u8]) -> bool {
    name_in_table(after).is_some()
}

/// The fuel to make the table, or 0 when the run made it.
pub(crate) fn units_of_table() -> u64 {
    if HAS_TABLE.load(Relaxed) {
        0
    } else {
        UNITS_PER_TABLE
    }
}

/// Tells whether the bytes after `&` start with a name of the table, and makes the table for
/// such a name. So the step that reads the name does not use this fuel.
pub(crate) fn make_table(after: &[u8]) -> bool {
    name_in_table(after).and_then(named).is_some()
}

/// The text of the reference `&name`, as [`named_entity`] gives it, while the run has the
/// fuel for the table of names.
pub fn named(name: &str) -> Option<&'static str> {
    let bare = name.strip_suffix(';').unwrap_or(name);
    if bare.len() >= MAX_LEN || !bare.bytes().all(|byte| byte.is_ascii_alphanumeric()) {
        return None;
    }
    let can_make_table = can_make_table(bare);
    if can_make_table && !proceed(units_of_table()) {
        return None;
    }
    let text = named_entity(name)?;
    // The search for an unknown name can end before it makes the table.
    HAS_TABLE.fetch_or(can_make_table, Relaxed);
    Some(text)
}

#[cfg(test)]
mod tests {
    use super::{NAMES_WITH_NO_TABLE, named, needs_table};

    #[test]
    fn a_name_with_a_semicolon_can_need_the_table() {
        assert!(needs_table(b"alpha; b"));
        assert!(!needs_table(b"alpha b"));
        assert!(!needs_table(b"eacute;"));
        assert!(!needs_table(b"; "));
        assert_eq!(named("alpha;"), Some("\u{3B1}"));
        assert_eq!(named("nosuch;"), None);
        assert_eq!(named("=;"), None);
    }

    #[test]
    fn each_name_with_no_table_is_a_name() {
        assert!(NAMES_WITH_NO_TABLE.is_sorted());
        for name in NAMES_WITH_NO_TABLE {
            assert!(named(&format!("{name};")).is_some(), "{name}");
        }
    }
}

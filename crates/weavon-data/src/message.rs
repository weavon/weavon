//! The shared code of the packed messages of each crate.
//!
//! The build script of a crate packs each text that a message macro names, and
//! `cold_messages!` adds the functions that the macros call. The binary keeps
//! only the index of a text at the place of use.

use std::fmt;
use std::sync::OnceLock;

/// The index of a text in the sorted texts of its crate.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MessageId(pub u16);

const fn precedes(a: &[u8], b: &[u8]) -> bool {
    let mut at = 0;
    while at < a.len() && at < b.len() {
        if a[at] != b[at] {
            return a[at] < b[at];
        }
        at += 1;
    }
    a.len() < b.len()
}

/// Does the work of [`text_id`] for a text with one `{}` for each of the
/// `values`. A wrong count stops the build.
pub const fn message_id(messages: &[&str], text: &str, values: usize) -> MessageId {
    let bytes = text.as_bytes();
    let (mut at, mut holes) = (1, 0);
    while at < bytes.len() {
        if bytes[at - 1] == b'{' && bytes[at] == b'}' {
            holes += 1;
        }
        at += 1;
    }
    assert!(holes == values, "each {{}} needs one value");
    text_id(messages, text)
}

/// Finds `text` in the sorted `messages`. An unknown text stops the build.
pub const fn text_id(messages: &[&str], text: &str) -> MessageId {
    let bytes = text.as_bytes();
    let (mut low, mut high) = (0, messages.len());
    while low < high {
        let middle = low + (high - low) / 2;
        if precedes(messages[middle].as_bytes(), bytes) {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    assert!(
        low < messages.len() && !precedes(bytes, messages[low].as_bytes()),
        "the packed messages do not have this text"
    );
    assert!(low <= u16::MAX as usize);
    MessageId(low as u16)
}

/// The unpacked texts of a crate, in the order of their ids.
pub type MessageTable = OnceLock<Vec<&'static str>>;

/// Returns the text of `id`. The first call unpacks `blob`, the zlib stream of
/// the texts with U+000C between them, and keeps the texts in `table`.
#[cold]
#[inline(never)]
pub fn nth_message(table: &'static MessageTable, blob: &[u8], id: MessageId) -> &'static str {
    let table = table.get_or_init(|| crate::inflate_text(blob, 0).leak().split('\u{c}').collect());
    table.get(usize::from(id.0)).copied().unwrap_or_default()
}

/// Adds `get`, which returns a text that `weavon_buildutil::messages::pack_named`
/// packed, and the constants with the indexes of the texts.
#[doc(hidden)]
#[macro_export]
macro_rules! named_texts {
    () => {
        include!(concat!(env!("OUT_DIR"), "/named_texts.rs"));

        #[inline(never)]
        pub(crate) fn get(id: usize) -> &'static str {
            static TABLE: $crate::MessageTable = $crate::MessageTable::new();
            let blob = include_bytes!(concat!(env!("OUT_DIR"), "/named_texts.zlib"));
            $crate::nth_message(&TABLE, blob, $crate::MessageId(id as u16))
        }
    };
}

/// Returns `template` with one value in place of each `{}`.
#[cold]
#[inline(never)]
pub fn format_template(template: &str, values: &[&dyn fmt::Display]) -> String {
    use fmt::Write as _;
    let mut pieces = template.split("{}");
    let mut text = pieces.next().unwrap_or_default().to_owned();
    for (value, piece) in values.iter().zip(pieces) {
        let _ = write!(text, "{value}");
        text.push_str(piece);
    }
    text
}

/// Does the work of [`format_template`] for texts, without `core::fmt`.
#[cold]
#[inline(never)]
pub fn fill_template(template: &str, values: &[&str]) -> String {
    let mut pieces = template.split("{}");
    let mut text = pieces.next().unwrap_or_default().to_owned();
    for (value, piece) in values.iter().zip(pieces) {
        text.push_str(value);
        text.push_str(piece);
    }
    text
}

/// Adds the functions of `cold!` and `say!` to the module `cold_text` of a crate.
///
/// With `str`, a plain value of `say!` is a `&str`, and a value after `display:`
/// can be any `Display`. With `display`, each value can be any `Display`.
#[doc(hidden)]
#[macro_export]
macro_rules! cold_messages {
    (str) => {
        $crate::cold_messages!(@shared);

        #[cold]
        #[inline(never)]
        pub(crate) fn filled_message(id: MessageId, values: &[&str]) -> String {
            $crate::fill_template(message(id), values)
        }

        #[cold]
        #[inline(never)]
        pub(crate) fn one(id: MessageId, value: &str) -> String {
            filled_message(id, &[value])
        }

        #[cold]
        #[inline(never)]
        pub(crate) fn two(id: MessageId, a: &str, b: &str) -> String {
            filled_message(id, &[a, b])
        }
    };
    (display) => {
        $crate::cold_messages!(@shared);

        pub(crate) use {show_one as one, show_two as two, shown_message as filled_message};
    };
    (@shared) => {
        const MESSAGES: &[&str] = include!(concat!(env!("OUT_DIR"), "/messages.rs"));

        pub(crate) use $crate::MessageId;

        pub(crate) const fn message_id(text: &str, values: usize) -> MessageId {
            $crate::message_id(MESSAGES, text, values)
        }

        #[cold]
        #[inline(never)]
        pub(crate) fn message(id: MessageId) -> &'static str {
            static TABLE: $crate::MessageTable = $crate::MessageTable::new();
            let blob = include_bytes!(concat!(env!("OUT_DIR"), "/messages.zlib"));
            $crate::nth_message(&TABLE, blob, id)
        }

        #[cold]
        #[inline(never)]
        pub(crate) fn shown_message(id: MessageId, values: &[&dyn std::fmt::Display]) -> String {
            $crate::format_template(message(id), values)
        }

        #[cold]
        #[inline(never)]
        pub(crate) fn show_one(id: MessageId, value: &dyn std::fmt::Display) -> String {
            shown_message(id, &[value])
        }

        #[cold]
        #[inline(never)]
        pub(crate) fn show_two(
            id: MessageId,
            a: &dyn std::fmt::Display,
            b: &dyn std::fmt::Display,
        ) -> String {
            shown_message(id, &[a, b])
        }

        #[cfg(test)]
        #[test]
        fn each_packed_message_is_the_text_of_its_source() {
            for (id, text) in MESSAGES.iter().enumerate() {
                assert_eq!(message(MessageId(id as u16)), *text);
            }
        }
    };
}

/// The id of a constant text.
#[doc(hidden)]
#[macro_export]
#[allow(
    clippy::crate_in_macro_def,
    reason = "each crate has its own packed messages"
)]
macro_rules! text_id {
    ($text:literal) => {
        const { crate::cold_text::message_id($text, 0) }
    };
}

/// A constant text as `&'static str`.
#[doc(hidden)]
#[macro_export]
#[allow(
    clippy::crate_in_macro_def,
    reason = "each crate has its own packed messages"
)]
macro_rules! cold {
    ($text:literal) => {
        crate::cold_text::message(const { crate::cold_text::message_id($text, 0) })
    };
}

/// A text as `String`, with one value for each `{}`.
#[doc(hidden)]
#[macro_export]
#[allow(
    clippy::crate_in_macro_def,
    reason = "each crate has its own packed messages"
)]
macro_rules! say {
    ($text:literal, display: $a:expr $(,)?) => {
        crate::cold_text::show_one(const { crate::cold_text::message_id($text, 1) }, &$a)
    };
    ($text:literal, display: $a:expr, $b:expr $(,)?) => {
        crate::cold_text::show_two(const { crate::cold_text::message_id($text, 2) }, &$a, &$b)
    };
    ($text:literal, display: $($value:expr),+ $(,)?) => {
        crate::cold_text::shown_message(
            const { crate::cold_text::message_id($text, <[&str]>::len(&[$(stringify!($value)),+])) },
            &[$(&$value),+],
        )
    };
    ($text:literal, $a:expr $(,)?) => {
        crate::cold_text::one(const { crate::cold_text::message_id($text, 1) }, &$a)
    };
    ($text:literal, $a:expr, $b:expr $(,)?) => {
        crate::cold_text::two(const { crate::cold_text::message_id($text, 2) }, &$a, &$b)
    };
    ($text:literal, $($value:expr),+ $(,)?) => {
        crate::cold_text::filled_message(
            const { crate::cold_text::message_id($text, <[&str]>::len(&[$(stringify!($value)),+])) },
            &[$(&$value),+],
        )
    };
}

#[cfg(test)]
mod tests {
    use std::io::Write as _;

    use super::*;

    const MESSAGES: &[&str] = &["", "a {} b {} c", "a {} b {} c {}", "b"];

    #[test]
    fn an_id_gives_its_text() {
        static TABLE: MessageTable = MessageTable::new();
        let mut packer = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
        packer
            .write_all(MESSAGES.join("\u{c}").as_bytes())
            .expect("a stream");
        let blob = packer.finish().expect("a stream");
        for (text, values) in [("", 0), ("a {} b {} c", 2), ("a {} b {} c {}", 3), ("b", 0)] {
            let id = message_id(MESSAGES, text, values);
            assert_eq!(nth_message(&TABLE, &blob, id), text);
        }
        assert_eq!(nth_message(&TABLE, &blob, MessageId(9)), "");
    }

    #[test]
    fn an_unknown_text_and_a_wrong_count_panic() {
        for (text, values) in [("c", 0), ("a", 0), ("b b", 0), ("a {} b {} c", 1)] {
            let found = std::panic::catch_unwind(|| message_id(MESSAGES, text, values).0);
            assert!(found.is_err(), "{text}");
        }
    }

    #[test]
    fn each_hole_takes_the_next_value() {
        assert_eq!(format_template("a {} b {} c", &[&"{}", &7]), "a {} b 7 c");
        assert_eq!(fill_template("a {} b {} c", &["{}", "7"]), "a {} b 7 c");
    }
}

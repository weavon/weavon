//! The packed texts of the messages and of the XML parts.

use std::fmt::{self, Display, Write as _};
use std::sync::OnceLock;

use crate::gather::Gather as _;
use weavon_ast::slicing::SliceExt as _;

pub(crate) const TEXTS: &[&str] = include!(concat!(env!("OUT_DIR"), "/texts.rs"));

/// The place of the next value, which is `{}` in the source.
const NEXT: char = '\u{1}';
/// The place of the first value, which is `{0}` in the source.
const FIRST: char = '\u{2}';

/// Finds `text` in `table`. The text has one `{}` for each of the `values`.
pub(crate) const fn id(table: &[&str], text: &str, values: usize) -> u16 {
    let bytes = text.as_bytes();
    let (mut at, mut holes) = (0, 0);
    while at + 1 < bytes.len() {
        if bytes[at] == b'{' && bytes[at + 1] == b'}' {
            holes += 1;
        }
        at += 1;
    }
    assert!(holes == values, "each {{}} needs one value");
    let mut id = 0;
    while !same(table[id].as_bytes(), bytes) {
        id += 1;
    }
    id as u16
}

const fn same(a: &[u8], b: &[u8]) -> bool {
    let mut at = 0;
    while at < a.len() && at < b.len() && a[at] == b[at] {
        at += 1;
    }
    at == a.len() && at == b.len()
}

/// Unpacks the LZSS-compressed text table written by `build.rs`.
#[cold]
#[inline(never)]
fn unpack(pack: &[u8]) -> Vec<&'static str> {
    let mut out = Vec::with_capacity(pack.len() * 3);
    let mut i = 0usize;
    while let Some(&flags) = pack.get(i) {
        i += 1;
        for bit in 0..8 {
            if i >= pack.len() {
                break;
            }
            if flags & (1 << bit) != 0 {
                let Some(&lo) = pack.get(i) else { break };
                let Some(&hi) = pack.get(i + 1) else { break };
                i += 2;
                let code = u16::from_le_bytes([lo, hi]);
                let dist = usize::from(code >> 4) + 1;
                let mut len = usize::from(code & 0xF) + 3;
                if len == 18 {
                    let Some(&extra) = pack.get(i) else { break };
                    i += 1;
                    len += usize::from(extra);
                }
                let start = out.len().saturating_sub(dist);
                for k in 0..len {
                    let b = *out.at(start + k);
                    out.push(b);
                }
            } else {
                out.push(*pack.at(i));
                i += 1;
            }
        }
    }
    String::from_utf8(out)
        .unwrap_or_default()
        .leak()
        .split('\0')
        .gather()
}

/// Returns the unpacked static text for `id`.
#[inline(never)]
pub(crate) fn xml(id: u16) -> &'static str {
    static ALL: OnceLock<Vec<&str>> = OnceLock::new();
    let pack = include_bytes!(concat!(env!("OUT_DIR"), "/texts.bin"));
    ALL.get_or_init(|| unpack(pack)).at(usize::from(id))
}

#[inline(never)]
pub(crate) fn list_pos(list: &str, needle: &str) -> Option<usize> {
    list.split('|').position(|item| item == needle)
}

#[inline(never)]
pub(crate) fn list_has(list: &str, needle: &str) -> bool {
    list_pos(list, needle).is_some()
}

#[inline(never)]
pub(crate) fn list_pos_ci(list: &str, needle: &str) -> Option<usize> {
    list.split('|')
        .position(|item| item.eq_ignore_ascii_case(needle))
}

#[inline(never)]
pub(crate) fn list_find<'a>(list: &'a str, needle: &str) -> Option<&'a str> {
    list.split('|').find(|&item| item == needle)
}

#[inline(never)]
pub(crate) fn list_nth(list: &str, sep: char, idx: usize) -> Option<&str> {
    list.split(sep).nth(idx)
}

fn fill(out: &mut String, mut text: &str, values: &[&dyn Display]) {
    let mut next = values.iter();
    while let Some(at) = text.find([NEXT, FIRST]) {
        let (before, hole) = text.split_at(at);
        out.push_str(before);
        text = hole.at(1..);
        let value = if hole.starts_with(NEXT) {
            next.next()
        } else {
            values.first()
        };
        if let Some(value) = value {
            let _ = write!(out, "{value}");
        }
    }
    out.push_str(text);
}

/// The text of the message `id` with a value for each `{}`.
#[cold]
#[inline(never)]
pub(crate) fn said(id: u16, values: &[&dyn Display]) -> String {
    let mut out = String::new();
    fill(&mut out, xml(id), values);
    out
}

/// Adds the XML text `id` with a value for each `{}`.
pub(crate) fn push_xml(out: &mut String, id: u16, values: &[&dyn Display]) {
    fill(out, xml(id), values);
}

/// Shows a text in quotation marks, with the escapes of Rust.
pub(crate) struct Quoted<'a>(pub(crate) &'a str);

impl Display for Quoted<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.0, f)
    }
}

macro_rules! text_id {
    ($text:literal $(, $value:expr)*) => {
        const {
            $crate::texts::id(
                $crate::texts::TEXTS,
                $text,
                <[&str]>::len(&[$(stringify!($value)),*]),
            )
        }
    };
}

/// A constant XML text.
macro_rules! xml {
    ($text:literal) => {
        $crate::texts::xml(text_id!($text))
    };
}

/// Adds an XML text to a `String`. Each `{}` takes the next value and each
/// `{0}` repeats the first value.
macro_rules! fill {
    ($out:expr, $text:literal $(, $value:expr)* $(,)?) => {
        $crate::texts::push_xml(
            $out,
            text_id!($text $(, $value)*),
            &[$(&$value),*],
        )
    };
}

/// A `String` with the XML text of [`fill!`].
macro_rules! filled {
    ($text:literal $(, $value:expr)* $(,)?) => {{
        let mut out = String::new();
        fill!(&mut out, $text $(, $value)*);
        out
    }};
}

/// The text of a message with a value for each `{}`.
macro_rules! say {
    ($text:literal $(, $value:expr)* $(,)?) => {
        $crate::texts::said(text_id!($text $(, $value)*), &[$(&$value),*])
    };
}

/// An [`EditError`](crate::edit::EditError) of a kind with a message.
macro_rules! edit_err {
    ($kind:ident, $text:literal $(, $value:expr)* $(,)?) => {
        $crate::edit::EditError::said(
            $crate::edit::EditErrorKind::$kind,
            text_id!($text $(, $value)*),
            &[$(&$value),*],
        )
    };
}

/// A [`ChartError`](crate::charts::ChartError) of a kind with a message.
macro_rules! chart_err {
    ($kind:ident, $text:literal $(, $value:expr)* $(,)?) => {
        $crate::charts::ChartError::said(
            $crate::charts::ChartErrorKind::$kind,
            text_id!($text $(, $value)*),
            &[$(&$value),*],
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_packs_hold_each_text_of_the_sources() {
        for (id, expected) in TEXTS.iter().enumerate() {
            let mut shown = String::new();
            fill(&mut shown, xml(id as u16), &[&"{}" as &dyn Display; 32]);
            assert_eq!(shown, expected.replace("{0}", "{}"));
        }
    }

    #[test]
    fn each_place_takes_its_value() {
        assert_eq!(
            say!("The text {} occurs {} times, not once", Quoted("a\"b"), 7),
            r#"The text "a\"b" occurs 7 times, not once"#
        );
        let mut out = String::from("<");
        fill(&mut out, "\u{1}:a \u{2}:b=\u{1}", &[&"p", &3]);
        assert_eq!(out, "<p:a p:b=3");
    }
}

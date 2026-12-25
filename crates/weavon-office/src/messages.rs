//! The packed texts of the messages of the edits and the charts.

use std::fmt::{self, Display, Write as _};

use weavon_ast::slicing::SliceExt as _;

const TEXTS: &[&str] = include!(concat!(env!("OUT_DIR"), "/messages.rs"));

/// The number of literal codes, the byte of each literal code, the two parts
/// of each other code, then the codes of each text with a zero at its end.
static PACK: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/messages.bin"));

const HOLE: u8 = 1;

#[derive(Clone, Copy)]
pub(crate) struct MessageId(u16);

impl MessageId {
    /// Finds the message `text`, which has one `{}` for each of the `values`.
    pub(crate) const fn new(text: &str, values: usize) -> Self {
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
        while !same(TEXTS[id].as_bytes(), bytes) {
            id += 1;
        }
        MessageId(id as u16)
    }
}

const fn same(a: &[u8], b: &[u8]) -> bool {
    let mut at = 0;
    while at < a.len() && at < b.len() && a[at] == b[at] {
        at += 1;
    }
    at == a.len() && at == b.len()
}

fn unpack(out: &mut String, code: u8, values: &mut std::slice::Iter<'_, &dyn Display>) {
    let (literals, table) = PACK.split_first().unwrap_or((&0, &[]));
    if let Some(pair) = code.checked_sub(*literals) {
        let at = usize::from(*literals) + 2 * usize::from(pair);
        for &part in table.at(at..at + 2) {
            unpack(out, part, values);
        }
    } else {
        match *table.at(usize::from(code)) {
            HOLE => {
                if let Some(value) = values.next() {
                    let _ = write!(out, "{value}");
                }
            }
            byte => out.push(char::from(byte)),
        }
    }
}

/// The text of the message `id` with a value for each `{}`.
#[cold]
#[inline(never)]
pub(crate) fn text(id: MessageId, values: &[&dyn Display]) -> String {
    let literals = usize::from(*PACK.at(0));
    let texts = PACK.at(1 + literals + 2 * (256 - literals)..);
    let mut out = String::new();
    let mut values = values.iter();
    let codes = texts.split(|&code| code == 0).nth(usize::from(id.0));
    for &code in codes.unwrap_or_default() {
        unpack(&mut out, code, &mut values);
    }
    out
}

/// Shows a text in quotation marks, with the escapes of Rust.
pub(crate) struct Quoted<'a>(pub(crate) &'a str);

impl Display for Quoted<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.0, f)
    }
}

macro_rules! message_id {
    ($text:literal $(, $value:expr)*) => {
        const { $crate::messages::MessageId::new($text, <[&str]>::len(&[$(stringify!($value)),*])) }
    };
}

/// The text of a message with a value for each `{}`.
macro_rules! say {
    ($text:literal $(, $value:expr)* $(,)?) => {
        $crate::messages::text(message_id!($text $(, $value)*), &[$(&$value),*])
    };
}

/// An [`EditError`](crate::edit::EditError) of a kind with a message.
macro_rules! edit_err {
    ($kind:ident, $text:literal $(, $value:expr)* $(,)?) => {
        $crate::edit::EditError::said(
            $crate::edit::EditErrorKind::$kind,
            message_id!($text $(, $value)*),
            &[$(&$value),*],
        )
    };
}

/// A [`ChartError`](crate::charts::ChartError) of a kind with a message.
macro_rules! chart_err {
    ($kind:ident, $text:literal $(, $value:expr)* $(,)?) => {
        $crate::charts::ChartError::said(
            $crate::charts::ChartErrorKind::$kind,
            message_id!($text $(, $value)*),
            &[$(&$value),*],
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pack_holds_each_text_of_the_sources() {
        for (id, expected) in TEXTS.iter().enumerate() {
            let holes = vec![&"{}" as &dyn Display; expected.matches("{}").count()];
            assert_eq!(text(MessageId(id as u16), &holes), *expected);
        }
    }

    #[test]
    fn each_hole_takes_the_next_value() {
        assert_eq!(
            say!("The text {} occurs {} times, not once", Quoted("a\"b"), 7),
            r#"The text "a\"b" occurs 7 times, not once"#
        );
    }
}

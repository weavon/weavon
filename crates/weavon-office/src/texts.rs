//! The packed texts of the messages and of the XML parts.

use std::fmt::{self, Display, Write as _};
use std::sync::OnceLock;

use weavon_ast::slicing::SliceExt as _;

pub(crate) const MESSAGES: &[&str] = include!(concat!(env!("OUT_DIR"), "/messages.rs"));
pub(crate) const XML: &[&str] = include!(concat!(env!("OUT_DIR"), "/xml.rs"));

/// The place of the next value, which is `{}` in the source.
const NEXT: char = '\u{1}';
/// The place of the first value, which is `{0}` in the source.
const FIRST: char = '\u{2}';

/// Returns the text at `index` of the messages, then the XML texts.
fn text(index: usize) -> &'static str {
    static PACK: OnceLock<String> = OnceLock::new();
    static TEXTS: OnceLock<Vec<&str>> = OnceLock::new();
    let texts = TEXTS.get_or_init(|| {
        let pack = include_bytes!(concat!(env!("OUT_DIR"), "/texts.zlib"));
        PACK.get_or_init(|| weavon_data::inflate_text(pack, 0))
            .split('\0')
            .collect()
    });
    texts.get(index).copied().unwrap_or_default()
}

#[cold]
#[inline(never)]
pub(crate) fn message(id: u16) -> &'static str {
    text(usize::from(id))
}

/// The XML text `id`. The macro [`xml!`] calls it.
pub(crate) fn xml(id: u16) -> &'static str {
    text(MESSAGES.len() + usize::from(id))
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
    fill(&mut out, message(id), values);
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
    ($table:ident, $text:literal $(, $value:expr)*) => {
        const {
            weavon_data::message_id(
                $crate::texts::$table,
                $text,
                <[&str]>::len(&[$(stringify!($value)),*]),
            )
            .0
        }
    };
}

/// A constant XML text.
macro_rules! xml {
    ($text:literal) => {
        $crate::texts::xml(text_id!(XML, $text))
    };
}

/// Adds an XML text to a `String`. Each `{}` takes the next value and each
/// `{0}` repeats the first value.
macro_rules! fill {
    ($out:expr, $text:literal $(, $value:expr)* $(,)?) => {
        $crate::texts::push_xml(
            $out,
            text_id!(XML, $text $(, $value)*),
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

/// A constant cold message as `&'static str`.
macro_rules! cold {
    ($text:literal) => {
        $crate::texts::message(text_id!(MESSAGES, $text))
    };
}

/// The text of a message with a value for each `{}`.
macro_rules! say {
    ($text:literal $(, $value:expr)* $(,)?) => {
        $crate::texts::said(text_id!(MESSAGES, $text $(, $value)*), &[$(&$value),*])
    };
}

/// An [`EditError`](crate::edit::EditError) of a kind with a message.
macro_rules! edit_err {
    ($kind:ident, $text:literal $(, $value:expr)* $(,)?) => {
        $crate::edit::EditError::said(
            $crate::edit::EditErrorKind::$kind,
            text_id!(MESSAGES, $text $(, $value)*),
            &[$(&$value),*],
        )
    };
}

/// A [`ChartError`](crate::charts::ChartError) of a kind with a message.
macro_rules! chart_err {
    ($kind:ident, $text:literal $(, $value:expr)* $(,)?) => {
        $crate::charts::ChartError::said(
            $crate::charts::ChartErrorKind::$kind,
            text_id!(MESSAGES, $text $(, $value)*),
            &[$(&$value),*],
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_packs_hold_each_text_of_the_sources() {
        for (table, text) in [(MESSAGES, message as fn(u16) -> &'static str), (XML, xml)] {
            for (id, expected) in table.iter().enumerate() {
                let mut shown = String::new();
                fill(&mut shown, text(id as u16), &[&"{}" as &dyn Display; 32]);
                assert_eq!(shown, expected.replace("{0}", "{}"));
            }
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

//! BWT-packed cold error, warning, and diagnostic message pool.

use std::fmt;
use std::sync::OnceLock;

use weavon_ast::Text;

static MESSAGE_BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/messages.bwt"));

const MESSAGES: &[&str] = include!(concat!(env!("OUT_DIR"), "/messages.rs"));

#[derive(Clone, Copy)]
pub(crate) struct MessageId(u16);

#[inline]
pub(crate) const fn message_id(text: &str, values: usize) -> MessageId {
    let bytes = text.as_bytes();
    let mut i = 0;
    let mut holes = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b'{' && bytes[i + 1] == b'}' {
            holes += 1;
            i += 2;
        } else {
            i += 1;
        }
    }
    assert!(holes == values, "each {{}} needs one value");
    let mut low = 0;
    let mut high = MESSAGES.len();
    while low < high {
        let mid = low + (high - low) / 2;
        let cand = MESSAGES[mid].as_bytes();
        let mut k = 0;
        let less = loop {
            if k == cand.len() || k == bytes.len() {
                break cand.len() < bytes.len();
            }
            if cand[k] != bytes[k] {
                break cand[k] < bytes[k];
            }
            k += 1;
        };
        if less {
            low = mid + 1;
        } else {
            high = mid;
        }
    }
    assert!(low < MESSAGES.len(), "build.rs did not find this text");
    let found = MESSAGES[low].as_bytes();
    assert!(
        found.len() == bytes.len(),
        "build.rs did not find this text"
    );
    let mut k = 0;
    while k < bytes.len() {
        assert!(found[k] == bytes[k], "build.rs did not find this text");
        k += 1;
    }
    assert!(low <= u16::MAX as usize);
    MessageId(low as u16)
}

#[cold]
#[inline(never)]
pub(crate) fn message(id: MessageId) -> &'static str {
    static TEXT: OnceLock<String> = OnceLock::new();
    let all = TEXT.get_or_init(|| {
        crate::decompress_bwt(MESSAGE_BLOB)
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .unwrap_or_default()
    });
    all.split('\u{c}')
        .nth(usize::from(id.0))
        .unwrap_or_default()
}

#[cold]
#[inline(never)]
pub(crate) fn filled_message(id: MessageId, values: &[&str]) -> String {
    let mut rest = message(id);
    let extra: usize = values.iter().map(|v| v.len()).sum();
    let mut out = String::with_capacity(rest.len() + extra);
    for &value in values {
        let Some((head, tail)) = rest.split_once("{}") else {
            break;
        };
        out.push_str(head);
        out.push_str(value);
        rest = tail;
    }
    out.push_str(rest);
    out
}

#[cold]
#[inline(never)]
pub(crate) fn filled_text(id: MessageId, values: &[&str]) -> Text {
    crate::shared::text_owned(filled_message(id, values))
}

#[cold]
#[inline(never)]
pub(crate) fn shown_message(id: MessageId, values: &[&dyn fmt::Display]) -> String {
    use fmt::Write as _;
    let mut pieces = message(id).split("{}");
    let mut text = pieces.next().unwrap_or_default().to_owned();
    for (value, piece) in values.iter().zip(pieces) {
        let _ = write!(text, "{value}");
        text.push_str(piece);
    }
    text
}

#[cold]
#[inline(never)]
pub(crate) fn shown_text(id: MessageId, values: &[&dyn fmt::Display]) -> Text {
    crate::shared::text_owned(shown_message(id, values))
}

#[cold]
#[inline(never)]
pub(crate) fn write_str_message(
    f: &mut fmt::Formatter<'_>,
    id: MessageId,
    values: &[&str],
) -> fmt::Result {
    let mut pieces = message(id).split("{}");
    f.write_str(pieces.next().unwrap_or_default())?;
    for (value, piece) in values.iter().zip(pieces) {
        f.write_str(value)?;
        f.write_str(piece)?;
    }
    Ok(())
}

#[cold]
#[inline(never)]
pub(crate) fn write_display_message(
    f: &mut fmt::Formatter<'_>,
    id: MessageId,
    values: &[&dyn fmt::Display],
) -> fmt::Result {
    let mut pieces = message(id).split("{}");
    f.write_str(pieces.next().unwrap_or_default())?;
    for (value, piece) in values.iter().zip(pieces) {
        value.fmt(f)?;
        f.write_str(piece)?;
    }
    Ok(())
}

/// Formats a string slice with [`fmt::Debug`] inside a [`fmt::Display`] slot.
pub(crate) struct Quoted<'a>(pub(crate) &'a str);

impl fmt::Display for Quoted<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(self.0, f)
    }
}

macro_rules! cold {
    ($text:literal) => {
        $crate::cold_text::message(const { $crate::cold_text::message_id($text, 0) })
    };
}

macro_rules! say {
    ($text:literal, display: $($value:expr),+ $(,)?) => {
        $crate::cold_text::shown_message(
            const { $crate::cold_text::message_id($text, [$(stringify!($value)),+].len()) },
            &[$(&$value),+],
        )
    };
    ($text:literal, $($value:expr),+ $(,)?) => {
        $crate::cold_text::filled_message(
            const { $crate::cold_text::message_id($text, [$(stringify!($value)),+].len()) },
            &[$($value),+],
        )
    };
}

macro_rules! say_text {
    ($text:literal, display: $($value:expr),+ $(,)?) => {
        $crate::cold_text::shown_text(
            const { $crate::cold_text::message_id($text, [$(stringify!($value)),+].len()) },
            &[$(&$value),+],
        )
    };
    ($text:literal, $($value:expr),+ $(,)?) => {
        $crate::cold_text::filled_text(
            const { $crate::cold_text::message_id($text, [$(stringify!($value)),+].len()) },
            &[$($value),+],
        )
    };
}

macro_rules! fmt_cold {
    ($f:expr, $text:literal) => {
        $f.write_str($crate::cold_text::message(
            const { $crate::cold_text::message_id($text, 0) },
        ))
    };
}

macro_rules! fmt_say {
    ($f:expr, $text:literal, display: $($value:expr),+ $(,)?) => {
        $crate::cold_text::write_display_message(
            $f,
            const { $crate::cold_text::message_id($text, [$(stringify!($value)),+].len()) },
            &[$(&$value),+],
        )
    };
    ($f:expr, $text:literal, $($value:expr),+ $(,)?) => {
        $crate::cold_text::write_str_message(
            $f,
            const { $crate::cold_text::message_id($text, [$(stringify!($value)),+].len()) },
            &[$($value),+],
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn packed_messages_match_source_literals() {
        for (id, text) in MESSAGES.iter().enumerate() {
            assert_eq!(message(MessageId(id as u16)), *text);
        }
    }
}

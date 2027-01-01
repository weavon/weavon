//! The cold messages of this crate.

use std::fmt;

use weavon_ast::Text;

weavon_data::cold_messages!(str);

#[cold]
#[inline(never)]
pub(crate) fn filled_text(id: MessageId, values: &[&str]) -> Text {
    crate::shared::text_owned(filled_message(id, values))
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

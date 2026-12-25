//! The messages of this crate. `build.rs` packs each text that a macro of this
//! file names.

use std::fmt::{Display, Write as _};

use crate::cold_tables;

/// The texts of the pool in their order. Only the compiler reads them.
const MESSAGES: &[&str] = include!(concat!(env!("OUT_DIR"), "/messages.rs"));

/// The start of a text in the pool. A text ends at a form feed.
#[derive(Clone, Copy)]
pub(crate) struct Message(u16);

impl Message {
    pub(crate) const fn find(text: &str) -> Self {
        let text = text.as_bytes();
        let (mut index, mut start) = (0, 0);
        loop {
            assert!(index < MESSAGES.len(), "build.rs did not find this text");
            let known = MESSAGES[index].as_bytes();
            let mut same = 0;
            while same < known.len() && same < text.len() && known[same] == text[same] {
                same += 1;
            }
            if same == known.len() && same == text.len() {
                assert!(start <= u16::MAX as usize, "the pool is too large");
                return Self(start as u16);
            }
            start += known.len() + 1;
            index += 1;
        }
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn text(self) -> &'static str {
        let pool = cold_tables::bytes(cold_tables::MESSAGES);
        let rest = pool.get(usize::from(self.0)..).unwrap_or_default();
        let end = rest.iter().position(|&byte| byte == b'\x0c');
        std::str::from_utf8(&rest[..end.unwrap_or(rest.len())]).unwrap_or_default()
    }

    /// The text with one value in place of each `{}`.
    #[cold]
    #[inline(never)]
    pub(crate) fn with(self, values: &[&dyn Display]) -> String {
        let mut pieces = self.text().split("{}");
        let mut text = pieces.next().unwrap_or_default().to_owned();
        for (value, piece) in values.iter().zip(pieces) {
            let _ = write!(text, "{value}{piece}");
        }
        text
    }
}

impl From<Message> for String {
    fn from(message: Message) -> Self {
        message.with(&[])
    }
}

/// A text of the pool as [`Message`].
macro_rules! note {
    ($text:literal) => {
        const { $crate::messages::Message::find($text) }
    };
}

/// A text of the pool as `&'static str`.
macro_rules! cold {
    ($text:literal) => {
        note!($text).text()
    };
}

/// A text of the pool as `String`, with one value for each `{}`.
macro_rules! say {
    ($text:literal $(, $value:expr)* $(,)?) => {
        note!($text).with(&[$(&$value),*])
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_pool_has_the_texts_of_the_sources() {
        assert!(MESSAGES.len() > 100);
        for text in MESSAGES {
            assert_eq!(Message::find(text).text(), *text);
        }
    }

    #[test]
    fn each_hole_takes_the_next_value() {
        let holes = |text: &&&str| text.matches("{}").count() == 2;
        let text = MESSAGES.iter().find(holes).expect("a text with two holes");
        let (start, rest) = text.split_once("{}").expect("a hole");
        let (middle, end) = rest.split_once("{}").expect("a hole");
        assert_eq!(
            Message::find(text).with(&[&"{}", &7]),
            [start, "{}", middle, "7", end].concat()
        );
    }
}

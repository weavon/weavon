//! The messages of this crate. `build.rs` packs each text that a macro of this
//! file names.

use std::fmt::Display;

use weavon_data::MessageId;

/// The texts of the pool in their order. Only the compiler reads them.
const MESSAGES: &[&str] = include!(concat!(env!("OUT_DIR"), "/messages.rs"));

/// A text of the pool.
#[derive(Clone, Copy)]
pub(crate) struct Message(MessageId);

impl Message {
    pub(crate) const fn find(text: &str) -> Self {
        Self(weavon_data::text_id(MESSAGES, text))
    }

    #[cold]
    #[inline(never)]
    pub(crate) fn text(self) -> &'static str {
        static TABLE: weavon_data::MessageTable = weavon_data::MessageTable::new();
        let blob = include_bytes!(concat!(env!("OUT_DIR"), "/messages.zlib"));
        weavon_data::nth_message(&TABLE, blob, self.0)
    }

    /// The text with one value in place of each `{}`.
    #[cold]
    #[inline(never)]
    pub(crate) fn with(self, values: &[&dyn Display]) -> String {
        weavon_data::format_template(self.text(), values)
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

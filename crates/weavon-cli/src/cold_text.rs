//! Re-exports CLI cold static texts from `weavon_data::cold` and local LZMA-packed
//! CLI help/template/preview texts decoded lazily via `weavon_data::lzma_decompress_prefix`.

use std::sync::OnceLock;

pub(crate) use weavon_data::cold::get;
pub(crate) const BATCH_BOOK_HTML: usize = weavon_data::cold::PROGRAM_BATCH_BOOK_HTML;
pub(crate) const GIT_SETUP_CHECK: usize = weavon_data::cold::PROGRAM_GIT_SETUP_CHECK;
pub(crate) const INFO_COMPLETION_BASH: usize = weavon_data::cold::PROGRAM_INFO_COMPLETION_BASH;
pub(crate) const INFO_COMPLETION_ZSH: usize = weavon_data::cold::PROGRAM_INFO_COMPLETION_ZSH;
pub(crate) const INFO_EXTENSION_ORDER: usize = weavon_data::cold::PROGRAM_INFO_EXTENSION_ORDER;
pub(crate) const INFO_HIGHLIGHT_LANGUAGES: usize =
    weavon_data::cold::PROGRAM_INFO_HIGHLIGHT_LANGUAGES;
pub(crate) const INFO_INPUT_FORMATS: usize = weavon_data::cold::PROGRAM_INFO_INPUT_FORMATS;
pub(crate) const INFO_OUTPUT_FORMATS: usize = weavon_data::cold::PROGRAM_INFO_OUTPUT_FORMATS;

#[cfg(feature = "server")]
pub(crate) const LOCAL_PREVIEW_CSS: usize = 0;
pub(crate) const LOCAL_INIT_STARTER: usize = 1;
pub(crate) const LOCAL_INIT_PAPER: usize = 2;
pub(crate) const LOCAL_INIT_RESUME: usize = 3;
pub(crate) const LOCAL_INIT_BOOK: usize = 4;
pub(crate) const LOCAL_INIT_SLIDES: usize = 5;
pub(crate) const LOCAL_INIT_INVOICE: usize = 6;
pub(crate) const LOCAL_INIT_REPORT: usize = 7;
pub(crate) const LOCAL_AGENT_HELP: usize = 8;

include!(concat!(env!("OUT_DIR"), "/cli_bundle.rs"));

static CLI_BUNDLE: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/cli_bundle.lzma"));

#[inline(never)]
fn decode(cell: &'static OnceLock<String>, limit: usize) -> &'static str {
    cell.get_or_init(|| {
        weavon_data::lzma_decompress_prefix(CLI_BUNDLE, limit)
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .unwrap_or_default()
    })
}

#[inline(never)]
fn bundle() -> &'static str {
    static FULL: OnceLock<String> = OnceLock::new();
    decode(&FULL, usize::MAX)
}

#[inline(never)]
pub(crate) fn complete_topics() -> &'static str {
    static FAST: OnceLock<String> = OnceLock::new();
    decode(&FAST, COMPLETE_END)
}

#[inline(never)]
pub(crate) fn command_topics() -> &'static str {
    bundle().get(COMMANDS_RANGE).unwrap_or_default()
}

#[inline(never)]
pub(crate) fn licenses() -> &'static str {
    bundle().get(LICENSES_START..).unwrap_or_default()
}

#[inline(never)]
pub(crate) fn local(index: usize) -> &'static str {
    bundle()
        .get(LOCAL_RANGE)
        .unwrap_or_default()
        .split('\u{c}')
        .nth(index)
        .unwrap_or_default()
}

const MESSAGES: &[&str] = include!(concat!(env!("OUT_DIR"), "/messages.rs"));

#[inline]
const fn precedes(a: &[u8], b: &[u8]) -> bool {
    let mut i = 0;
    while i < a.len() && i < b.len() {
        if a[i] != b[i] {
            return a[i] < b[i];
        }
        i += 1;
    }
    a.len() < b.len()
}

#[derive(Clone, Copy)]
pub(crate) struct MessageId(pub(crate) u16);

#[inline]
pub(crate) const fn message_id(text: &str, values: usize) -> MessageId {
    let bytes = text.as_bytes();
    let (mut i, mut holes) = (0, 0);
    while i + 1 < bytes.len() {
        if bytes[i] == b'{' && bytes[i + 1] == b'}' {
            holes += 1;
        }
        i += 1;
    }
    assert!(holes == values, "each {{}} needs one value");
    let (mut low, mut high) = (0, MESSAGES.len());
    while low < high {
        let middle = (low + high) / 2;
        if precedes(MESSAGES[middle].as_bytes(), bytes) {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    assert!(
        low < MESSAGES.len() && !precedes(bytes, MESSAGES[low].as_bytes()),
        "build.rs did not find this text"
    );
    assert!(low <= u16::MAX as usize);
    MessageId(low as u16)
}

#[cold]
#[inline(never)]
pub(crate) fn message(id: MessageId) -> &'static str {
    bundle()
        .get(MESSAGES_RANGE)
        .unwrap_or_default()
        .split('\u{c}')
        .nth(usize::from(id.0))
        .unwrap_or_default()
}

#[cold]
#[inline(never)]
pub(crate) fn filled_message(id: MessageId, values: &[&str]) -> String {
    let mut pieces = message(id).split("{}");
    let mut text = pieces.next().unwrap_or_default().to_owned();
    for (value, piece) in values.iter().zip(pieces) {
        text.push_str(value);
        text.push_str(piece);
    }
    text
}

#[cold]
#[inline(never)]
pub(crate) fn shown_message(id: MessageId, values: &[&dyn std::fmt::Display]) -> String {
    use std::fmt::Write as _;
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
pub(crate) fn one(id: MessageId, value: &str) -> String {
    filled_message(id, &[value])
}

#[cold]
#[inline(never)]
pub(crate) fn two(id: MessageId, a: &str, b: &str) -> String {
    filled_message(id, &[a, b])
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

macro_rules! text_id {
    ($text:literal) => {
        const { $crate::cold_text::message_id($text, 0) }
    };
}

macro_rules! cold {
    ($text:literal) => {
        $crate::cold_text::message(text_id!($text))
    };
}

macro_rules! say {
    ($text:literal, display: $a:expr $(,)?) => {
        $crate::cold_text::show_one(const { $crate::cold_text::message_id($text, 1) }, &$a)
    };
    ($text:literal, display: $a:expr, $b:expr $(,)?) => {
        $crate::cold_text::show_two(const { $crate::cold_text::message_id($text, 2) }, &$a, &$b)
    };
    ($text:literal, display: $($value:expr),+ $(,)?) => {
        $crate::cold_text::shown_message(
            const { $crate::cold_text::message_id($text, [$(stringify!($value)),+].len()) },
            &[$(&$value),+],
        )
    };
    ($text:literal, $a:expr $(,)?) => {
        $crate::cold_text::one(const { $crate::cold_text::message_id($text, 1) }, &$a)
    };
    ($text:literal, $a:expr, $b:expr $(,)?) => {
        $crate::cold_text::two(const { $crate::cold_text::message_id($text, 2) }, &$a, &$b)
    };
    ($text:literal, $($value:expr),+ $(,)?) => {
        $crate::cold_text::filled_message(
            const { $crate::cold_text::message_id($text, [$(stringify!($value)),+].len()) },
            &[$(&$value),+],
        )
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_packed_messages_are_the_texts_of_the_sources() {
        for (id, text) in MESSAGES.iter().enumerate() {
            assert_eq!(message(MessageId(id as u16)), *text);
        }
    }

    #[test]
    fn each_hole_takes_the_next_value() {
        let id = MESSAGES
            .iter()
            .position(|text| text.matches("{}").count() == 2);
        let id = id.expect("a message with two holes");
        let (a, rest) = MESSAGES[id].split_once("{}").expect("a hole");
        let (b, c) = rest.split_once("{}").expect("a hole");
        assert_eq!(
            shown_message(MessageId(id as u16), &[&"{}", &7]),
            [a, "{}", b, "7", c].concat()
        );
    }
}

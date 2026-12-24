//! Re-exports CLI cold static texts from `weavon_data::cold` and local BWT-packed
//! CLI help/template/preview texts decoded lazily via `weavon::decompress_bwt`.

use crate::lists::CollectVec as _;
use std::sync::OnceLock;

pub(crate) use weavon_data::cold::get;
pub(crate) const BATCH_BOOK_HTML: usize = weavon_data::cold::CLI_BATCH_BOOK_HTML;
pub(crate) const COMPLETIONS_BASH: usize = weavon_data::cold::CLI_COMPLETIONS_BASH;
pub(crate) const COMPLETIONS_PS1: usize = weavon_data::cold::CLI_COMPLETIONS_PS1;
pub(crate) const COMPLETIONS_ZSH: usize = weavon_data::cold::CLI_COMPLETIONS_ZSH;
pub(crate) const GIT_SETUP_CHECK: usize = weavon_data::cold::CLI_GIT_SETUP_CHECK;
pub(crate) const INFO_COMPLETION_BASH: usize = weavon_data::cold::CLI_INFO_COMPLETION_BASH;
pub(crate) const INFO_COMPLETION_ZSH: usize = weavon_data::cold::CLI_INFO_COMPLETION_ZSH;
pub(crate) const INFO_EXTENSION_ORDER: usize = weavon_data::cold::CLI_INFO_EXTENSION_ORDER;
pub(crate) const INFO_HIGHLIGHT_LANGUAGES: usize = weavon_data::cold::CLI_INFO_HIGHLIGHT_LANGUAGES;
pub(crate) const INFO_INPUT_FORMATS: usize = weavon_data::cold::CLI_INFO_INPUT_FORMATS;
pub(crate) const INFO_OUTPUT_FORMATS: usize = weavon_data::cold::CLI_INFO_OUTPUT_FORMATS;
#[cfg(feature = "server")]
pub(crate) const LIB_NATIVE_SERVER_HELP: usize = weavon_data::cold::CLI_LIB_NATIVE_SERVER_HELP;
pub(crate) const SUBCOMMAND_SUMMARIES: usize = weavon_data::cold::CLI_SUBCOMMAND_SUMMARIES;
pub(crate) const USAGE_AUDIT: usize = weavon_data::cold::CLI_USAGE_AUDIT;
pub(crate) const USAGE_CHUNK: usize = weavon_data::cold::CLI_USAGE_CHUNK;
pub(crate) const USAGE_COMPLETIONS: usize = weavon_data::cold::CLI_USAGE_COMPLETIONS;
pub(crate) const USAGE_DOCTOR: usize = weavon_data::cold::CLI_USAGE_DOCTOR;
pub(crate) const USAGE_EXTRACT: usize = weavon_data::cold::CLI_USAGE_EXTRACT;
pub(crate) const USAGE_FMT: usize = weavon_data::cold::CLI_USAGE_FMT;
pub(crate) const USAGE_GIT_SETUP: usize = weavon_data::cold::CLI_USAGE_GIT_SETUP;
pub(crate) const USAGE_INIT: usize = weavon_data::cold::CLI_USAGE_INIT;
pub(crate) const USAGE_INSPECT: usize = weavon_data::cold::CLI_USAGE_INSPECT;
pub(crate) const USAGE_LINT: usize = weavon_data::cold::CLI_USAGE_LINT;
pub(crate) const USAGE_LSP: usize = weavon_data::cold::CLI_USAGE_LSP;
pub(crate) const USAGE_MCP: usize = weavon_data::cold::CLI_USAGE_MCP;
pub(crate) const USAGE_PREVIEW: usize = weavon_data::cold::CLI_USAGE_PREVIEW;
pub(crate) const USAGE_REDACT: usize = weavon_data::cold::CLI_USAGE_REDACT;
pub(crate) const USAGE_SETUP: usize = weavon_data::cold::CLI_USAGE_SETUP;
pub(crate) const USAGE_WATCH: usize = weavon_data::cold::CLI_USAGE_WATCH;

pub(crate) const LOCAL_USAGE_BATCH: usize = 0;
pub(crate) const LOCAL_USAGE_MERGE: usize = 1;
pub(crate) const LOCAL_USAGE_DIFF: usize = 2;
pub(crate) const LOCAL_NATIVE_HELP_START: usize = 3;
pub(crate) const LOCAL_NATIVE_HELP_FOOTER: usize = 4;
pub(crate) const LOCAL_NATIVE_OPTIONS_HELP: usize = 5;
#[cfg(feature = "server")]
pub(crate) const LOCAL_PREVIEW_CSS: usize = 6;
#[cfg(feature = "server")]
pub(crate) const LOCAL_PREVIEW_SHELL: usize = 7;
#[cfg(feature = "server")]
pub(crate) const LOCAL_PREVIEW_SCRIPT: usize = 8;
pub(crate) const LOCAL_INIT_STARTER: usize = 9;
pub(crate) const LOCAL_INIT_PAPER: usize = 10;
pub(crate) const LOCAL_INIT_RESUME: usize = 11;
pub(crate) const LOCAL_INIT_BOOK: usize = 12;
pub(crate) const LOCAL_INIT_SLIDES: usize = 13;
pub(crate) const LOCAL_INIT_INVOICE: usize = 14;
pub(crate) const LOCAL_INIT_REPORT: usize = 15;
pub(crate) const LOCAL_USAGE_CHECK: usize = 16;
pub(crate) const LOCAL_USAGE_TRUST: usize = 17;
pub(crate) const LOCAL_CONVERT_HELP: usize = 18;

static LOCAL_BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/cli_cold.bwt"));

/// The text number `index` of a packed list, which stays unpacked after the first use.
fn unpacked(cell: &'static OnceLock<String>, blob: &[u8], index: usize) -> &'static str {
    let all = cell.get_or_init(|| {
        weavon::decompress_bwt(blob)
            .and_then(|bytes| String::from_utf8(bytes).ok())
            .unwrap_or_default()
    });
    all.split('\u{c}').nth(index).unwrap_or_default()
}

#[inline(never)]
pub(crate) fn local(index: usize) -> &'static str {
    static TEXT: OnceLock<String> = OnceLock::new();
    unpacked(&TEXT, LOCAL_BLOB, index)
}

static MESSAGE_BLOB: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/messages.bwt"));

/// Each text of `text_id!`, `cold!`, `say!` and the error macros, sorted. `build.rs`
/// reads them from the sources. Only the compiler uses this list.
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

/// The number of `text` in the packed messages. The build fails when the text is
/// absent, or when its `{}` holes do not match the number of values.
#[inline]
pub(crate) const fn message_id(text: &str, values: usize) -> u16 {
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
    low as u16
}

#[cold]
#[inline(never)]
pub(crate) fn message(id: u16) -> &'static str {
    static TEXT: OnceLock<String> = OnceLock::new();
    unpacked(&TEXT, MESSAGE_BLOB, usize::from(id))
}

/// The message with each `{}` replaced by the next value.
#[cold]
#[inline(never)]
pub(crate) fn filled_message(id: u16, values: &[&str]) -> String {
    let mut pieces = message(id).split("{}");
    let mut text = pieces.next().unwrap_or_default().to_owned();
    for (value, piece) in values.iter().zip(pieces) {
        text.push_str(value);
        text.push_str(piece);
    }
    text
}

/// As [`filled_message`], for values that are not all texts.
#[cold]
#[inline(never)]
pub(crate) fn shown_message(id: u16, values: &[&dyn std::fmt::Display]) -> String {
    let texts: Vec<_> = values.iter().map(ToString::to_string).collect_vec();
    let texts: Vec<_> = texts.iter().map(String::as_str).collect_vec();
    filled_message(id, &texts)
}

/// The number of a constant text of a rare path, for [`message`].
macro_rules! text_id {
    ($text:literal) => {
        $crate::cold_text::message_id($text, 0)
    };
}

/// A constant text of a rare path. The program holds it packed.
macro_rules! cold {
    ($text:literal) => {
        $crate::cold_text::message(const { text_id!($text) })
    };
}

/// A `String` from a text of a rare path. Each `{}` takes the next value. After
/// a `,` all values are texts, and after a `;` each value has `Display`.
macro_rules! say {
    ($text:literal, $($value:expr),+ $(,)?) => {
        $crate::cold_text::filled_message(
            const { $crate::cold_text::message_id($text, [$(stringify!($value)),+].len()) },
            &[$(&$value),+],
        )
    };
    ($text:literal; $($value:expr),+ $(,)?) => {
        $crate::cold_text::shown_message(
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
            assert_eq!(message(id as u16), *text);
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
            shown_message(id as u16, &[&"{}", &7]),
            [a, "{}", b, "7", c].concat()
        );
    }
}

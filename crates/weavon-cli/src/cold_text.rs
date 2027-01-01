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
    weavon_data::lzma_str_once(cell, CLI_BUNDLE, limit)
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

weavon_data::cold_messages!(str);

//! Utilities that two or more format crates need, with the results of Pandoc 3.13.
//!
//! - The plain text of a tree: [`stringify()`], [`stringify_blocks`], [`stringify_meta`].
//! - Blocks as inline text: [`blocks_to_inlines`].
//! - Automatic identifiers: [`auto_identifier`] and [`IdentifierSet`] (Pandoc
//!   rules), [`commonmark_auto_identifier`] and [`CommonmarkIdentifierSet`]
//!   (rules of the CommonMark reader).
//! - HTML character references: [`named_entity`], [`numeric_entity`].
//! - Emoji: [`emoji_from_alias`], [`alias_from_emoji`], [`replace_emoji_with_aliases`].
//! - The default abbreviations of the `smart` extension: [`default_abbreviations`].
//! - Unicode Normalization Form C: [`nfc`], [`is_nfc_quick`].
//! - The Haskell `show` of a string and of a character: [`show_string`], [`show_char`].
//! - BCP 47 language tags and their lookup fallbacks: [`Bcp47Lang`].
//!
//! `tools/shared_tables.py` writes the tables. `tools/shared_oracle.py` writes
//! the oracle results that the test `tests/shared_replay.rs` replays.
//! `tools/abbreviations.py` writes the abbreviation table and its sample.
//! `tools/shared_nfc.py` writes the NFC tables and their oracle results.
//! `build.rs` compresses the cold tables in `data/`: the crate inflates each
//! one on its first use.

mod abbreviations;
#[cfg(test)]
#[rustfmt::skip]
mod classes_reference;
#[rustfmt::skip]
mod abbreviation_table;
pub mod chunks;
mod date;
mod digest;
mod emoji;
mod entities;
mod flatten;
mod identifiers;
mod lang;
pub mod meta_context;
mod nfc;
mod packed;
mod schemes;
#[rustfmt::skip]
mod nfc_tables;
#[rustfmt::skip]
mod tables;
pub mod sections;
mod text;
pub mod toc;
pub mod xml_scan;

pub use abbreviations::default_abbreviations;
pub use date::civil_date;
pub use digest::{sha256, sha256_hex, sha256_parts};
pub use emoji::{alias_from_emoji, emoji_from_alias, replace_emoji_with_aliases};
pub use entities::{entity_name, named_entity, numeric_entity};
pub use flatten::blocks_to_inlines;
pub use identifiers::{
    CommonmarkIdentifierSet, IdentifierSet, auto_identifier, commonmark_auto_identifier,
    is_haskell_alphanum, is_haskell_space,
};

pub use lang::Bcp47Lang;
pub use nfc::{is_nfc_quick, nfc, nfc_with_spans};
pub use schemes::is_uri_scheme;
pub use text::{parse_roman_numeral, stringify, stringify_blocks, stringify_meta};
pub use weavon_ast::json::{show_char, show_string};

/// Converts a string slice into a [`weavon_ast::Text`] out-of-line so cold call
/// sites do not inline `CompactString::new` or emit per-site panic locations.
#[inline(never)]
pub fn text_from(s: &str) -> weavon_ast::Text {
    weavon_ast::Text::from(s)
}

/// Converts an owned `String` into a [`weavon_ast::Text`] out-of-line so cold
/// call sites do not inline `CompactString::from(String)` panic locations.
#[inline(never)]
pub fn text_owned(s: String) -> weavon_ast::Text {
    weavon_ast::Text::from(s)
}

/// Splits a space-delimited literal into a `Vec<Text>` out-of-line.
#[inline(never)]
pub fn text_words(s: &str) -> Vec<weavon_ast::Text> {
    s.split(' ').map(weavon_ast::Text::from).collect()
}

/// Returns `s[start..end]`, or `""` if out of bounds or off a char boundary,
/// without emitting a per-site panic location.
#[inline(never)]
pub fn str_range(s: &str, start: usize, end: usize) -> &str {
    s.get(start..end).unwrap_or("")
}

/// Returns `s[start..]`, or `""` if out of bounds or off a char boundary.
#[inline(never)]
pub fn str_from(s: &str, start: usize) -> &str {
    s.get(start..).unwrap_or("")
}

/// Returns `s[..end]`, or `""` if out of bounds or off a char boundary.
#[inline(never)]
pub fn str_to(s: &str, end: usize) -> &str {
    s.get(..end).unwrap_or("")
}

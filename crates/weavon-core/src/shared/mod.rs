//! Utilities that two or more format crates need, with the results of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
//!
//! - The plain text of a tree: [`stringify()`], [`stringify_blocks`], [`stringify_meta`].
//! - Blocks as inline text: [`blocks_to_inlines`].
//! - Automatic identifiers: [`auto_identifier`] and [`IdentifierSet`] (Pandoc
//!   rules), [`ascii_auto_identifier_into`] and [`FastIdentifierSet`] (the
//!   same rules, with a fast path for ASCII text),
//!   [`commonmark_auto_identifier`] and [`CommonmarkIdentifierSet`] (rules of
//!   the CommonMark reader).
//! - HTML character references: [`named_entity`], [`numeric_entity`].
//! - HTML escapes and URL percent escapes: [`escape_html`], [`percent_encode`],
//!   [`percent_decode`], [`escape_uri`].
//! - The attribute names that HTML5 writes without a `data-` prefix: [`is_html5_attribute`].
//! - Emoji: [`emoji_from_alias`], [`alias_from_emoji`], [`replace_emoji_with_aliases`].
//! - The default abbreviations of the `smart` extension: [`default_abbreviations`].
//! - Unicode Normalization Form C: [`nfc`], [`is_nfc_quick`].
//! - The Haskell `show` of a string and of a character: [`show_string`], [`show_char`].
//! - BCP 47 language tags and their lookup fallbacks: [`Bcp47Lang`].
//! - Inline builders and views: [`words_to_inlines`], [`ascii_words_to_inlines`],
//!   [`drain_trimmed_exact`], [`block_kind_name`].
//! - Text parsers: [`read_as_int`], [`normalize_line_endings`], [`parse_a1_range`].
//! - URL tests: [`is_scheme_url`], [`is_data_uri`], [`is_non_local_url`].
//! - The end of a bare URI in text: [`bare_uri_len`].
//! - The time of archive formats: [`archive_timestamp`].
//! - The length of an image attribute: [`Dimension`], [`Unit`], [`show_fixed`].
//! - A hasher with a fixed seed and its maps: [`FxHasher`], [`FastHashMap`], [`FastHashSet`].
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
mod bare_uri;
pub mod chunks;
#[doc(hidden)]
pub mod color;
mod date;
#[doc(hidden)]
pub mod delimited;
mod digest;
mod dimension;
mod emoji;
mod entities;
mod escape;
mod fast_identifiers;
mod flatten;
mod fx_hash;
mod helvetica;
#[cfg(test)]
#[allow(
    unreachable_pub,
    reason = "generated reference table kept for parity tests"
)]
mod html_attributes;
mod identifiers;
mod inlines;
#[doc(hidden)]
pub mod jpeg;
mod lang;
mod lists;
mod md5;
pub mod meta_context;
mod name_filter;
mod name_lists;
mod nfc;
mod packed;
#[doc(hidden)]
pub mod png;
mod schemes;
#[rustfmt::skip]
#[cfg(test)]
mod tables;
pub mod sections;
mod text;
pub mod toc;
mod uri;
mod words;
pub mod xml_scan;

pub use crate::context::fixed_timestamp;
pub use abbreviations::default_abbreviations;
pub use bare_uri::bare_uri_len;
pub use date::{archive_timestamp, civil_date};
pub use digest::{Sha256Hasher, sha256, sha256_hex, sha256_parts};
#[doc(hidden)]
pub use dimension::split_dimension;
pub use dimension::{Dimension, Unit, decimal_text, show_fixed};
pub use emoji::{alias_from_emoji, emoji_from_alias, replace_emoji_with_aliases};
pub use entities::{entity_name, named_entity, numeric_entity, replace_codes};
pub use escape::{Quotes, escape_html, escape_html_into, has_image_extension, image_file_name};
pub use fast_identifiers::{FastIdentifierSet, ascii_auto_identifier_into};
pub use flatten::{blocks_into_inlines, blocks_to_inlines};
pub use fx_hash::{FastHashMap, FastHashSet, FxHasher};
#[doc(hidden)]
pub use helvetica::helvetica_width;
pub use identifiers::{
    CommonmarkIdentifierSet, IdentifierSet, auto_identifier, commonmark_auto_identifier,
    is_citation_alphanum, is_haskell_alpha, is_haskell_alphanum, is_haskell_space,
};
pub use md5::md5_parts;

pub use inlines::{ascii_words_to_inlines, block_kind_name, drain_trimmed_exact, words_to_inlines};
pub use lang::Bcp47Lang;
#[doc(hidden)]
pub use lists::{
    cyclic_list_number, delimited_number, ends_with_plain, list_marker, list_number,
    roman_digits_value,
};
#[doc(hidden)]
pub use nfc::compose_pair;
pub use nfc::{canonical_decomposition, combining_class, is_nfc_quick, nfc, nfc_with_spans};
pub use schemes::{is_data_uri, is_non_local_url, is_scheme_url, is_uri_scheme};
#[doc(hidden)]
pub use text::haskell_integer;
pub use text::{
    expand_tabs, has_byte, normalize_line_endings, parse_a1_range, parse_roman_numeral,
    read_as_int, read_haskell_int, stringify, stringify_blocks, stringify_meta,
};
pub use uri::{escape_uri, escape_uri_cow, percent_decode, percent_encode};
#[doc(hidden)]
pub use uri::{
    has_valid_escapes, hex_digit, is_ip_literal, is_uri_authority, is_uri_component,
    next_escaped_byte, percent_bytes, percent_decode_strict, percent_encode_bytes,
    percent_encode_chars,
};
pub use weavon_ast::json::{show_char, show_string};
#[doc(hidden)]
pub use weavon_base::{json, png_dpi_from_ppm};

/// Converts a string slice to document text through one shared function.
#[inline(always)]
pub fn text_from(s: &str) -> weavon_ast::Text {
    weavon_ast::text_from(s)
}

/// Converts a string to document text through a shared function.
/// This keeps one panic location for each input type.
pub trait IntoText {
    /// Converts the string to document text.
    fn into_text(self) -> weavon_ast::Text;
}

impl IntoText for &str {
    #[inline]
    fn into_text(self) -> weavon_ast::Text {
        text_from(self)
    }
}

impl IntoText for String {
    #[inline]
    fn into_text(self) -> weavon_ast::Text {
        text_owned(self)
    }
}

/// Converts an owned `String` into a [`weavon_ast::Text`] out-of-line so cold
/// call sites do not inline `CompactString::from(String)` panic locations.
#[inline(never)]
pub fn text_owned(s: String) -> weavon_ast::Text {
    weavon_ast::Text::from(s)
}

/// Appends to a [`weavon_ast::Text`] through one shared function, so a cold
/// call site does not get its own copy of the `CompactString` append code.
pub trait PushCold {
    /// Appends one character, as `push` does.
    fn push_cold(&mut self, c: char);

    /// Appends a string, as `push_str` does.
    fn push_str_cold(&mut self, s: &str);
}

impl PushCold for weavon_ast::Text {
    #[inline(never)]
    fn push_cold(&mut self, c: char) {
        self.push(c);
    }

    #[inline(never)]
    fn push_str_cold(&mut self, s: &str) {
        self.push_str(s);
    }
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

/// Returns the newline-separated list of highlight language names known to
/// the Markdown code-fence writer.
pub fn highlight_languages() -> &'static str {
    name_lists::names(name_lists::CODE_LANGUAGES)
}

/// Returns `true` when `name` is a highlight language or extension known to
/// the Markdown code-fence writer.
pub fn is_highlight_language(name: &str) -> bool {
    name_lists::has_name(name_lists::CODE_LANGUAGES, &name.to_ascii_lowercase())
}

/// Returns `true` when HTML5 permits the attribute name without a `data-`
/// prefix, as in <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->: a name of the HTML5 attribute list, or a name
/// that starts with `data-` or `aria-` or that contains a `:`.
pub fn is_html5_attribute(key: &str) -> bool {
    key.starts_with("data-")
        || key.starts_with("aria-")
        || key.contains(':')
        || name_lists::has_name(name_lists::HTML5_ATTRIBUTES, key)
}

#[cfg(test)]
mod html_attribute_tests {
    use super::*;

    #[test]
    fn html5_attributes_match_reference() {
        let names = name_lists::names(name_lists::HTML5_ATTRIBUTES);
        let entries: Vec<&str> = names.lines().collect();
        assert_eq!(entries.len(), 219);
        assert!(entries.windows(2).all(|pair| pair[0] < pair[1]));
        assert_eq!(
            packed::fingerprint(entries.iter().copied()),
            0xa53b_7e1e_6185_fc5a
        );
        for entry in &entries {
            assert!(is_html5_attribute(entry), "{entry}");
            assert!(html_attributes::is_html5_attribute(entry), "{entry}");
        }
        for sample in [
            "",
            "data-x",
            "aria-label",
            "xml:lang",
            "HREF",
            "not-an-attr",
            "zzz",
            "a",
            "href",
            "wrap",
        ] {
            assert_eq!(
                is_html5_attribute(sample),
                html_attributes::is_html5_attribute(sample),
                "{sample}"
            );
        }
    }
}

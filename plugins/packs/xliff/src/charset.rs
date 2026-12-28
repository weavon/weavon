use weavon_core::{DecodedText, TextEncoding};
use weavon_plugin_kit::text::{find_char, skip_chars, split_once};
use weavon_plugin_sdk::Failure;

/// The encodings that Windows-1252 contains. The value `CHARSET` is in a new
/// PO template.
const LATIN: [&str; 6] = [
    "US-ASCII",
    "ASCII",
    "ISO-8859-1",
    "WINDOWS-1252",
    "CP1252",
    "CHARSET",
];

pub(crate) fn check(decoded: &DecodedText, declared: &str) -> Result<(), Failure> {
    let is_known = decoded.encoding != TextEncoding::Windows1252
        || LATIN.iter().any(|name| declared.eq_ignore_ascii_case(name));
    is_known.then_some(()).ok_or(Failure::Malformed)
}

pub(crate) fn of_xml(text: &str) -> &str {
    let is_quote = |c| matches!(c, '"' | '\'');
    let declaration = text
        .strip_prefix("<?xml")
        .and_then(|rest| split_once(rest, "?>"))
        .map_or("", |(declaration, _)| declaration);
    let value = split_once(declaration, "encoding").map_or("", |(_, value)| value);
    let value = skip_chars(value, |c| matches!(c, ' ' | '='));
    let value = skip_chars(value, is_quote);
    let end = find_char(value, is_quote).unwrap_or(value.len());
    value.get(..end).unwrap_or_default()
}

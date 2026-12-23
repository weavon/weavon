use weavon_core::{DecodedText, TextEncoding};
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
    let declaration = text
        .strip_prefix("<?xml")
        .and_then(|rest| rest.split_once("?>"))
        .map_or("", |(declaration, _)| declaration);
    let value = declaration.split_once("encoding").map_or("", |(_, v)| v);
    let value = value.trim_start_matches([' ', '=']);
    value
        .split(['"', '\''])
        .find(|part| !part.is_empty())
        .unwrap_or_default()
}

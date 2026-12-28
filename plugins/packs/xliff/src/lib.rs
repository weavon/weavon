//! The `xliff` plugin of Weavon. It reads one translation file and writes
//! its segments as tables in Pandoc JSON through the plugin interface
//! `weavon-plugin-1`.
//!
//! | Format | Recognised by | Output |
//! | --- | --- | --- |
//! | XLIFF 1.2 and 2.0 | the root element `xliff` | a level 1 heading and a table of segments for each file |
//! | gettext PO and POT | the first keyword | the header fields and a table of messages |
//! | TMX 1.4 | the root element `tmx` | the header fields and a table with a column for each language |

#![forbid(unsafe_code)]

mod charset;
mod inline;
mod page;
mod po;
mod tmx;
mod units;

use weavon_plugin_kit::text::{decode_text, skip_chars};
use weavon_plugin_kit::xml;
use weavon_plugin_sdk::{Failure, Input, Output};

/// The size in bytes of the largest file that the plugin reads.
pub const MAX_INPUT_BYTES: u64 = xml::MAX_XML_BYTES;
/// The largest number of table rows in one output document.
pub const MAX_ROWS: usize = 1 << 16;

weavon_plugin_sdk::export_plugin!(run);

/// Reads the input of the plugin and writes it as Pandoc JSON.
///
/// # Errors
///
/// [`Failure::UnknownFormat`] for an input in no format of the plugin,
/// [`Failure::Malformed`] for an input that breaks its format,
/// [`Failure::Limit`] for an input that passes a cap of the plugin, and
/// [`Failure::Input`] or [`Failure::Output`] when the host refuses a read or a
/// write.
pub fn run(input: &Input, output: &mut Output) -> Result<(), Failure> {
    let bytes = weavon_plugin_kit::read_all(input, MAX_INPUT_BYTES)?;
    let decoded = decode_text(bytes, Failure::Malformed)?;
    let text = decoded.text.as_str();
    if !skip_chars(text, char::is_whitespace).starts_with('<') {
        return po::write(&decoded, output);
    }
    charset::check(&decoded, charset::of_xml(text))?;
    let root = xml::root_name(text.as_bytes())?.ok_or(Failure::UnknownFormat)?;
    let write = match xml::local(&root) {
        "xliff" => units::write,
        "tmx" => tmx::write,
        _ => return Err(Failure::UnknownFormat),
    };
    write(xml::parse(text.as_bytes(), false)?.root(), output)
}

#[cfg(test)]
mod tests;

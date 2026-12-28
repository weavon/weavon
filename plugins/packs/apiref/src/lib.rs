//! The `apiref` plugin of Weavon. It reads one description of an interface
//! and writes a reference document as Pandoc JSON through the plugin
//! interface `weavon-plugin-1`.
//!
//! | Format | Recognised by | Output |
//! | --- | --- | --- |
//! | OpenAPI 3.0 and 3.1, JSON or YAML | the key `openapi` | servers, authentication, operations by tag, webhooks, and schemas |
//! | AsyncAPI 2 and 3, JSON or YAML | the key `asyncapi` | servers, authentication, channels, operations, messages, and schemas |
//! | GraphQL schema definition language | the first definition | queries, mutations, subscriptions, and types |
//! | Protocol Buffers `proto2` and `proto3` | the first statement | services, messages, and enums |
//! | SQL data definitions | the first statement | tables, views, indexes, and types |
//!
//! Descriptions are Markdown. Each definition has a heading with an
//! identifier, and each use of a definition is a link to that heading.

#![forbid(unsafe_code)]

mod asyncapi;
mod detect;
mod graphql;
mod info;
mod lexer;
mod markdown;
mod openapi;
mod page;
mod protobuf;
mod schema;
mod sql;
mod yaml;

use weavon_plugin_kit::json;
use weavon_plugin_kit::text::{decode_text, find, split};
use weavon_plugin_kit::work::Kept;
use weavon_plugin_sdk::{Failure, Input, Output, has_room};

use detect::Language;

/// The size in bytes of the largest file that the plugin reads.
pub const MAX_INPUT_BYTES: u64 = 2 << 20;
/// The largest number of values in one JSON or YAML document.
pub const MAX_VALUES: usize = 1 << 17;
/// The largest number of tokens and comments in one GraphQL, Protocol
/// Buffers, or SQL text.
pub const MAX_TOKENS: usize = 1 << 17;
/// The largest number of blocks and table rows in one output document.
pub const MAX_ITEMS: usize = 1 << 16;
/// The largest sum in bytes of the descriptions in one output document. A
/// description counts each time that the document shows it.
pub const MAX_TEXT_BYTES: usize = 8 << 20;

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
    let text = decode_text(bytes, Failure::Malformed)?.text;
    let text = with_unix_line_ends(text)?;
    match detect::language(&text)? {
        Language::Json => write_values(&text, output),
        Language::Yaml => write_values(&yaml::to_json(&text)?, output),
        Language::Graphql => graphql::write(&text, output),
        Language::Protobuf => protobuf::write(&text, output),
        Language::Sql => sql::write(&text, output),
    }
}

fn with_unix_line_ends(text: String) -> Result<String, Failure> {
    if find(&text, "\r").is_none() {
        return Ok(text);
    }
    let mut out = String::new();
    if !has_room(out.try_reserve_exact(text.len())) {
        return Err(Failure::Limit);
    }
    for (index, part) in split(&text, "\r").enumerate() {
        if index > 0 && !part.starts_with('\n') {
            out.push('\n');
        }
        out.push_str(part);
    }
    Ok(out)
}

/// The rows of a table with `N` columns.
type Rows<const N: usize> = Kept<Vec<[page::Cell; N]>>;

fn write_values(json: &str, output: &mut Output) -> Result<(), Failure> {
    json::read(json.as_bytes(), MAX_VALUES, |root| {
        if openapi::is_supported(root) {
            openapi::write(root, output)
        } else if asyncapi::is_supported(root) {
            asyncapi::write(root, output)
        } else {
            Err(Failure::UnknownFormat)
        }
    })
}

#[cfg(test)]
mod tests;

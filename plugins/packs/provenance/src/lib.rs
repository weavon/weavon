//! The `provenance` plugin of Weavon. It reads one file that shows where
//! documents come from or that they did not change, and writes it as Pandoc
//! JSON through the plugin interface `weavon-plugin-1`.
//!
//! | Format | Recognised by |
//! | --- | --- |
//! | Concordance load file `.dat` | a first line with qualified field names |
//! | Opticon load file `.opt` | a first line with a page image, which has four to seven values |
//! | EDRM XML | the root element `Root` or `EDRM` with a batch |
//! | BagIt | a ZIP, tar, or gzip tar archive with `bagit.txt`, or a manifest |
//! | PREMIS | the root element `premis` |
//! | METS | the root element `mets` |
//! | C2PA | JUMBF boxes, or a file type that can have a manifest store |
//! | Audit trail and privilege log | JSON or NDJSON |
//!
//! The output has the findings of the checks. The Rust modules also have
//! builders. The plugin interface has only readers, so [`run`] does not call
//! them.

#![forbid(unsafe_code)]

#[cfg(test)]
extern crate self as provenance;

pub mod audit;
pub mod bagit;
pub mod c2pa;
pub mod digest;
pub mod discovery;
pub mod finding;
mod page;
pub mod preservation;
pub mod spacing;
mod xml;

use std::mem::ManuallyDrop;

use weavon_plugin_kit::work::check_fuel;
use weavon_plugin_kit::xml::{MAX_XML_BYTES, SNIFF_BYTES, local, root_name};
use weavon_plugin_kit::{read, read_all, zip};
use weavon_plugin_sdk::{Failure, Input, Output};

use digest::Budget;
use discovery::{concordance, edrm, opticon};
use preservation::{mets, premis};

/// The largest number of table rows in one output, and of records in one list
/// of a file.
pub const MAX_ROWS: usize = 1 << 16;
/// The size in bytes of the largest text file.
pub const MAX_TEXT_BYTES: u64 = 16 << 20;

weavon_plugin_sdk::export_plugin!(run);

/// Reads the input of the plugin and writes it as Pandoc JSON.
///
/// # Errors
///
/// [`Failure::UnknownFormat`] for an input in no format of the plugin,
/// [`Failure::Malformed`] for an input that breaks its format,
/// [`Failure::Limit`] for an input that passes a cap of the plugin,
/// [`Failure::Encrypted`] for an encrypted archive, and [`Failure::Input`] or
/// [`Failure::Output`] when the host refuses a read or a write.
pub fn run(input: &Input, output: &mut Output) -> Result<(), Failure> {
    let head = read(input, 0, input.len().min(SNIFF_BYTES), SNIFF_BYTES)?;
    if head.starts_with(zip::LOCAL) || bagit::is_gzip(&head) || bagit::is_tar(&head) {
        return bagit::write(input, output);
    }
    if c2pa::is_container(&head) {
        return c2pa::write(input, output);
    }
    if let Some(root) = root_name(&head) {
        let write = match local(&root) {
            "Root" | "EDRM" if edrm::is_load_file(&head) => edrm::write,
            "premis" => premis::write,
            "mets" => mets::write,
            _ => return Err(Failure::UnknownFormat),
        };
        check_fuel(input.len().saturating_mul(UNITS_PER_READ_BYTE))?;
        let bytes = read_all(input, MAX_XML_BYTES)?;
        let units = xml::units(&bytes);
        check_fuel(units)?;
        // The run ends after the document, so it uses no fuel to release the document.
        let document = ManuallyDrop::new(weavon_plugin_kit::xml::parse(&bytes, false)?);
        // The checks of the document use less than a half of these units.
        check_fuel(units / 2)?;
        return write(document.root(), output);
    }
    check_fuel(input.len().saturating_mul(UNITS_PER_BYTE_OF_TEXT_FILE))?;
    write_text(
        read_all(input, MAX_TEXT_BYTES)?,
        Budget::plugin(input),
        output,
    )
}

/// The measured fuel to get one byte of an XML file from the host, before the parser
/// starts.
const UNITS_PER_READ_BYTE: u64 = 35;
/// The measured fuel for one byte of a text file with its output. No text file needs
/// less.
const UNITS_PER_BYTE_OF_TEXT_FILE: u64 = 64;
/// The measured fuel to read one byte of a text file, and one line with no
/// text. No line of these formats needs less.
const UNITS_PER_TEXT_BYTE: u64 = 12;
const UNITS_PER_LINE_END: u64 = 330;

fn write_text(bytes: Vec<u8>, mut budget: Budget, output: &mut Output) -> Result<(), Failure> {
    budget.work().spend(bytes.len(), UNITS_PER_TEXT_BYTE)?;
    let line_ends = bytes.iter().filter(|byte| matches!(byte, b'\n' | b'\r'));
    budget.work().spend(line_ends.count(), UNITS_PER_LINE_END)?;
    let decoded = weavon_core::decode_text(bytes).map_err(|_| Failure::UnknownFormat)?;
    let text = decoded.text.as_ref();
    if concordance::Delimiters::detect(text).is_some() {
        return concordance::write(&decoded, output);
    }
    if text.trim_start().starts_with(['{', '[']) {
        return audit::write(text, &mut budget, output);
    }
    if bagit::manifest::detect(text).is_some() {
        return bagit::write_manifest(text, &mut budget, output);
    }
    opticon::write(text, output)
}

#[cfg(test)]
mod tests;

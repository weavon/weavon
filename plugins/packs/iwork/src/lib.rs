//! The `iwork` plugin of Weavon. It reads one Apple iWork package and writes
//! it as Pandoc JSON through the plugin interface `weavon-plugin-1`.
//!
//! | Package | Recognised by | Output |
//! | --- | --- | --- |
//! | Keynote | `Index/Slide*.iwa` or `Index/MasterSlide*.iwa` | a level 1 heading for each slide, its text, tables and notes |
//! | Numbers | a sheet in `Index/Document.iwa` | a level 1 heading for each sheet, and its tables |
//! | Pages | each other package with `.iwa` files | the body text with headings, and the tables |
//! | iWork '09 | `index.xml` or `index.apxl` | the paragraphs |
//!
//! A package with no text and a preview image gives a notice that names the
//! image.

#![forbid(unsafe_code)]

mod keynote;
mod legacy;
mod numbers;
mod package;
mod pages;
mod proto;
mod render;
mod snappy;
mod store;
mod table;
mod text;

use weavon_plugin_sdk::{Error, Failure, Input, Output};

use package::{Package, Part};
use render::DocumentWriter;
use store::Store;

const MAX_INPUT_BYTES: u64 = 16 << 20;
const MAX_ENTRIES: usize = 4_096;
const MAX_ENTRY_BYTES: u64 = 8 << 20;
const MAX_INFLATED_BYTES: u64 = 32 << 20;
const MAX_RATIO: u64 = 100;
const MAX_CHUNKS: usize = 4_096;
const MAX_CHUNK_BYTES: u64 = 4 << 20;
const MAX_IWA_BYTES: u64 = 8 << 20;
const MAX_TOTAL_IWA_BYTES: u64 = 32 << 20;
const MAX_OBJECTS: usize = 200_000;
const MAX_XML_BYTES: u64 = 4 << 20;
const MAX_TABLE_CELLS: usize = 100_000;
const MAX_INLINES: usize = 8_192;

weavon_plugin_sdk::export_plugin!(run);

/// Reads the input of the plugin and writes it as Pandoc JSON.
///
/// # Errors
///
/// [`Failure::UnknownFormat`] for an input that is not an iWork package,
/// [`Failure::Malformed`] for an input that breaks its format,
/// [`Failure::Limit`] for an input that passes a cap of the plugin, and
/// [`Failure::Input`] or [`Failure::Output`] when the host refuses a read or
/// a write.
pub fn run(input: &Input, output: &mut Output) -> Result<(), Failure> {
    let bytes = input
        .read_slice_at(0, input.len(), MAX_INPUT_BYTES)
        .map_err(|error| match error {
            Error::TooLarge { .. } => Failure::Limit,
            Error::UnexpectedEof => Failure::Malformed,
            _ => Failure::Input,
        })?;
    if !bytes.starts_with(b"PK") {
        return Err(Failure::UnknownFormat);
    }
    let mut package = Package::open(&bytes)?;
    let mut doc = DocumentWriter::new(output);
    let legacy = package
        .first(Part::LegacyPresentation)
        .or_else(|| package.first(Part::LegacyIndex));
    if package.entries().iter().any(|entry| entry.part.is_iwa()) {
        write_iwa(&mut doc, &mut package)?;
    } else if let Some(index) = legacy {
        let xml = package.read(index)?;
        if xml.len() as u64 > MAX_XML_BYTES {
            return Err(Failure::Limit);
        }
        legacy::write(&mut doc, &xml)?;
    } else if package.first(Part::Preview).is_none() {
        return Err(Failure::UnknownFormat);
    }
    if doc.is_empty()
        && let Some(preview) = package.first(Part::Preview)
    {
        let path = package
            .entries()
            .get(preview)
            .map(|entry| entry.package_path.as_str());
        doc.preview_notice(path.unwrap_or_default())?;
    }
    doc.finish()
}

fn write_iwa(doc: &mut DocumentWriter<'_>, package: &mut Package<'_>) -> Result<(), Failure> {
    let decoded: Vec<usize> = package
        .entries()
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.part.is_decoded())
        .map(|(index, _)| index)
        .collect();
    let store = Store::read(
        decoded
            .into_iter()
            .map(|index| Ok((index, package.read(index)?))),
    )?;
    let entries = package.entries();
    let slides: Vec<keynote::SlideFile<'_>> = entries
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.part == Part::Slide)
        .map(|(file, entry)| keynote::SlideFile {
            file,
            name: entry.package_path.as_str(),
        })
        .collect();
    let document = package.first(Part::Document);
    if entries
        .iter()
        .any(|entry| matches!(entry.part, Part::Slide | Part::MasterSlide))
    {
        keynote::write(doc, &store, &slides)
    } else if document.is_some_and(|document| numbers::is_numbers(&store, document)) {
        numbers::write(doc, &store)
    } else {
        pages::write(doc, &store, document)
    }
}

#[cfg(test)]
mod tests;

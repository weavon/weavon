//! Builds the Concordance and Opticon load files of a production.

use weavon_plugin_sdk::Failure;

use super::bates::{Bates, Range};
use super::concordance::{Delimiters, LoadFile};
use super::opticon::{self, Image};

/// A document of a production.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Document<'t> {
    /// The paths of the page images. Each image has one page and gets one
    /// Bates number.
    pub images: Vec<&'t str>,
    /// Tells whether the document is an attachment of the last document before
    /// it that is not an attachment.
    pub is_attachment: bool,
    /// The values of the fields that the production names.
    pub values: Vec<&'t str>,
}

/// The input of [`Production::build`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Production<'t> {
    /// The first Bates number.
    pub first: Bates,
    /// The name of the volume, for example `VOL001`.
    pub volume: &'t str,
    /// The names of the fields after the Bates fields.
    pub fields: Vec<&'t str>,
    /// The documents, in the order of the production.
    pub documents: Vec<Document<'t>>,
}

/// The load files of a production.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LoadFiles {
    /// The Concordance load file.
    pub dat: Vec<u8>,
    /// The Opticon load file.
    pub opt: Vec<u8>,
    /// The Bates numbers of each document, for the stamps on the pages.
    pub ranges: Vec<Range>,
}

const BATES_FIELDS: [&str; 5] = ["BEGBATES", "ENDBATES", "BEGATTACH", "ENDATTACH", "PGCOUNT"];

impl Production<'_> {
    /// The Bates numbers of the documents, with no gap.
    ///
    /// # Errors
    ///
    /// [`Failure::Malformed`] for a document with no image, and
    /// [`Failure::Limit`] when a number needs more than 18 digits.
    pub fn ranges(&self) -> Result<Vec<Range>, Failure> {
        let mut next = self.first.clone();
        self.documents
            .iter()
            .map(|document| {
                let pages = document.images.len() as u64;
                let last_offset = pages.checked_sub(1).ok_or(Failure::Malformed)?;
                let last = next.after(last_offset).ok_or(Failure::Limit)?;
                let after = last.after(1).ok_or(Failure::Limit)?;
                let first = std::mem::replace(&mut next, after);
                Range::new(first, &last).ok_or(Failure::Malformed)
            })
            .collect()
    }

    /// Gives a Bates number to each page and writes the two load files. An
    /// attachment and its parent have the same family range.
    ///
    /// # Errors
    ///
    /// The errors of [`Production::ranges`], and [`Failure::Malformed`] for a
    /// document that does not have one value for each field, an attachment
    /// with no parent, and a text that has a delimiter of a load file.
    pub fn build(&self) -> Result<LoadFiles, Failure> {
        let ranges = self.ranges()?;
        let mut families: Vec<(String, String)> = Vec::new();
        let mut documents = self.documents.iter().zip(&ranges).peekable();
        while let Some((parent, range)) = documents.next() {
            if parent.is_attachment {
                return Err(Failure::Malformed);
            }
            let mut last = range.last();
            let mut members = 1;
            while let Some((_, range)) = documents.next_if(|(document, _)| document.is_attachment) {
                last = range.last();
                members += 1;
            }
            let family = (range.first().to_string(), last.to_string());
            families.extend(std::iter::repeat_n(family, members));
        }
        let numbers: Vec<[String; 5]> = ranges
            .iter()
            .zip(families)
            .map(|(range, (first, last))| {
                [
                    range.first().to_string(),
                    range.last().to_string(),
                    first,
                    last,
                    range.pages().to_string(),
                ]
            })
            .collect();
        let rows = numbers.iter().zip(&self.documents);
        let dat = LoadFile {
            delimiters: Delimiters::default(),
            fields: [&BATES_FIELDS[..], &self.fields].concat(),
            documents: rows
                .map(|(numbers, document)| {
                    let numbers = numbers.iter().map(String::as_str);
                    numbers.chain(document.values.iter().copied()).collect()
                })
                .collect(),
        };
        let keys: Vec<Vec<String>> = ranges
            .iter()
            .map(|range| {
                let keys = (0..range.pages()).filter_map(|page| range.first().after(page));
                keys.map(|key| key.to_string()).collect()
            })
            .collect();
        let images: Vec<Image<'_>> = self
            .documents
            .iter()
            .zip(&keys)
            .flat_map(|(document, keys)| {
                let pages = u32::try_from(keys.len()).ok();
                let images = document.images.iter().zip(keys).enumerate();
                images.map(move |(index, (path, key))| Image {
                    key,
                    volume: self.volume,
                    path,
                    is_document_start: index == 0,
                    is_folder_start: false,
                    is_box_start: false,
                    pages: pages.filter(|_| index == 0),
                })
            })
            .collect();
        Ok(LoadFiles {
            dat: dat.to_bytes()?,
            opt: opticon::to_bytes(&images)?,
            ranges,
        })
    }
}

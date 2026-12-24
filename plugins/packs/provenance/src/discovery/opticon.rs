//! Opticon image load files (`.opt`). Each line is one page image with seven
//! values. These are the image key, the volume, the path, `Y` for the first page of a
//! document, the folder break, the box break, and the number of pages.

use std::collections::{BTreeSet, HashSet};

use weavon_plugin_kit::doc::{text_cell, words};
use weavon_plugin_sdk::{Failure, Output};

use super::bates::Bates;
use super::concordance::id_cell;
use crate::MAX_ROWS;
use crate::finding::Findings;
use crate::page::{Cell, Page};

/// One page image.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Image<'t> {
    /// The identifier of the page, usually its Bates number.
    pub key: &'t str,
    /// The name of the production volume.
    pub volume: &'t str,
    /// The path of the image file.
    pub path: &'t str,
    /// Tells whether the page is the first page of a document.
    pub is_document_start: bool,
    /// Tells whether the page is the first page of a folder.
    pub is_folder_start: bool,
    /// Tells whether the page is the first page of a box.
    pub is_box_start: bool,
    /// The number of pages of the document, which its first page has.
    pub pages: Option<u32>,
}

fn flag(text: &str) -> Option<bool> {
    match text.trim() {
        "" | "N" | "n" => Some(false),
        "Y" | "y" => Some(true),
        _ => None,
    }
}

impl<'t> Image<'t> {
    fn parse(line: &'t str) -> Option<Image<'t>> {
        let mut values = line.split(',');
        let (key, volume, path) = (values.next()?, values.next()?, values.next()?);
        let is_document_start = flag(values.next()?)?;
        let is_folder_start = flag(values.next().unwrap_or_default())?;
        let is_box_start = flag(values.next().unwrap_or_default())?;
        let pages = match values.next().unwrap_or_default().trim() {
            "" => None,
            pages => Some(pages.parse().ok()?),
        };
        let is_valid = !key.trim().is_empty() && !path.trim().is_empty() && values.next().is_none();
        is_valid.then_some(Image {
            key: key.trim(),
            volume: volume.trim(),
            path: path.trim(),
            is_document_start,
            is_folder_start,
            is_box_start,
            pages,
        })
    }
}

/// Reads the text of an image load file.
///
/// # Errors
///
/// [`Failure::UnknownFormat`] when the first line is not a page image,
/// [`Failure::Malformed`] for a different line that is not a page image, and
/// [`Failure::Limit`] for more than [`MAX_ROWS`] lines.
pub fn parse(text: &str) -> Result<Vec<Image<'_>>, Failure> {
    let mut images = Vec::new();
    for line in text.lines() {
        if line.trim_matches(['\u{1A}', ' ']).is_empty() {
            continue;
        }
        if images.len() == MAX_ROWS {
            return Err(Failure::Limit);
        }
        images.push(Image::parse(line).ok_or(if images.is_empty() {
            Failure::UnknownFormat
        } else {
            Failure::Malformed
        })?);
    }
    if images.is_empty() {
        return Err(Failure::UnknownFormat);
    }
    Ok(images)
}

/// Writes `images` as a load file with the line end CR LF.
///
/// # Errors
///
/// [`Failure::Malformed`] when a value has a comma or a line break, or when an
/// image has no key or no path.
pub fn to_bytes(images: &[Image<'_>]) -> Result<Vec<u8>, Failure> {
    let mut text = String::new();
    for image in images {
        let values = [image.key, image.volume, image.path];
        if values.iter().any(|value| value.contains([',', '\n', '\r']))
            || image.key.trim().is_empty()
            || image.path.trim().is_empty()
        {
            return Err(Failure::Malformed);
        }
        let flag = |is_set: bool| if is_set { "Y" } else { "" };
        let pages = image.pages.map(|pages| pages.to_string());
        let [key, volume, path] = values;
        text.push_str(&format!(
            "{key},{volume},{path},{},{},{},{}\r\n",
            flag(image.is_document_start),
            flag(image.is_folder_start),
            flag(image.is_box_start),
            pages.unwrap_or_default()
        ));
    }
    Ok(text.into_bytes())
}

/// The page images of each document. A document starts at each image with
/// [`Image::is_document_start`], and at the first image.
pub fn documents<'i, 't>(images: &'i [Image<'t>]) -> impl Iterator<Item = &'i [Image<'t>]> {
    images.chunk_by(|_, next| !next.is_document_start)
}

/// Checks the document breaks, the page counts, and the image keys.
pub fn check(images: &[Image<'_>]) -> Findings {
    let mut findings = Findings::default();
    let mut keys = HashSet::new();
    if let Some(first) = images.first().filter(|image| !image.is_document_start) {
        findings.error(first.key, "The first image does not start a document.");
    }
    for document in documents(images) {
        let Some(first) = document.first() else {
            continue;
        };
        let is_one_file = document.len() == 1;
        if let Some(pages) = first.pages
            && !is_one_file
            && usize::try_from(pages) != Ok(document.len())
        {
            findings.error(
                first.key,
                format!(
                    "The page count is {pages}, and the document has {} images.",
                    document.len()
                ),
            );
        }
        let mut before: Option<Bates> = None;
        for image in document {
            if !keys.insert(image.key) {
                findings.error(image.key, "Two images have the same key.");
            }
            let number = Bates::parse(image.key);
            if let (Some(before), Some(number)) = (&before, &number)
                && before.after(1).as_ref() != Some(number)
            {
                findings.warning(image.key, format!("The image does not follow {before}."));
            }
            before = number;
        }
    }
    findings
}

pub(crate) fn write(text: &str, output: &mut Output) -> Result<(), Failure> {
    let images = parse(text)?;
    let volumes: BTreeSet<&str> = images.iter().map(|image| image.volume).collect();
    let volumes: Vec<&str> = volumes.into_iter().filter(|v| !v.is_empty()).collect();
    let mut page = Page::start(output, "Opticon image load file")?;
    page.facts([
        ("Documents", words(&documents(&images).count().to_string())),
        ("Images", words(&images.len().to_string())),
        ("Volumes", words(&volumes.join(", "))),
    ])?;
    page.findings(&check(&images))?;
    page.heading(1, "Documents")?;
    let rows = documents(&images).filter_map(|document| {
        let (first, last) = (document.first()?, document.last()?);
        let pages = match first.pages {
            Some(pages) if document.len() == 1 => pages as usize,
            _ => document.len(),
        };
        Some(vec![
            id_cell(first.key),
            id_cell(last.key),
            text_cell(&pages.to_string()),
            text_cell(first.volume),
        ])
    });
    page.table(
        &["First image", "Last image", "Pages", "Volume"],
        rows.collect(),
    )?;
    page.heading(1, "Images")?;
    let rows = images.iter().map(|image| {
        let starts = [
            (image.is_box_start, "box"),
            (image.is_folder_start, "folder"),
            (image.is_document_start, "document"),
        ];
        let starts: Vec<&str> = starts
            .into_iter()
            .filter_map(|(is_set, name)| is_set.then_some(name))
            .collect();
        let row: Vec<Cell> = vec![
            id_cell(image.key),
            id_cell(image.path),
            text_cell(&starts.join(", ")),
        ];
        row
    });
    page.table(&["Image", "File", "Starts a"], rows.collect())?;
    page.finish()
}

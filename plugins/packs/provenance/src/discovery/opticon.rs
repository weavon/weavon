//! Opticon image load files (`.opt`). Each line is one page image with seven
//! values. These are the image key, the volume, the path, `Y` for the first page of a
//! document, the folder break, the box break, and the number of pages.

use weavon_plugin_kit::doc::{Cell, concat};
use weavon_plugin_kit::text::lines;
use weavon_plugin_kit::work::{check_fuel, push, push_text};
use weavon_plugin_sdk::{Failure, Output, fueled};

use super::bates::Bates;
use super::concordance::id_cell;
use crate::MAX_ROWS;
use crate::finding::{Findings, UNITS_OF_FINDINGS};
use crate::names::{can_compare, table, totals};
use crate::page::Page;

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
    /// The measured fuel to divide a line and to find the blanks around its values.
    const UNITS_PER_BYTE: u64 = 125;
    let mut images = Vec::new();
    for line in lines(text) {
        check_fuel(line.len() as u64 * UNITS_PER_BYTE)?;
        if line.trim_matches(['\u{1A}', ' ']).is_empty() {
            continue;
        }
        if images.len() == MAX_ROWS {
            return Err(Failure::Limit);
        }
        let image = Image::parse(line).ok_or(if images.is_empty() {
            Failure::UnknownFormat
        } else {
            Failure::Malformed
        })?;
        push(&mut images, image)?;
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
    let Some(mut keys) = table(images.len()) else {
        return findings;
    };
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
            if !can_compare(&[image.key]) {
                return findings;
            }
            if keys.insert(image.key, ()).is_some() {
                findings.error(image.key, "Two images have the same key.");
            }
            let number = Bates::parse(image.key);
            if let (Some(before), Some(number)) = (&before, &number)
                && before.after(1).as_ref() != Some(number)
            {
                findings.warning(
                    image.key,
                    concat(&["The image does not follow ", &before.text(), "."]),
                );
            }
            before = number;
        }
    }
    findings
}

/// The measured fuel to check one image.
const UNITS_PER_IMAGE: u64 = 3_000;

pub(crate) fn write(text: &str, output: &mut Output) -> Result<(), Failure> {
    let images = parse(text)?;
    check_fuel(images.len() as u64 * UNITS_PER_IMAGE + UNITS_OF_FINDINGS)?;
    let mut volumes = String::new();
    for (volume, _) in totals(images.iter().map(|image| image.volume)) {
        let mark = if volumes.is_empty() { "" } else { ", " };
        push_text(&mut volumes, mark)?;
        push_text(&mut volumes, volume)?;
    }
    let count = fueled(documents(&images)).count();
    let mut page = Page::start(output, "Opticon image load file")?;
    page.facts([
        ("Documents", Cell::text(&count.to_string())),
        ("Images", Cell::text(&images.len().to_string())),
        ("Volumes", Cell::text(&volumes)),
    ])?;
    page.findings(&check(&images))?;
    page.heading(1, "Documents")?;
    let has_volume = !volumes.is_empty();
    let rows = documents(&images).filter_map(|document| {
        let (first, last) = (document.first()?, document.last()?);
        let pages = match first.pages {
            Some(pages) if document.len() == 1 => pages as usize,
            _ => document.len(),
        };
        let mut row = vec![
            id_cell(first.key),
            id_cell(last.key),
            Cell::text(&pages.to_string()),
        ];
        row.extend(has_volume.then(|| Cell::text(first.volume)));
        Some(row)
    });
    let mut head = vec!["First image", "Last image", "Pages"];
    head.extend(has_volume.then_some("Volume"));
    page.long_table(&head, count, rows)?;
    page.heading(1, "Images")?;
    let starts = |image: &Image<'_>| {
        let starts = [
            (image.is_box_start, "box"),
            (image.is_folder_start, "folder"),
            (image.is_document_start, "document"),
        ];
        let starts = starts.into_iter();
        let starts = starts.filter_map(|(is_set, name)| is_set.then_some(name));
        starts.collect::<Vec<&str>>().join(", ")
    };
    let has_start = fueled(&images)
        .any(|image| image.is_box_start || image.is_folder_start || image.is_document_start);
    let rows = images.iter().map(|image| {
        let mut row = vec![id_cell(image.key), id_cell(image.path)];
        row.extend(has_start.then(|| Cell::text(&starts(image))));
        row
    });
    let mut head = vec!["Image", "File"];
    head.extend(has_start.then_some("Starts a"));
    page.long_table(&head, images.len(), rows)?;
    page.finish()
}

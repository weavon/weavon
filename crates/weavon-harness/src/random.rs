//! Pandoc makes two values at random: the identifier of an EPUB book that has
//! none, and the `id` of each new ipynb cell. Both are version 4 UUIDs.

use std::borrow::Cow;
use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::Path;

use crate::compare::{MAX_ARCHIVE_BYTES, ZIP_MAGIC};
use crate::xml;

const UUID_LEN: usize = 36;
const URN_PREFIX: &str = "urn:uuid:";
const DUBLIN_CORE: &str = "http://purl.org/dc/elements/1.1/";
const NCX: &str = "http://www.daisy.org/z3986/2005/ncx/";

/// What a case gives to a program. A value in it is not random.
pub(crate) struct Input<'a> {
    parts: Vec<&'a [u8]>,
    unpacked: OnceCell<Vec<Vec<u8>>>,
}

impl<'a> Input<'a> {
    pub(crate) fn new(parts: Vec<&'a [u8]>) -> Input<'a> {
        Input {
            parts,
            unpacked: OnceCell::new(),
        }
    }

    fn contains(&self, value: &str) -> bool {
        let unpacked = self.unpacked.get_or_init(|| {
            self.parts
                .iter()
                .filter_map(|part| entries(part))
                .flat_map(|entries| entries.flatten().map(|(_, contents)| contents))
                .collect()
        });
        self.parts.iter().any(|part| contains(part, value))
            || unpacked.iter().any(|part| contains(part, value))
    }
}

/// Returns `None` when it replaces nothing. Different values get different
/// texts, and no text is in `output` or in `input`, so a program that uses one
/// value for two cells still differs from the oracle.
pub(crate) fn fixed(output: &[u8], input: &Input<'_>) -> Option<Vec<u8>> {
    if output.starts_with(ZIP_MAGIC) {
        fixed_book(output, input)
    } else {
        fixed_notebook(output, input)
    }
}

/// `is_output` gets the path relative to `dir`. Returns true when a file changed.
pub(crate) fn fix_files(
    dir: &Path,
    is_output: &dyn Fn(&Path) -> bool,
    input: &Input<'_>,
) -> Result<bool, String> {
    let mut changed = false;
    let mut folders = vec![dir.to_path_buf()];
    while let Some(folder) = folders.pop() {
        let failed = |e: std::io::Error| format!("{}: {e}", folder.display());
        for entry in fs::read_dir(&folder).map_err(failed)? {
            let entry = entry.map_err(failed)?;
            let kind = entry.file_type().map_err(failed)?;
            let path = entry.path();
            if kind.is_dir() {
                folders.push(path);
                continue;
            }
            if !kind.is_file() || !is_output(path.strip_prefix(dir).unwrap_or(&path)) {
                continue;
            }
            let failed = |e: std::io::Error| format!("{}: {e}", path.display());
            if let Some(bytes) = fixed(&fs::read(&path).map_err(failed)?, input) {
                fs::write(&path, bytes).map_err(failed)?;
                changed = true;
            }
        }
    }
    Ok(changed)
}

fn placeholders(is_used: impl Fn(&str) -> bool) -> impl Iterator<Item = String> {
    (0u64..)
        .map(|index| format!("00000000-0000-4000-8000-{index:012}"))
        .filter(move |text| !is_used(text))
}

/// A version 4 UUID in lowercase, as Pandoc writes it.
fn is_random_uuid(text: &str) -> bool {
    text.len() == UUID_LEN
        && text.bytes().enumerate().all(|(index, byte)| match index {
            8 | 13 | 18 | 23 => byte == b'-',
            14 => byte == b'4',
            19 => matches!(byte, b'8' | b'9' | b'a' | b'b'),
            _ => matches!(byte, b'0'..=b'9' | b'a'..=b'f'),
        })
}

/// Each part is a slice of `text`, and the parts are in the order of `text`.
fn replace_parts(text: &str, parts: &[(&str, String)]) -> String {
    let mut replaced = String::with_capacity(text.len());
    let mut done = 0;
    for (part, replacement) in parts {
        let start = part.as_ptr().addr() - text.as_ptr().addr();
        replaced.push_str(&text[done..start]);
        replaced.push_str(replacement);
        done = start + part.len();
    }
    replaced.push_str(&text[done..]);
    replaced
}

#[derive(serde::Deserialize)]
struct Notebook<'a> {
    #[serde(borrow)]
    cells: Vec<Cell<'a>>,
}

#[derive(serde::Deserialize)]
struct Cell<'a> {
    #[serde(borrow, default)]
    id: Cow<'a, str>,
}

/// Serde refuses an object with two `nbformat` or two `cells` keys.
#[derive(serde::Deserialize)]
struct Format {
    nbformat: u64,
    #[serde(rename = "cells")]
    _cells: Vec<serde_json::Map<String, serde_json::Value>>,
}

fn is_version_4_notebook(text: &str) -> bool {
    serde_json::from_str(text).is_ok_and(|format: Format| format.nbformat == 4)
}

fn fixed_notebook(output: &[u8], input: &Input<'_>) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(output).ok()?;
    if !is_version_4_notebook(text) {
        return None;
    }
    let notebook: Notebook<'_> = serde_json::from_str(text).ok()?;
    let mut unused = placeholders(|value| text.contains(value) || input.contains(value));
    let mut names: BTreeMap<&str, String> = BTreeMap::new();
    let mut parts = Vec::new();
    for cell in &notebook.cells {
        // An identifier with an escape sequence is not a slice of `text`.
        let Cow::Borrowed(id) = cell.id else { continue };
        if !is_random_uuid(id) || input.contains(id) {
            continue;
        }
        if !names.contains_key(id) {
            names.insert(id, unused.next()?);
        }
        parts.push((id, names[id].clone()));
    }
    (!parts.is_empty()).then(|| replace_parts(text, &parts).into_bytes())
}

type Entry = (String, Vec<u8>);

/// Returns `None` when `bytes` is not an archive, and an entry that is `None`
/// when the harness cannot read it.
fn entries(bytes: &[u8]) -> Option<impl Iterator<Item = Option<Entry>>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).ok()?;
    let mut left = MAX_ARCHIVE_BYTES;
    Some((0..archive.len()).map(move |index| {
        let file = archive.by_index(index).ok()?;
        let name = file.name().ok()?.into_owned();
        let mut contents = Vec::new();
        file.take(left + 1).read_to_end(&mut contents).ok()?;
        left = left.checked_sub(contents.len() as u64)?;
        Some((name, contents))
    }))
}

/// Returns the one element that `is_wanted` accepts.
fn only<'a>(
    document: &'a str,
    is_wanted: impl Fn(&xml::Element<'a>) -> bool,
) -> Option<xml::Element<'a>> {
    let mut wanted = xml::elements(document)?.into_iter().filter(is_wanted);
    let element = wanted.next()?;
    wanted.next().is_none().then_some(element)
}

fn package_uuid(package: &str) -> Option<&str> {
    let identifier = only(package, |element| {
        element.namespace == DUBLIN_CORE && element.name == "identifier"
    })?;
    identifier
        .text?
        .strip_prefix(URN_PREFIX)
        .filter(|uuid| is_random_uuid(uuid))
}

/// The navigation file `toc.ncx` repeats the identifier of the package file.
fn navigation_uuid(navigation: &str) -> Option<&str> {
    let uid = only(navigation, |element| {
        element.namespace == NCX
            && element.name == "meta"
            && element.attribute("name") == Some("dtb:uid")
    })?;
    uid.attribute("content")?.strip_prefix(URN_PREFIX)
}

/// Returns the new texts by entry index.
fn fixed_entries(entries: &[Entry], input: &Input<'_>) -> Option<BTreeMap<usize, String>> {
    let with_extension = |extension: &'static str| {
        entries
            .iter()
            .enumerate()
            .filter(move |(_, (name, _))| name.ends_with(extension))
            .map(|(index, (_, contents))| (index, std::str::from_utf8(contents).ok()))
    };
    let mut packages = with_extension(".opf");
    let (index, package) = packages.next()?;
    if packages.next().is_some() {
        return None;
    }
    let package = package?;
    let uuid = package_uuid(package).filter(|uuid| !input.contains(uuid))?;
    let placeholder = placeholders(|value| {
        input.contains(value)
            || entries
                .iter()
                .any(|(_, contents)| contains(contents, value))
    })
    .next()?;
    let replace = |text, uuid| replace_parts(text, &[(uuid, placeholder.clone())]);
    let mut fixed = BTreeMap::from([(index, replace(package, uuid))]);
    for (index, navigation) in with_extension(".ncx") {
        let navigation = navigation?;
        let same = navigation_uuid(navigation).filter(|same| *same == uuid)?;
        fixed.insert(index, replace(navigation, same));
    }
    Some(fixed)
}

fn fixed_book(output: &[u8], input: &Input<'_>) -> Option<Vec<u8>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(output)).ok()?;
    // The new archive cannot keep these parts, and a change in them is not a random identifier.
    if archive.has_duplicate_names() || !archive.comment().is_empty() {
        return None;
    }
    let entries: Vec<Entry> = entries(output)?.collect::<Option<_>>()?;
    let (name, contents) = entries.first()?;
    if name != "mimetype" || contents != b"application/epub+zip" {
        return None;
    }
    // The central directory can give the entries in another order than the file.
    let mimetype = archive.by_index_raw(0).ok()?;
    if mimetype.header_start() != 0 || mimetype.compression() != zip::CompressionMethod::Stored {
        return None;
    }
    drop(mimetype);
    let fixed = fixed_entries(&entries, input)?;

    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (index, (name, _)) in entries.iter().enumerate() {
        let file = archive.by_index_raw(index).ok()?;
        let Some(text) = fixed.get(&index) else {
            writer.raw_copy_file(file).ok()?;
            continue;
        };
        if !file.comment().is_empty() || file.extra_data().is_some_and(|extra| !extra.is_empty()) {
            return None;
        }
        let options = file.options();
        drop(file);
        writer.start_file(name.as_str(), options).ok()?;
        writer.write_all(text.as_bytes()).ok()?;
    }
    writer.finish().ok().map(Cursor::into_inner)
}

fn contains(bytes: &[u8], value: &str) -> bool {
    bytes
        .windows(value.len())
        .any(|window| window == value.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;

    const A: &str = "087f8c63-3019-4289-8b6e-d2f4a94af363";
    const B: &str = "e3d78bde-f140-4950-b518-3c260260429f";
    const FIRST: &str = "00000000-0000-4000-8000-000000000000";
    const SECOND: &str = "00000000-0000-4000-8000-000000000001";

    fn notebook(ids: [&str; 3], text: &str) -> String {
        let cells = ids.map(|id| format!("{{\"source\": \"{text}\", \"id\": \"{id}\"}}"));
        format!(
            "{{\n \"cells\": [{}],\n \"nbformat\": 4, \"metadata\": {{\"id\": \"{B}\"}}\n}}\n",
            cells.join(", ")
        )
    }

    fn fixed_text(output: &str, input: &str) -> Option<String> {
        fixed(output.as_bytes(), &Input::new(vec![input.as_bytes()]))
            .map(|bytes| String::from_utf8(bytes).unwrap())
    }

    #[test]
    fn a_notebook_gets_one_fixed_text_for_each_random_cell_id() {
        let first_uuid = "11111111-1111-4111-9111-111111111111";
        assert_eq!(
            fixed_text(&notebook([A, first_uuid, "intro"], A), ""),
            Some(notebook([FIRST, SECOND, "intro"], A))
        );
        assert_eq!(
            fixed_text(&notebook([A, A, "intro"], ""), ""),
            Some(notebook([FIRST, FIRST, "intro"], ""))
        );
    }

    #[test]
    fn a_cell_id_of_the_input_or_of_another_form_stays() {
        assert_eq!(fixed_text(&notebook([A, A, A], ""), A), None);
        let version_1 = "087f8c63-3019-1289-8b6e-d2f4a94af363";
        let upper = A.to_uppercase();
        assert_eq!(
            fixed_text(&notebook(["a", version_1, &upper], ""), ""),
            None
        );
    }

    #[test]
    fn text_that_is_no_notebook_stays() {
        for text in ["", "urn:uuid:", A, "{\"cells\": [{\"id\": \"x\"}]}", "[]"] {
            assert_eq!(fixed_text(text, ""), None, "{text}");
        }
        let without_format = format!("{{\"cells\": [{{\"id\": \"{A}\"}}]}}");
        assert_eq!(fixed_text(&without_format, ""), None);
    }

    fn epub(entries: &[(&str, String)]) -> Vec<u8> {
        let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let stored = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        writer.start_file("mimetype", stored).unwrap();
        writer.write_all(b"application/epub+zip").unwrap();
        for (name, text) in entries {
            writer
                .start_file(*name, zip::write::SimpleFileOptions::default())
                .unwrap();
            writer.write_all(text.as_bytes()).unwrap();
        }
        writer.finish().unwrap().into_inner()
    }

    fn book(package: &str, navigation: &str) -> Vec<u8> {
        epub(&[
            (
                "EPUB/content.opf",
                format!(
                    "<package><metadata xmlns:dc=\"{DUBLIN_CORE}\"><dc:identifier id=\"i\">urn:uuid:{package}</dc:identifier><!-- </dc:identifier> --><dc:source>urn:uuid:{B}</dc:source></metadata></package>"
                ),
            ),
            (
                "EPUB/text/ch001.xhtml",
                format!("<p>urn:uuid:{package}</p>"),
            ),
            (
                "EPUB/toc.ncx",
                format!(
                    "<ncx xmlns=\"{NCX}\"><meta name=\"dtb:uid\" content=\"urn:uuid:{navigation}\" /></ncx>"
                ),
            ),
        ])
    }

    fn entries(bytes: &[u8]) -> Vec<(String, String)> {
        let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
        (0..archive.len())
            .map(|index| {
                let mut file = archive.by_index(index).unwrap();
                let mut text = String::new();
                file.read_to_string(&mut text).unwrap();
                (file.name().unwrap().into_owned(), text)
            })
            .collect()
    }

    #[test]
    fn a_book_gets_a_fixed_identifier_in_its_package_and_navigation_files_only() {
        let fixed_book = fixed(&book(A, A), &Input::new(vec![])).unwrap();
        let mut expected = entries(&book(FIRST, FIRST));
        expected[2].1 = format!("<p>urn:uuid:{A}</p>");
        assert_eq!(entries(&fixed_book), expected);
        let archive = crate::compare::read_archive(&fixed_book);
        assert_eq!(
            archive,
            crate::compare::read_archive(&epub(
                &expected[1..]
                    .iter()
                    .map(|(name, text)| (name.as_str(), text.clone()))
                    .collect::<Vec<_>>(),
            ))
        );
    }

    #[test]
    fn a_book_whose_navigation_file_has_another_identifier_stays() {
        assert_eq!(fixed(&book(A, B), &Input::new(vec![])), None);
    }

    #[test]
    fn a_book_identifier_of_the_input_and_a_different_archive_stay() {
        assert_eq!(fixed(&book(A, A), &Input::new(vec![A.as_bytes()])), None);
        let identifier = format!("<dc:identifier>urn:uuid:{A}</dc:identifier>");
        let package = |identifiers: &str| {
            format!("<package xmlns:dc=\"{DUBLIN_CORE}\">{identifiers}</package>")
        };
        let one = package(&identifier);
        assert!(fixed(&epub(&[("content.opf", one.clone())]), &Input::new(vec![])).is_some());
        assert_eq!(
            fixed(
                &epub(&[("content.opf", package(&identifier.repeat(2)))]),
                &Input::new(vec![])
            ),
            None
        );
        assert_eq!(
            fixed(&epub(&[("word/document.xml", one)]), &Input::new(vec![])),
            None
        );
        assert_eq!(fixed(ZIP_MAGIC, &Input::new(vec![])), None);
    }
}

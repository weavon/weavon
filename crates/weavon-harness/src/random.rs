//! Pandoc makes two values at random: the identifier of an EPUB book that has
//! none, and the `id` of each new ipynb cell. Both are version 4 UUIDs.

use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::Path;

use crate::compare::{MAX_ARCHIVE_BYTES, ZIP_MAGIC};

const UUID_LEN: usize = 36;
const URN_PREFIX: &str = "urn:uuid:";

/// Returns `None` when `output` has no random value. Different values get
/// different texts, so a program that uses one value for two cells still
/// differs from the oracle.
pub(crate) fn fixed(output: &[u8], is_input: &dyn Fn(&str) -> bool) -> Option<Vec<u8>> {
    if output.starts_with(ZIP_MAGIC) {
        fixed_epub(output, is_input)
    } else {
        fixed_notebook(output, is_input)
    }
}

/// `is_output` gets the path relative to `dir`.
pub(crate) fn fix_files(
    dir: &Path,
    is_output: &dyn Fn(&Path) -> bool,
    is_input: &dyn Fn(&str) -> bool,
) -> Result<(), String> {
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
            if let Some(bytes) = fixed(&fs::read(&path).map_err(failed)?, is_input) {
                fs::write(&path, bytes).map_err(failed)?;
            }
        }
    }
    Ok(())
}

fn placeholder(index: usize) -> String {
    format!("00000000-0000-4000-8000-{index:012}")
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

fn fixed_notebook(output: &[u8], is_input: &dyn Fn(&str) -> bool) -> Option<Vec<u8>> {
    let text = std::str::from_utf8(output).ok()?;
    let notebook: serde_json::Value = serde_json::from_str(text).ok()?;
    notebook.get("nbformat")?;
    let mut ids: Vec<&str> = Vec::new();
    for cell in notebook.get("cells")?.as_array()? {
        if let Some(id) = cell.get("id").and_then(serde_json::Value::as_str)
            && is_random_uuid(id)
            && !ids.contains(&id)
            && !is_input(id)
        {
            ids.push(id);
        }
    }
    if ids.is_empty() {
        return None;
    }
    let mut fixed = text.to_owned();
    for (index, id) in ids.into_iter().enumerate() {
        fixed = fixed.replace(
            &format!("\"id\": \"{id}\""),
            &format!("\"id\": \"{}\"", placeholder(index)),
        );
    }
    Some(fixed.into_bytes())
}

/// Returns the UUID of a book whose only identifier is a random one.
fn book_uuid(package: &str) -> Option<&str> {
    let mut elements = package.split("<dc:identifier").skip(1);
    let element = elements.next()?;
    if elements.next().is_some() {
        return None;
    }
    let (_, text) = element.split_once('>')?;
    let (value, _) = text.split_once("</dc:identifier>")?;
    value
        .strip_prefix(URN_PREFIX)
        .filter(|uuid| is_random_uuid(uuid))
}

/// The navigation file `toc.ncx` repeats the identifier of the package file.
fn names_the_book(entry: &str) -> bool {
    entry.ends_with(".opf") || entry.ends_with(".ncx")
}

fn fixed_epub(output: &[u8], is_input: &dyn Fn(&str) -> bool) -> Option<Vec<u8>> {
    let mut archive = zip::ZipArchive::new(Cursor::new(output)).ok()?;
    let mut book_files = std::collections::BTreeMap::new();
    let mut uuid = None;
    for index in 0..archive.len() {
        let file = archive.by_index(index).ok()?;
        let name = file.name().ok()?.into_owned();
        if !names_the_book(&name) {
            continue;
        }
        let mut text = String::new();
        file.take(MAX_ARCHIVE_BYTES)
            .read_to_string(&mut text)
            .ok()?;
        if name.ends_with(".opf") {
            uuid = Some(book_uuid(&text)?.to_owned());
        }
        book_files.insert(index, text);
    }
    let uuid = uuid.filter(|uuid| !is_input(uuid))?;
    let (random, fixed) = (
        format!("{URN_PREFIX}{uuid}"),
        format!("{URN_PREFIX}{}", placeholder(0)),
    );

    let mut writer = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..archive.len() {
        let file = archive.by_index_raw(index).ok()?;
        let Some(text) = book_files.get(&index) else {
            writer.raw_copy_file(file).ok()?;
            continue;
        };
        let name = file.name().ok()?.into_owned();
        // Without compression the bytes do not depend on the version of the compressor.
        let mut options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        if let Some(time) = file.last_modified() {
            options = options.last_modified_time(time);
        }
        drop(file);
        writer.start_file(name, options).ok()?;
        writer
            .write_all(text.replace(&random, &fixed).as_bytes())
            .ok()?;
    }
    writer.finish().ok().map(Cursor::into_inner)
}

pub(crate) fn contains(bytes: &[u8], value: &str) -> bool {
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
        fixed(output.as_bytes(), &|value| input.contains(value))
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
                    "<dc:identifier id=\"i\">urn:uuid:{package}</dc:identifier><dc:source>urn:uuid:{B}</dc:source>"
                ),
            ),
            (
                "EPUB/text/ch001.xhtml",
                format!("<p>urn:uuid:{package}</p>"),
            ),
            (
                "EPUB/toc.ncx",
                format!("<meta name=\"dtb:uid\" content=\"urn:uuid:{navigation}\" />"),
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
        let fixed_book = fixed(&book(A, A), &|_| false).unwrap();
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
    fn a_navigation_file_with_another_identifier_stays_different() {
        let same = fixed(&book(A, A), &|_| false).unwrap();
        let other = fixed(&book(A, B), &|_| false).unwrap();
        assert_ne!(entries(&same), entries(&other));
    }

    #[test]
    fn a_book_identifier_of_the_input_and_a_different_archive_stay() {
        assert_eq!(fixed(&book(A, A), &|value| value == A), None);
        let two = "<dc:identifier>urn:uuid:".to_owned() + A + "</dc:identifier>";
        assert_eq!(
            fixed(&epub(&[("content.opf", two.repeat(2))]), &|_| false),
            None
        );
        assert_eq!(
            fixed(&epub(&[("word/document.xml", two)]), &|_| false),
            None
        );
        assert_eq!(fixed(ZIP_MAGIC, &|_| false), None);
    }
}

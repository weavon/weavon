//! Comparison of a Weavon result with the oracle result.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use weavon_archive::zip::{Archive as ZipArchive, ArchiveLimits};
use weavon_core::FormatId;

use crate::cases::{Outcome, OutputDigest, Stdout, Unit, UnitKind};
use crate::files::{FileChanges, FileState};
use crate::ordered_json::OrderedJson;

/// The output formats that are ZIP archives.
const ZIP_FORMATS: [&str; 7] = [
    "docx",
    "odt",
    "epub",
    "epub2",
    "epub3",
    "pptx",
    "chunkedhtml",
];

/// The largest total size of the entries that the harness reads from one archive.
pub(crate) const MAX_ARCHIVE_BYTES: u64 = 512 << 20;

/// The largest number of entries that the harness reads from one archive.
const MAX_ARCHIVE_ENTRIES: usize = 100_000;

/// The result of one comparison.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub(crate) struct Verdict {
    /// The exit codes are equal.
    pub exit_ok: bool,
    /// The standard error outputs are equal.
    pub stderr_ok: bool,
    /// The standard outputs have the same bytes.
    pub bytes_ok: bool,
    /// The standard outputs have the same content after normalization.
    pub content_ok: bool,
    /// The changes to the work folder are equal.
    pub files_ok: bool,
    /// The unit passes.
    pub pass: bool,
}

/// The first four bytes of a ZIP archive: a local file header signature.
pub(crate) const ZIP_MAGIC: &[u8] = b"PK\x03\x04";

/// Returns `true` when the unit passes on content and not on bytes.
///
/// A read unit compares document trees, with the order of the object keys.
/// A ZIP format compares archive entries.
/// A command unit whose oracle stdout is a ZIP archive compares archive entries.
/// Each other unit must have the same bytes.
fn content_is_enough(unit: &Unit, expected: &[u8]) -> bool {
    unit.kind == UnitKind::Read || has_zip_format(unit) || is_zip_stdout(unit, expected)
}

fn has_zip_format(unit: &Unit) -> bool {
    unit.to
        .as_deref()
        .is_some_and(|to| ZIP_FORMATS.contains(&to))
}

/// A command unit has no output format, so the harness identifies a ZIP
/// archive on stdout by its first bytes.
fn is_zip_stdout(unit: &Unit, stdout: &[u8]) -> bool {
    unit.kind == UnitKind::Command && stdout.starts_with(ZIP_MAGIC)
}

/// The semantic content of a ZIP archive. The timestamps, the compression
/// level and the central directory layout are not part of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Archive {
    /// The SHA-256 of the contents of each file entry by name. Directory
    /// entries are not included.
    entries: BTreeMap<String, String>,
    /// The name of the entry with the first local header.
    first: Option<String>,
    /// The first entry is stored without compression.
    first_stored: bool,
}

/// Reads an archive. An archive that is not valid, that is too large or that
/// has two entries with one name gives `None`.
pub(crate) fn read_archive(bytes: &[u8]) -> Option<Archive> {
    let limits = ArchiveLimits {
        max_input: u64::MAX,
        max_entries: MAX_ARCHIVE_ENTRIES,
        max_total: MAX_ARCHIVE_BYTES,
        max_entry: MAX_ARCHIVE_BYTES,
        max_ratio: None,
    };
    let mut archive = ZipArchive::open(bytes, limits).ok()?;
    let mut entries = BTreeMap::new();
    let mut first: Option<(u64, String, bool)> = None;
    for index in 0..archive.len() {
        let raw = archive.raw_entry(index).ok()?;
        let name = std::str::from_utf8(raw.name()).ok()?.to_owned();
        let start = raw.local_header_offset();
        if first.as_ref().is_none_or(|(offset, _, _)| start < *offset) {
            let stored = raw.method() == 0;
            first = Some((start, name.clone(), stored));
        }
        if name.ends_with('/') || name.ends_with('\\') {
            continue;
        }
        let contents = archive.read_index(index).ok()?;
        if entries
            .insert(name, weavon_core::shared::sha256_hex(&contents))
            .is_some()
        {
            return None;
        }
    }
    let (first, first_stored) = match first {
        Some((_, name, stored)) => (Some(name), stored),
        None => (None, false),
    };
    Some(Archive {
        entries,
        first,
        first_stored,
    })
}

/// Lists each difference between two archives, as text for a person.
///
/// The entry names and contents must be equal. The first entry must have the
/// same name: an EPUB container must start with `mimetype`. When the oracle
/// stores the first entry without compression, Weavon must do the same.
fn archive_differences(expected: &Archive, actual: &Archive) -> Vec<String> {
    let mut differences = Vec::new();
    if expected.first != actual.first {
        differences.push(format!(
            "first entry {:?}, weavon gives {:?}",
            expected.first.as_deref().unwrap_or(""),
            actual.first.as_deref().unwrap_or("")
        ));
    } else if expected.first_stored && !actual.first_stored {
        differences.push(format!(
            "first entry {:?} is compressed, the oracle stores it",
            expected.first.as_deref().unwrap_or("")
        ));
    }
    for (name, contents) in &expected.entries {
        match actual.entries.get(name) {
            None => differences.push(format!("missing entry {name:?}")),
            Some(other) if other != contents => {
                differences.push(format!("different entry {name:?}"));
            }
            Some(_) => {}
        }
    }
    for name in actual.entries.keys() {
        if !expected.entries.contains_key(name) {
            differences.push(format!("extra entry {name:?}"));
        }
    }
    differences
}

/// When the oracle archive starts with a stored `mimetype` entry, as an EPUB
/// or ODT container must, the Weavon archive must start with it too. The
/// order of the other entries does not matter.
fn keeps_stored_mimetype(expected: &Archive, actual: &Archive) -> bool {
    let stored_mimetype =
        |archive: &Archive| archive.first.as_deref() == Some("mimetype") && archive.first_stored;
    !stored_mimetype(expected) || stored_mimetype(actual)
}

/// Describes why the ZIP archive on the stdout of a command unit is different
/// from the oracle archive. Gives `None` when the unit does not compare
/// archives or when the archives are equal.
pub(crate) fn zip_stdout_difference(
    unit: &Unit,
    expected: &Stdout,
    actual: &Stdout,
) -> Option<String> {
    if unit.kind != UnitKind::Command {
        return None;
    }
    let (expected, actual) = match (expected.bytes(), actual.bytes()) {
        (Some(expected), Some(actual)) => {
            if !expected.starts_with(ZIP_MAGIC) || expected == actual {
                return None;
            }
            (read_archive(&expected), read_archive(&actual))
        }
        _ => {
            let (expected, actual) = (expected.digest(), actual.digest());
            if expected.zip.is_none() || expected == actual {
                return None;
            }
            (expected.zip, actual.zip)
        }
    };
    let (Some(expected), Some(actual)) = (expected, actual) else {
        return Some("stdout is not a valid ZIP archive, the bytes are different".to_owned());
    };
    let differences = archive_differences(&expected, &actual);
    (!differences.is_empty()).then(|| format!("ZIP stdout: {}", differences.join("; ")))
}

/// Compares two archives. A ZIP format needs the same entries and keeps a
/// stored `mimetype` entry first. A command unit also needs the same first entry.
fn same_archive(unit: &Unit, expected: &Archive, actual: &Archive) -> bool {
    if has_zip_format(unit) {
        expected.entries == actual.entries && keeps_stored_mimetype(expected, actual)
    } else {
        archive_differences(expected, actual).is_empty()
    }
}

fn same_content(unit: &Unit, expected: &[u8], actual: &[u8]) -> bool {
    if expected == actual {
        return true;
    }
    let is_json =
        unit.kind == UnitKind::Read || unit.to.as_deref() == Some(FormatId::Json.as_str());
    if is_json {
        let parse = |bytes: &[u8]| serde_json::from_slice::<OrderedJson>(bytes).ok();
        return matches!((parse(expected), parse(actual)), (Some(a), Some(b)) if a == b);
    }
    if has_zip_format(unit) || is_zip_stdout(unit, expected) {
        return matches!(
            (read_archive(expected), read_archive(actual)),
            (Some(a), Some(b)) if same_archive(unit, &a, &b)
        );
    }
    false
}

fn same_file_changes(expected: &FileChanges, actual: &FileChanges) -> bool {
    expected.len() == actual.len()
        && expected
            .iter()
            .zip(actual)
            .all(|((name, expected), (path, actual))| {
                name == path && same_file_state(expected, actual)
            })
}

fn same_file_state(expected: &Option<FileState>, actual: &Option<FileState>) -> bool {
    match (expected, actual) {
        (Some(FileState::InvalidZip { .. }), _) => false,
        (
            Some(FileState::Zip {
                sha256: expected_hash,
                first_stored_mimetype: expected_mimetype,
            }),
            Some(FileState::Zip {
                sha256: actual_hash,
                first_stored_mimetype: actual_mimetype,
            }),
        ) => expected_hash == actual_hash && (!expected_mimetype || *actual_mimetype),
        _ => expected == actual,
    }
}

/// Returns `true` when `unit` explicitly passes `--eol` on the command line
/// or sets an `eol:` key in one of its defaults files.
pub(crate) fn unit_sets_eol(unit: &Unit) -> bool {
    unit.args
        .iter()
        .any(|arg| arg == "--eol" || arg.starts_with("--eol="))
        || unit.files.values().any(|bytes| {
            std::str::from_utf8(bytes).is_ok_and(|text| {
                text.lines()
                    .any(|line| line.trim_start().starts_with("eol:"))
            })
        })
}

/// Returns `true` when `unit` explicitly tests `--eol=native`.
fn unit_sets_native_eol(unit: &Unit) -> bool {
    unit.args.iter().any(|arg| arg == "--eol=native")
        || unit
            .args
            .windows(2)
            .any(|pair| pair[0] == "--eol" && pair[1] == "native")
}

/// Strips `\r` before `\n` from UTF-8 text when comparing Windows native CRLF
/// output (for info commands, Lua stdout/stderr, and `--eol=native`) against
/// LF-only Unix-recorded oracle expectations.
fn strip_crlf(bytes: &[u8]) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
            i += 1;
            continue;
        }
        out.push(bytes[i]);
        i += 1;
    }
    out
}

struct StdoutVerdict {
    bytes_ok: bool,
    content_ok: bool,
    pass: bool,
}

fn compare_stdout_bytes(unit: &Unit, expected: &[u8], actual_raw: Vec<u8>) -> StdoutVerdict {
    let (actual, native_eol_ok) = if cfg!(windows) {
        let explicit_eol = unit_sets_eol(unit);
        let native_eol = unit_sets_native_eol(unit);
        let normalized = if !expected.contains(&b'\r') && (!explicit_eol || native_eol) {
            strip_crlf(&actual_raw)
        } else {
            actual_raw.clone()
        };
        // When a unit explicitly requests `--eol=native` on Windows and the
        // expected output contains LF, require actual output to emit CRLF.
        let native_ok = !native_eol
            || !expected.contains(&b'\n')
            || actual_raw.windows(2).any(|w| w == b"\r\n");
        (normalized, native_ok)
    } else {
        (actual_raw, true)
    };
    let bytes_ok = native_eol_ok && expected == actual;
    let content_ok = native_eol_ok && same_content(unit, expected, &actual);
    StdoutVerdict {
        bytes_ok,
        content_ok,
        pass: if content_is_enough(unit, expected) {
            content_ok
        } else {
            bytes_ok
        },
    }
}

/// Compares the digests of the standard outputs, when the stored result
/// keeps only a digest. A digest compares the bytes as they are, as the
/// digest of a captured file does. An archive compares the digests of its
/// entries, as `compare_stdout_bytes` compares their contents.
fn compare_stdout_digests(
    unit: &Unit,
    expected: &OutputDigest,
    actual: &OutputDigest,
) -> StdoutVerdict {
    let bytes_ok = expected.sha256 == actual.sha256 && expected.bytes == actual.bytes;
    let archive_unit = has_zip_format(unit) || unit.kind == UnitKind::Command;
    let content_ok = bytes_ok
        || (archive_unit
            && matches!(
                (&expected.zip, &actual.zip),
                (Some(expected), Some(actual)) if same_archive(unit, expected, actual)
            ));
    StdoutVerdict {
        bytes_ok,
        content_ok,
        pass: content_ok,
    }
}

/// Compares the outcome of Weavon with the outcome of the oracle.
pub(crate) fn compare(unit: &Unit, expected: &Outcome, actual: &Outcome) -> Verdict {
    let expected_err = expected.stderr_bytes();
    let actual_err_raw = actual.stderr_bytes();
    let actual_err = if cfg!(windows) && !expected_err.contains(&b'\r') {
        strip_crlf(&actual_err_raw)
    } else {
        actual_err_raw
    };
    let stdout = match (expected.stdout_bytes(), actual.stdout_bytes()) {
        (Some(expected_out), Some(actual_out)) => {
            compare_stdout_bytes(unit, &expected_out, actual_out)
        }
        _ => compare_stdout_digests(unit, &expected.stdout().digest(), &actual.stdout().digest()),
    };
    let exit_ok = expected.exit == actual.exit;
    let stderr_ok = expected_err == actual_err;
    let files_ok = unit.capture_files.is_none()
        || matches!(
            (&expected.file_changes, &actual.file_changes),
            (Some(expected), Some(actual)) if same_file_changes(expected, actual)
        );
    Verdict {
        exit_ok,
        stderr_ok,
        bytes_ok: stdout.bytes_ok,
        content_ok: stdout.content_ok,
        files_ok,
        pass: exit_ok && stderr_ok && stdout.pass && files_ok,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cases::Stdin;
    use weavon_archive::zip::ArchiveWriter;

    fn unit(kind: UnitKind, to: Option<&str>) -> Unit {
        Unit {
            id: "s/f/c#u".into(),
            file_key: "s/f".into(),
            local_id: "c#u".into(),
            kind,
            args: Vec::new(),
            stdin: Stdin::Bytes(Vec::new()),
            files: BTreeMap::new(),
            env: BTreeMap::new(),
            unset_env: Vec::new(),
            capture_files: None,
            fixtures: BTreeMap::new(),
            from: None,
            to: to.map(str::to_owned),
            covers: Vec::new(),
            reader_error: false,
            oracle_data: Vec::new(),
        }
    }

    fn outcome(exit: i32, stdout: &[u8], stderr: &[u8]) -> Outcome {
        Outcome::new(exit, stdout.to_vec(), stderr.to_vec())
    }

    #[test]
    fn identical_invalid_zip_files_do_not_pass() {
        let mut unit = unit(UnitKind::Command, None);
        unit.capture_files = Some(crate::files::CaptureFiles {
            zip: ["out.zip".to_owned()].into(),
        });
        let mut result = outcome(0, b"", b"");
        result.file_changes = Some(BTreeMap::from([(
            "out.zip".to_owned(),
            Some(FileState::InvalidZip {
                sha256: "same".to_owned(),
            }),
        )]));
        assert!(!compare(&unit, &result, &result).pass);
    }

    #[test]
    fn written_zip_needs_a_first_stored_mimetype_when_the_oracle_has_one() {
        let mut unit = unit(UnitKind::Command, None);
        unit.capture_files = Some(crate::files::CaptureFiles {
            zip: ["out.epub".to_owned()].into(),
        });
        let with_mimetype = |first_stored_mimetype| {
            let mut result = outcome(0, b"", b"");
            result.file_changes = Some(BTreeMap::from([(
                "out.epub".to_owned(),
                Some(FileState::Zip {
                    sha256: "same".to_owned(),
                    first_stored_mimetype,
                }),
            )]));
            result
        };
        let stored_first = with_mimetype(true);
        let repacked = with_mimetype(false);
        assert!(compare(&unit, &stored_first, &stored_first).pass);
        assert!(!compare(&unit, &stored_first, &repacked).pass);
        assert!(compare(&unit, &repacked, &stored_first).pass);
    }

    fn zip_bytes(entries: &[(&str, &[u8])], stored: bool) -> Vec<u8> {
        let mut writer = ArchiveWriter::new();
        for (name, contents) in entries {
            if stored {
                writer.write_stored(name, contents).unwrap();
            } else {
                writer.write_deflated(name, contents).unwrap();
            }
        }
        writer.finish().unwrap()
    }

    #[test]
    fn text_formats_need_the_same_bytes() {
        let html = unit(UnitKind::Write, Some("html"));
        let same = compare(
            &html,
            &outcome(0, b"<p>a</p>\n", b""),
            &outcome(0, b"<p>a</p>\n", b""),
        );
        assert_eq!(
            same,
            Verdict {
                exit_ok: true,
                stderr_ok: true,
                bytes_ok: true,
                content_ok: true,
                files_ok: true,
                pass: true
            }
        );
        let different = compare(
            &html,
            &outcome(0, b"<p>a</p>\n", b""),
            &outcome(0, b"<p>a</p>", b""),
        );
        assert!(!different.bytes_ok && !different.content_ok && !different.pass);
    }

    #[test]
    fn exit_code_and_stderr_are_part_of_the_verdict() {
        let html = unit(UnitKind::EndToEnd, Some("html"));
        let exit = compare(&html, &outcome(0, b"x", b""), &outcome(1, b"x", b""));
        assert!(!exit.exit_ok && exit.stderr_ok && exit.bytes_ok && !exit.pass);
        let stderr = compare(
            &html,
            &outcome(0, b"x", b"[WARNING] a\n"),
            &outcome(0, b"x", b""),
        );
        assert!(stderr.exit_ok && !stderr.stderr_ok && stderr.bytes_ok && !stderr.pass);
    }

    #[test]
    fn stderr_is_compared_by_bytes() {
        let command = unit(UnitKind::Command, None);
        let verdict = compare(
            &command,
            &outcome(0, b"", &[0xff]),
            &outcome(0, b"", &[0xfe]),
        );
        assert!(!verdict.stderr_ok && !verdict.pass);
        let verdict = compare(
            &command,
            &outcome(0, b"", &[0xff]),
            &outcome(0, b"", &[0xff]),
        );
        assert!(verdict.pass);
    }

    #[test]
    fn a_read_unit_compares_the_tree_and_not_the_bytes() {
        let read = unit(UnitKind::Read, None);
        let spaced = compare(
            &read,
            &outcome(0, br#"{"a":[1,2]}"#, b""),
            &outcome(0, br#"{ "a": [1, 2] }"#, b""),
        );
        assert!(!spaced.bytes_ok && spaced.content_ok && spaced.pass);
        let different = compare(
            &read,
            &outcome(0, br#"{"a":[1,2]}"#, b""),
            &outcome(0, br#"{"a":[1,3]}"#, b""),
        );
        assert!(!different.content_ok && !different.pass);
        let invalid = compare(&read, &outcome(0, b"{", b""), &outcome(0, b"{ ", b""));
        assert!(!invalid.content_ok && !invalid.pass);
    }

    #[test]
    fn a_read_unit_needs_the_metadata_keys_in_the_order_of_the_oracle() {
        let tree = |meta: &str| {
            format!(r#"{{"pandoc-api-version":[1,23,1,2],"meta":{{{meta}}},"blocks":[]}}"#)
                .into_bytes()
        };
        let title = r#""title":{"t":"MetaString","c":"T"}"#;
        let author = r#""author":{"t":"MetaString","c":"A"}"#;
        let oracle = tree(&format!("{title},{author}"));
        let read = unit(UnitKind::Read, None);
        let verdict = |actual: &str| {
            compare(
                &read,
                &outcome(0, &oracle, b""),
                &outcome(0, &tree(actual), b""),
            )
        };
        let same = verdict(&format!("{title}, {author}"));
        assert!(!same.bytes_ok && same.content_ok && same.pass);
        let swapped = verdict(&format!("{author},{title}"));
        assert!(!swapped.content_ok && !swapped.pass);
        let nested = |keys: &str| tree(&format!(r#""m":{{"t":"MetaMap","c":{{{keys}}}}}"#));
        let swapped_map = compare(
            &read,
            &outcome(0, &nested(&format!("{title},{author}")), b""),
            &outcome(0, &nested(&format!("{author},{title}")), b""),
        );
        assert!(!swapped_map.content_ok && !swapped_map.pass);
    }

    #[test]
    fn json_as_a_text_output_format_needs_the_same_bytes() {
        let write = unit(UnitKind::Write, Some("json"));
        let spaced = compare(
            &write,
            &outcome(0, br#"{"a":1}"#, b""),
            &outcome(0, br#"{"a": 1}"#, b""),
        );
        assert!(spaced.content_ok && !spaced.pass);
    }

    #[test]
    fn zip_formats_ignore_entry_order_and_compression() {
        let docx = unit(UnitKind::Write, Some("docx"));
        let a = zip_bytes(
            &[
                ("word/document.xml", b"<w/>"),
                ("[Content_Types].xml", b"<t/>"),
            ],
            false,
        );
        let b = zip_bytes(
            &[
                ("[Content_Types].xml", b"<t/>"),
                ("word/document.xml", b"<w/>"),
            ],
            true,
        );
        assert_ne!(a, b);
        let same = compare(&docx, &outcome(0, &a, b""), &outcome(0, &b, b""));
        assert!(!same.bytes_ok && same.content_ok && same.pass);

        let changed = zip_bytes(
            &[
                ("[Content_Types].xml", b"<t/>"),
                ("word/document.xml", b"<x/>"),
            ],
            true,
        );
        let different = compare(&docx, &outcome(0, &a, b""), &outcome(0, &changed, b""));
        assert!(!different.content_ok && !different.pass);

        let missing = zip_bytes(&[("[Content_Types].xml", b"<t/>")], true);
        assert!(!compare(&docx, &outcome(0, &a, b""), &outcome(0, &missing, b"")).pass);
        assert!(!compare(&docx, &outcome(0, &a, b""), &outcome(0, b"not a zip", b"")).pass);
    }

    #[test]
    fn an_archive_with_two_entries_of_one_name_does_not_pass() {
        let docx = unit(UnitKind::Write, Some("docx"));
        let expected = zip_bytes(&[("a.txt", b"good")], true);
        let mut actual = zip_bytes(&[("a.txt", b"bad!"), ("b.txt", b"good")], true);
        // Rename the second entry to the name of the first entry, in the local
        // header and in the central directory.
        let mut renamed = 0;
        for start in 0..actual.len().saturating_sub(4) {
            if &actual[start..start + 5] == b"b.txt" {
                actual[start..start + 5].copy_from_slice(b"a.txt");
                renamed += 1;
            }
        }
        assert_eq!(renamed, 2);
        assert!(
            !compare(
                &docx,
                &outcome(0, &expected, b""),
                &outcome(0, &actual, b"")
            )
            .pass
        );
        assert!(read_archive(&actual).is_none());
    }

    /// One entry of a test archive: name, contents, compression method,
    /// and modification year.
    type TestEntry<'a> = (&'a str, &'a [u8], bool, u16);

    fn archive_bytes(entries: &[TestEntry<'_>]) -> Vec<u8> {
        let mut writer = ArchiveWriter::new();
        for (name, contents, deflated, year) in entries {
            let unix_seconds = i64::from(year.saturating_sub(1970)) * 365 * 86_400 + 86_400;
            if *deflated {
                writer
                    .write_deflated_with_time(name, contents, Some(unix_seconds))
                    .unwrap();
            } else {
                writer
                    .write_stored_with_time(name, contents, Some(unix_seconds))
                    .unwrap();
            }
        }
        writer.finish().unwrap()
    }

    const STORED: bool = false;
    const DEFLATED: bool = true;
    const PAGE: &[u8] = b"<html><body><p>Some text, some text, some text.</p></body></html>\n";

    fn oracle_archive() -> Vec<u8> {
        archive_bytes(&[
            ("mimetype", b"application/epub+zip", STORED, 2023),
            ("index.html", PAGE, DEFLATED, 2023),
            ("sitemap.json", b"{}", DEFLATED, 2023),
        ])
    }

    fn command_verdict(expected: &[u8], actual: &[u8]) -> (Verdict, Option<String>) {
        let command = unit(UnitKind::Command, None);
        let (expected, actual) = (outcome(0, expected, b""), outcome(0, actual, b""));
        (
            compare(&command, &expected, &actual),
            zip_stdout_difference(&command, expected.stdout(), actual.stdout()),
        )
    }

    #[test]
    fn a_command_zip_on_stdout_ignores_time_stamps_and_compression_level() {
        let expected = oracle_archive();
        let actual = archive_bytes(&[
            ("mimetype", b"application/epub+zip", STORED, 2030),
            ("sitemap.json", b"{}", STORED, 2030),
            ("index.html", PAGE, STORED, 2030),
        ]);
        assert_ne!(expected, actual);
        let (verdict, difference) = command_verdict(&expected, &actual);
        assert!(!verdict.bytes_ok && verdict.content_ok && verdict.pass);
        assert_eq!(difference, None);

        let method_only = archive_bytes(&[
            ("mimetype", b"application/epub+zip", STORED, 2023),
            ("index.html", PAGE, STORED, 2023),
            ("sitemap.json", b"{}", DEFLATED, 2023),
        ]);
        let exp_zip = ZipArchive::open(&expected, ArchiveLimits::default()).unwrap();
        let act_zip = ZipArchive::open(&method_only, ArchiveLimits::default()).unwrap();
        let exp_page = exp_zip.raw_entry(1).unwrap();
        let act_page = act_zip.raw_entry(1).unwrap();
        assert_ne!(exp_page.method(), act_page.method());
        assert_ne!(exp_page.data(), act_page.data());
        assert_ne!(expected, method_only);
        let (verdict, difference) = command_verdict(&expected, &method_only);
        assert!(!verdict.bytes_ok && verdict.content_ok && verdict.pass);
        assert_eq!(difference, None);
    }

    #[test]
    fn a_command_zip_on_stdout_with_other_entries_fails_with_the_entry_names() {
        let expected = oracle_archive();
        let cases: [(Vec<u8>, &str); 5] = [
            (
                archive_bytes(&[
                    ("mimetype", b"application/epub+zip", STORED, 2023),
                    ("index.html", b"<p>changed</p>", DEFLATED, 2023),
                    ("sitemap.json", b"{}", DEFLATED, 2023),
                ]),
                "ZIP stdout: different entry \"index.html\"",
            ),
            (
                archive_bytes(&[
                    ("mimetype", b"application/epub+zip", STORED, 2023),
                    ("index.html", PAGE, DEFLATED, 2023),
                ]),
                "ZIP stdout: missing entry \"sitemap.json\"",
            ),
            (
                archive_bytes(&[
                    ("mimetype", b"application/epub+zip", STORED, 2023),
                    ("index.html", PAGE, DEFLATED, 2023),
                    ("sitemap.json", b"{}", DEFLATED, 2023),
                    ("extra.css", b"p {}", DEFLATED, 2023),
                ]),
                "ZIP stdout: extra entry \"extra.css\"",
            ),
            (
                archive_bytes(&[
                    ("index.html", PAGE, DEFLATED, 2023),
                    ("mimetype", b"application/epub+zip", STORED, 2023),
                    ("sitemap.json", b"{}", DEFLATED, 2023),
                ]),
                "ZIP stdout: first entry \"mimetype\", weavon gives \"index.html\"",
            ),
            (
                archive_bytes(&[
                    ("mimetype", b"application/epub+zip", DEFLATED, 2023),
                    ("index.html", PAGE, DEFLATED, 2023),
                    ("sitemap.json", b"{}", DEFLATED, 2023),
                ]),
                "ZIP stdout: first entry \"mimetype\" is compressed, the oracle stores it",
            ),
        ];
        for (actual, message) in cases {
            let (verdict, difference) = command_verdict(&expected, &actual);
            assert!(!verdict.content_ok && !verdict.pass, "{message}");
            assert_eq!(difference.as_deref(), Some(message));
        }
    }

    #[test]
    fn a_damaged_zip_on_stdout_needs_the_same_bytes() {
        let valid = oracle_archive();
        let truncated = &valid[..valid.len() - 10];
        assert!(truncated.starts_with(ZIP_MAGIC) && read_archive(truncated).is_none());
        let mut damaged = valid.clone();
        let end = damaged.len() - 22;
        damaged[end..end + 4].copy_from_slice(b"XXXX");
        assert!(read_archive(&damaged).is_none());

        let not_valid = Some("stdout is not a valid ZIP archive, the bytes are different");
        for (expected, actual) in [
            (truncated, valid.as_slice()),
            (valid.as_slice(), truncated),
            (damaged.as_slice(), valid.as_slice()),
            (truncated, damaged.as_slice()),
        ] {
            let (verdict, difference) = command_verdict(expected, actual);
            assert!(!verdict.content_ok && !verdict.pass);
            assert_eq!(difference.as_deref(), not_valid);
        }
        let (verdict, difference) = command_verdict(truncated, truncated);
        assert!(verdict.bytes_ok && verdict.pass);
        assert_eq!(difference, None);
    }

    #[test]
    fn command_stdout_that_is_not_a_zip_needs_the_same_bytes() {
        let valid = oracle_archive();
        let (verdict, difference) = command_verdict(b"PK text\n", b"PK text \n");
        assert!(!verdict.content_ok && !verdict.pass);
        assert_eq!(difference, None);
        // Only the oracle stdout selects the ZIP comparison.
        let (verdict, difference) = command_verdict(b"text\n", &valid);
        assert!(!verdict.pass);
        assert_eq!(difference, None);
        let (verdict, _) = command_verdict(&valid, b"text\n");
        assert!(!verdict.pass);
    }

    #[test]
    fn a_zip_comparison_does_not_apply_to_text_formats() {
        let html = unit(UnitKind::Write, Some("html"));
        let a = zip_bytes(&[("a", b"1"), ("b", b"2")], false);
        let b = zip_bytes(&[("b", b"2"), ("a", b"1")], false);
        assert!(!compare(&html, &outcome(0, &a, b""), &outcome(0, &b, b"")).pass);
    }

    #[test]
    fn a_zip_writer_unit_needs_the_stored_mimetype_first_only_when_the_oracle_has_it() {
        let write = |to: &str, expected: &[u8], actual: &[u8]| {
            compare(
                &unit(UnitKind::Write, Some(to)),
                &outcome(0, expected, b""),
                &outcome(0, actual, b""),
            )
            .pass
        };
        let expected = oracle_archive();
        let reordered = archive_bytes(&[
            ("mimetype", b"application/epub+zip", STORED, 2030),
            ("sitemap.json", b"{}", DEFLATED, 2030),
            ("index.html", PAGE, DEFLATED, 2030),
        ]);
        assert!(write("epub", &expected, &reordered));
        let mimetype_later = archive_bytes(&[
            ("index.html", PAGE, DEFLATED, 2023),
            ("mimetype", b"application/epub+zip", STORED, 2023),
            ("sitemap.json", b"{}", DEFLATED, 2023),
        ]);
        assert!(!write("epub", &expected, &mimetype_later));
        let compressed = archive_bytes(&[
            ("mimetype", b"application/epub+zip", DEFLATED, 2023),
            ("index.html", PAGE, DEFLATED, 2023),
            ("sitemap.json", b"{}", DEFLATED, 2023),
        ]);
        assert!(!write("epub", &expected, &compressed));
        let docx = archive_bytes(&[
            ("[Content_Types].xml", b"<Types/>", DEFLATED, 2023),
            ("word/document.xml", PAGE, DEFLATED, 2023),
        ]);
        let docx_reordered = archive_bytes(&[
            ("word/document.xml", PAGE, DEFLATED, 2023),
            ("[Content_Types].xml", b"<Types/>", DEFLATED, 2023),
        ]);
        assert!(write("docx", &docx, &docx_reordered));
    }

    fn keeps_digest(mut unit: Unit) -> Unit {
        unit.oracle_data = vec!["reference.odt".to_owned()];
        unit
    }

    #[test]
    fn a_stored_digest_holds_no_output_bytes_and_passes_only_the_same_bytes() {
        let fodt = keeps_digest(unit(UnitKind::Command, None));
        let oracle = outcome(0, b"<office:document-styles/>\n", b"");
        let stored = oracle.clone().stored_for(&fodt);
        let json = serde_json::to_string(&stored).unwrap();
        assert!(!json.contains("office"), "{json}");
        let stored: Outcome = serde_json::from_str(&json).unwrap();
        assert_eq!(stored.stdout_bytes(), None);

        let same = compare(&fodt, &stored, &oracle);
        assert!(same.bytes_ok && same.pass);
        let wrong: [&[u8]; 3] = [
            b"<office:document-styles/>",
            b"<office:document-styles/>\r\n",
            b"<office:document-style5/>\n",
        ];
        for wrong in wrong {
            let verdict = compare(&fodt, &stored, &outcome(0, wrong, b""));
            assert!(!verdict.bytes_ok && !verdict.content_ok && !verdict.pass);
        }
    }

    #[test]
    fn a_stored_archive_digest_compares_the_entries() {
        let docx = keeps_digest(unit(UnitKind::Write, Some("docx")));
        let oracle = archive_bytes(&[
            ("[Content_Types].xml", b"<Types/>", DEFLATED, 2023),
            ("word/styles.xml", PAGE, DEFLATED, 2023),
        ]);
        let stored = outcome(0, &oracle, b"").stored_for(&docx);
        assert_eq!(stored.stdout_bytes(), None);
        let repacked = archive_bytes(&[
            ("word/styles.xml", PAGE, STORED, 2030),
            ("[Content_Types].xml", b"<Types/>", DEFLATED, 2030),
        ]);
        let verdict = compare(&docx, &stored, &outcome(0, &repacked, b""));
        assert!(!verdict.bytes_ok && verdict.content_ok && verdict.pass);
        let changed = archive_bytes(&[
            ("[Content_Types].xml", b"<Types/>", DEFLATED, 2023),
            ("word/styles.xml", b"<w:styles/>", DEFLATED, 2023),
        ]);
        assert!(!compare(&docx, &stored, &outcome(0, &changed, b"")).pass);
        assert!(!compare(&docx, &stored, &outcome(0, b"not a zip", b"")).pass);

        let command = keeps_digest(unit(UnitKind::Command, None));
        let stored = outcome(0, &oracle_archive(), b"").stored_for(&command);
        let mimetype_later = outcome(
            0,
            &archive_bytes(&[
                ("index.html", PAGE, DEFLATED, 2023),
                ("mimetype", b"application/epub+zip", STORED, 2023),
                ("sitemap.json", b"{}", DEFLATED, 2023),
            ]),
            b"",
        );
        assert!(!compare(&command, &stored, &mimetype_later).pass);
        assert_eq!(
            zip_stdout_difference(&command, stored.stdout(), mimetype_later.stdout()).as_deref(),
            Some("ZIP stdout: first entry \"mimetype\", weavon gives \"index.html\"")
        );
    }
}

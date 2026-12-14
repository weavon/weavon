use weavon_archive::zip::ArchiveWriter;

use super::*;

const TIME: i64 = 1_767_323_046;

/// Returns a ZIP archive with one deflated entry for each name and data.
fn zip(entries: &[(&str, &[u8], i64)]) -> Vec<u8> {
    let mut writer = ArchiveWriter::new();
    for (name, data, time) in entries {
        writer
            .write_deflated_with_time(name, data, Some(*time))
            .unwrap();
    }
    writer.finish().unwrap()
}

fn copies(source: &[u8], written: &[u8], changed: &[&str]) -> Result<usize, DocxEditError> {
    let limits = ArchiveLimits::default();
    let written = Archive::open(written, limits).unwrap();
    check_copies(source, &written, &changed.iter().copied().collect(), limits)
}

#[test]
fn a_kept_entry_after_a_longer_changed_entry_passes() {
    let source = zip(&[("a.xml", b"<a/>", TIME), ("b.xml", b"<b/>", TIME)]);
    let written = zip(&[
        ("a.xml", b"<a>a longer part</a>", TIME),
        ("b.xml", b"<b/>", TIME),
    ]);
    assert_eq!(copies(&source, &written, &["a.xml"]), Ok(1));
}

#[test]
fn a_kept_entry_with_another_time_is_refused() {
    let source = zip(&[("a.xml", b"<a/>", TIME), ("b.xml", b"<b/>", TIME)]);
    let written = zip(&[("a.xml", b"<a/>", TIME), ("b.xml", b"<b/>", TIME + 60)]);
    assert_eq!(
        copies(&source, &written, &[]),
        Err(DocxEditError::verify(
            Some("b.xml"),
            "the written entry is not a byte copy of the source entry"
        ))
    );
}

#[test]
fn a_written_package_with_another_entry_order_is_refused() {
    let source = zip(&[("a.xml", b"<a/>", TIME), ("b.xml", b"<b/>", TIME)]);
    let written = zip(&[("b.xml", b"<b/>", TIME), ("a.xml", b"<a/>", TIME)]);
    assert!(matches!(
        copies(&source, &written, &[]),
        Err(DocxEditError::Verify { part: Some(part), .. }) if part == "a.xml"
    ));
}

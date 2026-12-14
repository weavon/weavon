use weavon_archive::zip::ArchiveWriter;

use super::*;

const TIME: i64 = 1_767_323_046;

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

struct File<'a> {
    name: &'a [u8],
    utf8: bool,
    data: &'a [u8],
}

/// A ZIP archive of stored entries. The CRC-32 fields are 0, because the
/// copy check reads the raw records and not the data.
fn stored_zip(files: &[File<'_>]) -> Vec<u8> {
    let u16_of = |len: usize| u16::try_from(len).unwrap().to_le_bytes();
    let u32_of = |len: usize| u32::try_from(len).unwrap().to_le_bytes();
    let mut out = Vec::new();
    let mut central = Vec::new();
    for file in files {
        let flags: u16 = if file.utf8 { 0x0800 } else { 0 };
        let offset = out.len();
        let fields = [
            20u16.to_le_bytes().as_slice(),
            &flags.to_le_bytes(),
            &0u16.to_le_bytes(),
            &0u16.to_le_bytes(),
            &0x21u16.to_le_bytes(),
            &0u32.to_le_bytes(),
            &u32_of(file.data.len()),
            &u32_of(file.data.len()),
            &u16_of(file.name.len()),
            &0u16.to_le_bytes(),
        ]
        .concat();
        out.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        out.extend_from_slice(&fields);
        out.extend_from_slice(file.name);
        out.extend_from_slice(file.data);
        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&fields);
        central.extend_from_slice(&[0; 10]);
        central.extend_from_slice(&u32_of(offset));
        central.extend_from_slice(file.name);
    }
    let central_at = out.len();
    out.extend_from_slice(&central);
    out.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    out.extend_from_slice(&[0; 4]);
    out.extend_from_slice(&u16_of(files.len()));
    out.extend_from_slice(&u16_of(files.len()));
    out.extend_from_slice(&u32_of(central.len()));
    out.extend_from_slice(&u32_of(central_at));
    out.extend_from_slice(&[0; 2]);
    out
}

#[test]
fn an_entry_with_a_name_that_is_not_utf8_is_checked_when_a_part_with_its_lossy_name_changed() {
    let changed = "a\u{FFFD}.xml";
    let raw: &[u8] = b"a\xff.xml";
    let file = |name, utf8, data| File { name, utf8, data };
    let source = stored_zip(&[
        file(changed.as_bytes(), true, b"<a/>"),
        file(raw, false, b"<b/>"),
    ]);
    let written = stored_zip(&[
        file(changed.as_bytes(), true, b"<a>new</a>"),
        file(raw, false, b"<c/>"),
    ]);
    assert!(
        matches!(
            copies(&source, &written, &[changed]),
            Err(DocxEditError::Verify { part: Some(_), .. })
        ),
        "{:?}",
        copies(&source, &written, &[changed])
    );
}

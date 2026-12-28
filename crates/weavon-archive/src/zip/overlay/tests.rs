use super::super::DEFLATED;
use super::*;

const TIME: Option<i64> = Some(1_700_000_000);
const DOCUMENT: &str = "word/document.xml";

fn package() -> Vec<u8> {
    let mut writer = ArchiveWriter::new();
    writer
        .write_stored("mimetype", b"application/test")
        .unwrap();
    for (name, bytes) in [
        ("[Content_Types].xml", &b"<Types/>"[..]),
        ("_rels/.rels", b"<Relationships/>"),
        (DOCUMENT, &b"<w:document>old</w:document>".repeat(20)),
        ("word/media/image1.png", b"\x89PNG"),
    ] {
        writer.write_deflated_with_time(name, bytes, TIME).unwrap();
    }
    writer.finish().unwrap()
}

fn open(bytes: &[u8]) -> Archive<'_> {
    Archive::open(bytes, ArchiveLimits::default()).unwrap()
}

fn records(bytes: &[u8]) -> Vec<(Vec<u8>, [&[u8]; 3])> {
    open(bytes)
        .raw_entries()
        .map(|entry| {
            let entry = entry.unwrap();
            let descriptor = entry.data_descriptor().unwrap_or_default();
            (
                entry.name().to_vec(),
                [entry.local_header(), entry.data(), descriptor],
            )
        })
        .collect()
}

fn overlay(bytes: &[u8]) -> ArchiveOverlay<'_> {
    ArchiveOverlay::open(bytes, ArchiveLimits::default()).unwrap()
}

#[test]
fn an_overlay_with_no_change_writes_the_source_bytes() {
    let source = package();
    let output = overlay(&source).write().unwrap();
    assert_eq!(output.bytes, source);
    assert_eq!(output.kept_count, 5);
    assert!(output.changed_parts.is_empty());
    assert!(output.added_parts.is_empty());
    assert!(output.removed_parts.is_empty());
}

#[test]
fn a_replaced_part_changes_only_its_own_entry() {
    let source = package();
    let mut package = overlay(&source);
    let old = package.part(DOCUMENT).unwrap().unwrap().into_owned();
    let new = String::from_utf8(old).unwrap().replace("old", "new");
    package.replace(DOCUMENT, new.clone().into_bytes()).unwrap();
    assert_eq!(
        package.part(DOCUMENT).unwrap().as_deref(),
        Some(new.as_bytes())
    );
    let output = package.write().unwrap();
    assert_eq!(output.changed_parts, [DOCUMENT]);
    assert_eq!(output.kept_count, 4);

    let before = records(&source);
    let after = records(&output.bytes);
    assert_eq!(after.len(), before.len());
    for (before, after) in before.iter().zip(&after) {
        assert_eq!(after.0, before.0, "the entry order stays");
        if after.0 != DOCUMENT.as_bytes() {
            assert_eq!(after.1, before.1, "{}", String::from_utf8_lossy(&after.0));
        }
    }
    let mut written = open(&output.bytes);
    assert_eq!(
        written.read(DOCUMENT).unwrap().as_deref(),
        Some(new.as_bytes())
    );
    let document = written.entry_names().iter().position(|n| *n == DOCUMENT);
    assert_eq!(written.entry_modified(document.unwrap()), TIME);
    assert_eq!(written.raw_entry(3).unwrap().method(), 8);
}

#[test]
fn a_replaced_stored_part_stays_stored() {
    let source = package();
    let mut package = overlay(&source);
    package
        .replace("mimetype", b"application/other".to_vec())
        .unwrap();
    let output = package.write().unwrap();
    let mut written = open(&output.bytes);
    let mimetype = written.raw_entry(0).unwrap();
    assert_eq!(mimetype.name(), b"mimetype");
    assert_eq!(mimetype.method(), 0);
    assert_eq!(mimetype.data(), b"application/other");
    assert_eq!(
        written.read("mimetype").unwrap().as_deref(),
        Some(&b"application/other"[..])
    );
}

#[test]
fn added_and_removed_parts_keep_the_order_of_the_other_parts() {
    let source = package();
    let mut package = overlay(&source);
    package.remove("word/media/image1.png").unwrap();
    package
        .add("word/comments.xml", b"<w:comments/>".to_vec())
        .unwrap();
    package
        .add("customXml/item1.xml", b"<a/>".to_vec())
        .unwrap();
    package
        .replace("customXml/item1.xml", b"<b/>".to_vec())
        .unwrap();
    assert_eq!(package.part("word/media/image1.png").unwrap(), None);
    assert_eq!(
        package.part("customXml/item1.xml").unwrap().as_deref(),
        Some(&b"<b/>"[..])
    );
    let output = package.write().unwrap();
    assert_eq!(output.removed_parts, ["word/media/image1.png"]);
    assert_eq!(
        output.added_parts,
        ["word/comments.xml", "customXml/item1.xml"]
    );
    assert_eq!(output.kept_count, 4);
    let mut written = open(&output.bytes);
    assert_eq!(
        written.entry_names(),
        [
            "mimetype",
            "[Content_Types].xml",
            "_rels/.rels",
            DOCUMENT,
            "word/comments.xml",
            "customXml/item1.xml",
        ]
    );
    assert_eq!(
        written.read("customXml/item1.xml").unwrap().as_deref(),
        Some(&b"<b/>"[..])
    );
    let before = records(&source);
    assert_eq!(&records(&output.bytes)[..4], &before[..4]);
}

#[test]
fn a_removed_part_that_comes_back_keeps_its_position() {
    let source = package();
    let mut package = overlay(&source);
    package.remove("_rels/.rels").unwrap();
    package
        .add("_rels/.rels", b"<Relationships/>".to_vec())
        .unwrap();
    let output = package.write().unwrap();
    assert_eq!(output.changed_parts, ["_rels/.rels"]);
    assert!(output.removed_parts.is_empty());
    assert!(output.added_parts.is_empty());
    assert_eq!(open(&output.bytes).entry_names()[2], "_rels/.rels");
}

#[test]
fn calls_on_a_missing_or_existing_part_fail_and_change_nothing() {
    let source = package();
    let mut package = overlay(&source);
    let write_error = |result: Result<(), ArchiveError>| {
        assert!(
            matches!(result, Err(ArchiveError::Write { .. })),
            "{result:?}"
        );
    };
    write_error(package.replace("word/missing.xml", Vec::new()));
    write_error(package.remove("word/missing.xml"));
    write_error(package.add(DOCUMENT, Vec::new()));
    package.add("new.xml", Vec::new()).unwrap();
    write_error(package.add("new.xml", Vec::new()));
    package.remove("new.xml").unwrap();
    write_error(package.remove("new.xml"));
    write_error(package.replace("new.xml", Vec::new()));
    package.remove(DOCUMENT).unwrap();
    write_error(package.remove(DOCUMENT));
    write_error(package.replace(DOCUMENT, Vec::new()));
    assert_eq!(package.part("word/missing.xml").unwrap(), None);
    let output = package.write().unwrap();
    assert_eq!(output.removed_parts, [DOCUMENT]);
    assert_eq!(output.kept_count, 4);
}

fn limited(bytes: &[u8], limits: ArchiveLimits) -> ArchiveOverlay<'_> {
    ArchiveOverlay::open(bytes, limits).unwrap()
}

#[test]
fn the_limits_bound_each_part_the_entry_count_and_the_total_size() {
    let source = package();
    let limits = ArchiveLimits {
        max_entry: 100,
        ..ArchiveLimits::default()
    };
    let mut package = limited(&source, limits);
    for result in [
        package.add("big.xml", vec![b'x'; 101]),
        package.replace(DOCUMENT, vec![b'x'; 101]),
    ] {
        assert!(
            matches!(result, Err(ArchiveError::EntryTooLarge { limit: 100, .. })),
            "{result:?}"
        );
    }
    package.add("small.xml", vec![b'x'; 100]).unwrap();
    assert_eq!(package.write().unwrap().added_parts, ["small.xml"]);

    let mut package = limited(
        &source,
        ArchiveLimits {
            max_entries: 6,
            ..ArchiveLimits::default()
        },
    );
    package.add("one.xml", Vec::new()).unwrap();
    package.add("two.xml", Vec::new()).unwrap();
    assert_eq!(
        package.write().err(),
        Some(ArchiveError::TooManyEntries { count: 7, limit: 6 })
    );

    let total: u64 = open(&source)
        .raw_entries()
        .map(|entry| entry.unwrap().input_size())
        .sum();
    let mut package = limited(
        &source,
        ArchiveLimits {
            max_total: total + 10,
            ..ArchiveLimits::default()
        },
    );
    package.add("ten.xml", vec![b'x'; 10]).unwrap();
    assert!(package.write().is_ok());
    let mut package = limited(
        &source,
        ArchiveLimits {
            max_total: total + 10,
            ..ArchiveLimits::default()
        },
    );
    package.add("eleven.xml", vec![b'x'; 11]).unwrap();
    assert_eq!(
        package.write(),
        Err(ArchiveError::TotalTooLarge { limit: total + 10 })
    );
}

#[test]
fn an_unsafe_part_name_is_an_error() {
    let source = package();
    let mut package = overlay(&source);
    let long = "a".repeat(usize::from(u16::MAX) + 1);
    for name in [
        "",
        "/word/x.xml",
        "../x.xml",
        "word/../../x.xml",
        "word/..",
        r"word\x.xml",
        "word/x\0.xml",
        long.as_str(),
    ] {
        let result = package.add(name, Vec::new());
        assert!(
            matches!(result, Err(ArchiveError::Write { .. })),
            "{name:?}: {result:?}"
        );
    }
    package.add("word/..x/x.xml", Vec::new()).unwrap();
    package
        .add(&long[..usize::from(u16::MAX)], Vec::new())
        .unwrap();
    assert_eq!(package.write().unwrap().added_parts.len(), 2);
}

fn first_entry(bytes: &[u8]) -> (Vec<u8>, u16, usize) {
    let entry = open(bytes).raw_entry(0).unwrap();
    let extra_len = u16::from_le_bytes([entry.local_header()[28], entry.local_header()[29]]);
    (
        entry.name().to_vec(),
        entry.method(),
        usize::from(extra_len),
    )
}

#[test]
fn an_added_mimetype_part_goes_first_and_is_stored() {
    let mut writer = ArchiveWriter::new();
    writer
        .write_deflated("META-INF/container.xml", b"<container/>")
        .unwrap();
    let source = writer.finish().unwrap();
    let mut package = overlay(&source);
    package
        .add("OEBPS/content.opf", b"<package/>".to_vec())
        .unwrap();
    package
        .add("mimetype", b"application/epub+zip".to_vec())
        .unwrap();
    let output = package.write().unwrap();
    assert_eq!(output.added_parts, ["mimetype", "OEBPS/content.opf"]);
    assert_eq!(first_entry(&output.bytes), (b"mimetype".to_vec(), 0, 0));
    assert_eq!(
        open(&output.bytes).entry_names(),
        ["mimetype", "META-INF/container.xml", "OEBPS/content.opf"]
    );

    let mut writer = ArchiveWriter::new();
    writer.write_deflated("a.xml", b"<a/>").unwrap();
    writer
        .write_deflated("mimetype", b"application/epub+zip")
        .unwrap();
    let late = writer.finish().unwrap();
    let mut package = overlay(&late);
    package.remove("mimetype").unwrap();
    package
        .add("mimetype", b"application/epub+zip".to_vec())
        .unwrap();
    assert_eq!(
        package.part("mimetype").unwrap().as_deref(),
        Some(&b"application/epub+zip"[..])
    );
    let output = package.write().unwrap();
    assert_eq!(first_entry(&output.bytes), (b"mimetype".to_vec(), 0, 0));
    assert_eq!(open(&output.bytes).entry_names(), ["mimetype", "a.xml"]);
}

#[test]
fn a_deflated_first_mimetype_that_comes_back_is_stored() {
    let mut writer = ArchiveWriter::new();
    writer
        .write_deflated("mimetype", b"application/epub+zip")
        .unwrap();
    writer.write_deflated("a.xml", b"<a/>").unwrap();
    let source = writer.finish().unwrap();
    assert_eq!(first_entry(&source).1, 8);
    let mut package = overlay(&source);
    package.remove("mimetype").unwrap();
    package
        .add("mimetype", b"application/epub+zip".to_vec())
        .unwrap();
    let output = package.write().unwrap();
    assert_eq!(first_entry(&output.bytes), (b"mimetype".to_vec(), 0, 0));
    let mut written = open(&output.bytes);
    assert_eq!(written.entry_names(), ["mimetype", "a.xml"]);
    assert_eq!(
        written.read("mimetype").unwrap().as_deref(),
        Some(&b"application/epub+zip"[..])
    );
}

fn one_entry(name: &[u8], flags: u16, extra: &[u8]) -> Vec<u8> {
    use super::super::{put16, put32};
    let data = b"data";
    let crc = super::super::crc32_bytes(data);
    let mut out = Vec::new();
    put32(&mut out, 0x0403_4b50);
    for value in [20, flags, 0, 0, 33] {
        put16(&mut out, value);
    }
    for value in [crc, 4, 4] {
        put32(&mut out, value);
    }
    put16(&mut out, name.len() as u16);
    put16(&mut out, 0);
    out.extend_from_slice(name);
    out.extend_from_slice(data);
    let central_start = out.len();
    put32(&mut out, 0x0201_4b50);
    for value in [20, 20, flags, 0, 0, 33] {
        put16(&mut out, value);
    }
    for value in [crc, 4, 4] {
        put32(&mut out, value);
    }
    put16(&mut out, name.len() as u16);
    put16(&mut out, extra.len() as u16);
    out.extend_from_slice(&[0; 14]);
    out.extend_from_slice(name);
    out.extend_from_slice(extra);
    let central_len = out.len() - central_start;
    put32(&mut out, 0x0605_4b50);
    put32(&mut out, 0);
    put16(&mut out, 1);
    put16(&mut out, 1);
    put32(&mut out, central_len as u32);
    put32(&mut out, central_start as u32);
    put16(&mut out, 0);
    out
}

#[test]
fn an_entry_with_no_exact_name_is_kept_and_has_no_part() {
    let raw = b"a.txt";
    let mut unicode_path = Vec::new();
    unicode_path.extend_from_slice(&0x7075u16.to_le_bytes());
    unicode_path.extend_from_slice(&(5 + "\u{e4}.txt".len() as u16).to_le_bytes());
    unicode_path.push(1);
    unicode_path.extend_from_slice(&super::super::crc32_bytes(raw).to_le_bytes());
    unicode_path.extend_from_slice("\u{e4}.txt".as_bytes());
    let renamed = one_entry(raw, 0, &unicode_path);
    let cp437 = one_entry("caf\u{e9}.txt".as_bytes(), 0, &[]);
    for (source, name) in [(&renamed, "a.txt"), (&cp437, "caf\u{e9}.txt")] {
        let mut package = overlay(source);
        assert_eq!(package.part(name).unwrap(), None);
        assert!(matches!(
            package.replace(name, b"new".to_vec()),
            Err(ArchiveError::Write { .. })
        ));
        assert!(matches!(
            package.remove(name),
            Err(ArchiveError::Write { .. })
        ));
        let output = package.write().unwrap();
        assert_eq!(&output.bytes, source);
        assert_eq!(output.kept_count, 1);
    }
}

fn package_with_a_zip64_locator_in_a_comment() -> Vec<u8> {
    use super::super::{CENTRAL_LEN, EOCD_LEN, ZIP64_EOCD_SIG, ZIP64_LOCATOR_SIG, put32, put64};
    const CENTRAL_COMMENT_LEN: usize = 32;
    const END_DIRECTORY_SIZE: usize = 12;
    let mut end_record = Vec::new();
    put32(&mut end_record, ZIP64_EOCD_SIG);
    end_record.extend_from_slice(&[0; 20]);
    for value in [5, 5, 0, 0] {
        put64(&mut end_record, value);
    }
    let mut writer = ArchiveWriter::new();
    writer.write_stored("a", &end_record).unwrap();
    let end_record_at = writer.written_len() - (CENTRAL_LEN + 1) - end_record.len();
    writer.write_stored("separator", b"").unwrap();
    let mut bytes = writer.finish().unwrap();

    let mut locator = Vec::new();
    put32(&mut locator, ZIP64_LOCATOR_SIG);
    put32(&mut locator, 0);
    put64(&mut locator, end_record_at as u64);
    put32(&mut locator, 1);
    let end = bytes.len() - EOCD_LEN;
    let central = end - (CENTRAL_LEN + "separator".len()) - (CENTRAL_LEN + 1);
    bytes[central + CENTRAL_COMMENT_LEN] = locator.len() as u8;
    bytes[end + END_DIRECTORY_SIZE] += locator.len() as u8;
    let comment = central + CENTRAL_LEN + 1;
    bytes.splice(comment..comment, locator);
    bytes
}

#[test]
fn a_zip64_locator_in_the_last_comment_does_not_describe_the_copy() {
    let source = package_with_a_zip64_locator_in_a_comment();
    let mut package = overlay(&source);
    package.remove("separator").unwrap();
    let output = package.write().unwrap();
    assert_eq!(open(&output.bytes).entry_names(), ["a"]);
    assert_eq!(records(&output.bytes)[0], records(&source)[0]);
}

#[test]
fn a_new_part_above_the_ratio_limit_is_stored() {
    const FOUR_MIB: usize = 4 << 20;
    let source = package();
    let zeros = vec![0; FOUR_MIB];
    let text = b"<w:p/>".repeat(FOUR_MIB / 6);
    let mut package = overlay(&source);
    package.replace(DOCUMENT, zeros.clone()).unwrap();
    package.add("zeros.bin", zeros.clone()).unwrap();
    package.add("small.bin", vec![0; 1 << 20]).unwrap();
    let output = package.write().unwrap();
    let mut written = open(&output.bytes);
    for (name, bytes, method) in [
        (DOCUMENT, &zeros[..], STORED),
        ("zeros.bin", &zeros, STORED),
        ("small.bin", &zeros[..1 << 20], DEFLATED),
    ] {
        assert_eq!(
            written.read(name).unwrap().as_deref(),
            Some(bytes),
            "{name}"
        );
        let idx = written.position(name).unwrap();
        assert_eq!(written.raw_entry(idx).unwrap().method(), method, "{name}");
    }

    let ratio_limits = [
        (None, DEFLATED),
        (Some(2_000), DEFLATED),
        (Some(10), STORED),
    ];
    for (max_ratio, method) in ratio_limits {
        let limits = ArchiveLimits {
            max_ratio,
            ..ArchiveLimits::default()
        };
        let mut package = limited(&source, limits);
        package.replace(DOCUMENT, text.clone()).unwrap();
        let output = package.write().unwrap();
        let mut written = Archive::open(&output.bytes, limits).unwrap();
        assert_eq!(written.read(DOCUMENT).unwrap().as_ref(), Some(&text));
        assert_eq!(written.raw_entry(3).unwrap().method(), method);
    }
}

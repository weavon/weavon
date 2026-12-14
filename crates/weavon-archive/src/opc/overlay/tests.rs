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

/// Returns the local record of each entry by name.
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

fn overlay(bytes: &[u8]) -> OpcOverlay<'_> {
    OpcOverlay::open(bytes, ArchiveLimits::default()).unwrap()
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

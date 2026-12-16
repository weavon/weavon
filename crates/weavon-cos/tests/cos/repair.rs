use weavon_core::byte_source::SliceSource;
use weavon_cos::{CosDoc, CosError, CosLimits, ObjRef, Object, PdfString, XrefEntry, XrefKind};

use crate::common::{CATALOG, PAGES, Pdf, no_repair};

fn literal(text: &str) -> Object {
    Object::String(PdfString::literal(text.as_bytes().to_vec()))
}

fn value(doc: &CosDoc<'_>, num: u32) -> Object {
    doc.get_object(ObjRef::new(num, 0))
        .unwrap()
        .as_object()
        .unwrap()
        .clone()
}

fn replace_last(bytes: &mut Vec<u8>, from: &[u8], to: &[u8]) {
    let at = bytes
        .windows(from.len())
        .rposition(|window| window == from)
        .unwrap();
    bytes.splice(at..at + from.len(), to.iter().copied());
}

#[test]
fn a_damaged_startxref_value_is_repaired_by_a_scan() {
    let mut pdf = Pdf::with_catalog();
    pdf.object(3, "(first)");
    pdf.xref_table("/Root 1 0 R /Info 3 0 R");
    pdf.object(3, "(second)");
    let xref = pdf.xref_table("/Root 1 0 R /Info 3 0 R");
    let mut bytes = pdf.bytes;
    replace_last(
        &mut bytes,
        format!("startxref\n{xref}").as_bytes(),
        b"startxref\n7",
    );
    let source = SliceSource(bytes);
    assert!(matches!(
        CosDoc::open(&source, no_repair()),
        Err(CosError::Malformed { .. })
    ));
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    assert_eq!(doc.revisions().len(), 1);
    assert_eq!(doc.revisions()[0].xref, XrefKind::Repaired);
    assert_eq!(doc.root(), Some(ObjRef::new(1, 0)));
    assert_eq!(doc.info(), Some(ObjRef::new(3, 0)));
    assert_eq!(doc.trailer().get_int(b"Size"), Some(4));
    assert_eq!(value(&doc, 3), literal("second"));
}

#[test]
fn a_file_with_no_xref_and_no_trailer_finds_its_catalog() {
    let mut bytes = b"%PDF-1.4\n".to_vec();
    bytes.extend_from_slice(
        format!("1 0 obj\n{PAGES}\nendobj\n7 0 obj\n{CATALOG}endobj\n").as_bytes(),
    );
    bytes
        .extend_from_slice(b"2 0 obj<</Type /Pages /Kids [] /Count 0>>endobj 3 0 obj (x) endobj\n");
    let source = SliceSource(bytes);
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    assert_eq!(doc.root(), Some(ObjRef::new(7, 0)));
    assert_eq!(value(&doc, 3), literal("x"));
    assert!(
        value(&doc, 2)
            .as_dict()
            .unwrap()
            .has_name(b"Type", b"Pages")
    );
}

#[test]
fn a_repair_scan_lists_the_objects_of_each_object_stream() {
    let mut pdf = Pdf::new();
    pdf.object(1, CATALOG)
        .object_stream(10, &[(2, PAGES), (3, "(packed)")]);
    pdf.xref_stream(11, "/Root 1 0 R", true);
    let mut bytes = pdf.bytes;
    replace_last(&mut bytes, b"startxref", b"startxrex");
    let source = SliceSource(bytes);
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    assert_eq!(
        doc.xref_entry(3),
        Some(XrefEntry::Compressed {
            stream: 10,
            index: 1
        })
    );
    assert_eq!(value(&doc, 3), literal("packed"));
    assert_eq!(doc.root(), Some(ObjRef::new(1, 0)));
}

#[test]
fn a_wrong_catalog_offset_falls_back_to_the_scan() {
    let mut pdf = Pdf::with_catalog();
    pdf.xref_table("/Root 1 0 R");
    let mut bytes = pdf.bytes;
    let catalog = bytes
        .windows(7)
        .position(|window| window == b"1 0 obj")
        .unwrap();
    let entry = format!("{catalog:010} 00000 n");
    replace_last(
        &mut bytes,
        entry.as_bytes(),
        format!("{:010} 00000 n", catalog + 1).as_bytes(),
    );
    let source = SliceSource(bytes);
    assert!(matches!(
        CosDoc::open(&source, no_repair()),
        Err(CosError::Malformed { .. })
    ));
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    assert_eq!(doc.revisions()[0].xref, XrefKind::Repaired);
    assert!(
        value(&doc, 1)
            .as_dict()
            .unwrap()
            .has_name(b"Type", b"Catalog")
    );
}

#[test]
fn a_scan_with_no_catalog_is_malformed() {
    let source = SliceSource(&b"%PDF-1.4\n1 0 obj (only) endobj\n"[..]);
    assert!(matches!(
        CosDoc::open(&source, CosLimits::default()),
        Err(CosError::Malformed { .. })
    ));
}

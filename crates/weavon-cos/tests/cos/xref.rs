use weavon_core::CancelToken;
use weavon_core::byte_source::SliceSource;
use weavon_cos::{
    CosDoc, CosError, CosLimits, Indirect, Limit, ObjRef, Object, PdfString, Version, XrefEntry,
    XrefKind,
};

use crate::common::{CATALOG, PAGES, Pdf, no_repair};

fn object(doc: &CosDoc<'_>, num: u32) -> Object {
    match doc.get_object(ObjRef::new(num, 0)).unwrap() {
        Indirect::Object(object) => object,
        Indirect::Stream(stream) => panic!("object {num} is a stream: {stream:?}"),
    }
}

fn literal(text: &str) -> Object {
    Object::String(PdfString::literal(text.as_bytes().to_vec()))
}

#[test]
fn a_classic_table_gives_each_object_the_version_and_the_trailer() {
    let mut pdf = Pdf::with_catalog();
    pdf.object(3, "(three)");
    let xref = pdf.xref_table("/Root 1 0 R /Info 3 0 R /ID [<0102> <0304>]");
    let source = SliceSource(pdf.bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    assert_eq!(doc.version(), Version { major: 1, minor: 7 });
    assert_eq!(doc.root(), Some(ObjRef::new(1, 0)));
    assert_eq!(doc.info(), Some(ObjRef::new(3, 0)));
    let (first, second) = doc.id().unwrap();
    assert_eq!(
        (first.bytes.as_slice(), second.bytes.as_slice()),
        (&[1, 2][..], &[3, 4][..])
    );
    assert_eq!(doc.size(), 4);
    assert_eq!(doc.revisions().len(), 1);
    assert_eq!(doc.revisions()[0].xref, XrefKind::Table { offset: xref });
    assert_eq!(
        object(&doc, 2),
        weavon_cos::parse_object(PAGES.as_bytes(), &CosLimits::default()).unwrap()
    );
    assert_eq!(object(&doc, 3), literal("three"));
    assert_eq!(
        doc.xref_entry(0),
        Some(XrefEntry::Free {
            next: 0,
            generation: 65535
        })
    );
}

#[test]
fn the_newest_revision_hides_older_objects_and_a_free_entry_reads_as_null() {
    let mut pdf = Pdf::with_catalog();
    pdf.object(3, "(first)").object(4, "(four)");
    let first = pdf.xref_table("/Root 1 0 R");
    pdf.object(3, "(second)").object(5, "(five)");
    let second = pdf.xref_table("/Root 1 0 R");
    pdf.free(4, 1);
    let third = pdf.xref_table("/Root 1 0 R");
    let source = SliceSource(pdf.bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let offsets: Vec<XrefKind> = doc
        .revisions()
        .iter()
        .map(|revision| revision.xref)
        .collect();
    assert_eq!(
        offsets,
        [third, second, first].map(|offset| XrefKind::Table { offset })
    );
    assert_eq!(doc.trailer().get_int(b"Prev"), Some(second as i64));
    assert_eq!(doc.revisions()[2].trailer.get(b"Prev"), None);
    assert_eq!(object(&doc, 3), literal("second"));
    assert_eq!(object(&doc, 4), Object::Null);
    assert_eq!(object(&doc, 5), literal("five"));
    assert_eq!(
        doc.xref_entry(4),
        Some(XrefEntry::Free {
            next: 0,
            generation: 1
        })
    );
}

#[test]
fn an_xref_stream_with_a_png_predictor_finds_objects_in_an_object_stream() {
    let mut pdf = Pdf::new();
    pdf.object(1, CATALOG)
        .object_stream(10, &[(2, PAGES), (3, "<</K (v)>>")]);
    let xref = pdf.xref_stream(11, "/Root 1 0 R", true);
    let source = SliceSource(pdf.bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    assert_eq!(doc.revisions()[0].xref, XrefKind::Stream { offset: xref });
    assert_eq!(
        doc.xref_entry(3),
        Some(XrefEntry::Compressed {
            stream: 10,
            index: 1
        })
    );
    assert_eq!(
        object(&doc, 3).as_dict().unwrap().get(b"K"),
        Some(&literal("v"))
    );
    assert!(
        object(&doc, 2)
            .as_dict()
            .unwrap()
            .has_name(b"Type", b"Pages")
    );
}

#[test]
fn a_hybrid_file_reads_compressed_objects_through_xrefstm() {
    let mut pdf = Pdf::with_catalog();
    pdf.object_stream(5, &[(3, "(hidden)")]);
    let table = pdf.hybrid(6, "/Root 1 0 R");
    let source = SliceSource(pdf.bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let XrefKind::Hybrid {
        offset,
        stream_offset,
    } = doc.revisions()[0].xref
    else {
        panic!("not hybrid: {:?}", doc.revisions()[0].xref);
    };
    assert_eq!(offset, table);
    assert!(stream_offset < table);
    assert_eq!(object(&doc, 3), literal("hidden"));
    assert!(
        object(&doc, 1)
            .as_dict()
            .unwrap()
            .has_name(b"Type", b"Catalog")
    );
}

#[test]
fn a_prev_cycle_is_malformed_without_repair_and_repaired_with_it() {
    let mut pdf = Pdf::with_catalog();
    let at = pdf.len();
    pdf.xref_table(&format!("/Root 1 0 R /Prev {at}"));
    let source = SliceSource(pdf.bytes);
    assert!(matches!(
        CosDoc::open(&source, no_repair()),
        Err(CosError::Malformed { .. })
    ));
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    assert_eq!(doc.revisions()[0].xref, XrefKind::Repaired);
    assert_eq!(doc.trailer().get(b"Prev"), None);
}

#[test]
fn the_revision_limit_stops_a_long_prev_chain() {
    let mut pdf = Pdf::with_catalog();
    for round in 0..5 {
        pdf.object(3, &format!("({round})"));
        pdf.xref_table("/Root 1 0 R");
    }
    let source = SliceSource(pdf.bytes);
    let limits = CosLimits {
        max_revisions: 3,
        ..CosLimits::default()
    };
    assert!(matches!(
        CosDoc::open(&source, limits),
        Err(CosError::Limit(Limit::Revisions))
    ));
    let limits = CosLimits {
        max_revisions: 5,
        ..no_repair()
    };
    assert_eq!(CosDoc::open(&source, limits).unwrap().revisions().len(), 5);
}

#[test]
fn an_encrypted_file_is_refused() {
    let mut pdf = Pdf::with_catalog();
    pdf.object(9, "<</Filter /Standard /V 2>>");
    pdf.xref_table("/Root 1 0 R /Encrypt 9 0 R");
    let source = SliceSource(pdf.bytes);
    assert!(matches!(
        CosDoc::open(&source, CosLimits::default()),
        Err(CosError::Encrypted)
    ));
}

#[test]
fn an_indirect_length_and_a_wrong_length_both_find_the_stream_data() {
    let mut pdf = Pdf::with_catalog();
    pdf.stream_with_length(5, "", "6 0 R", b"indirect")
        .object(6, "8");
    pdf.stream_with_length(7, "", "3", b"wrong length\r\n");
    pdf.stream_with_length(8, "", "99999", b"past the end");
    pdf.xref_table("/Root 1 0 R");
    let source = SliceSource(pdf.bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let data = |num| {
        let found = doc.get_object(ObjRef::new(num, 0)).unwrap();
        doc.decode_stream(found.as_stream().unwrap()).unwrap()
    };
    assert_eq!(data(5), b"indirect");
    assert_eq!(data(7), b"wrong length\r\n");
    assert_eq!(data(8), b"past the end");
}

#[test]
fn a_chain_of_references_that_comes_back_is_a_cycle() {
    let mut pdf = Pdf::with_catalog();
    pdf.object(5, "6 0 R").object(6, "5 0 R").object(8, "5 0 R");
    pdf.stream_with_length(7, "", "7 0 R", b"loop");
    pdf.xref_table("/Root 1 0 R");
    let source = SliceSource(pdf.bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    assert!(
        matches!(doc.resolve(&Object::Ref(ObjRef::new(8, 0))), Err(CosError::Cycle(r)) if r == ObjRef::new(5, 0))
    );
    assert!(
        matches!(doc.get_object(ObjRef::new(7, 0)), Err(CosError::Cycle(r)) if r == ObjRef::new(7, 0))
    );
    assert_eq!(
        doc.resolve(&Object::Int(3)).unwrap(),
        Indirect::Object(Object::Int(3))
    );
}

#[test]
fn a_reference_to_a_missing_object_or_generation_is_null() {
    let mut pdf = Pdf::with_catalog();
    pdf.xref_table("/Root 1 0 R");
    let source = SliceSource(pdf.bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    assert_eq!(
        doc.get_object(ObjRef::new(99, 0)).unwrap(),
        Indirect::Object(Object::Null)
    );
    assert_eq!(
        doc.get_object(ObjRef::new(1, 5)).unwrap(),
        Indirect::Object(Object::Null)
    );
}

#[test]
fn a_cancelled_token_stops_the_open() {
    let mut pdf = Pdf::with_catalog();
    pdf.xref_table("/Root 1 0 R");
    let source = SliceSource(pdf.bytes);
    let cancel = CancelToken::new();
    cancel.cancel();
    let limits = CosLimits {
        cancel: Some(cancel),
        ..CosLimits::default()
    };
    assert!(matches!(
        CosDoc::open(&source, limits),
        Err(CosError::Cancelled)
    ));
}

#[test]
fn a_file_with_no_header_is_malformed() {
    let mut pdf = Pdf::with_catalog();
    pdf.xref_table("/Root 1 0 R");
    pdf.bytes[..5].copy_from_slice(b"%XYZ-");
    let source = SliceSource(pdf.bytes);
    assert!(matches!(
        CosDoc::open(&source, CosLimits::default()),
        Err(CosError::Malformed { offset: 0, .. })
    ));
}

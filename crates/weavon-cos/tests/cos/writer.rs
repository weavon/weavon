use weavon_core::revision::Sha256Digest;
use weavon_cos::{
    CosErrorKind, CosLimits, CosValue, Dict, IncrementalOutput, IncrementalWriter, ObjId, XrefKind,
};

use crate::fixture::{Pdf, Row, Rows, classic, id, one_page, open};

fn dict(entries: &[(&str, CosValue)]) -> Dict {
    entries
        .iter()
        .map(|(key, value)| (key.as_bytes().to_vec(), value.clone()))
        .collect()
}

fn text(value: &str) -> CosValue {
    CosValue::String(value.as_bytes().to_vec())
}

fn with_xref_stream() -> Vec<u8> {
    let mut pdf = one_page();
    let rows = pdf.rows();
    pdf.xref_stream(
        5,
        &rows,
        "/Root 1 0 R /ID [<00112233> <44556677>]",
        Rows::Png(2),
    );
    pdf.bytes
}

fn edit(original: &[u8]) -> (IncrementalOutput, ObjId, ObjId) {
    let mut writer = IncrementalWriter::open(original, None, CosLimits::default()).unwrap();
    let page = writer.base().get_object(id(3)).unwrap();
    let mut page = page.as_dict().unwrap().clone();
    let stream = writer.alloc_id().unwrap();
    page.insert(b"Contents".to_vec(), CosValue::Ref(stream));
    page.insert(b"Rotate".to_vec(), CosValue::Int(90));
    writer.set_object(id(3), CosValue::Dict(page)).unwrap();
    let content = b"BT /F1 24 Tf (Edited) Tj ET ".repeat(20);
    writer
        .set_stream(stream, Dict::new(), content, true)
        .unwrap();
    writer.delete_object(id(4)).unwrap();
    let info = writer.alloc_id().unwrap();
    let fields = dict(&[
        ("Title", text("Edited (once)")),
        ("Pi", CosValue::Real(3.25)),
        ("Whole", CosValue::Real(2.0)),
    ]);
    writer.set_object(info, CosValue::Dict(fields)).unwrap();
    writer
        .set_trailer_entry(b"Info".to_vec(), CosValue::Ref(info))
        .unwrap();
    (writer.finish_and_verify().unwrap(), stream, info)
}

fn check_edit(original: &[u8], kind: XrefKind) {
    let (output, stream, info) = edit(original);
    assert_eq!(&output.bytes[..original.len()], original);
    assert_eq!(output.original_len, original.len());
    assert_eq!(output.source_sha256, Sha256Digest::of(original));
    assert_eq!(output.output_sha256, Sha256Digest::of(&output.bytes));
    assert_eq!(output.updated_ids, [id(3), stream, info]);
    assert_eq!(output.deleted_ids, [id(4)]);

    let mut document = open(&output.bytes);
    assert_eq!(document.xref_kind(), kind);
    assert_eq!(document.revisions().len(), 2);
    assert_eq!(document.revisions()[0].startxref, output.new_startxref);
    assert_eq!(document.revisions()[0].end, Some(output.bytes.len() as u64));
    assert_eq!(
        document.revisions()[1].startxref,
        open(original).revisions()[0].startxref
    );
    assert_eq!(
        document.get_object(id(4)).unwrap_err().kind(),
        CosErrorKind::NotFound
    );
    let page = document.page(0).unwrap();
    assert_eq!(page.rotate, 90);
    assert_eq!(page.contents, [stream]);
    let CosValue::Stream(content) = document.get_object(stream).unwrap() else {
        panic!("not a stream");
    };
    assert_eq!(
        content.dict.get(&b"Filter"[..]),
        Some(&CosValue::Name(b"FlateDecode".to_vec()))
    );
    assert_eq!(
        document.decode_stream(&content).unwrap(),
        b"BT /F1 24 Tf (Edited) Tj ET ".repeat(20)
    );
    let info_ref = document.trailer().get(&b"Info"[..]).unwrap().clone();
    let info_dict = document.resolve(&info_ref).unwrap();
    assert_eq!(
        info_dict.as_dict().unwrap().get(&b"Title"[..]),
        Some(&text("Edited (once)"))
    );
    assert_eq!(
        info_dict.as_dict().unwrap().get(&b"Whole"[..]),
        Some(&CosValue::Real(2.0))
    );
    assert_eq!(
        document.trailer().get(&b"Root"[..]),
        Some(&CosValue::Ref(id(1)))
    );
    let ids = document
        .trailer()
        .get(&b"ID"[..])
        .unwrap()
        .as_array()
        .unwrap()
        .to_vec();
    assert_eq!(ids.len(), 2);
}

#[test]
fn an_edit_of_a_file_with_a_table_appends_a_table() {
    check_edit(&classic(), XrefKind::Table);
}

#[test]
fn an_edit_of_a_file_with_an_xref_stream_appends_an_xref_stream() {
    let original = with_xref_stream();
    check_edit(&original, XrefKind::Stream);
    let (output, _, _) = edit(&original);
    let ids = open(&output.bytes)
        .trailer()
        .get(&b"ID"[..])
        .unwrap()
        .clone();
    assert_eq!(
        ids.as_array().unwrap()[0],
        CosValue::String(vec![0x00, 0x11, 0x22, 0x33])
    );
}

#[test]
fn the_same_edit_gives_the_same_bytes() {
    let original = classic();
    assert_eq!(edit(&original).0.bytes, edit(&original).0.bytes);
}

#[test]
fn a_second_edit_keeps_both_earlier_revisions_and_reuses_a_freed_number() {
    let original = classic();
    let (first, _, _) = edit(&original);
    let mut writer = IncrementalWriter::open(
        &first.bytes,
        Some(first.output_sha256),
        CosLimits::default(),
    )
    .unwrap();
    let reused = ObjId::new(4, 1).unwrap();
    writer.set_object(reused, text("back")).unwrap();
    assert_eq!(
        writer.set_object(id(4), text("old")).unwrap_err().kind(),
        CosErrorKind::NotFound
    );
    writer
        .set_object(
            id(1),
            CosValue::Dict(dict(&[
                ("Type", CosValue::Name(b"Catalog".to_vec())),
                ("Pages", CosValue::Ref(id(2))),
            ])),
        )
        .unwrap();
    let second = writer.finish_and_verify().unwrap();
    assert_eq!(&second.bytes[..first.bytes.len()], first.bytes.as_slice());
    let mut document = open(&second.bytes);
    let chain: Vec<u64> = document
        .revisions()
        .iter()
        .map(|revision| revision.startxref)
        .collect();
    assert_eq!(
        chain,
        [
            second.new_startxref,
            first.new_startxref,
            open(&original).revisions()[0].startxref
        ]
    );
    assert_eq!(document.get_object(reused).unwrap(), text("back"));
    assert_eq!(document.page(0).unwrap().rotate, 90);
}

#[test]
fn a_wrong_expected_digest_is_a_stale_revision() {
    let original = classic();
    let wrong = Sha256Digest::of(b"another file");
    let error = IncrementalWriter::open(&original, Some(wrong), CosLimits::default())
        .err()
        .unwrap();
    assert_eq!(error.kind(), CosErrorKind::StaleRevision);
    assert_eq!(error.code(), "E_ADDRESS_STALE");
    assert!(
        IncrementalWriter::open(
            &original,
            Some(Sha256Digest::of(&original)),
            CosLimits::default()
        )
        .is_ok()
    );
}

#[test]
fn the_writer_refuses_computed_trailer_entries_and_unknown_objects() {
    let original = classic();
    let mut writer = IncrementalWriter::open(&original, None, CosLimits::default()).unwrap();
    for key in ["Size", "Prev", "ID", "XRefStm"] {
        let error = writer
            .set_trailer_entry(key.as_bytes().to_vec(), CosValue::Int(1))
            .unwrap_err();
        assert_eq!(error.kind(), CosErrorKind::Malformed, "{key}");
    }
    assert_eq!(
        writer
            .set_object(ObjId::new(3, 1).unwrap(), CosValue::Null)
            .unwrap_err()
            .kind(),
        CosErrorKind::NotFound
    );
    assert_eq!(
        writer
            .set_object(id(40), CosValue::Null)
            .unwrap_err()
            .kind(),
        CosErrorKind::NotFound
    );
    assert_eq!(
        writer.delete_object(id(40)).unwrap_err().kind(),
        CosErrorKind::NotFound
    );
    let nan = writer.alloc_id().unwrap();
    writer.set_object(nan, CosValue::Real(f64::NAN)).unwrap();
    assert_eq!(
        writer.finish_and_verify().unwrap_err().kind(),
        CosErrorKind::Malformed
    );
}

#[test]
fn values_of_each_kind_read_back_unchanged() {
    let original = classic();
    let mut writer = IncrementalWriter::open(&original, None, CosLimits::default()).unwrap();
    let target = writer.alloc_id().unwrap();
    let value = CosValue::Array(vec![
        CosValue::Null,
        CosValue::Bool(true),
        CosValue::Int(i64::MIN),
        CosValue::Real(-0.000_125),
        CosValue::Real(1e20),
        CosValue::Name(b"A B/#(x)\x00\xFF".to_vec()),
        CosValue::Name(Vec::new()),
        CosValue::String(b"(\\)\r\n\t\x00\xFF".to_vec()),
        CosValue::Dict(dict(&[
            ("K", CosValue::Ref(id(2))),
            ("Empty", CosValue::Dict(Dict::new())),
        ])),
    ]);
    writer.set_object(target, value.clone()).unwrap();
    let output = writer.finish_and_verify().unwrap();
    assert_eq!(open(&output.bytes).get_object(target).unwrap(), value);
}

#[test]
fn a_file_without_a_final_end_of_line_gets_one_before_the_new_revision() {
    let mut original = classic();
    original.pop();
    let mut writer = IncrementalWriter::open(&original, None, CosLimits::default()).unwrap();
    writer
        .set_object(
            id(2),
            CosValue::Dict(dict(&[
                ("Type", CosValue::Name(b"Pages".to_vec())),
                ("Kids", CosValue::Array(vec![CosValue::Ref(id(3))])),
                ("Count", CosValue::Int(1)),
            ])),
        )
        .unwrap();
    let output = writer.finish_and_verify().unwrap();
    assert_eq!(&output.bytes[..original.len()], original.as_slice());
    assert_eq!(output.bytes[original.len()], b'\n');
}

#[test]
fn a_file_with_leading_bytes_keeps_its_offset_base() {
    let mut pdf = Pdf::with_prefix(b"leading bytes\n");
    pdf.object(1, "<< /Type /Catalog >>");
    let rows = pdf.rows();
    pdf.table(&rows, "/Size 2 /Root 1 0 R");
    let mut writer = IncrementalWriter::open(&pdf.bytes, None, CosLimits::default()).unwrap();
    writer
        .set_object(
            id(1),
            CosValue::Dict(dict(&[
                ("Type", CosValue::Name(b"Catalog".to_vec())),
                ("Lang", text("en")),
            ])),
        )
        .unwrap();
    let output = writer.finish_and_verify().unwrap();
    let catalog = open(&output.bytes).get_object(id(1)).unwrap();
    assert_eq!(
        catalog.as_dict().unwrap().get(&b"Lang"[..]),
        Some(&text("en"))
    );
}

#[test]
fn a_stream_of_the_original_keeps_its_bytes_with_a_new_dictionary() {
    let mut pdf = Pdf::new();
    pdf.object(1, "<< /Type /Catalog >>").stream(
        2,
        "/Filter /FlateDecode",
        &crate::fixture::zlib(b"kept bytes"),
    );
    pdf.table(
        &[
            (0, Row::Free(0, 65535)),
            (1, Row::InFile(pdf.offsets[&1], 0)),
            (2, Row::InFile(pdf.offsets[&2], 0)),
        ],
        "/Size 3 /Root 1 0 R",
    );
    let mut writer = IncrementalWriter::open(&pdf.bytes, None, CosLimits::default()).unwrap();
    let CosValue::Stream(mut stream) = writer.base().get_object(id(2)).unwrap() else {
        panic!("not a stream");
    };
    stream
        .dict
        .insert(b"Subtype".to_vec(), CosValue::Name(b"XML".to_vec()));
    writer.set_object(id(2), CosValue::Stream(stream)).unwrap();
    let output = writer.finish_and_verify().unwrap();
    let mut document = open(&output.bytes);
    let CosValue::Stream(stream) = document.get_object(id(2)).unwrap() else {
        panic!("not a stream");
    };
    assert_eq!(
        stream.dict.get(&b"Subtype"[..]),
        Some(&CosValue::Name(b"XML".to_vec()))
    );
    assert_eq!(document.decode_stream(&stream).unwrap(), b"kept bytes");
}

#[test]
fn compression_goes_first_before_the_filters_of_the_caller() {
    let original = classic();
    let mut writer = IncrementalWriter::open(&original, None, CosLimits::default()).unwrap();
    let target = writer.alloc_id().unwrap();
    let parms = dict(&[("Predictor", CosValue::Int(1))]);
    let stream_dict = dict(&[
        ("Filter", CosValue::Name(b"ASCIIHexDecode".to_vec())),
        ("DecodeParms", CosValue::Dict(parms.clone())),
    ]);
    writer
        .set_stream(target, stream_dict, b"414243>".to_vec(), true)
        .unwrap();
    let output = writer.finish_and_verify().unwrap();
    let mut document = open(&output.bytes);
    let CosValue::Stream(stream) = document.get_object(target).unwrap() else {
        panic!("not a stream");
    };
    assert_eq!(
        stream.dict.get(&b"Filter"[..]),
        Some(&CosValue::Array(vec![
            CosValue::Name(b"FlateDecode".to_vec()),
            CosValue::Name(b"ASCIIHexDecode".to_vec())
        ]))
    );
    assert_eq!(
        stream.dict.get(&b"DecodeParms"[..]),
        Some(&CosValue::Array(vec![
            CosValue::Null,
            CosValue::Dict(parms)
        ]))
    );
    assert_eq!(document.decode_stream(&stream).unwrap(), b"ABC");
}

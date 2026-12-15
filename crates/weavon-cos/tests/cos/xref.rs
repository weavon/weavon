use weavon_cos::{CosDocument, CosErrorKind, CosValue, XrefKind};

use crate::fixture::{Pdf, Row, Rows, classic, id, limits, open, zlib};

fn string(text: &str) -> CosValue {
    CosValue::String(text.as_bytes().to_vec())
}

#[test]
fn a_classic_table_gives_each_object() {
    let bytes = classic();
    let mut document = open(&bytes);
    assert_eq!(document.xref_kind(), XrefKind::Table);
    assert_eq!(document.revisions().len(), 1);
    assert_eq!(document.revisions()[0].end, Some(bytes.len() as u64));
    assert_eq!(
        document.trailer().get(&b"Size"[..]),
        Some(&CosValue::Int(5))
    );
    let catalog = document.get_object(id(1)).unwrap();
    assert_eq!(
        catalog.as_dict().unwrap().get(&b"Pages"[..]),
        Some(&CosValue::Ref(id(2)))
    );
    assert_eq!(
        document.get_object(id(9)).unwrap_err().kind(),
        CosErrorKind::NotFound
    );
    assert_eq!(
        document.resolve(&CosValue::Ref(id(9))).unwrap(),
        CosValue::Null
    );
}

#[test]
fn a_reference_with_the_wrong_generation_is_not_found() {
    let bytes = classic();
    let wrong = weavon_cos::ObjId::new(1, 3).unwrap();
    assert_eq!(
        open(&bytes).get_object(wrong).unwrap_err().kind(),
        CosErrorKind::NotFound
    );
}

fn three_revisions() -> (Vec<u8>, [u64; 3], [u64; 3]) {
    let mut pdf = Pdf::new();
    pdf.object(1, "(first)").object(2, "(two)");
    let rows = pdf.rows();
    let first = pdf.table(&rows, "/Size 3");
    let first_end = pdf.bytes.len() as u64;
    pdf.object(1, "(second)");
    let second = pdf.table(
        &[(1, Row::InFile(pdf.offsets[&1], 0))],
        &format!("/Size 3 /Prev {first}"),
    );
    let second_end = pdf.bytes.len() as u64;
    pdf.object(1, "(third)").object(3, "(new)");
    let rows = [
        (0, Row::Free(2, 65535)),
        (1, Row::InFile(pdf.offsets[&1], 0)),
        (2, Row::Free(0, 1)),
        (3, Row::InFile(pdf.offsets[&3], 0)),
    ];
    let third = pdf.table(&rows, &format!("/Size 4 /Prev {second}"));
    let end = pdf.bytes.len() as u64;
    (
        pdf.bytes,
        [third, second, first],
        [end, second_end, first_end],
    )
}

#[test]
fn the_newest_revision_wins_and_the_chain_keeps_each_revision() {
    let (bytes, starts, ends) = three_revisions();
    let mut document = open(&bytes);
    let revisions = document.revisions();
    assert_eq!(
        revisions
            .iter()
            .map(|revision| revision.startxref)
            .collect::<Vec<_>>(),
        starts
    );
    assert_eq!(
        revisions
            .iter()
            .map(|revision| revision.end)
            .collect::<Vec<_>>(),
        ends.map(Some)
    );
    assert_eq!(document.get_object(id(1)).unwrap(), string("third"));
    assert_eq!(document.get_object(id(3)).unwrap(), string("new"));
    assert_eq!(
        document.get_object(id(2)).unwrap_err().kind(),
        CosErrorKind::NotFound
    );
}

fn stream_file(encoding: Rows) -> Vec<u8> {
    let mut pdf = Pdf::new();
    pdf.object(1, "(one)")
        .object(4, "(four)")
        .object(5, "<< /Kind /Five >>");
    let rows = [
        (0, Row::Free(0, 65535)),
        (1, Row::InFile(pdf.offsets[&1], 0)),
        (4, Row::InFile(pdf.offsets[&4], 0)),
        (5, Row::InFile(pdf.offsets[&5], 0)),
    ];
    pdf.xref_stream(9, &rows, "/Root 5 0 R", encoding);
    pdf.bytes
}

#[test]
fn a_cross_reference_stream_with_index_gaps_and_each_png_filter_reads() {
    for encoding in [
        Rows::Plain,
        Rows::Flate,
        Rows::Png(1),
        Rows::Png(2),
        Rows::Png(4),
    ] {
        let bytes = stream_file(encoding);
        let mut document = open(&bytes);
        assert_eq!(document.xref_kind(), XrefKind::Stream, "{encoding:?}");
        assert_eq!(
            document.get_object(id(1)).unwrap(),
            string("one"),
            "{encoding:?}"
        );
        assert_eq!(
            document.get_object(id(4)).unwrap(),
            string("four"),
            "{encoding:?}"
        );
        assert_eq!(
            document.get_object(id(2)).unwrap_err().kind(),
            CosErrorKind::NotFound,
            "{encoding:?}"
        );
        assert_eq!(
            document.trailer().get(&b"Root"[..]),
            Some(&CosValue::Ref(id(5)))
        );
    }
}

#[test]
fn objects_in_an_object_stream_read_and_refer_to_each_other() {
    let mut pdf = Pdf::new();
    pdf.object(1, "<< /Type /Catalog /Pages 3 0 R >>")
        .object_stream(
            2,
            &[
                (3, "<< /Type /Pages /Kids [] /Count 0 /Size 4 0 R >>"),
                (4, "42"),
                (6, "[(a) (b)]"),
            ],
        );
    let rows = [
        (0, Row::Free(0, 65535)),
        (1, Row::InFile(pdf.offsets[&1], 0)),
        (2, Row::InFile(pdf.offsets[&2], 0)),
        (3, Row::Packed(2, 0)),
        (4, Row::Packed(2, 1)),
        (6, Row::Packed(2, 2)),
    ];
    pdf.xref_stream(7, &rows, "/Root 1 0 R", Rows::Png(2));
    let mut document = open(&pdf.bytes);
    for _ in 0..3 {
        let pages = document.get_object(id(3)).unwrap();
        let size = pages.as_dict().unwrap().get(&b"Size"[..]).unwrap().clone();
        assert_eq!(document.resolve(&size).unwrap(), CosValue::Int(42));
    }
    assert_eq!(
        document.get_object(id(6)).unwrap(),
        CosValue::Array(vec![string("a"), string("b")])
    );
    assert_eq!(document.page_count().unwrap(), 0);
}

#[test]
fn a_hybrid_file_finds_packed_objects_through_its_xrefstm() {
    let mut pdf = Pdf::new();
    pdf.object(1, "(in the file)")
        .object_stream(2, &[(3, "(packed)")]);
    let table_rows = [
        (0, Row::Free(0, 65535)),
        (1, Row::InFile(pdf.offsets[&1], 0)),
        (2, Row::InFile(pdf.offsets[&2], 0)),
    ];
    let stream_at = pdf.here();
    let stream_rows = [(3, Row::Packed(2, 0))];
    pdf.xref_stream(4, &stream_rows, "", Rows::Flate);
    pdf.table(&table_rows, &format!("/Size 5 /XRefStm {stream_at}"));
    let mut document = open(&pdf.bytes);
    assert_eq!(document.revisions().len(), 1);
    assert_eq!(document.xref_kind(), XrefKind::Table);
    assert_eq!(document.get_object(id(1)).unwrap(), string("in the file"));
    assert_eq!(document.get_object(id(3)).unwrap(), string("packed"));
}

fn with_table(mut pdf: Pdf, xref: &str) -> Vec<u8> {
    let start = pdf.here();
    pdf.bytes.extend_from_slice(xref.as_bytes());
    pdf.bytes
        .extend_from_slice(format!("startxref\n{start}\n%%EOF\n").as_bytes());
    pdf.bytes
}

#[test]
fn rows_that_are_not_20_bytes_still_read() {
    let mut pdf = Pdf::new();
    pdf.object(1, "(short rows)").object(2, "(two)");
    let xref = format!(
        "xref\n0 3\n0000000000 65535 f\n{:010} 00000 n\n{:010} 00000 n\ntrailer\n<< /Size 3 >>\n",
        pdf.offsets[&1], pdf.offsets[&2]
    );
    let bytes = with_table(pdf, &xref);
    let mut document = open(&bytes);
    assert_eq!(document.get_object(id(2)).unwrap(), string("two"));
    assert_eq!(document.get_object(id(1)).unwrap(), string("short rows"));
}

#[test]
fn subsections_in_any_order_give_each_object() {
    let mut pdf = Pdf::new();
    pdf.object(1, "(one)").object(2, "(two)");
    let xref = format!(
        "xref\n2 1\n{:010} 00000 n\r\n0 2\n0000000000 65535 f\r\n{:010} 00000 n\r\ntrailer\n<< /Size 3 >>\n",
        pdf.offsets[&2], pdf.offsets[&1]
    );
    let bytes = with_table(pdf, &xref);
    let mut document = open(&bytes);
    assert_eq!(document.get_object(id(1)).unwrap(), string("one"));
    assert_eq!(document.get_object(id(2)).unwrap(), string("two"));
}

#[test]
fn subsections_that_overlap_are_malformed() {
    let mut pdf = Pdf::new();
    pdf.object(1, "(one)");
    let offset = pdf.offsets[&1];
    let xref = format!(
        "xref\n0 2\n0000000000 65535 f\r\n{offset:010} 00000 n\r\n1 1\n{offset:010} 00000 n\r\ntrailer\n<< /Size 2 >>\n"
    );
    let error = CosDocument::open_bytes(&with_table(pdf, &xref), Default::default())
        .err()
        .unwrap();
    assert_eq!(error.kind(), CosErrorKind::Malformed);
}

/// A file with a cross-reference stream whose `/Index` lists object 3
/// before objects 0 to 2. With `cut`, the stream data has no row for
/// object 2.
fn index_out_of_order(cut: bool) -> Vec<u8> {
    let mut pdf = Pdf::new();
    pdf.object(1, "(one)").object(2, "(two)");
    let start = pdf.here();
    let row = |kind: u8, field: u64, generation: u16| {
        let mut row = vec![kind];
        row.extend_from_slice(&field.to_be_bytes()[5..]);
        row.extend_from_slice(&generation.to_be_bytes());
        row
    };
    let mut data = [
        row(1, start, 0),
        row(0, 0, 65535),
        row(1, pdf.offsets[&1], 0),
        row(1, pdf.offsets[&2], 0),
    ]
    .concat();
    if cut {
        data.truncate(data.len() - 6);
    }
    pdf.stream(3, "/Type /XRef /Size 4 /W [1 3 2] /Index [3 1 0 3]", &data);
    pdf.bytes
        .extend_from_slice(format!("startxref\n{start}\n%%EOF\n").as_bytes());
    pdf.bytes
}

#[test]
fn an_index_out_of_order_gives_each_object() {
    let bytes = index_out_of_order(false);
    let mut document = open(&bytes);
    assert_eq!(document.get_object(id(1)).unwrap(), string("one"));
    assert_eq!(document.get_object(id(2)).unwrap(), string("two"));
}

#[test]
fn an_index_out_of_order_with_a_missing_row_is_malformed() {
    let bytes = index_out_of_order(true);
    let error = CosDocument::open_bytes(&bytes, Default::default())
        .err()
        .unwrap();
    assert_eq!(error.kind(), CosErrorKind::Malformed);
}

#[test]
fn each_empty_subsection_counts_against_max_xref_entries() {
    let mut pdf = Pdf::new();
    pdf.object(1, "(one)");
    let xref = format!(
        "xref\n0 2\n0000000000 65535 f\r\n{:010} 00000 n\r\n{}trailer\n<< /Size 2 >>\n",
        pdf.offsets[&1],
        "7 0\n".repeat(100)
    );
    let bytes = with_table(pdf, &xref);
    assert_eq!(open(&bytes).get_object(id(1)).unwrap(), string("one"));
    let few = limits(|limits| limits.max_xref_entries = 50);
    let error = CosDocument::open_bytes(&bytes, few).err().unwrap();
    assert_eq!(error.kind(), CosErrorKind::Limit);
}

#[test]
fn a_stream_with_a_filter_array_decodes_each_filter_in_order() {
    let data = b"filters in a row".repeat(10);
    let hex: String = zlib(&data)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let mut pdf = Pdf::new();
    pdf.stream(
        1,
        "/Filter [/ASCIIHexDecode /FlateDecode] /DecodeParms [null null]",
        format!("{hex}>").as_bytes(),
    );
    let rows = pdf.rows();
    pdf.table(&rows, "/Size 2");
    let mut document = open(&pdf.bytes);
    let CosValue::Stream(stream) = document.get_object(id(1)).unwrap() else {
        panic!("not a stream");
    };
    assert_eq!(document.decode_stream(&stream).unwrap(), data);
}

#[test]
fn an_unsupported_filter_is_its_own_error() {
    let mut pdf = Pdf::new();
    pdf.stream(1, "/Filter /DCTDecode", b"\xFF\xD8\xFF");
    let rows = pdf.rows();
    pdf.table(&rows, "/Size 2");
    let mut document = open(&pdf.bytes);
    let CosValue::Stream(stream) = document.get_object(id(1)).unwrap() else {
        panic!("not a stream");
    };
    let error = document.decode_stream(&stream).unwrap_err();
    assert_eq!(error.kind(), CosErrorKind::UnsupportedFilter);
    assert_eq!(error.code(), "E_PDF_UNSUPPORTED_FILTER");
    assert_eq!(document.stream_bytes(&stream).unwrap(), b"\xFF\xD8\xFF");
}

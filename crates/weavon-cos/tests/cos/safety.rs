use weavon_cos::{CosDocument, CosErrorKind, CosLimits, CosValue};

use crate::fixture::{Pdf, Row, id, open, zlib};

fn kind_of<T>(result: Result<T, weavon_cos::CosError>) -> CosErrorKind {
    result.err().unwrap().kind()
}

#[test]
fn a_flate_bomb_stops_at_max_stream_bytes() {
    let bomb = zlib(&vec![0u8; 64 << 20]);
    assert!(bomb.len() < 128 << 10);
    let mut pdf = Pdf::new();
    pdf.stream(1, "/Filter /FlateDecode", &bomb);
    let rows = pdf.rows();
    pdf.table(&rows, "/Size 2");
    let limits = crate::fixture::limits(|limits| {
        limits.max_stream_bytes = 1 << 20;
    });
    let mut document = CosDocument::open_bytes(&pdf.bytes, limits).unwrap();
    let CosValue::Stream(stream) = document.get_object(id(1)).unwrap() else {
        panic!("not a stream");
    };
    assert_eq!(
        kind_of(document.decode_stream(&stream)),
        CosErrorKind::Limit
    );
}

#[test]
fn a_prev_chain_with_a_cycle_is_a_cycle_error() {
    let mut pdf = Pdf::new();
    pdf.object(1, "(one)");
    let rows = pdf.rows();
    let first = pdf.here();
    let second = first + 200;
    let table = format!(
        "xref\n0 2\n0000000000 65535 f\r\n{:010} 00000 n\r\ntrailer\n<< /Size 2 /Prev {second} >>\n",
        pdf.offsets[&1]
    );
    pdf.bytes.extend_from_slice(table.as_bytes());
    pdf.bytes
        .resize((pdf.header_offset + second) as usize, b' ');
    pdf.table(&rows, &format!("/Size 2 /Prev {first}"));
    let error = CosDocument::open_bytes(&pdf.bytes, CosLimits::default())
        .err()
        .unwrap();
    assert_eq!(error.kind(), CosErrorKind::Cycle);
    assert_eq!(error.code(), "E_PDF_CYCLE");
}

#[test]
fn a_chain_longer_than_max_xref_revisions_is_a_limit_error() {
    let mut pdf = Pdf::new();
    pdf.object(1, "(one)");
    let rows = pdf.rows();
    let mut prev = pdf.table(&rows, "/Size 2");
    for _ in 0..5 {
        prev = pdf.table(
            &[(1, Row::InFile(pdf.offsets[&1], 0))],
            &format!("/Size 2 /Prev {prev}"),
        );
    }
    let limits = crate::fixture::limits(|limits| {
        limits.max_xref_revisions = 4;
    });
    assert_eq!(
        kind_of(CosDocument::open_bytes(&pdf.bytes, limits)),
        CosErrorKind::Limit
    );
    assert_eq!(
        CosDocument::open_bytes(&pdf.bytes, CosLimits::default())
            .unwrap()
            .revisions()
            .len(),
        6
    );
}

#[test]
fn a_page_tree_with_a_cycle_is_a_cycle_error() {
    let mut pdf = Pdf::new();
    pdf.object(1, "<< /Type /Catalog /Pages 2 0 R >>")
        .object(2, "<< /Type /Pages /Kids [3 0 R] >>")
        .object(3, "<< /Type /Pages /Kids [2 0 R] >>");
    let rows = pdf.rows();
    pdf.table(&rows, "/Size 4 /Root 1 0 R");
    let mut document = open(&pdf.bytes);
    assert_eq!(kind_of(document.page_count()), CosErrorKind::Cycle);
    assert_eq!(kind_of(document.page(0)), CosErrorKind::Cycle);
}

#[test]
fn a_page_tree_whose_counts_point_back_is_a_cycle_error() {
    let mut pdf = Pdf::new();
    pdf.object(1, "<< /Type /Catalog /Pages 2 0 R >>")
        .object(2, "<< /Type /Pages /Kids [3 0 R] /Count 5 >>")
        .object(3, "<< /Type /Pages /Kids [2 0 R] /Count 5 >>");
    let rows = pdf.rows();
    pdf.table(&rows, "/Size 4 /Root 1 0 R");
    assert_eq!(kind_of(open(&pdf.bytes).page(0)), CosErrorKind::Cycle);
}

#[test]
fn references_with_a_cycle_are_a_cycle_error() {
    let mut pdf = Pdf::new();
    pdf.object(1, "2 0 R")
        .object(2, "1 0 R")
        .object(3, "<< /Length 3 0 R >>\nstream\nabc\nendstream");
    let rows = pdf.rows();
    pdf.table(&rows, "/Size 4");
    let mut document = open(&pdf.bytes);
    assert_eq!(
        kind_of(document.resolve(&CosValue::Ref(id(1)))),
        CosErrorKind::Cycle
    );
    assert_eq!(kind_of(document.get_object(id(3))), CosErrorKind::Cycle);
    assert_eq!(document.get_object(id(1)).unwrap(), CosValue::Ref(id(2)));
}

#[test]
fn a_long_chain_of_references_is_a_limit_error() {
    let mut pdf = Pdf::new();
    for number in 1..100 {
        pdf.object(number, format!("{} 0 R", number + 1));
    }
    pdf.object(100, "(end)");
    let rows = pdf.rows();
    pdf.table(&rows, "/Size 101");
    let mut document = open(&pdf.bytes);
    assert_eq!(
        kind_of(document.resolve(&CosValue::Ref(id(1)))),
        CosErrorKind::Limit
    );
    assert_eq!(
        document.resolve(&CosValue::Ref(id(60))).unwrap(),
        CosValue::String(b"end".to_vec())
    );
}

#[test]
fn an_encrypted_file_is_refused() {
    let mut pdf = Pdf::new();
    pdf.object(1, "<< /Filter /Standard /V 2 /R 3 >>");
    let rows = pdf.rows();
    pdf.table(&rows, "/Size 2 /Encrypt 1 0 R /ID [<01> <02>]");
    let error = CosDocument::open_bytes(&pdf.bytes, CosLimits::default())
        .err()
        .unwrap();
    assert_eq!(error.kind(), CosErrorKind::Encrypted);
    assert_eq!(error.code(), "E_PDF_ENCRYPTED");
    assert_eq!(error.to_diagnostic().code, "E_PDF_ENCRYPTED");
}

#[test]
fn a_file_larger_than_max_file_bytes_is_refused() {
    let bytes = crate::fixture::classic();
    let limits = crate::fixture::limits(|limits| {
        limits.max_file_bytes = 100;
    });
    assert_eq!(
        kind_of(CosDocument::open_bytes(&bytes, limits)),
        CosErrorKind::Limit
    );
}

#[test]
fn a_dictionary_or_an_array_over_its_limit_is_a_limit_error() {
    let mut pdf = Pdf::new();
    pdf.object(1, "<< /A 1 /B 2 /C 3 >>").object(2, "[1 2 3 4]");
    let rows = pdf.rows();
    pdf.table(&rows, "/Size 3");
    let limits = crate::fixture::limits(|limits| {
        limits.max_dict_entries = 2;
        limits.max_array_items = 3;
    });
    let mut document = CosDocument::open_bytes(&pdf.bytes, limits).unwrap();
    assert_eq!(kind_of(document.get_object(id(1))), CosErrorKind::Limit);
    assert_eq!(kind_of(document.get_object(id(2))), CosErrorKind::Limit);
}

#[test]
fn an_object_stream_over_max_objstm_bytes_is_a_limit_error() {
    let mut pdf = Pdf::new();
    let big = format!("({})", "x".repeat(4096));
    pdf.object_stream(1, &[(2, big.as_str())]);
    let rows = [
        (0, Row::Free(0, 65535)),
        (1, Row::InFile(pdf.offsets[&1], 0)),
        (2, Row::Packed(1, 0)),
    ];
    pdf.xref_stream(3, &rows, "", crate::fixture::Rows::Flate);
    let limits = crate::fixture::limits(|limits| {
        limits.max_objstm_bytes = 1024;
    });
    let mut document = CosDocument::open_bytes(&pdf.bytes, limits).unwrap();
    assert_eq!(kind_of(document.get_object(id(2))), CosErrorKind::Limit);
    assert!(matches!(
        open(&pdf.bytes).get_object(id(2)).unwrap(),
        CosValue::String(_)
    ));
}

#[test]
fn an_xref_entry_that_points_to_a_different_object_is_malformed() {
    let mut pdf = Pdf::new();
    pdf.object(1, "(one)").object(2, "(two)");
    pdf.table(
        &[
            (0, Row::Free(0, 65535)),
            (1, Row::InFile(pdf.offsets[&2], 0)),
        ],
        "/Size 2",
    );
    assert_eq!(
        kind_of(open(&pdf.bytes).get_object(id(1))),
        CosErrorKind::Malformed
    );
}

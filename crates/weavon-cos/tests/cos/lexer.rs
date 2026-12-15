use weavon_cos::{CosDocument, CosErrorKind, CosLimits, CosValue, Dict, StreamData};

use crate::fixture::{Pdf, id, open};

fn file_with(body: &[u8]) -> Vec<u8> {
    let mut pdf = Pdf::new();
    pdf.object(1, body);
    let rows = pdf.rows();
    pdf.table(&rows, "/Size 2");
    pdf.bytes
}

fn value_of(body: &[u8]) -> CosValue {
    open(&file_with(body)).get_object(id(1)).unwrap()
}

fn error_of(body: &[u8]) -> CosErrorKind {
    let bytes = file_with(body);
    open(&bytes).get_object(id(1)).unwrap_err().kind()
}

fn name(text: &[u8]) -> CosValue {
    CosValue::Name(text.to_vec())
}

fn string(text: &[u8]) -> CosValue {
    CosValue::String(text.to_vec())
}

#[test]
fn names_decode_their_hexadecimal_escapes() {
    assert_eq!(value_of(b"/Foo#20Bar"), name(b"Foo Bar"));
    assert_eq!(value_of(b"/A#2FB#2f"), name(b"A/B/"));
    assert_eq!(value_of(b"/"), name(b""));
}

#[test]
fn a_name_escape_without_two_hexadecimal_digits_is_malformed() {
    assert_eq!(error_of(b"/A#G1"), CosErrorKind::Malformed);
    assert_eq!(error_of(b"/A#4"), CosErrorKind::Malformed);
}

#[test]
fn literal_strings_keep_nested_parentheses_and_read_each_escape() {
    assert_eq!(value_of(b"(a (b (c)) d)"), string(b"a (b (c)) d"));
    assert_eq!(
        value_of(br"(\n\r\t\b\f\\\(\)\q)"),
        string(b"\n\r\t\x08\x0C\\()q")
    );
    assert_eq!(value_of(br"(\101\60\0053\777)"), string(b"A0\x053\xFF"));
}

#[test]
fn a_backslash_before_an_end_of_line_continues_the_line() {
    assert_eq!(value_of(b"(ab\\\r\ncd\\\ne\\\rf)"), string(b"abcdef"));
}

#[test]
fn an_end_of_line_inside_a_literal_string_reads_as_a_line_feed() {
    assert_eq!(value_of(b"(a\r\nb\rc\nd)"), string(b"a\nb\nc\nd"));
}

#[test]
fn hexadecimal_strings_skip_white_space_and_pad_an_odd_digit() {
    assert_eq!(value_of(b"<48 65 6C\n6c 6F>"), string(b"Hello"));
    assert_eq!(value_of(b"<414>"), string(&[0x41, 0x40]));
    assert_eq!(value_of(b"<>"), string(b""));
    assert_eq!(error_of(b"<4G>"), CosErrorKind::Malformed);
}

#[test]
fn numbers_read_as_integers_or_real_numbers() {
    let CosValue::Array(items) =
        value_of(b"[-17 +4 00987 34.5 -3. +.5 -.002 0 99999999999999999999]")
    else {
        panic!("not an array");
    };
    assert_eq!(
        items,
        [
            CosValue::Int(-17),
            CosValue::Int(4),
            CosValue::Int(987),
            CosValue::Real(34.5),
            CosValue::Real(-3.0),
            CosValue::Real(0.5),
            CosValue::Real(-0.002),
            CosValue::Int(0),
            CosValue::Real(1e20),
        ]
    );
    assert_eq!(error_of(b"1.2.3"), CosErrorKind::Malformed);
    assert_eq!(error_of(b"-"), CosErrorKind::Malformed);
}

#[test]
fn comments_are_white_space_outside_strings() {
    let value = value_of(b"<< % a comment with ( and <<\r/A 1 %x\n/B (%not a comment) >>");
    let dict: Dict = [
        (b"A".to_vec(), CosValue::Int(1)),
        (b"B".to_vec(), string(b"%not a comment")),
    ]
    .into_iter()
    .collect();
    assert_eq!(value, CosValue::Dict(dict));
}

#[test]
fn arrays_hold_references_integers_and_keywords() {
    let value = value_of(b"[1 0 R 2 5 R 3 true false null /N 0 0 R]");
    let reference = |number: u32, generation: u16| {
        CosValue::Ref(weavon_cos::ObjId::new(number, generation).unwrap())
    };
    assert_eq!(
        value,
        CosValue::Array(vec![
            reference(1, 0),
            reference(2, 5),
            CosValue::Int(3),
            CosValue::Bool(true),
            CosValue::Bool(false),
            CosValue::Null,
            name(b"N"),
            CosValue::Null,
        ])
    );
}

#[test]
fn a_dictionary_with_a_key_and_no_value_is_malformed() {
    assert_eq!(error_of(b"<< /A 1 /B >>"), CosErrorKind::Malformed);
    assert_eq!(error_of(b"<< 1 2 >>"), CosErrorKind::Malformed);
    assert_eq!(error_of(b"[1 2"), CosErrorKind::Malformed);
}

#[test]
fn nesting_deeper_than_the_limit_is_a_limit_error() {
    let deep = format!("{}{}", "[".repeat(100), "]".repeat(100));
    assert_eq!(error_of(deep.as_bytes()), CosErrorKind::Limit);
    let allowed = format!("{}{}", "[".repeat(64), "]".repeat(64));
    assert!(matches!(value_of(allowed.as_bytes()), CosValue::Array(_)));
}

#[test]
fn a_token_longer_than_the_limit_is_a_limit_error() {
    let bytes = file_with(format!("({})", "x".repeat(5000)).as_bytes());
    let limits = crate::fixture::limits(|limits| {
        limits.max_token_bytes = 4096;
    });
    let mut document = CosDocument::open_bytes(&bytes, limits).unwrap();
    assert_eq!(
        document.get_object(id(1)).unwrap_err().kind(),
        CosErrorKind::Limit
    );
}

#[test]
fn a_stream_takes_its_length_from_an_indirect_object() {
    let mut pdf = Pdf::new();
    pdf.object(
        1,
        b"<< /Length 2 0 R >>\r\nstream\r\nABC\x00\xFFDEF\r\nendstream",
    )
    .object(2, "8");
    let rows = pdf.rows();
    pdf.table(&rows, "/Size 3");
    let mut document = open(&pdf.bytes);
    let CosValue::Stream(stream) = document.get_object(id(1)).unwrap() else {
        panic!("not a stream");
    };
    assert_eq!(document.stream_bytes(&stream).unwrap(), b"ABC\x00\xFFDEF");
    assert!(matches!(stream.data, StreamData::Range { length: 8, .. }));
}

#[test]
fn a_wrong_length_is_malformed() {
    let mut pdf = Pdf::new();
    pdf.object(1, b"<< /Length 5 >>\nstream\nABCDEFGH\nendstream");
    let rows = pdf.rows();
    pdf.table(&rows, "/Size 2");
    let error = open(&pdf.bytes).get_object(id(1)).unwrap_err();
    assert_eq!(error.kind(), CosErrorKind::Malformed);
    assert_eq!(error.code(), "E_PDF_MALFORMED");
}

#[test]
fn offsets_count_from_the_header_after_leading_bytes() {
    let mut pdf = Pdf::with_prefix(b"garbage before the header\n");
    pdf.object(1, "(after the prefix)");
    let rows = pdf.rows();
    pdf.table(&rows, "/Size 2");
    assert_eq!(
        open(&pdf.bytes).get_object(id(1)).unwrap(),
        string(b"after the prefix")
    );
}

#[test]
fn offsets_that_count_from_the_first_byte_also_open() {
    let mut pdf = Pdf::with_prefix(b"junk\n");
    pdf.header_offset = 0;
    pdf.object(1, "(absolute)");
    let rows = pdf.rows();
    pdf.table(&rows, "/Size 2");
    assert_eq!(
        open(&pdf.bytes).get_object(id(1)).unwrap(),
        string(b"absolute")
    );
}

#[test]
fn a_file_with_no_header_is_malformed() {
    let error = CosDocument::open_bytes(b"not a pdf startxref 0 %%EOF", CosLimits::default())
        .err()
        .unwrap();
    assert_eq!(error.kind(), CosErrorKind::Malformed);
}

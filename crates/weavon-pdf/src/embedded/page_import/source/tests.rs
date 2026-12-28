use std::io::Write as _;

use flate2::Compression;
use flate2::write::{DeflateEncoder, ZlibEncoder};

use super::*;

const CONTENT: &[u8] = b"0 0 m 10 10 l S";

fn raw_deflate(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

fn zlib(bytes: &[u8]) -> Vec<u8> {
    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(bytes).unwrap();
    encoder.finish().unwrap()
}

fn object_stream_pdf(page: &str, deflate: fn(&[u8]) -> Vec<u8>) -> Vec<u8> {
    let mut pdf = b"%PDF-1.5\n".to_vec();
    let mut rows: Vec<[u8; 6]> = vec![[0, 0, 0, 0, 0, 0]];
    let mut put = |pdf: &mut Vec<u8>, number: usize, dict: &str, data: &[u8]| {
        let [.., a, b, c, d] = (pdf.len() as u64).to_be_bytes();
        pdf.extend(format!("{number} 0 obj\n<<{dict} /Length {}>>", data.len()).bytes());
        if !data.is_empty() {
            pdf.extend(b"\nstream\n");
            pdf.extend(data);
            pdf.extend(b"\nendstream");
        }
        pdf.extend(b"\nendobj\n");
        rows.push([1, a, b, c, d, 0]);
    };
    put(&mut pdf, 1, "/Type /Catalog /Pages 2 0 R", b"");
    put(
        &mut pdf,
        2,
        "/Type /Pages /Kids [3 0 R] /Count 1 /MediaBox [0 0 20 10]",
        b"",
    );
    put(
        &mut pdf,
        4,
        "/Type /ObjStm /N 1 /First 4 /Filter /FlateDecode",
        &deflate(format!("3 0 {page}").as_bytes()),
    );
    put(&mut pdf, 5, "/Filter /FlateDecode", &deflate(CONTENT));
    rows.insert(3, [2, 0, 0, 0, 4, 0]);
    let section = pdf.len();
    pdf.extend(b"6 0 obj\n<</Type /XRef /Root 1 0 R /Size 6 /W [1 4 1] /Length 36>>\nstream\n");
    pdf.extend(rows.concat());
    pdf.extend(format!("\nendstream\nendobj\nstartxref\n{section}\n%%EOF\n").bytes());
    pdf
}

const PAGE: &str = "<</Type /Page /Parent 2 0 R /Contents 5 0 R>>";

#[test]
fn a_page_with_raw_deflate_data_is_imported() {
    let page = import_first_page(&object_stream_pdf(PAGE, raw_deflate), 10, 1 << 20).unwrap();
    assert_eq!(page.bbox, [0.0, 0.0, 20.0, 10.0]);
    assert_eq!(page.content, [CONTENT, b"\n"].concat());
}

#[test]
fn page_content_with_a_damaged_zlib_header_is_an_error() {
    let without_header = |bytes: &[u8]| zlib(bytes)[2..].to_vec();
    assert!(import_first_page(&object_stream_pdf(PAGE, without_header), 10, 1 << 20).is_err());
}

#[test]
fn a_dictionary_with_one_closing_bracket_keeps_the_next_key() {
    let page = "<</Type /Page /Group <</S /X>/Parent 2 0 R/Contents 5 0 R>>";
    let page = import_first_page(&object_stream_pdf(page, zlib), 10, 1 << 20).unwrap();
    assert_eq!(page.content, [CONTENT, b"\n"].concat());
}

#[test]
fn an_object_stream_decodes_only_into_the_budget_that_is_left() {
    let pdf = object_stream_pdf(PAGE, zlib);
    let file = file_of(&pdf).unwrap();
    let object_stream = 4 + PAGE.len();
    for (left, fits) in [(object_stream, true), (object_stream - 1, false)] {
        let mut source = Source::open(&file, 4096).unwrap();
        let rows = source.doc.decoded_len();
        source.charge(source.budget - left).unwrap();
        assert_eq!(source.get(3).is_ok(), fits);
        let decoded = source.doc.decoded_len() - rows;
        assert_eq!(decoded, if fits { object_stream as u64 } else { 0 });
    }
}

#[test]
fn an_invalid_packed_value_still_pays_for_the_object_stream() {
    for (value, expected) in [
        ("<< /A", "the file ends in an object"),
        ("[1", "the file ends in an array"),
        ("<<", "a dictionary key is not a name"),
        ("(x", "the file ends in a string"),
        ("[ 1z", "a bad number at byte 2"),
        ("[ xyz", "an unexpected token at byte 2"),
    ] {
        let pdf = object_stream_pdf(value, zlib);
        let file = file_of(&pdf).unwrap();
        let mut source = Source::open(&file, 4096).unwrap();
        let before = source.budget;
        assert_eq!(String::from(source.get(3).unwrap_err()), expected);
        assert_eq!(before - source.budget, 4 + value.len());
    }
}

#[test]
fn raw_deflate_accepts_only_a_whitespace_suffix() {
    for (suffix, valid) in [(" \r\n", true), ("tail", false)] {
        let mut data = raw_deflate(CONTENT);
        data.extend(suffix.bytes());
        let mut out = Vec::new();
        assert_eq!(inflate_raw(&data, 1024, &mut out), valid);
        assert_eq!(out, CONTENT);
    }
}

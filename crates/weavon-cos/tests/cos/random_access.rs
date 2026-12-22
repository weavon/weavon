use weavon_core::byte_source::{BoundedByteSource, SliceSource};
use weavon_cos::{CosDoc, CosError, CosLimits, Limit, ObjRef, ParsePolicy};

use crate::common::{Counting, Pdf, no_repair};

const OBJECTS: u32 = 5000;
const CONTENT_LEN: usize = 2048;

fn large_pdf(xref_stream: bool) -> (Vec<u8>, u64) {
    let mut pdf = Pdf::with_catalog();
    for num in 3..OBJECTS {
        let content =
            format!("BT /F1 12 Tf 72 720 Td (object {num}) Tj ET\n").repeat(CONTENT_LEN / 40 + 1);
        pdf.stream(num, "", &content.as_bytes()[..CONTENT_LEN]);
    }
    let xref = if xref_stream {
        pdf.xref_stream(OBJECTS, "/Root 1 0 R", true)
    } else {
        pdf.xref_table("/Root 1 0 R")
    };
    (pdf.bytes, xref)
}

fn bytes_read_for_one_object(bytes: &[u8]) -> u64 {
    let source = Counting::new(SliceSource(bytes));
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let found = doc.get_object(ObjRef::new(2500, 0)).unwrap();
    let data = doc.decode_stream(found.as_stream().unwrap()).unwrap();
    assert!(data.starts_with(b"BT /F1 12 Tf 72 720 Td (object 2500) Tj ET\n"));
    source.bytes_read()
}

#[test]
fn one_object_of_a_large_table_file_reads_its_xref_and_a_few_windows() {
    let (bytes, xref) = large_pdf(false);
    let total = bytes.len() as u64;
    let xref_len = total - xref;
    let read = bytes_read_for_one_object(&bytes);
    assert!(total > 10_000_000);
    assert!(
        read <= xref_len + 32 * 1024,
        "read {read} bytes with a table of {xref_len} bytes"
    );
    assert!(read * 50 < total, "read {read} of {total} bytes");

    let budget = BoundedByteSource::new(SliceSource(bytes.as_slice()), xref_len + 32 * 1024);
    let doc = CosDoc::open(&budget, no_repair()).unwrap();
    assert!(
        doc.get_object(ObjRef::new(4000, 0))
            .unwrap()
            .as_stream()
            .is_some()
    );
}

#[test]
fn one_object_of_a_large_xref_stream_file_reads_a_small_part_of_it() {
    let (bytes, xref) = large_pdf(true);
    let total = bytes.len() as u64;
    let read = bytes_read_for_one_object(&bytes);
    assert!(read <= (total - xref) + 32 * 1024, "read {read} bytes");
    assert!(read * 500 < total, "read {read} of {total} bytes");
}

#[test]
fn a_long_token_never_reads_more_than_the_window_of_a_string() {
    const MAX_STRING: usize = 1_100_000;
    let body = |open: &str, text: &str, close: &str| {
        let count = 6 * MAX_STRING / text.len();
        format!("{open}{}{close}", text.repeat(count))
    };
    for body in [
        body("(", "\\\n", ")"),
        body("(", "\\101", ")"),
        body("<", " ", ">"),
        body("", "x", ""),
        body("", "1", ""),
    ] {
        let mut pdf = Pdf::with_catalog();
        pdf.object(3, &body);
        pdf.xref_table("/Root 1 0 R");
        let source = Counting::new(SliceSource(pdf.bytes));
        let limits = CosLimits {
            policy: ParsePolicy::Repair,
            max_string_len: MAX_STRING,
            ..no_repair()
        };
        let doc = CosDoc::open(&source, limits).unwrap();
        let result = doc.get_object(ObjRef::new(3, 0));
        let shown = &body[..8];
        let widest = source.widest_read();
        assert!(widest <= 4 * MAX_STRING, "{shown:?} read {widest} bytes");
        assert!(
            matches!(result, Err(CosError::Limit(Limit::StringLen))),
            "{shown:?}"
        );
    }
}

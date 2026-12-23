use weavon_core::byte_source::SliceSource;
use weavon_cos::{Anomaly, AnomalyKind, CosDoc, CosLimits, XrefKind};

use crate::common::{Pdf, no_repair, position};

fn end_and_anomalies(bytes: &[u8]) -> (Option<u64>, Vec<Anomaly>) {
    let source = SliceSource(bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let end = doc.revision_end(&doc.revisions()[0]).unwrap();
    (end, doc.anomalies().unwrap())
}

fn insert_before_footer(bytes: &mut Vec<u8>, section: u64, text: &str) {
    let at = position(bytes, format!("startxref\n{section}\n").as_bytes()) as usize;
    bytes.splice(at..at, text.bytes());
}

#[test]
fn only_a_marker_outside_comments_strings_and_streams_ends_a_revision() {
    let mut pdf = Pdf::with_catalog();
    let section = pdf.xref_table("/Root 1 0 R");
    let marker = format!("startxref {section} %%EOF");
    let hidden = format!("x\nendstream\nendobj\n{marker}\n");
    for text in [
        format!("% {marker}\n"),
        format!("% x{marker}garbage\n"),
        format!("x{marker}\n"),
        format!("{marker}garbage\n"),
        format!("({marker})\n"),
        format!("9 0 obj\n[({marker})]\nendobj\n"),
        format!(
            "9 0 obj\n<</Length {}>>\nstream\n{hidden}\nendstream\nendobj\n",
            hidden.len()
        ),
        format!("startxref {} %%EOF {marker}\n", section + 1),
    ] {
        let mut bytes = pdf.bytes.clone();
        insert_before_footer(&mut bytes, section, &text);
        let expected = Some(bytes.len() as u64 - 1);
        assert_eq!(end_and_anomalies(&bytes), (expected, vec![]), "{text}");
    }
}

#[test]
fn an_indirect_length_bounds_the_stream_that_a_marker_is_in() {
    let mut pdf = Pdf::with_catalog();
    let mut data: Vec<u8> = [&b"1 0 obj"[..], b"2 0 obj"]
        .iter()
        .flat_map(|header| (position(&pdf.bytes, header) as u32).to_be_bytes())
        .collect();
    let length = |len: usize| format!("{len:03}");
    pdf.object(3, &length(0));
    let section = pdf.len();
    data.extend((position(&pdf.bytes, b"3 0 obj") as u32).to_be_bytes());
    data.extend(format!("\nendstream\nendobj\nstartxref\n{section}\n%%EOF\n").bytes());
    let at = position(&pdf.bytes, b"\n000\n") as usize + 1;
    pdf.bytes
        .splice(at..at + 3, length(data.len()).into_bytes());
    pdf.stream_with_length(
        4,
        "/Type /XRef /Size 5 /W [0 4 0] /Index [1 3] /Root 1 0 R",
        "3 0 R",
        &data,
    );
    pdf.bytes
        .extend(format!("startxref\n{section}\n%%EOF\n").bytes());
    let expected = Some(pdf.len() - 1);
    assert_eq!(end_and_anomalies(&pdf.bytes), (expected, vec![]));
}

#[test]
fn an_update_cannot_move_the_end_of_an_earlier_revision() {
    let mut pdf = Pdf::with_catalog();
    let rows: Vec<u8> = [&b"1 0 obj"[..], b"2 0 obj"]
        .iter()
        .flat_map(|header| (position(&pdf.bytes, header) as u32).to_be_bytes())
        .collect();
    pdf.object(3, "0008");
    let at = pdf.len() as u32 - b"3 0 obj\n0008\nendobj\n".len() as u32;
    let rows = [rows, at.to_be_bytes().to_vec()].concat();
    let length = position(&pdf.bytes, b"\n0008\n") as usize + 1;
    pdf.bytes.splice(length..length + 4, *b"0012");
    let section = pdf.len();
    pdf.stream_with_length(
        4,
        "/Type /XRef /Size 5 /W [0 4 0] /Index [1 3] /Root 1 0 R",
        "3 0 R",
        &rows,
    );
    pdf.bytes
        .extend(format!("startxref\n{section}\n%%EOF\n").bytes());
    let signed = pdf.len() - 1;

    let data = position(&pdf.bytes, b"stream\n") + 7;
    let mut update = Pdf::at(pdf.len());
    update.stream(5, "", b"more");
    let longer = update.len() - b"\nendstream\nendobj\n".len() as u64 - data;
    update.object(3, &longer.to_string());
    let table = update.len();
    let moved = pdf.len() + position(&update.bytes, b"3 0 obj");
    pdf.bytes.extend(update.bytes);
    pdf.bytes.extend(
        format!(
            "xref\n3 1\n{moved:010} 00000 n\r\ntrailer\n<</Size 6 /Root 1 0 R /Prev {section}>>\n\
             startxref\n{section}\n%%EOF\nstartxref\n{table}\n%%EOF\n"
        )
        .bytes(),
    );
    let source = SliceSource(pdf.bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let end = doc.revision_end(&doc.revisions()[1]).unwrap();
    assert_eq!(end, Some(signed));
}

#[test]
fn the_open_and_the_revision_end_read_the_same_markers() {
    let mut pdf = Pdf::with_catalog();
    let section = pdf.xref_table("/Root 1 0 R");
    let from = format!("startxref\n{section}\n");
    let at = position(&pdf.bytes, from.as_bytes()) as usize;
    for footer in [
        format!("startxref\n+{section}\n"),
        format!("startxref % the offset\n{section}\n"),
        format!("startxref\r\n%\r{section} "),
    ] {
        let mut bytes = pdf.bytes.clone();
        bytes.splice(at..at + from.len(), footer.bytes());
        let expected = Some(bytes.len() as u64 - 1);
        assert_eq!(end_and_anomalies(&bytes), (expected, vec![]), "{footer:?}");
    }
}

#[test]
fn the_trailing_bytes_of_a_repaired_file_start_after_its_marker() {
    let mut pdf = Pdf::with_catalog();
    let section = pdf.xref_table("/Root 1 0 R");
    let at = position(&pdf.bytes, format!("startxref\n{section}\n").as_bytes()) as usize;
    for (footer, trailing) in [
        ("startxref\n7\n%%EOF\n", None),
        ("startxref\n7\n%%EOF\nmore", Some("more")),
        ("startxref\n99999\n%%EOF\nmore", Some("more")),
        ("startxref\n7\n%%EOFmore", Some("%%EOFmore")),
        ("startxref\n7\nmore", Some("more")),
    ] {
        let mut bytes = pdf.bytes[..at].to_vec();
        bytes.extend(footer.bytes());
        let len = bytes.len() as u64;
        let source = SliceSource(bytes);
        let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
        assert_eq!(doc.revisions()[0].xref, XrefKind::Repaired);
        let expected: Vec<Anomaly> = trailing
            .map(|text| Anomaly {
                span: len - text.len() as u64..len,
                kind: AnomalyKind::TrailingBytes,
            })
            .into_iter()
            .collect();
        assert_eq!(doc.anomalies().unwrap(), expected, "{footer:?}");
    }
}

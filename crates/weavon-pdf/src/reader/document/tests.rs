use weavon_core::byte_source::SliceSource;

use super::*;

fn file(data: &[u8]) -> Vec<u8> {
    let mut file = b"%PDF-1.7\n1 0 obj\n<< /Type /Catalog >>\nendobj\n".to_vec();
    file.extend(b"2 0 obj\n<< /Length 99 >>\nstream\n");
    file.extend(data);
    file.extend(b"endstream\nendobj\n");
    file
}

fn stream_data(document: &mut Document<'_>, file: &[u8]) -> Vec<u8> {
    match document.get(2) {
        Ok(Object::Stream(stream)) => file[stream.data.clone()].to_vec(),
        other => panic!("object 2 is not a stream: {other:?}"),
    }
}

#[test]
fn a_stream_with_a_wrong_length_ends_before_the_line_end_of_endstream() {
    let context = Context::pure();
    let password = Password::default();
    let cases: [(&[u8], &[u8]); 6] = [
        (b"abc\r\n", b"abc"),
        (b"abc\n", b"abc"),
        (b"abc\r", b"abc"),
        (b"abc", b"abc"),
        (b"abc\n\n", b"abc\n"),
        (b"\n", b""),
    ];
    for (data, expected) in cases {
        let file = file(data);
        let source = SliceSource(file.as_slice());
        let mut memory = Document::open(&file, &context, &password).expect("open the file");
        let mut windows =
            Document::open_source(&source, &context, &password).expect("open the source");
        assert_eq!(stream_data(&mut memory, &file), expected, "{data:?}");
        assert_eq!(stream_data(&mut windows, &file), expected, "{data:?}");
    }
}

#[test]
fn a_spent_decode_budget_stops_an_encrypted_stream_before_it_decrypts() {
    let bytes = include_bytes!("../../../tests/fixtures/encrypted/aes-128-bad-padding.pdf");
    let context = Context::pure();
    let mut document = Document::open(bytes, &context, &Password::default()).expect("open");
    let Ok(Object::Stream(stream)) = document.get(10) else {
        panic!("object 10 is not a stream");
    };
    document.decode_budget = 0;
    let error = match document.decode_stream(&stream) {
        Err(error) => error.to_string(),
        other => panic!("expected the limit error, got {other:?}"),
    };
    assert!(error.contains("decodes to more than"), "{error}");
}

use std::io::{self, Write as _};
use std::sync::atomic::{AtomicUsize, Ordering};
use weavon_core::{CancelToken, Error};

struct ShortReads<'a> {
    bytes: &'a [u8],
    read: AtomicUsize,
}

impl ByteSource for ShortReads<'_> {
    fn len(&self) -> u64 {
        self.bytes.len() as u64
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> io::Result<usize> {
        let limit = buf.len().min(17);
        let n = SliceSource(self.bytes).read_at(offset, &mut buf[..limit])?;
        self.read.fetch_add(n, Ordering::Relaxed);
        Ok(n)
    }
}

fn both(
    bytes: &[u8],
    context: &Context,
    password: &Password,
    check: impl Fn(Result<Document<'_>>),
) -> usize {
    let source = ShortReads {
        bytes,
        read: AtomicUsize::new(0),
    };
    check(Document::open(bytes, context, password));
    check(Document::open_source(&source, context, password));
    source.read.load(Ordering::Relaxed)
}

#[test]
fn only_a_bad_first_section_or_a_missing_root_rebuilds_the_index() {
    let mut bytes = b"%PDF-1.7\n1 0 obj << /Type /Catalog >> endobj\n".to_vec();
    let old = bytes.len();
    bytes.extend(b"2 0 obj 41 endobj\n2 1 obj 42 endobj\n");
    let table = bytes.len();
    for (root, start, expected) in [
        ("/Root 1 0 R", table, 41),
        ("", table, 42),
        ("/Root 1 0 R", 1, 42),
    ] {
        bytes.truncate(table);
        writeln!(
            bytes,
            "xref\n2 1\n{old} 0 n\ntrailer << {root} /Prev 1 >>\nstartxref\n{start}"
        )
        .unwrap();
        both(&bytes, &Context::pure(), &Password::default(), |opened| {
            assert_eq!(opened.unwrap().get(2).unwrap().as_i64(), Some(expected));
        });
    }
}

#[test]
fn primary_rows_win_and_free_rows_leave_older_numbers_visible() {
    let mut bytes = b"%PDF-1.7\n".to_vec();
    let old = bytes.len();
    bytes.extend(b"2 0 obj 20 endobj\n");
    let reused = bytes.len();
    bytes.extend(b"2 1 obj 21 endobj\n");
    let third = bytes.len();
    bytes.extend(b"3 0 obj 30 endobj\n");
    let previous = bytes.len();
    writeln!(
        bytes,
        "xref\n2 2\n{old} 0 n\n{third} 0 n\ntrailer << /Root 1 0 R /Info 3 0 R >>"
    )
    .unwrap();
    let stream = bytes.len();
    bytes.extend(b"4 0 obj << /Type /XRef /W [1 1 0] /Index [2 1] /Length 2 /Root 9 0 R /Prev 0 >>\nstream\n");
    bytes.extend([1, u8::try_from(old).unwrap()]);
    bytes.extend(b"\nendstream\nendobj\n");
    let latest = bytes.len();
    writeln!(bytes, "xref\n2 2\n{reused} 1 n\n0 1 f\ntrailer << /XRefStm {stream} /Prev {previous} /Info 2 1 R >>\nstartxref\n{latest}").unwrap();
    bytes.splice(..0, *b"prefix\n");
    both(&bytes, &Context::pure(), &Password::default(), |opened| {
        let mut doc = opened.unwrap();
        assert_eq!(doc.trailer["Root"].ref_id(), Some(1));
        assert_eq!(doc.trailer["Info"].ref_id(), Some(2));
        assert_eq!(doc.get(2).unwrap().as_i64(), Some(21));
        assert_eq!(doc.get(3).unwrap().as_i64(), Some(30));
    });
}

#[test]
fn a_cycle_fails_before_repair_and_a_cancelled_read_stops_before_the_cycle() {
    let bytes = b"%PDF-1.7\nxref\n0 1\n0 0 f\ntrailer << /Prev 9 >>\nstartxref\n9";
    let mut context = Context::pure();
    let password = Password::default();
    both(bytes, &context, &password, |opened| {
        let error = opened.err().unwrap();
        assert!(
            matches!(*error.0, Error::Parse(ref message) if message == "PDF: the cross-reference /Prev chain has a cycle")
        );
    });
    let token = CancelToken::new();
    token.cancel();
    context.set_cancel_token(Some(token));
    both(bytes, &context, &password, |opened| {
        assert!(matches!(*opened.err().unwrap().0, Error::Cancelled));
    });
}

#[test]
fn packed_numbers_prefer_the_index_then_the_first_match_after_cache_trim() {
    let mut bytes = b"%PDF-1.7\n".to_vec();
    let packed = bytes.len();
    let header = "2 0 2 3 3 6 3 9 5 99 bad ";
    let data = format!("{header}11 12 21 22");
    writeln!(
        bytes,
        "6 0 obj << /Type /ObjStm /N 6 /First {} /Length {} >>\nstream\n{data}\nendstream\nendobj",
        header.len(),
        data.len()
    )
    .unwrap();
    let xref = bytes.len();
    bytes.extend(b"7 0 obj << /Type /XRef /Root 1 0 R /W [1 1 1] /Index [2 null 6 8] /Length 15 >>\nstream\n");
    bytes.extend([
        2,
        6,
        1,
        2,
        6,
        0,
        2,
        6,
        9,
        2,
        6,
        4,
        1,
        u8::try_from(packed).unwrap(),
        0,
    ]);
    writeln!(bytes, "\nendstream\nendobj\nstartxref\n{xref}").unwrap();
    both(&bytes, &Context::pure(), &Password::default(), |opened| {
        let mut doc = opened.unwrap();
        assert_eq!(doc.get(2).unwrap().as_i64(), Some(12));
        assert_eq!(doc.object_stream_bytes, data.len() + 80);
        doc.object_stream_bytes = MAX_CACHED_STREAM_BYTES + 1;
        doc.trim_cache();
        assert_eq!(doc.get(3).unwrap().as_i64(), Some(21));
        assert!(doc.get(4).unwrap().is_null());
        let error = doc.get(5).unwrap_err();
        assert!(
            matches!(*error.0, Error::Parse(ref message) if message == "PDF: an object stream offset is not valid")
        );
        assert_eq!(MAX_DECODED - doc.decode_budget, 15 + 2 * data.len());
        assert!(!doc.limited);
    });
}

#[test]
fn a_split_stream_keyword_and_wrong_length_keep_exact_bytes_and_work() {
    let mut bytes = b"%PDF-1.7\n2 0 obj << /Length 1 >>".to_vec();
    bytes.resize(9 + 1021, b' ');
    bytes.extend(b"stream\r\nabc\r\nendstream\nendobj\n");
    bytes.resize(8192, b' ');
    bytes.extend(b"xref\n2 1\n9 0 n\ntrailer << /Root 1 0 R >>\nstartxref\n8192");
    let volume = both(&bytes, &Context::pure(), &Password::default(), |opened| {
        let mut doc = opened.unwrap();
        let Object::Stream(stream) = doc.get(2).unwrap() else {
            panic!("expected stream")
        };
        assert_eq!(stream.data, 1038..1041);
        assert_eq!(doc.decode_strict(&stream).unwrap(), b"abc");
        assert_eq!((doc.lexed, doc.cached_tokens, doc.limited), (59, 12, false));
    });
    assert_eq!(volume, 9276);
}

#[test]
fn the_password_controls_the_same_encrypted_pages_on_short_reads() {
    let bytes = include_bytes!("../../../tests/fixtures/encrypted/rc4-128.pdf");
    both(
        bytes,
        &Context::pure(),
        &Password::new("user128"),
        |opened| {
            assert_eq!(opened.unwrap().pages().unwrap().len(), 1);
        },
    );
    both(bytes, &Context::pure(), &Password::new("wrong"), |opened| {
        let error = opened.err().unwrap();
        assert!(matches!(*error.0, Error::Parse(ref message) if message.contains("does not open")));
    });
}

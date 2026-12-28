use std::ops::Range;

use weavon_core::byte_source::SliceSource;
use weavon_cos::{
    Anomaly, AnomalyKind, CosDoc, CosError, CosLimits, Limit, ObjRef, ParsePolicy, XrefEntry,
    XrefKind,
};

use crate::common::{CATALOG, PAGES, Pdf, no_repair, position};

fn repair() -> CosLimits {
    CosLimits {
        policy: ParsePolicy::Repair,
        ..no_repair()
    }
}

fn chain_file(prev: &[Option<usize>], start: usize, streams: bool) -> (Vec<u8>, Vec<u64>) {
    let mut offsets = vec![0; prev.len()];
    loop {
        let mut bytes = format!("%PDF-1.7\n1 0 obj\n{CATALOG}\nendobj\n2 0 obj\n{PAGES}\nendobj\n")
            .into_bytes();
        let objects = [
            position(&bytes, b"1 0 obj") as u32,
            position(&bytes, b"2 0 obj") as u32,
        ];
        let mut written = Vec::new();
        for target in prev {
            written.push(bytes.len() as u64);
            let link = target.map_or(String::new(), |to| format!("/Prev {:010}", offsets[to]));
            let trailer = format!("/Size 3 /Root 1 0 R {link}");
            if streams {
                bytes.extend(
                    format!("9 0 obj\n<</Type /XRef /W [0 4 0] /Index [1 2] /Length 8 {trailer}>>\nstream\n")
                        .bytes(),
                );
                bytes.extend(objects.iter().flat_map(|offset| offset.to_be_bytes()));
                bytes.extend(b"\nendstream\nendobj\n");
            } else {
                bytes.extend(b"xref\n1 2\n");
                for offset in objects {
                    bytes.extend(format!("{offset:010} 00000 n\r\n").bytes());
                }
                bytes.extend(format!("trailer\n<<{trailer}>>\n").bytes());
            }
        }
        bytes.extend(format!("startxref\n{}\n%%EOF\n", written[start]).bytes());
        if written == offsets {
            return (bytes, offsets);
        }
        offsets = written;
    }
}

fn walk(prev: &[Option<usize>], start: usize) -> (Vec<usize>, bool) {
    let mut path = vec![start];
    while let Some(next) = prev[path[path.len() - 1]] {
        if path.contains(&next) {
            return (path, true);
        }
        path.push(next);
    }
    (path, false)
}

fn sections(doc: &CosDoc<'_>) -> Vec<u64> {
    let offset = |xref| match xref {
        XrefKind::Table { offset } | XrefKind::Stream { offset } => offset,
        other => panic!("unexpected section {other:?}"),
    };
    doc.revisions().iter().map(|rev| offset(rev.xref)).collect()
}

#[test]
fn each_revision_chain_ends_and_each_cycle_is_found() {
    let mut cycles = 0;
    let mut files = 0;
    for count in 1..=4usize {
        for graph in 0..(count + 1).pow(count as u32) {
            let prev: Vec<Option<usize>> = (0..count)
                .map(|place| (graph / (count + 1).pow(place as u32) % (count + 1)).checked_sub(1))
                .collect();
            for start in 0..count {
                for streams in [false, true] {
                    let case = format!("{prev:?} from {start}, streams {streams}");
                    let (bytes, offsets) = chain_file(&prev, start, streams);
                    let (path, cycle) = walk(&prev, start);
                    let expected: Vec<u64> = path.iter().map(|&place| offsets[place]).collect();
                    let source = SliceSource(bytes);
                    let open = |limits: CosLimits, max_revisions| {
                        CosDoc::open(
                            &source,
                            CosLimits {
                                max_revisions,
                                ..limits
                            },
                        )
                    };

                    let strict = open(no_repair(), path.len());
                    if cycle {
                        assert!(
                            matches!(strict, Err(CosError::Malformed { .. })),
                            "{case} gave {strict:?}"
                        );
                    } else {
                        assert_eq!(sections(&strict.unwrap()), expected, "{case}");
                    }
                    let repaired = open(repair(), path.len()).unwrap();
                    assert_eq!(sections(&repaired), expected, "{case}");
                    for limits in [no_repair(), repair()] {
                        let short = open(limits, path.len() - 1);
                        assert!(
                            matches!(short, Err(CosError::Limit(Limit::Revisions))),
                            "{case} gave {short:?}"
                        );
                    }
                    files += 1;
                    cycles += usize::from(cycle);
                }
            }
        }
    }
    assert_eq!(files, 2 * (2 + 2 * 9 + 3 * 64 + 4 * 625));
    assert!(cycles > files / 4 && cycles < files, "{cycles} of {files}");
}

fn signed_file() -> Vec<u8> {
    let mut pdf = Pdf::with_catalog();
    pdf.object(
        3,
        "<</Type /Sig /Contents % the signature\n <30820A> /ByteRange [0 1 2 3] /Reason (> /Contents <00>)>>",
    )
    .object(4, "<</Contents <01> /Contents 5 0 R /After true>>")
    .object(5, "[1 2]")
    .stream(6, "/Contents (a\\)b)", b"data");
    pdf.object_stream(8, &[(7, "<</Contents <02>>>")]);
    pdf.xref_stream(9, "/Root 1 0 R", false);
    pdf.bytes
}

#[test]
fn the_span_of_a_value_is_its_raw_bytes() {
    let bytes = signed_file();
    let source = SliceSource(bytes.as_slice());
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let raw = |num, generation, key: &str| {
        let span = doc
            .value_span(ObjRef::new(num, generation), key.as_bytes())
            .unwrap()?;
        let span = span.start as usize..span.end as usize;
        Some(String::from_utf8(bytes[span].to_vec()).unwrap())
    };
    for (num, key, expected) in [
        (3, "Contents", Some("<30820A>")),
        (3, "ByteRange", Some("[0 1 2 3]")),
        (3, "Missing", None),
        (4, "Contents", Some("5 0 R")),
        (4, "After", Some("true")),
        (5, "Contents", None),
        (6, "Contents", Some("(a\\)b)")),
        (7, "Contents", None),
        (99, "Contents", None),
    ] {
        assert_eq!(raw(num, 0, key).as_deref(), expected, "object {num} {key}");
    }
    assert_eq!(raw(3, 1, "Contents"), None);
}

#[test]
fn a_revision_ends_at_the_first_marker_that_names_its_section() {
    let mut pdf = Pdf::with_catalog();
    pdf.object(3, "(startxref 9 %%EOF)");
    let mut ends = Vec::new();
    let mut section = 0;
    for round in 0..3 {
        pdf.object(4, &format!("({round})"));
        section = pdf.xref_table("/Root 1 0 R");
        ends.push(pdf.len() - 1);
    }
    pdf.bytes
        .extend(format!("later bytes\nstartxref\n{section}\n%%EOF\n").bytes());
    let source = SliceSource(pdf.bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let found: Vec<u64> = doc
        .revisions()
        .iter()
        .rev()
        .map(|revision| doc.revision_end(revision).unwrap().unwrap())
        .collect();
    assert_eq!(found, ends);

    let newest = doc.revision_entries(&doc.revisions()[0]).unwrap();
    assert_eq!(newest.keys().copied().collect::<Vec<_>>(), [4]);
    let oldest = doc.revision_entries(&doc.revisions()[2]).unwrap();
    assert_eq!(oldest.keys().copied().collect::<Vec<_>>(), [0, 1, 2, 3, 4]);
    assert_ne!(newest[&4], oldest[&4]);
}

#[test]
fn a_hybrid_revision_gives_the_entry_that_a_read_uses() {
    let mut pdf = Pdf::with_catalog();
    pdf.object_stream(5, &[(3, "(three)")]);
    pdf.hybrid(6, "/Root 1 0 R");
    let source = SliceSource(pdf.bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let entries = doc.revision_entries(&doc.revisions()[0]).unwrap();
    assert_eq!(
        entries[&3],
        XrefEntry::Compressed {
            stream: 5,
            index: 0
        }
    );
    assert_eq!(doc.xref_entry(3), Some(entries[&3]));
}

#[test]
fn a_section_that_no_marker_names_has_no_end() {
    let (bytes, _) = chain_file(&[Some(1), None], 0, false);
    let len = bytes.len() as u64;
    let source = SliceSource(bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let ends: Vec<Option<u64>> = doc
        .revisions()
        .iter()
        .map(|revision| doc.revision_end(revision).unwrap())
        .collect();
    assert_eq!(ends, [Some(len - 1), None]);
}

#[test]
fn an_update_is_found_on_each_side_of_the_earlier_revision() {
    for streams in [false, true] {
        for (prev, start) in [([Some(1), None], 0), ([None, Some(0)], 1)] {
            let (bytes, offsets) = chain_file(&prev, start, streams);
            let len = bytes.len() as u64;
            let source = SliceSource(bytes);
            let doc = CosDoc::open(&source, no_repair()).unwrap();
            let update = Anomaly {
                span: offsets[0]..len - 1,
                kind: AnomalyKind::Update,
            };
            assert_eq!(doc.anomalies().unwrap(), [update], "{prev:?} {streams}");
        }
    }
}

struct Linearized {
    dict: &'static str,
    extra_len: usize,
    first_object: u32,
}

const LINEARIZED: Linearized = Linearized {
    dict: "/Linearized 1",
    extra_len: 0,
    first_object: 3,
};

fn linearized_file(shape: &Linearized) -> Vec<u8> {
    let (mut len, mut main) = (0, 0);
    loop {
        let mut pdf = Pdf::new();
        let dict = format!(
            "<<{} /L {:06} /H [100 20] /O {} /E {main:06} /N 1 /T {:06}>>",
            shape.dict,
            len + shape.extra_len,
            shape.first_object,
            main + 8,
        );
        pdf.object(5, &dict);
        let bodies = [
            (4, CATALOG.to_string()),
            (3, "<</Type /Page /Parent 2 0 R>>".to_string()),
        ];
        let head = pdf.bytes.len();
        let mut bytes = pdf.bytes;
        let mut offsets = Vec::new();
        for _ in 0..2 {
            bytes.truncate(head);
            let first = bytes.len();
            bytes.extend(b"xref\n3 3\n");
            for at in offsets
                .iter()
                .rev()
                .chain(&[position(&bytes, b"5 0 obj") as usize])
            {
                bytes.extend(format!("{at:010} 00000 n\r\n").bytes());
            }
            bytes.extend(
                format!("trailer\n<</Size 6 /Root 4 0 R /Prev {main:06}>>\nstartxref\n0\n%%EOF\n")
                    .bytes(),
            );
            if offsets.is_empty() {
                bytes.extend([b' '; 40]);
            }
            offsets = bodies
                .iter()
                .map(|(num, body)| {
                    let at = bytes.len();
                    bytes.extend(format!("{num} 0 obj\n{body}\nendobj\n").bytes());
                    at
                })
                .collect();
            let pages = bytes.len();
            bytes.extend(b"2 0 obj\n<</Type /Pages /Kids [3 0 R] /Count 1>>\nendobj\n");
            main = bytes.len();
            bytes.extend(
                format!(
                    "xref\n0 3\n0000000000 65535 f\r\n0000000000 00000 f\r\n{pages:010} 00000 n\r\n\
                     trailer\n<</Size 3>>\nstartxref\n{first}\n%%EOF\n"
                )
                .bytes(),
            );
        }
        if bytes.len() == len {
            return bytes;
        }
        len = bytes.len();
    }
}

#[test]
fn only_a_genuine_linearized_file_has_two_sections_without_an_update() {
    let kinds = |bytes: &[u8]| -> Vec<AnomalyKind> {
        let found = anomalies(bytes);
        found.into_iter().map(|(kind, _)| kind).collect()
    };
    let genuine = linearized_file(&LINEARIZED);
    assert_eq!(kinds(&genuine), []);
    for (case, shape) in [
        (
            "no dictionary",
            Linearized {
                dict: "/Linear 1",
                ..LINEARIZED
            },
        ),
        (
            "wrong length",
            Linearized {
                extra_len: 10,
                ..LINEARIZED
            },
        ),
        (
            "wrong first object",
            Linearized {
                first_object: 2,
                ..LINEARIZED
            },
        ),
    ] {
        let bytes = linearized_file(&shape);
        assert_eq!(kinds(&bytes), [AnomalyKind::Update], "{case}");
    }

    let first = position(&genuine, b"xref\n3 3");
    let mut updated = genuine;
    let len = updated.len();
    let section = updated.len();
    updated.extend(
        format!(
            "xref\n0 0\ntrailer\n<</Size 6 /Root 4 0 R /Prev {first}>>\nstartxref\n{section}\n%%EOF\n"
        )
        .bytes(),
    );
    let update = String::from_utf8_lossy(&updated[len - 1..updated.len() - 1]).into_owned();
    assert_eq!(anomalies(&updated), [(AnomalyKind::Update, update)]);
}

#[test]
fn an_update_starts_before_its_section_when_the_older_marker_comes_late() {
    let (mut bytes, offsets) = chain_file(&[None, Some(0)], 1, false);
    let len = bytes.len() as u64;
    for section in [offsets[0], offsets[1]] {
        bytes.extend(format!("startxref\n{section}\n%%EOF\n").bytes());
    }
    let end = bytes.len() as u64;
    let source = SliceSource(bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let found = doc.anomalies().unwrap();
    let spans: Vec<_> = found
        .into_iter()
        .map(|part| (part.kind, part.span))
        .collect();
    assert_eq!(
        spans,
        [
            (AnomalyKind::Update, offsets[0]..len - 1),
            (AnomalyKind::TrailingBytes, len..end),
        ]
    );
}

fn anomalies(bytes: &[u8]) -> Vec<(AnomalyKind, String)> {
    let source = SliceSource(bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let text = |span: &Range<u64>| {
        String::from_utf8_lossy(&bytes[span.start as usize..span.end as usize]).into_owned()
    };
    let found = doc.anomalies().unwrap();
    found
        .iter()
        .map(|anomaly| (anomaly.kind, text(&anomaly.span)))
        .collect()
}

#[test]
fn each_kind_of_anomaly_is_found_at_its_bytes() {
    let mut pdf = Pdf::with_catalog();
    pdf.object(3, "[(a % string) <</K 1 /L 2>> <</K 3>>]");
    pdf.xref_table("/Root 1 0 R");
    assert_eq!(anomalies(&pdf.bytes), []);

    pdf.object(4, "[1 % note\n2 0 R 5 % five\n6 7]")
        .object(5, "<</K 1 /L [<</K 2>>] /#4B (x)>>")
        .object(6, "[1 (open")
        .object(7, "[1 2 <</K 3>>");
    let mut expected = vec![
        (AnomalyKind::Comment, "% note"),
        (AnomalyKind::DuplicateKey, "/#4B (x)"),
        (AnomalyKind::DuplicateKey, "/Size 8"),
    ];
    pdf.xref_table("/Root 1 0 R /Size 8");
    let update =
        pdf.bytes[position(&pdf.bytes, b"%%EOF") as usize + 5..pdf.bytes.len() - 1].to_vec();
    pdf.bytes.extend(b"more");

    let found = anomalies(&pdf.bytes);
    let of = |kind| -> Vec<&str> {
        found
            .iter()
            .filter(|(found, _)| *found == kind)
            .map(|(_, text)| text.as_str())
            .collect()
    };
    expected.push((AnomalyKind::TrailingBytes, "more"));
    for (kind, text) in expected {
        assert!(of(kind).contains(&text), "{kind:?} {text} in {found:?}");
    }
    assert_eq!(of(AnomalyKind::Comment), ["% note", "% five"]);
    assert_eq!(of(AnomalyKind::DuplicateKey).len(), 2);
    assert_eq!(of(AnomalyKind::Update), [String::from_utf8_lossy(&update)]);
    let broken = of(AnomalyKind::Broken);
    assert_eq!(broken.len(), 2);
    assert!(broken[0].starts_with("6 0 obj") && broken[1].starts_with("7 0 obj"));
}

#[test]
fn a_marker_in_a_trailer_string_does_not_end_the_revision() {
    let mut pdf = Pdf::with_catalog();
    let section = pdf.len();
    pdf.xref_table(&format!("/Root 1 0 R /Note (startxref {section} %%EOF)"));
    let len = pdf.len();
    let source = SliceSource(pdf.bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let end = doc.revision_end(&doc.revisions()[0]).unwrap();
    assert_eq!(end, Some(len - 1));
    assert_eq!(doc.anomalies().unwrap(), []);
}

#[test]
fn an_object_without_its_last_delimiter_is_broken() {
    for body in [
        "<</A 1>\nendobj",
        "<</A 1>endobj",
        "<</Length 4>stream\nabcd\nendstream\nendobj",
        "<</A [1 2>>",
        "(open",
        "<</A 1>> enobj",
        "<</Length 2>>\nstream\nab",
    ] {
        let mut pdf = Pdf::with_catalog();
        pdf.object(3, "null");
        pdf.xref_table("/Root 1 0 R");
        let at = position(&pdf.bytes, b"null\nendobj\n") as usize;
        let xref = position(&pdf.bytes, b"xref\n") as usize;
        let mut bytes = pdf.bytes[..at].to_vec();
        bytes.extend(body.bytes());
        bytes.push(b'\n');
        let moved = bytes.len();
        bytes.extend(&pdf.bytes[xref..]);
        let footer = position(&bytes, format!("startxref\n{xref}").as_bytes()) as usize;
        bytes.splice(footer.., format!("startxref\n{moved}\n%%EOF\n").bytes());
        let kinds: Vec<_> = anomalies(&bytes)
            .into_iter()
            .map(|(kind, _)| kind)
            .collect();
        assert_eq!(kinds, [AnomalyKind::Broken], "{body}");
    }
}

#[test]
fn a_comment_in_a_cross_reference_stream_that_no_entry_names_is_found() {
    let mut pdf = Pdf::with_catalog();
    let offsets = [&b"1 0 obj"[..], b"2 0 obj"].map(|header| position(&pdf.bytes, header) as u32);
    let rows: Vec<u8> = offsets.iter().flat_map(|at| at.to_be_bytes()).collect();
    pdf.raw_xref_stream(
        3,
        "/Size 4 /W [0 4 0] /Index [1 2] /Root 1 0 R % note\n",
        &rows,
    );
    assert_eq!(
        anomalies(&pdf.bytes),
        [(AnomalyKind::Comment, "% note".to_string())]
    );
}

#[test]
fn the_span_of_an_object_with_another_generation_is_an_error() {
    let mut pdf = Pdf::with_catalog();
    pdf.object(3, "<</Contents <41>>>");
    pdf.xref_table("/Root 1 0 R");
    let at = position(&pdf.bytes, b"3 0 obj") as usize;
    pdf.bytes[at + 2] = b'1';
    let source = SliceSource(pdf.bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    let r = ObjRef::new(3, 0);
    assert!(doc.get_object(r).is_err());
    assert!(doc.value_span(r, b"Contents").is_err());
}

#[test]
fn the_entry_limit_stops_the_list_of_anomalies() {
    let mut pdf = Pdf::with_catalog();
    pdf.object(3, "[%\n%\n%\n%\n%\n%\n%\n]");
    pdf.xref_table("/Root 1 0 R");
    let source = SliceSource(pdf.bytes);
    let limits = CosLimits {
        max_entries: 6,
        ..no_repair()
    };
    let doc = CosDoc::open(&source, limits).unwrap();
    assert!(matches!(
        doc.anomalies(),
        Err(CosError::Limit(Limit::Entries))
    ));
}

#[test]
fn a_stream_without_endobj_is_broken() {
    let fake = b"x\nendstream\nendobj\ny";
    for (length, data) in [("2", &b"ab"[..]), ("4 0 R", fake)] {
        for end in ["\nendstream\nendobj\n", "\nendstream\n"] {
            let mut pdf = Pdf::with_catalog();
            pdf.object(4, &data.len().to_string());
            pdf.stream_with_length(3, "", length, data);
            let whole = pdf.bytes.len() - b"\nendstream\nendobj\n".len();
            pdf.bytes.truncate(whole);
            pdf.bytes.extend(end.bytes());
            pdf.xref_table("/Root 1 0 R");
            let kinds: Vec<_> = anomalies(&pdf.bytes)
                .into_iter()
                .map(|(kind, _)| kind)
                .collect();
            let expected = if end.contains("endobj") {
                vec![]
            } else {
                vec![AnomalyKind::Broken]
            };
            assert_eq!(kinds, expected, "/Length {length} {end:?}");
        }
    }
}

#[test]
fn an_object_whose_header_does_not_match_its_entry_is_broken() {
    for header in ["4 0 obj", "3 1 obj"] {
        let mut pdf = Pdf::with_catalog();
        pdf.object(3, "(three)");
        pdf.xref_table("/Root 1 0 R");
        let at = position(&pdf.bytes, b"3 0 obj") as usize;
        pdf.bytes.splice(at..at + 7, header.bytes());
        let expected = (AnomalyKind::Broken, format!("{header}\n(three)\nendobj"));
        assert_eq!(anomalies(&pdf.bytes), [expected]);
    }
}

#[test]
fn an_entry_that_names_the_file_header_gives_no_object() {
    let at_start = |num: u32| {
        let mut pdf = Pdf::with_catalog();
        pdf.object(3, "(three)");
        let row = format!(
            "{:010} 00000 n",
            position(&pdf.bytes, format!("{num} 0 obj").as_bytes())
        );
        pdf.xref_table("/Root 1 0 R");
        let at = position(&pdf.bytes, row.as_bytes()) as usize;
        pdf.bytes[at..at + 10].fill(b'0');
        pdf.bytes
    };
    assert_eq!(anomalies(&at_start(3)), []);
    let [(AnomalyKind::Comment, _), ..] = anomalies(&at_start(1))[..] else {
        panic!("object 1 comes after the header, so a read from offset 0 finds it");
    };
}

fn hybrid_file(row: [u8; 7], hidden: &str) -> Vec<u8> {
    let mut pdf = Pdf::with_catalog();
    pdf.object(3, "(shown)");
    let mut row = row;
    row[1..5].copy_from_slice(&(pdf.len() as u32).to_be_bytes());
    pdf.bytes
        .extend(format!("3 0 obj\n{hidden}\nendobj\n").bytes());
    let stream = pdf.len();
    pdf.stream(6, "/Type /XRef /Size 7 /W [1 4 2] /Index [3 1]", &row);
    pdf.xref_table(&format!("/Root 1 0 R /XRefStm {stream}"));
    pdf.bytes
}

#[test]
fn an_object_that_the_two_parts_of_a_hybrid_section_define_is_found() {
    let bytes = hybrid_file([1, 0, 0, 0, 0, 0, 0], "(hidden)");
    let source = SliceSource(bytes.as_slice());
    let hidden = position(&bytes, b"3 0 obj\n(hidden)");
    for limits in [no_repair(), repair()] {
        let doc = CosDoc::open(&source, limits).unwrap();
        let end = hidden + b"3 0 obj\n(hidden)\nendobj".len() as u64;
        let expected = Anomaly {
            span: hidden..end,
            kind: AnomalyKind::Shadowed,
        };
        assert_eq!(doc.anomalies().unwrap(), [expected]);
    }
    let with_comment = hybrid_file([1, 0, 0, 0, 0, 0, 0], "(hidden) % note");
    assert!(anomalies(&with_comment).contains(&(AnomalyKind::Comment, "% note".to_string())));

    let mut plain = Pdf::with_catalog();
    plain.object_stream(5, &[(3, "(three)")]);
    plain.hybrid(6, "/Root 1 0 R");
    assert_eq!(anomalies(&plain.bytes), []);
}

#[test]
fn a_dictionary_with_one_closing_bracket_ends_at_that_bracket() {
    let mut pdf = Pdf::with_catalog();
    pdf.object(3, "<</X <</A 1>/Contents <41>>>")
        .object(4, "null");
    pdf.xref_table("/Root 1 0 R");
    let source = SliceSource(pdf.bytes.as_slice());
    let doc = CosDoc::open(&source, repair()).unwrap();
    let span = doc.value_span(ObjRef::new(3, 0), b"Contents").unwrap();
    let span = span.map(|span| &pdf.bytes[span.start as usize..span.end as usize]);
    assert_eq!(span, Some(&b"<41>"[..]));
    assert_eq!(
        anomalies(&pdf.bytes),
        [(AnomalyKind::Broken, ">".to_string())]
    );
}

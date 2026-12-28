use weavon_core::byte_source::SliceSource;
use weavon_cos::{
    CosDoc, CosError, CosLimits, Dict, Limit, Name, ObjRef, Object, ParsePolicy, RawObject,
    parse_object, parse_object_at, parse_raw_object, parse_raw_object_at, write_object,
    write_raw_object,
};

use super::common::{Pdf, no_repair};

fn raw(bytes: &[u8]) -> RawObject {
    parse_raw_object(bytes, &CosLimits::default()).unwrap()
}

fn written(value: &RawObject) -> Vec<u8> {
    let mut out = Vec::new();
    write_raw_object(value, &mut out);
    out
}

#[test]
fn escaped_keys_retain_each_value_in_source_order_including_null() {
    let bytes = b"<</A (first) /B [<</A false /#41 true>>] /#41 01 /A null>>";
    let object = raw(bytes);
    let dict = object.as_dict().unwrap();
    let keys: Vec<_> = dict
        .entries()
        .iter()
        .map(|(key, _)| key.as_bytes())
        .collect();
    assert_eq!(keys, [b"A", b"B", b"A", b"A"]);
    assert!(dict.has_duplicates());
    assert_eq!(dict.get_first(b"A"), Some(&raw(b"(first)")));
    assert_eq!(dict.get_last(b"A"), Some(&RawObject::Null));
    assert_eq!(
        dict.values(b"A").map(written).collect::<Vec<_>>(),
        [b"(first)".as_slice(), b"01", b"null"]
    );
    assert_eq!(dict.get_first(b"C"), None);
    let Some(RawObject::Array(items)) = dict.get_last(b"B") else {
        panic!()
    };
    let inner = items[0].as_dict().unwrap();
    assert_eq!(inner.get_first(b"A"), Some(&RawObject::Bool(false)));
    assert_eq!(inner.get_last(b"A"), Some(&RawObject::Bool(true)));
    assert_eq!(raw(&written(&object)), object);

    let canonical = parse_object(bytes, &CosLimits::default()).unwrap();
    let mut expected = Dict::from_iter([(Name::from("A"), Object::Null)]);
    expected.insert(
        "B",
        parse_object(b"[<</A true>>]", &CosLimits::default()).unwrap(),
    );
    assert_eq!(canonical.as_dict(), Some(&expected));
    assert_eq!(expected.len(), 2);
    assert_eq!(expected.get(b"A"), None);
    let mut out = Vec::new();
    write_object(&canonical, &mut out);
    assert_eq!(out, b"<</A null /B [<</A true>>]>>");
    assert_eq!(expected.insert("A", Object::Int(1)), Some(Object::Null));
    assert_eq!(expected.remove(b"A"), Some(Object::Int(1)));
    assert_eq!(expected.iter().next().unwrap().0.as_bytes(), b"B");
}

#[test]
fn numbers_retain_their_spelling_across_reference_lookahead() {
    let bytes = b"[-0.0 0.5000 +.25 1.000000 12345678901234567890 001 +2 3 0 R 5.]";
    let object = raw(bytes);
    assert_eq!(written(&object), bytes);
    let RawObject::Array(items) = object else {
        panic!()
    };
    assert_eq!(items[4].as_number_text(), Some("12345678901234567890"));
    assert_eq!(items[7], RawObject::Ref(ObjRef::new(3, 0)));
    assert_eq!(items[7].as_number_text(), None);
    let across = format!("[+0007 %{}\n 0003 /End]", "x".repeat(8192));
    assert_eq!(written(&raw(across.as_bytes())), b"[+0007 0003 /End]");
    let wide = "9".repeat(400);
    assert_eq!(written(&raw(wide.as_bytes())), wide.as_bytes());
    assert!(parse_object(wide.as_bytes(), &CosLimits::default()).is_err());
}

#[test]
fn raw_objects_follow_limits_and_stop_at_the_end_of_the_value() {
    let bytes = b"4 0 obj % note\n<</A 1 /A 2>> stream\n";
    let limits = CosLimits::default();
    let (value, end) = parse_raw_object_at(bytes, 7, &limits).unwrap();
    assert_eq!(written(&value), b"<</A 1 /A 2>>");
    assert_eq!(&bytes[end..], b" stream\n");
    let (canonical, after) = parse_object_at(bytes, 7, &limits).unwrap();
    assert_eq!(after, end);
    assert_eq!(canonical.as_dict().unwrap().get_int(b"A"), Some(2));
    assert_eq!(
        parse_object_at(b" 01 2 /Next", 0, &limits).unwrap(),
        (Object::Int(1), 3)
    );
    assert!(parse_raw_object(&bytes[7..], &limits).is_err());
    assert!(parse_raw_object_at(bytes, usize::MAX, &limits).is_err());
    let mut limits = CosLimits {
        max_entries: 2,
        max_depth: 2,
        max_name_len: 1,
        max_string_len: 2,
        ..limits
    };
    for (input, limit) in [
        ("<</A 0 /A [1]>>", Limit::Entries),
        ("[[[]]]", Limit::Depth),
        ("/AB", Limit::NameLen),
        ("(abc)", Limit::StringLen),
    ] {
        assert!(
            matches!(parse_raw_object(input.as_bytes(), &limits), Err(CosError::Limit(found)) if found == limit)
        );
    }
    for input in ["+", "1.2.3", "1 2", "<</A 1>", "<</A>>", &"9".repeat(401)] {
        assert!(matches!(
            parse_raw_object(input.as_bytes(), &limits),
            Err(CosError::Malformed { .. })
        ));
    }
    limits.policy = ParsePolicy::Repair;
    for bad in ["+inf", "1.2.3", "-NaN", &"9".repeat(401)] {
        assert!(parse_raw_object(bad.as_bytes(), &limits).is_err());
    }
    assert_eq!(
        written(&parse_raw_object(b"-1.000e+02", &limits).unwrap()),
        b"-1.000e+02"
    );
    assert_eq!(
        parse_raw_object(b"<</A -.5> rest", &limits).unwrap(),
        raw(b"<</A -.5>>")
    );
}

#[test]
fn raw_reads_count_all_entries_and_check_depth_before_descending() {
    let limits = CosLimits::default();
    for prefix in ["[", "<</K "] {
        let input = prefix.repeat(limits.max_depth + 1);
        assert!(matches!(
            parse_raw_object(input.as_bytes(), &limits),
            Err(CosError::Limit(Limit::Depth))
        ));
    }
    let entries = (0..48).map(|i| format!("/K {i} ")).collect::<String>();
    let input = format!("<<{entries}>>");
    let object = raw(input.as_bytes());
    let dict = object.as_dict().unwrap();
    assert_eq!(dict.entries().len(), 48);
    assert!(dict.has_duplicates());
    assert!(
        dict.values(b"K")
            .zip(0..48)
            .all(|(value, n)| value.as_number_text().unwrap() == n.to_string())
    );
    let limits = CosLimits {
        max_entries: 47,
        ..limits
    };
    assert!(matches!(
        parse_raw_object(input.as_bytes(), &limits),
        Err(CosError::Limit(Limit::Entries))
    ));
}

#[test]
fn raw_document_reads_include_streams_compressed_objects_and_each_trailer() {
    let mut pdf = Pdf::with_catalog();
    pdf.object(3, "<</K 01 /K 02>>")
        .stream(4, "/K +.25 /K 0.5000", b"x");
    pdf.xref_table("/Root 1 0 R /K 03 /K 04");
    pdf.object_stream(5, &[(6, "<</K 05 /K 06>>")]);
    pdf.xref_stream(7, "/Root 1 0 R /K 07 /K 08", false);
    let source = SliceSource(pdf.bytes);
    let doc = CosDoc::open(&source, no_repair()).unwrap();
    for (number, first, last) in [(3, "01", "02"), (4, "+.25", "0.5000"), (6, "05", "06")] {
        let value = doc.get_raw_object(ObjRef::new(number, 0)).unwrap();
        let dict = value.as_dict().unwrap();
        assert_eq!(dict.get_first(b"K").unwrap().as_number_text(), Some(first));
        assert_eq!(dict.get_last(b"K").unwrap().as_number_text(), Some(last));
    }
    for (revision, first, last) in [
        (&doc.revisions()[0], "07", "08"),
        (&doc.revisions()[1], "03", "04"),
    ] {
        let dict = doc.raw_trailer(revision).unwrap().unwrap();
        assert_eq!(dict.get_first(b"K").unwrap().as_number_text(), Some(first));
        assert_eq!(dict.get_last(b"K").unwrap().as_number_text(), Some(last));
    }
    assert_eq!(
        doc.get_raw_object(ObjRef::new(3, 1)).unwrap(),
        RawObject::Null
    );
    assert_eq!(
        doc.get_raw_object(ObjRef::new(6, 1)).unwrap(),
        RawObject::Null
    );
    assert_eq!(doc.trailer().get_int(b"K"), Some(8));
    assert!(
        !doc.get_raw_object(ObjRef::new(1, 0))
            .unwrap()
            .as_dict()
            .unwrap()
            .has_duplicates()
    );
}

use weavon_cos::read::{ImportFault, import_value_at, into_raw_entries};
use weavon_cos::{CosLimits, ObjRef, ParsePolicy, RawObject, parse_raw_object_at};

fn read(bytes: &[u8]) -> (RawObject, usize) {
    import_value_at(bytes, 0, 64).unwrap()
}

#[test]
fn import_preserves_each_numeric_word_and_rewinds_failed_references() {
    for (input, expected) in [
        ("+001.00 0 R", "+001.00"),
        ("-0 0 R", "-0"),
        ("1e+3", "1e+3"),
        ("-.2E-7", "-.2E-7"),
        ("+inf", "+inf"),
        ("-Infinity", "-Infinity"),
        ("+NaN", "+NaN"),
        ("4294967296 0 R", "4294967296"),
        ("7 -1 R", "7"),
        ("7 1.0 R", "7"),
        ("7 0 Remainder", "7"),
        ("7 0 (", "7"),
        ("7 %comment\n 0 /R", "7"),
        ("7 9223372036854775808 R", "7"),
    ] {
        let (value, end) = read(input.as_bytes());
        assert_eq!(value.as_number_text(), Some(expected), "{input}");
        assert_eq!(end, expected.len(), "{input}");
    }
    let long = "9".repeat(401);
    let (value, end) = read(long.as_bytes());
    assert_eq!(value.as_number_text(), Some(long.as_str()));
    assert_eq!(end, long.len());
    for input in ["7 0 R", "7 0R", "7 65536 R", "+007 % c\n 8 R", "7 -0 R"] {
        let (value, end) = read(input.as_bytes());
        assert_eq!(value, RawObject::Ref(ObjRef::new(7, 0)), "{input}");
        assert_eq!(end, input.len());
    }
}

#[test]
fn import_keeps_order_duplicates_null_and_non_unicode_names() {
    let bytes = b"xx %c\n<< /A#42 null /AB 2 /#FF 3 >> stream";
    let (RawObject::Dict(dict), end) = import_value_at(bytes, 2, 64).unwrap() else {
        panic!("expected a dictionary");
    };
    assert_eq!(&bytes[end..], b" stream");
    assert_eq!(dict.get_first(b"AB"), Some(&RawObject::Null));
    let entries = into_raw_entries(dict);
    assert_eq!(entries.len(), 3);
    assert_eq!(entries[0].0.as_bytes(), b"AB");
    assert_eq!(entries[1].0.as_bytes(), b"AB");
    assert_eq!(entries[1].1.as_number_text(), Some("2"));
    assert_eq!(entries[2].0.as_bytes(), b"\xff");
    assert_eq!(entries[2].1.as_number_text(), Some("3"));

    let (RawObject::Dict(dict), _) = read(b"<< /#z\xfe /#2341 /X (a\r\nb\rc) >") else {
        panic!("expected a dictionary");
    };
    let Some(RawObject::Name(name)) = dict.get_first(b"#z\xfe") else {
        panic!("expected a name");
    };
    assert_eq!(name.as_bytes(), b"#41");
    let Some(RawObject::String(s)) = dict.get_first(b"X") else {
        panic!("expected a string");
    };
    assert_eq!(s.bytes, b"a\nb\nc");
}

#[test]
fn import_distinguishes_incomplete_tokens_keys_and_values() {
    use ImportFault::*;
    let cases: &[(&[u8], ImportFault)] = &[
        (b"", EndObject),
        (b"<< /A", EndObject),
        (b"<< /A (", EndString),
        (b"[ <42", EndString),
        (b"[ 7", EndArray),
        (b"<<", Key),
        (b"<< 42", Key),
        (b"<< /A 1 ", Key),
        (b"<< /A >>", Unexpected(6)),
        (b"%x\n ", EndObject),
        (b"[ true /X xyz ]", Unexpected(10)),
        (b"  7\xff", BadNumber(None)),
        (b"[ %x\n 7x ]", BadNumber(Some(6))),
    ];
    for (input, error) in cases {
        assert_eq!(
            import_value_at(input, 0, 64).unwrap_err(),
            *error,
            "{input:?}"
        );
    }
    assert_eq!(import_value_at(b"xx  1F", 2, 64), Err(BadNumber(Some(4))));
    assert_eq!(import_value_at(b"xx", usize::MAX, 64), Err(EndObject));
}

#[test]
fn import_counts_value_depth_including_scalars() {
    for (open, close) in [("[", "]"), ("<< /A ", ">>")] {
        for leaf in ["true", "[]", "<<>>"] {
            for depth in [64, 65] {
                let bytes = format!("{}{leaf}{}", open.repeat(depth), close.repeat(depth));
                let parsed = import_value_at(bytes.as_bytes(), 0, 64);
                if depth == 64 {
                    assert_eq!(parsed.unwrap().1, bytes.len());
                } else {
                    assert_eq!(parsed, Err(ImportFault::Depth));
                }
            }
        }
    }
    assert!(import_value_at(b"[]", 0, 0).is_ok());
    assert_eq!(import_value_at(b"[null]", 0, 0), Err(ImportFault::Depth));
    assert_eq!(import_value_at(b"[(", 0, 0), Err(ImportFault::EndString));
}

#[test]
fn document_readers_keep_their_own_generation_and_number_rules() {
    for policy in [ParsePolicy::Strict, ParsePolicy::Repair] {
        let limits = CosLimits {
            policy,
            ..CosLimits::default()
        };
        let (value, _) = parse_raw_object_at(b"7 12 R", 0, &limits).unwrap();
        assert_eq!(value, RawObject::Ref(ObjRef::new(7, 12)));
        assert!(parse_raw_object_at(b"+inf", 0, &limits).is_err());
        assert!(parse_raw_object_at(&[b'9'; 401], 0, &limits).is_err());
    }
}

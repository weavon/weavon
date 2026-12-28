use weavon_cos::{
    CosError, CosLimits, Dict, Lexer, Limit, Name, ObjRef, Object, OpenString, ParsePolicy,
    PdfString, StringForm, Token, object_header, parse_object, write_object,
};

fn parse(text: &[u8]) -> Object {
    parse_object(text, &CosLimits::default()).unwrap()
}

fn parse_with(text: &[u8], limits: &CosLimits) -> Result<Object, CosError> {
    parse_object(text, limits)
}

fn written(object: &Object) -> Vec<u8> {
    let mut out = Vec::new();
    write_object(object, &mut out);
    out
}

fn string_bytes(object: &Object) -> &[u8] {
    &object.as_string().unwrap().bytes
}

#[test]
fn a_literal_string_keeps_balanced_parentheses_and_decodes_escapes() {
    assert_eq!(string_bytes(&parse(br"(a(b)c\)\(\\)")), br"a(b)c)(\");
    assert_eq!(
        string_bytes(&parse(br"(\053\53\0053\377\400)")),
        b"++\x053\xff\x00"
    );
    assert_eq!(string_bytes(&parse(br"(\n\r\t\b\f\q)")), b"\n\r\t\x08\x0cq");
    assert_eq!(
        string_bytes(&parse(b"(ab\\\r\ncd\\\nef\\\rgh)")),
        b"abcdefgh"
    );
    assert_eq!(string_bytes(&parse(b"(a\r\nb\rc\nd)")), b"a\nb\nc\nd");
    let mut lexer = Lexer::new(b"(a\r\nb\rc)", 0, ParsePolicy::Strict);
    lexer.keep_line_ends = true;
    let kept = lexer.next_token().unwrap();
    assert_eq!(kept, Some(Token::String(PdfString::literal(b"a\r\nb\rc"))));
    assert_eq!(parse(b"(x)").as_string().unwrap().form, StringForm::Literal);
}

#[test]
fn a_hex_string_skips_white_space_and_pads_an_odd_digit() {
    let string = parse(b"<48 65\n6c6C 6f7>");
    assert_eq!(string, Object::String(PdfString::hex(b"Hellop".to_vec())));
    assert_eq!(parse(b"<>"), Object::String(PdfString::hex(Vec::new())));
}

#[test]
fn a_name_decodes_hex_escapes_and_keeps_a_lone_number_sign() {
    let names = parse(b"[/A#20B /#41 /a#zz / /x#2F]");
    let expected: Vec<Object> = ["A B", "A", "a#zz", "", "x/"]
        .iter()
        .map(|text| Object::Name(Name::from(*text)))
        .collect();
    assert_eq!(names, Object::Array(expected));
}

#[test]
fn comments_and_each_form_of_end_of_line_separate_tokens() {
    let items = parse(b"[1%comment\r2\n3\r\n%x\n4\x0c5\t6\x007]");
    assert_eq!(items, Object::Array((1..=7).map(Object::Int).collect()));
}

#[test]
fn token_ranges_skip_comments_and_keep_the_original_name() {
    let data = b"xx % a\r\n/#41#20B % b\n+.25(hi)";
    let mut lexer = Lexer::new(data, 2, ParsePolicy::Strict);
    let (span, name) = lexer.next_spanned().unwrap().unwrap();
    assert_eq!(span, 8..16);
    assert_eq!(name, Token::Name(Name::from("A B")));
    assert_eq!(&data[span.clone()], b"/#41#20B");
    let (number, value) = lexer.next_spanned().unwrap().unwrap();
    assert_eq!(&data[number], b"+.25");
    assert_eq!(value, Token::Real(0.25));
    assert_eq!(
        lexer.next_token().unwrap(),
        Some(Token::String(PdfString::literal(b"hi")))
    );
    assert_eq!(lexer.next_spanned().unwrap(), None);
    lexer.pos = span.start;
    assert_eq!(lexer.next_raw(), Some((span, &b"/#41#20B"[..])));
}

#[test]
fn a_raw_scan_keeps_words_strings_and_delimiters_intact() {
    let data = b"% skip\n<</#41[12x -1.2.3 / (a\\)(b)%c)<4 1>]>> } > (open\\";
    let mut lexer = Lexer::new(data, 0, ParsePolicy::Repair);
    let expected: &[&[u8]] = &[
        b"<<",
        b"/#41",
        b"[",
        b"12x",
        b"-1.2.3",
        b"/",
        b"(a\\)(b)%c)",
        b"<4 1>",
        b"]",
        b">>",
        b"}",
        b">",
        b"(open\\",
    ];
    for &want in expected {
        let (span, bytes) = lexer.next_raw().unwrap();
        assert_eq!(bytes, want);
        assert_eq!(span.end, lexer.pos);
        assert_eq!(&data[span], want);
    }
    assert_eq!(lexer.next_raw(), None);
    let mut lexer = Lexer::new(b" <41", 0, ParsePolicy::Strict);
    assert_eq!(lexer.next_raw(), Some((1..4, &b"<41"[..])));
    lexer.pos = usize::MAX;
    assert_eq!(lexer.next_raw(), None);
    assert_eq!(lexer.next_spanned().unwrap(), None);
}

#[test]
fn numbers_read_as_integers_or_reals() {
    let numbers = parse(b"[+17 -98 0 34.5 -3.62 +123.6 4. -.002 0.0 99999999999999999999]");
    let expected = vec![
        Object::Int(17),
        Object::Int(-98),
        Object::Int(0),
        Object::Real(34.5),
        Object::Real(-3.62),
        Object::Real(123.6),
        Object::Real(4.0),
        Object::Real(-0.002),
        Object::Real(0.0),
        Object::Real(1e20),
    ];
    assert_eq!(numbers, Object::Array(expected));
}

#[test]
fn two_integers_and_r_are_a_reference_and_other_integers_stay() {
    let items = parse(b"[1 0 R 2 3 4 0 R 5 70000 0 R]");
    let expected = vec![
        Object::Ref(ObjRef::new(1, 0)),
        Object::Int(2),
        Object::Int(3),
        Object::Ref(ObjRef::new(4, 0)),
        Object::Int(5),
        Object::Ref(ObjRef::new(70000, 0)),
    ];
    assert_eq!(items, Object::Array(expected));
}

#[test]
fn a_repeated_dictionary_key_keeps_its_place_and_takes_the_last_value() {
    let dict = parse(b"<</A 1 /B 2 /A 3 /C null>>");
    let dict = dict.as_dict().unwrap();
    let keys: Vec<&[u8]> = dict.iter().map(|(key, _)| key.as_bytes()).collect();
    assert_eq!(keys, [&b"A"[..], b"B", b"C"]);
    assert_eq!(dict.get_int(b"A"), Some(3));
    assert_eq!(dict.get(b"C"), None);
}

#[test]
fn a_large_dictionary_with_a_repeated_key_keeps_one_entry() {
    let text: String = (0..40)
        .map(|index| format!("/K{} {index} ", index % 30))
        .collect();
    let dict = parse(format!("<<{text}>>").as_bytes());
    let dict = dict.as_dict().unwrap();
    assert_eq!(dict.len(), 30);
    assert_eq!(dict.get_int(b"K5"), Some(35));
    assert_eq!(
        dict.iter().next().map(|(key, _)| key.as_bytes()),
        Some(&b"K0"[..])
    );
}

#[test]
fn malformed_input_is_a_malformed_error() {
    let inputs: [&[u8]; 12] = [
        b"[1 2", b"<</A>>", b"<</A 1", b"(abc", b"<4G>", b")", b"{", b"1 2", b"--5", b"1.2.3",
        b"<<1 2>>", b"",
    ];
    for input in inputs {
        let error = parse_with(input, &CosLimits::default()).unwrap_err();
        assert!(
            matches!(error, CosError::Malformed { .. }),
            "{input:?} gave {error:?}"
        );
    }
}

#[test]
fn a_deep_nesting_bomb_stops_at_the_depth_limit() {
    let arrays = "[".repeat(100_000);
    assert!(matches!(
        parse_with(arrays.as_bytes(), &CosLimits::default()),
        Err(CosError::Limit(Limit::Depth))
    ));
    let dicts = "<</A ".repeat(100_000);
    assert!(matches!(
        parse_with(dicts.as_bytes(), &CosLimits::default()),
        Err(CosError::Limit(Limit::Depth))
    ));
    let limits = CosLimits {
        max_depth: 2,
        ..CosLimits::default()
    };
    assert!(parse_with(b"[[1]]", &limits).is_ok());
    assert!(matches!(
        parse_with(b"[[[1]]]", &limits),
        Err(CosError::Limit(Limit::Depth))
    ));
}

#[test]
fn the_limits_stop_large_containers_strings_and_names() {
    let limits = CosLimits {
        max_entries: 3,
        max_string_len: 4,
        max_name_len: 2,
        ..CosLimits::default()
    };
    assert!(parse_with(b"[1 [2] ]", &limits).is_ok());
    assert!(matches!(
        parse_with(b"[1 [2 3]]", &limits),
        Err(CosError::Limit(Limit::Entries))
    ));
    assert!(parse_with(b"(abcd)", &limits).is_ok());
    assert!(matches!(
        parse_with(b"(abcde)", &limits),
        Err(CosError::Limit(Limit::StringLen))
    ));
    assert!(matches!(
        parse_with(b"<0102030405>", &limits),
        Err(CosError::Limit(Limit::StringLen))
    ));
    assert!(matches!(
        parse_with(b"/abc", &limits),
        Err(CosError::Limit(Limit::NameLen))
    ));
}

#[test]
fn write_object_writes_one_canonical_form() {
    let mut dict = Dict::new();
    dict.insert("Type", Object::Name(Name::from("Page")));
    dict.insert(
        "Kids",
        Object::Array(vec![
            Object::Ref(ObjRef::new(4, 0)),
            Object::Null,
            Object::Bool(true),
        ]),
    );
    dict.insert(
        "T",
        Object::String(PdfString::literal(b"a(b)\\\n\x01\xe9".to_vec())),
    );
    dict.insert("H", Object::String(PdfString::hex(vec![0xab, 0x01])));
    dict.insert("N", Object::Name(Name::from("A B#/")));
    dict.insert(
        "R",
        Object::Array(vec![
            Object::Real(2.0),
            Object::Real(-0.5),
            Object::Real(f64::NAN),
        ]),
    );
    assert_eq!(
        written(&Object::Dict(dict)),
        b"<</Type /Page /Kids [4 0 R null true] /T (a\\(b\\)\\\\\\n\\001\xe9) /H <AB01> /N /A#20B#23#2F /R [2.0 -0.5 0.0]>>"
    );
}

#[test]
fn a_written_object_reads_back_equal() {
    let every_byte: Vec<u8> = (0..=255).collect();
    let mut inner = Dict::new();
    inner.insert(
        Name::new(every_byte.clone()),
        Object::String(PdfString::literal(every_byte.clone())),
    );
    inner.insert("Hex", Object::String(PdfString::hex(every_byte)));
    let object = Object::Array(vec![
        Object::Null,
        Object::Bool(false),
        Object::Int(i64::MIN),
        Object::Int(i64::MAX),
        Object::Real(0.1),
        Object::Real(-1e-7),
        Object::Real(123_456_789.125),
        Object::Real(1e300),
        Object::Real(f64::MAX),
        Object::Real(-f64::MAX),
        Object::Real(f64::MIN_POSITIVE),
        Object::Real(-5e-324),
        Object::Ref(ObjRef::new(u32::MAX, u16::MAX)),
        Object::Dict(inner),
        Object::Array(vec![Object::Array(Vec::new()), Object::Dict(Dict::new())]),
    ]);
    let bytes = written(&object);
    let read = parse(&bytes);
    assert_eq!(read, object);
    assert_eq!(written(&read), bytes);
}

fn tokens(text: &[u8], policy: ParsePolicy) -> Vec<Result<Token<'_>, ()>> {
    let mut lexer = Lexer::new(text, 0, policy);
    let mut out = Vec::new();
    loop {
        match lexer.next_token() {
            Ok(Some(token)) => out.push(Ok(token)),
            Ok(None) => return out,
            Err(_) => {
                out.push(Err(()));
                return out;
            }
        }
    }
}

#[test]
fn only_the_repair_policy_reads_damaged_tokens() {
    let word = |text| Token::Keyword(text);
    let damaged: [(&[u8], Vec<Token>); 8] = [
        (b"1.2.3", vec![Token::Real(1.2), Token::Real(0.3)]),
        (b"4-5", vec![Token::Int(4), Token::Int(-5)]),
        (b"7e", vec![Token::Int(7), word(b"e")]),
        (b"-", vec![Token::Int(0)]),
        (b".", vec![Token::Real(0.0)]),
        (b"<4x1>", vec![Token::String(PdfString::hex(*b"A"))]),
        (b")", vec![word(b")")]),
        (b"{ >", vec![word(b"{"), word(b">")]),
    ];
    for (text, expected) in damaged {
        let shown = text.escape_ascii();
        let repaired: Vec<_> = expected.into_iter().map(Ok).collect();
        assert_eq!(tokens(text, ParsePolicy::Repair), repaired, "{shown}");
        assert_eq!(tokens(text, ParsePolicy::Strict), [Err(())], "{shown}");
    }
    for policy in [ParsePolicy::Strict, ParsePolicy::Repair] {
        for text in [&b"(a"[..], b"(a\\", b"<41"] {
            assert_eq!(tokens(text, policy), [Err(())], "{}", text.escape_ascii());
        }
        assert_eq!(
            tokens(b"/A#42 (a\\)\\101) <4 1> +5 -.5 R % x\n[]<<>>", policy),
            [
                Token::Name(Name::from("AB")),
                Token::String(PdfString::literal(*b"a)A")),
                Token::String(PdfString::hex(*b"A")),
                Token::Int(5),
                Token::Real(-0.5),
                word(b"R"),
                Token::ArrayOpen,
                Token::ArrayClose,
                Token::DictOpen,
                Token::DictClose,
            ]
            .map(Ok)
        );
    }
}

#[test]
fn a_token_reads_the_same_at_each_place_of_the_read_window() {
    let long = "x".repeat(20_000);
    let text = format!("<</Name#41 -12.5/B(a\\(b\\)\\101)/C<4142 43>/D true/E 12 0 R/F({long})>>");
    let expected = parse_object(text.as_bytes(), &CosLimits::default()).unwrap();
    assert_eq!(expected.as_dict().unwrap().len(), 6);
    for pad in 4_096 - text.len().min(120)..=4_096 {
        let shifted = [" ".repeat(pad).as_bytes(), text.as_bytes()].concat();
        let found = parse_object(&shifted, &CosLimits::default()).unwrap();
        assert_eq!(found, expected, "{pad}");
    }
}

#[test]
fn a_single_closing_bracket_ends_only_its_own_dictionary() {
    let repair = CosLimits {
        policy: ParsePolicy::Repair,
        ..CosLimits::default()
    };
    for (text, expected) in [
        (&b"<</X <</A 1>/B 2>>>>"[..], "<</X <</A 1>> /B 2>>"),
        (b"<</X <</A 1>/B 2>>", "<</X <</A 1>> /B 2>>"),
        (b"[<</A 1>(b)]", "[<</A 1>> (b)]"),
        (b"[<</A 1>]", "[<</A 1>>]"),
    ] {
        let object = parse_with(text, &repair).unwrap();
        let shown = text.escape_ascii();
        assert_eq!(
            String::from_utf8(written(&object)).unwrap(),
            expected,
            "{shown}"
        );
    }
}

#[test]
fn a_number_past_the_range_of_a_real_is_never_infinite() {
    let digits = "9".repeat(400);
    for text in [digits.clone(), format!("-{digits}"), format!("{digits}.5")] {
        assert_eq!(
            tokens(text.as_bytes(), ParsePolicy::Repair),
            [Ok(Token::Real(0.0))]
        );
        assert_eq!(tokens(text.as_bytes(), ParsePolicy::Strict), [Err(())]);
    }
}

#[test]
fn the_caller_chooses_what_a_string_without_an_end_gives() {
    let read = |text: &'static [u8], open_string| {
        let mut lexer = Lexer::new(text, 0, ParsePolicy::Repair);
        lexer.open_string = open_string;
        std::iter::from_fn(|| lexer.next_token().transpose()).collect::<Result<Vec<_>, _>>()
    };
    let literal = |text: &str| Token::String(PdfString::literal(text));
    let word = |text: &'static str| Token::Keyword(text.as_bytes());
    for text in [&b"(a (b) c"[..], b"(a\\", b"<41 4"] {
        assert!(read(text, OpenString::Refuse).is_err(), "{text:?}");
    }
    let to_end = |text| read(text, OpenString::ToEnd).unwrap();
    assert_eq!(to_end(b"(a (b) c"), [literal("a (b) c")]);
    assert_eq!(to_end(b"(a\\"), [literal("a")]);
    assert_eq!(to_end(b"<41 4"), [Token::String(PdfString::hex("A@"))]);
    assert_eq!(
        read(b"(a (b (c", OpenString::GoOn(2)).unwrap(),
        [
            literal(""),
            word("a"),
            literal(""),
            word("b"),
            word("("),
            word("c"),
        ]
    );
    assert_eq!(
        read(b"(a) (b", OpenString::GoOn(1)).unwrap(),
        [literal("a"), literal(""), word("b")],
        "a string with an end does not count"
    );
}

#[test]
fn comments_and_words_read_on_their_own() {
    let mut lexer = Lexer::new(b" %one\r\n%\n% two\n12x/N", 0, ParsePolicy::Strict);
    assert_eq!(lexer.next_comment(), Some(&b"one"[..]));
    assert_eq!(lexer.next_comment(), Some(&b""[..]));
    assert_eq!(lexer.next_comment(), Some(&b" two"[..]));
    assert_eq!(lexer.next_comment(), None);
    assert_eq!(lexer.word(), b"12x");
    assert_eq!(lexer.word(), b"");
    assert_eq!(
        lexer.next_token().unwrap(),
        Some(Token::Name(Name::from("N")))
    );
}

#[test]
fn an_object_header_gives_the_places_of_its_two_numbers() {
    let white = |bytes: &[u8], end: usize| {
        let space = bytes[..end].iter().rev().take_while(|&&b| b == b' ');
        end - space.count()
    };
    let header = |text: &[u8]| {
        let at = text.windows(3).position(|word| word == b"obj").unwrap();
        object_header(text, at, white)
    };
    assert_eq!(header(b"x12 0  obj"), Some((1..3, 4..5)));
    assert_eq!(header(b"12 0obj"), Some((0..2, 3..4)));
    for text in [&b"obj"[..], b"0 obj", b"120 obj", b"x 0 obj", b"1 x obj"] {
        assert_eq!(header(text), None, "{text:?}");
    }
    assert_eq!(object_header(b"1 0 obj", 99, |_, end| end), None);
    assert_eq!(object_header(b"x12 0 ", 99, white), Some((1..3, 4..5)));
    assert_eq!(object_header(b"1 0", 3, |_, _| 99), None);
}

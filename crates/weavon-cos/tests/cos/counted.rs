use weavon_cos::read::{CmapEvent, Counted, ReadFault, into_entries, stream_start, visit_cmap};
use weavon_cos::{Name, Object, Token};

#[test]
fn rewinding_keeps_the_charge_and_a_higher_limit_allows_more_tokens() {
    let mut input = Counted::new(b"1 0 Q", 0, 1, 3);
    assert_eq!(input.object().unwrap(), Object::Int(1));
    assert_eq!((input.pos(), input.tokens()), (1, 3));
    assert!(matches!(input.next_token(), Err(ReadFault::Tokens)));
    input.set_token_limit(6);
    assert_eq!(input.next_token().unwrap(), Some(Token::Int(0)));
    assert_eq!(input.next_token().unwrap(), Some(Token::Keyword(b"Q")));
    assert_eq!(input.next_token().unwrap(), None);
    assert_eq!(input.tokens(), 5);
}

#[test]
fn counted_entries_keep_explicit_null_and_the_last_lossy_key() {
    let data = b"<< 9 /#FF 1 /B true /#FE 2 /#FF null /dangling >>";
    let mut input = Counted::new(data, 0, 1, 16);
    let Object::Dict(dict) = input.object().unwrap() else {
        panic!()
    };
    assert_eq!(
        into_entries(dict),
        [
            (Name::from("\u{fffd}"), Object::Null),
            (Name::from("B"), Object::Bool(true)),
        ]
    );
}

#[test]
fn counted_faults_distinguish_an_incomplete_container_from_a_bad_token() {
    fn parse(bytes: &[u8]) -> Result<Object, ReadFault<'_>> {
        Counted::new(bytes, 0, 1, 10).object()
    }
    assert!(matches!(parse(b"["), Err(ReadFault::EndArray)));
    assert!(matches!(parse(b"<< /A"), Err(ReadFault::EndDict)));
    assert!(matches!(parse(b"]"), Err(ReadFault::Closing)));
    assert!(matches!(
        parse(b"(abc"),
        Err(ReadFault::Lex(weavon_cos::StringForm::Literal))
    ));
    assert!(matches!(
        parse(b"<aa"),
        Err(ReadFault::Lex(weavon_cos::StringForm::Hex))
    ));
    assert!(matches!(parse(&[b'x'; 40]), Err(ReadFault::Keyword(word)) if word == [b'x'; 32]));
}

#[test]
fn a_visitor_can_stop_before_the_next_code_or_return_a_deadline_error() {
    let data = b"beginbfrange <00000000> <FFFFFFFF> <0041> endbfrange";
    let mut seen = Vec::new();
    let complete = visit_cmap(data, &mut |event| {
        seen.push(event);
        Ok::<_, ()>(seen.len() < 3)
    })
    .unwrap();
    assert!(!complete);
    assert_eq!(
        seen,
        [
            CmapEvent::Step,
            CmapEvent::Text(0, "A".into()),
            CmapEvent::Step
        ]
    );
    let data = "0 ".repeat(4096);
    assert_eq!(
        visit_cmap(data.as_bytes(), &mut |event| {
            assert_eq!(event, CmapEvent::CheckDeadline);
            Err("deadline")
        }),
        Err("deadline")
    );
}

#[test]
fn oversized_sections_report_truncation_and_leave_the_next_section_readable() {
    use weavon_cos::read::MAX_CMAP_ENTRIES;
    let items = "<41>".repeat(3 * MAX_CMAP_ENTRIES);
    let data = format!("beginbfchar [{items}] endbfchar beginbfchar <01> <0041> endbfchar");
    let mut seen = Vec::new();
    assert!(
        visit_cmap(data.as_bytes(), &mut |event| {
            if event != CmapEvent::CheckDeadline {
                seen.push(event);
            }
            Ok::<_, ()>(true)
        })
        .unwrap()
    );
    assert_eq!(
        seen,
        [
            CmapEvent::Truncated,
            CmapEvent::Step,
            CmapEvent::Text(1, "A".into())
        ]
    );
}

#[test]
fn the_walker_bounds_range_expansion_even_when_the_visitor_accepts_every_code() {
    let mut steps = 0;
    let data = b"beginbfrange <00000000> <FFFFFFFF> <> endbfrange";
    assert!(
        !visit_cmap(data, &mut |event| {
            steps += usize::from(event == CmapEvent::Step);
            Ok::<_, ()>(true)
        })
        .unwrap()
    );
    assert_eq!(steps, weavon_cos::read::MAX_CMAP_ENTRIES);
}

#[test]
fn inline_data_ends_at_the_first_delimited_ei_without_spending_a_token() {
    let mut input = Counted::new(b"EI abcEI EIabc EI/F", 0, 1, 1);
    input.skip_inline_image_data();
    assert_eq!(input.tokens(), 0);
    assert_eq!(
        input.next_token().unwrap(),
        Some(Token::Name(Name::from("F")))
    );
    for data in [b" EI".as_slice(), b" () EIabc", b""] {
        let mut input = Counted::new(data, 0, 1, 1);
        input.skip_inline_image_data();
        assert_eq!(input.pos(), data.len());
    }
}

#[test]
fn a_header_spends_three_tokens_even_if_its_first_field_is_invalid() {
    let mut input = Counted::new(b"bad 0 obj 12 -1 obj 8 5 obj", 0, 1, 9);
    assert!(matches!(input.header(None), Err(ReadFault::Header)));
    assert_eq!(input.tokens(), 3);
    assert_eq!(input.header(Some(12)).unwrap(), 0);
    assert!(matches!(input.header(Some(9)), Err(ReadFault::Number)));
    assert!(input.at_token_limit());
}

#[test]
fn a_stream_prefix_needs_space_for_both_line_end_bytes_in_the_window() {
    for (bytes, start) in [
        (&b" stream\r\nx"[..], Some(9)),
        (b" stream\nx", Some(8)),
        (b" stream\rx", Some(8)),
        (b" streamx", Some(7)),
        (b" strea", None),
        (b" %\nstream", None),
    ] {
        assert_eq!(stream_start(bytes, 0), (start, 9));
    }
}

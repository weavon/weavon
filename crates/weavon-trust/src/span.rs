use std::ops::Range;

use weavon_cos::{Lexer, OpenString, ParsePolicy, Token};

pub(crate) fn name_bytes(text: &[u8]) -> Vec<u8> {
    match Lexer::new(text, 0, ParsePolicy::Repair).next_token() {
        Ok(Some(Token::Name(name))) => name.into_bytes(),
        _ => Vec::new(),
    }
}

pub(crate) fn string_bytes(text: &[u8]) -> Vec<u8> {
    let text = match text {
        [b'(', .., b')'] => &text[..text.len() - 1],
        _ => text,
    };
    let mut lexer = Lexer::new(text, 0, ParsePolicy::Repair);
    lexer.open_string = OpenString::ToEnd;
    lexer.keep_line_ends = true;
    match lexer.next_token() {
        Ok(Some(Token::String(string))) => string.bytes,
        _ => Vec::new(),
    }
}

pub(crate) fn is_word(token: &[u8]) -> bool {
    !matches!(token, [b'/' | b'(' | b'<', ..] | b"[" | b"]" | b">>")
}

pub(crate) fn only_value(bytes: &[u8], offset: usize, key: &[u8]) -> Option<Range<usize>> {
    let mut lexer = Lexer::new(bytes, offset, ParsePolicy::Repair);
    lexer.next_raw()?;
    lexer.next_raw()?;
    if lexer.next_raw()?.1 != b"obj" {
        return None;
    }
    only_entry(&mut lexer, key)
}

pub(crate) fn only_entry(lexer: &mut Lexer<'_>, key: &[u8]) -> Option<Range<usize>> {
    if lexer.next_raw()?.1 != b"<<" {
        return None;
    }
    let mut found = None;
    loop {
        let is_key = match lexer.next_raw()?.1 {
            b">>" => return found,
            name @ [b'/', ..] => name_bytes(name) == key,
            _ => return None,
        };
        let value = value(lexer)?;
        if is_key && found.replace(value).is_some() {
            return None;
        }
    }
}

fn value(lexer: &mut Lexer<'_>) -> Option<Range<usize>> {
    let (first, token) = lexer.next_raw()?;
    match token {
        b"<<" | b"[" => {
            let mut depth = 1;
            while depth > 0 {
                match lexer.next_raw()?.1 {
                    b"<<" | b"[" => depth += 1,
                    b">>" | b"]" => depth -= 1,
                    _ => {}
                }
            }
        }
        word if is_word(word) => {
            let after_number = lexer.pos;
            if !lexer.next_raw().is_some_and(|(_, word)| is_word(word))
                || !matches!(lexer.next_raw(), Some((_, b"R")))
            {
                lexer.pos = after_number;
            }
        }
        _ => {}
    }
    Some(first.start..lexer.pos)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find<'a>(text: &'a str, key: &str) -> Option<&'a str> {
        only_value(text.as_bytes(), 0, key.as_bytes()).map(|place| &text[place])
    }

    #[test]
    fn the_only_value_of_a_key_has_a_place() {
        let text = "4 0 obj % note\n<</A[1 2 R<<//B 1>>]/B 7 0 R/C(\\)(x))/D 5/#45 <0 1>/F/G>>";
        assert_eq!(find(text, "A"), Some("[1 2 R<<//B 1>>]"));
        assert_eq!(find(text, "B"), Some("7 0 R"));
        assert_eq!(find(text, "C"), Some("(\\)(x))"));
        assert_eq!(find(text, "D"), Some("5"));
        assert_eq!(find(text, "E"), Some("<0 1>"));
        assert_eq!(find(text, "F"), Some("/G"));
        assert_eq!(find(text, "G"), None);
    }

    #[test]
    fn a_key_that_occurs_two_times_has_no_value() {
        assert_eq!(find("4 0 obj<</A 1/B 2/A 3>>", "A"), None);
        assert_eq!(find("4 0 obj<</A 1/B 2/#41 3>>", "A"), None);
        assert_eq!(find("4 0 obj<</A 1/B<</A 3>>>>", "A"), Some("1"));
    }

    #[test]
    fn a_dictionary_with_no_end_has_no_value() {
        let text = "4 0 obj<</A[1(2)<<3>>]/B<4>>>";
        for end in 0..text.len() {
            assert_eq!(find(&text[..end], "A"), None, "{end}");
        }
        assert_eq!(find("4 0 obj 7", "A"), None);
    }

    #[test]
    fn a_string_gives_its_bytes() {
        assert_eq!(string_bytes(b"<4 14>"), b"A@");
        assert_eq!(string_bytes(b"(a\\)\\101\\n\\\r\nb(c))"), b"a)A\nb(c)");
        assert_eq!(string_bytes(b"(a\\"), b"a");
    }

    #[test]
    fn raw_spans_keep_whole_words_and_original_name_bytes() {
        let data = b"\0\t\n\x0c\r %x\r\n%y\n<<[]/A#42#zz#FF\xfe 12x{} ) > >>%end";
        let mut lexer = Lexer::new(data, 0, ParsePolicy::Repair);
        for span in [
            13..15,
            15..16,
            16..17,
            17..29,
            30..33,
            33..34,
            34..35,
            36..37,
            38..39,
            40..42,
        ] {
            let word = &data[span.clone()];
            assert_eq!(lexer.next_raw(), Some((span.clone(), word)));
            assert_eq!(lexer.pos, span.end);
            lexer.pos = span.start;
            assert_eq!(lexer.next_raw(), Some((span, word)));
        }
        assert_eq!(lexer.next_raw(), None);
        assert_eq!(lexer.pos, data.len());
        assert_eq!(lexer.next_raw(), None);
        assert_eq!(name_bytes(&data[17..29]), b"AB#zz\xff\xfe");
    }

    #[test]
    fn a_reference_needs_two_words_and_an_r() {
        assert_eq!(find("1 0 obj<</A 12x gen R>>", "A"), Some("12x gen R"));
        assert_eq!(find("1 0 obj<</A 12x/B R>>", "A"), Some("12x"));
        assert_eq!(find("1 0 obj<</A 12x/B R>>", "B"), Some("R"));
        assert_eq!(
            find("1 0 obj<</A [<< /B 2 ] >>>>", "A"),
            Some("[<< /B 2 ] >>")
        );
        assert_eq!(find("1 0 objx<</A 1>>", "A"), None);
        let data = b"pre 1 0 obj<</#FF#x0 5>>";
        assert_eq!(only_value(data, 4, b"\xff#x0"), Some(21..22));
    }

    #[test]
    fn a_string_keeps_physical_lines_and_ends_at_the_last_available_byte() {
        let cases: &[(&[u8], &[u8])] = &[
            (b"(a(b\\)c)d)", b"a(b)c)d"),
            (b"(a(b)", b"a(b"),
            (b"(a\\)", b"a"),
            (b"(a\\", b"a"),
            (b"(\\400\\777\\z\\\r\nx\r\ny)", b"\0\xffzx\r\ny"),
            (b"<4z1F>", b"A\xf0"),
            (b"<4z1F", b"A\xf0"),
        ];
        for &(text, expected) in cases {
            let mut lexer = Lexer::new(text, 0, ParsePolicy::Repair);
            assert_eq!(lexer.next_raw(), Some((0..text.len(), text)));
            assert_eq!(string_bytes(text), expected);
        }
    }
}

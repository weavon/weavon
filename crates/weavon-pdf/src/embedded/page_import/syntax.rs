use super::*;

impl ImportedPage {
    /// Writes an object as PDF syntax. `ids` has the object number of each
    /// local number.
    pub(in super::super) fn serialize(&self, obj: &Obj, ids: &[u32]) -> String {
        let mut out = String::new();
        write_obj(&mut out, obj, ids, &[]);
        out
    }

    /// Writes a stream dictionary with a new `/Length`.
    pub(in super::super) fn serialize_dict(
        &self,
        obj: &Obj,
        ids: &[u32],
        length: Option<usize>,
    ) -> String {
        serialize_dict_with_length(obj, ids, &[], length)
    }
}

pub(super) fn serialize_dict_with_length(
    obj: &Obj,
    ids: &[u32],
    page_ids: &[u32],
    length: Option<usize>,
) -> String {
    let mut out = String::from("<<");
    if let Some(length) = length {
        let _ = write!(out, " /Length {length}");
    }
    if let Obj::Dict(entries) = obj {
        for (key, value) in entries {
            if length.is_some() && key == b"Length" {
                continue;
            }
            out.push(' ');
            write_name(&mut out, key);
            out.push(' ');
            write_obj(&mut out, value, ids, page_ids);
        }
    }
    out.push_str(" >>");
    out
}

pub(super) fn write_name(out: &mut String, name: &[u8]) {
    out.push('/');
    for &byte in name {
        if (0x21..=0x7E).contains(&byte) && !b"()<>[]{}/%#".contains(&byte) {
            out.push(char::from(byte));
        } else {
            let _ = write!(out, "#{byte:02X}");
        }
    }
}

pub(super) fn write_obj(out: &mut String, obj: &Obj, ids: &[u32], page_ids: &[u32]) {
    match obj {
        Obj::Null => out.push_str("null"),
        Obj::Bool(value) => out.push_str(if *value { "true" } else { "false" }),
        Obj::Num(text) => out.push_str(text),
        Obj::Name(name) => write_name(out, name),
        Obj::Str(bytes) => {
            out.push('<');
            for byte in bytes {
                let _ = write!(out, "{byte:02X}");
            }
            out.push('>');
        }
        Obj::Array(items) => {
            out.push('[');
            for (index, item) in items.iter().enumerate() {
                if index > 0 {
                    out.push(' ');
                }
                write_obj(out, item, ids, page_ids);
            }
            out.push(']');
        }
        Obj::Dict(entries) => {
            out.push_str("<<");
            for (key, value) in entries {
                out.push(' ');
                write_name(out, key);
                out.push(' ');
                write_obj(out, value, ids, page_ids);
            }
            out.push_str(" >>");
        }
        Obj::Ref(local) => match ids.get(*local as usize) {
            Some(id) => {
                let _ = write!(out, "{id} 0 R");
            }
            None => out.push_str("null"),
        },
        Obj::PageRef(page_idx) => match page_ids.get(*page_idx) {
            Some(id) => {
                let _ = write!(out, "{id} 0 R");
            }
            None => out.push_str("null"),
        },
    }
}

pub(super) fn lexer(data: &[u8], pos: usize) -> Lexer<'_> {
    Lexer::new(data, pos, ParsePolicy::Repair)
}

pub(super) fn eat_prefix(lexer: &mut Lexer<'_>, keyword: &[u8]) -> bool {
    lexer.skip_space();
    let rest = lexer.data.get(lexer.pos..).unwrap_or_default();
    let found = rest.starts_with(keyword);
    if found {
        lexer.pos += keyword.len();
    }
    found
}

pub(super) fn skip_word(lexer: &mut Lexer<'_>) {
    let rest = lexer.data.get(lexer.pos..).unwrap_or_default();
    lexer.pos += rest
        .iter()
        .position(|&byte| is_white(byte) || is_delimiter(byte))
        .unwrap_or(rest.len());
}

pub(super) fn parse_object(lexer: &mut Lexer<'_>, depth: usize) -> IResult<Obj> {
    lexer.skip_space();
    let start = lexer.pos;
    match next_token(lexer)? {
        Some(token) => parse_value(lexer, token, start, depth),
        None => Err(cold!("the file ends in an object").into()),
    }
}

pub(super) fn next_token<'a>(lexer: &mut Lexer<'a>) -> IResult<Option<Token<'a>>> {
    lexer
        .next_token()
        .map_err(|_| cold!("the file ends in a string").into())
}

fn parse_value(
    lexer: &mut Lexer<'_>,
    token: Token<'_>,
    start: usize,
    depth: usize,
) -> IResult<Obj> {
    if depth > MAX_DEPTH {
        return Err(cold!("the objects nest too deeply").into());
    }
    Ok(match token {
        Token::Name(name) => Obj::Name(name.into_bytes()),
        Token::String(string) => Obj::Str(string.bytes),
        Token::DictOpen => {
            let mut entries = Vec::new();
            loop {
                match next_token(lexer)? {
                    Some(Token::DictClose | Token::Keyword(b">")) => break Obj::Dict(entries),
                    Some(Token::Name(key)) => {
                        entries.push((key.into_bytes(), parse_object(lexer, depth + 1)?));
                    }
                    _ => return Err(cold!("a dictionary key is not a name").into()),
                }
            }
        }
        Token::ArrayOpen => {
            let mut items = Vec::new();
            loop {
                lexer.skip_space();
                let start = lexer.pos;
                match next_token(lexer)? {
                    Some(Token::ArrayClose) => break Obj::Array(items),
                    Some(token) => items.push(parse_value(lexer, token, start, depth + 1)?),
                    None => return Err(cold!("the file ends in an array").into()),
                }
            }
        }
        Token::Int(_) | Token::Real(_) => {
            skip_word(lexer);
            let word = lexer.data.get(start..lexer.pos).unwrap_or_default();
            let text = std::str::from_utf8(word).map_err(|_| "a bad number")?;
            if text.parse::<f64>().is_err() {
                return Err(say!("a bad number at byte {}", start).into());
            }
            if let Ok(number) = text.parse::<u32>() {
                let mut ahead = lexer.clone();
                if let Ok(Some(Token::Int(0..))) = ahead.next_token()
                    && let Ok(Some(Token::Keyword(b"R"))) = ahead.next_token()
                {
                    lexer.pos = ahead.pos;
                    return Ok(Obj::Ref(number));
                }
            }
            Obj::Num(text.to_owned())
        }
        Token::Keyword(b"true") => Obj::Bool(true),
        Token::Keyword(b"false") => Obj::Bool(false),
        Token::Keyword(b"null") => Obj::Null,
        Token::Keyword(_) | Token::ArrayClose | Token::DictClose => {
            return Err(say!("an unexpected token at byte {}", start).into());
        }
    })
}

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

pub(super) fn next_token<'a>(lexer: &mut Lexer<'a>) -> IResult<Option<Token<'a>>> {
    lexer
        .next_token()
        .map_err(|_| cold!("the file ends in a string").into())
}

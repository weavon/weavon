//! Document type declaration and internal subset parsing (XML 1.0).

use std::collections::HashMap;

use super::{
    Cursor, EntityDef, MAX_ENTITIES, RawError, is_name_char, is_pubid_char, limit_error,
    parse_char_ref,
};
use weavon_core::shared::show_string;

#[cfg(test)]
thread_local! {
    pub(super) static SUBSET_STEPS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

fn step(_bytes: usize) {
    #[cfg(test)]
    SUBSET_STEPS.with(|steps| steps.set(steps.get() + _bytes));
}

/// Parses a `<!DOCTYPE ...>` declaration after `<!DOCTYPE` has been consumed.
pub(super) fn parse_doctype(
    cur: &mut Cursor<'_>,
    entities: &mut HashMap<String, EntityDef>,
) -> Result<(), RawError> {
    if !cur.eat_ws() {
        return Err(cur.err("expected whitespace"));
    }
    let _name = cur.read_name()?;
    let had_ws = cur.eat_ws();
    if had_ws && (starts_with_keyword(cur, "SYSTEM") || starts_with_keyword(cur, "PUBLIC")) {
        parse_external_id(cur)?;
        cur.eat_ws();
    }
    if cur.peek() == Some('[') {
        cur.bump();
        parse_internal_subset(cur, entities)?;
        cur.eat_ws();
    }
    if cur.peek() != Some('>') {
        return Err(cur.err("expected '>' at end of document type declaration"));
    }
    cur.bump();
    Ok(())
}

fn starts_with_keyword(cur: &Cursor<'_>, kw: &str) -> bool {
    let rest = cur.rest();
    let Some(after) = rest.strip_prefix(kw) else {
        return false;
    };
    after.chars().next().is_none_or(|c| !is_name_char(c))
}

fn parse_external_id(cur: &mut Cursor<'_>) -> Result<(), RawError> {
    if cur.starts_with("SYSTEM") {
        cur.advance_ascii(6);
        if !cur.eat_ws() {
            return Err(cur.err("expected whitespace"));
        }
        let _system = read_quoted_literal(cur)?;
        Ok(())
    } else if cur.starts_with("PUBLIC") {
        cur.advance_ascii(6);
        if !cur.eat_ws() {
            return Err(cur.err("expected whitespace"));
        }
        let pubid = read_quoted_literal(cur)?;
        if !pubid.chars().all(is_pubid_char) {
            return Err(cur.err(format!("invalid public identifier: {}", show_string(pubid))));
        }
        if !cur.eat_ws() {
            return Err(cur.err("expected whitespace"));
        }
        let _system = read_quoted_literal(cur)?;
        Ok(())
    } else {
        Err(cur.err("expected 'SYSTEM' or 'PUBLIC'"))
    }
}

fn read_quoted_literal<'a>(cur: &mut Cursor<'a>) -> Result<&'a str, RawError> {
    let Some(quote @ ('"' | '\'')) = cur.peek() else {
        return Err(cur.err("expected a quoted literal"));
    };
    cur.bump();
    let Some(len) = cur.rest().find(quote) else {
        cur.advance_to_eof();
        return Err(cur.err("unexpected end of input"));
    };
    step(len + 2);
    let value = cur.slice_advance(len);
    cur.bump();
    Ok(value)
}

fn parse_internal_subset(
    cur: &mut Cursor<'_>,
    entities: &mut HashMap<String, EntityDef>,
) -> Result<(), RawError> {
    loop {
        let before = cur.offset();
        cur.eat_ws();
        step(cur.offset() - before);
        match cur.peek() {
            None => return Err(cur.err("expected ']' at end of internal subset")),
            Some(']') => {
                cur.bump();
                step(1);
                return Ok(());
            }
            Some('%') => {
                let start = cur.offset();
                cur.bump();
                let _pe = cur.read_name()?;
                if cur.peek() != Some(';') {
                    return Err(cur.err("expected ';' after parameter entity reference"));
                }
                cur.bump();
                step(cur.offset() - start);
            }
            Some('<') if cur.starts_with("<!--") => {
                let start = cur.offset();
                cur.advance_ascii(4);
                let res = cur.skip_comment();
                step(cur.offset() - start);
                res?;
            }
            Some('<') if cur.starts_with("<?") => {
                let start = cur.offset();
                cur.advance_ascii(2);
                let res = cur.skip_pi(true);
                step(cur.offset() - start);
                res?;
            }
            Some('<') if cur.starts_with("<!ENTITY") => {
                let start = cur.offset();
                cur.advance_ascii(8);
                let res = parse_entity_decl(cur, entities);
                step(cur.offset() - start);
                res?;
            }
            Some('<') if cur.starts_with("<!ELEMENT") => {
                let start = cur.offset();
                cur.advance_ascii(9);
                let res = parse_element_decl(cur);
                step(cur.offset() - start);
                res?;
            }
            Some('<') if cur.starts_with("<!ATTLIST") => {
                let start = cur.offset();
                cur.advance_ascii(9);
                let res = parse_attlist_decl(cur);
                step(cur.offset() - start);
                res?;
            }
            Some('<') if cur.starts_with("<!NOTATION") => {
                let start = cur.offset();
                cur.advance_ascii(10);
                let res = parse_notation_decl(cur);
                step(cur.offset() - start);
                res?;
            }
            _ => return Err(cur.err("expected a markup declaration in the internal subset")),
        }
    }
}

fn parse_entity_decl(
    cur: &mut Cursor<'_>,
    entities: &mut HashMap<String, EntityDef>,
) -> Result<(), RawError> {
    if !cur.eat_ws() {
        return Err(cur.err("expected whitespace"));
    }
    let is_pe = if cur.peek() == Some('%') {
        cur.bump();
        if !cur.eat_ws() {
            return Err(cur.err("expected whitespace"));
        }
        true
    } else {
        false
    };
    let name = cur.read_name()?;
    if !cur.eat_ws() {
        return Err(cur.err("expected whitespace"));
    }
    let def = match cur.peek() {
        Some(quote @ ('"' | '\'')) => {
            cur.bump();
            EntityDef::Internal(read_entity_value(cur, quote)?)
        }
        _ if cur.starts_with("SYSTEM") || cur.starts_with("PUBLIC") => {
            parse_external_id(cur)?;
            if !is_pe && cur.eat_ws() && starts_with_keyword(cur, "NDATA") {
                cur.advance_ascii(5);
                if !cur.eat_ws() {
                    return Err(cur.err("expected whitespace"));
                }
                let _notation = cur.read_name()?;
            }
            EntityDef::External
        }
        _ => return Err(cur.err("expected 'SYSTEM' or 'PUBLIC'")),
    };
    cur.eat_ws();
    if cur.peek() != Some('>') {
        return Err(cur.err("expected '>' at end of declaration"));
    }
    cur.bump();
    if !is_pe && !entities.contains_key(name) {
        if entities.len() >= MAX_ENTITIES {
            return Err(limit_error(weavon_data::wrap_u64(
                "the style declares more than ",
                MAX_ENTITIES as u64,
                " entities (a Weavon limit)",
            )));
        }
        entities.insert(name.to_owned(), def);
    }
    Ok(())
}

fn read_entity_value(cur: &mut Cursor<'_>, quote: char) -> Result<String, RawError> {
    let mut out = String::new();
    loop {
        match cur.peek() {
            None => return Err(cur.err("unexpected end of input")),
            Some(c) if c == quote => {
                cur.bump();
                return Ok(out);
            }
            Some('&') => {
                cur.bump();
                if cur.peek() == Some('#') {
                    cur.bump();
                    out.push(parse_char_ref(cur)?);
                } else {
                    let name = cur.read_name()?;
                    if cur.peek() != Some(';') {
                        return Err(cur.err("expected ';' after entity reference"));
                    }
                    cur.bump();
                    out.push('&');
                    out.push_str(name);
                    out.push(';');
                }
            }
            Some(_) => {
                let len = cur.rest().find([quote, '&']).unwrap_or(cur.rest().len());
                out.push_str(cur.slice_advance(len));
            }
        }
    }
}

fn parse_element_decl(cur: &mut Cursor<'_>) -> Result<(), RawError> {
    if !cur.eat_ws() {
        return Err(cur.err("expected whitespace"));
    }
    let _name = cur.read_name()?;
    if !cur.eat_ws() {
        return Err(cur.err("expected whitespace"));
    }
    if starts_with_keyword(cur, "EMPTY") {
        cur.advance_ascii(5);
    } else if starts_with_keyword(cur, "ANY") {
        cur.advance_ascii(3);
    } else if cur.peek() == Some('(') {
        skip_balanced_parens(cur)?;
        if matches!(cur.peek(), Some('*' | '+' | '?')) {
            cur.bump();
        }
    } else {
        return Err(cur.err("expected '(', 'EMPTY' or 'ANY' in element declaration"));
    }
    cur.eat_ws();
    if cur.peek() != Some('>') {
        return Err(cur.err("expected '>' at end of declaration"));
    }
    cur.bump();
    Ok(())
}

fn skip_balanced_parens(cur: &mut Cursor<'_>) -> Result<(), RawError> {
    let mut depth: usize = 0;
    loop {
        match cur.peek() {
            None => return Err(cur.err("unexpected end of input")),
            Some('(') => {
                depth += 1;
                cur.bump();
            }
            Some(')') => {
                cur.bump();
                depth -= 1;
                if depth == 0 {
                    return Ok(());
                }
            }
            Some('<' | '>') => return Err(cur.err("expected ')' in element declaration")),
            Some(_) => {
                cur.bump();
            }
        }
    }
}

fn parse_attlist_decl(cur: &mut Cursor<'_>) -> Result<(), RawError> {
    if !cur.eat_ws() {
        return Err(cur.err("expected whitespace"));
    }
    let _name = cur.read_name()?;
    loop {
        cur.eat_ws();
        match cur.peek() {
            None => return Err(cur.err("expected '>' at end of declaration")),
            Some('>') => {
                cur.bump();
                return Ok(());
            }
            Some('"' | '\'') => {
                let _ = read_quoted_literal(cur)?;
            }
            Some('(') => {
                skip_balanced_parens(cur)?;
            }
            Some('<') => return Err(cur.err("expected '>' at end of declaration")),
            Some(_) => {
                cur.bump();
            }
        }
    }
}

fn parse_notation_decl(cur: &mut Cursor<'_>) -> Result<(), RawError> {
    if !cur.eat_ws() {
        return Err(cur.err("expected whitespace"));
    }
    let _name = cur.read_name()?;
    if !cur.eat_ws() {
        return Err(cur.err("expected whitespace"));
    }
    if cur.starts_with("SYSTEM") {
        cur.advance_ascii(6);
        if !cur.eat_ws() {
            return Err(cur.err("expected whitespace"));
        }
        let _ = read_quoted_literal(cur)?;
    } else if cur.starts_with("PUBLIC") {
        cur.advance_ascii(6);
        if !cur.eat_ws() {
            return Err(cur.err("expected whitespace"));
        }
        let pubid = read_quoted_literal(cur)?;
        if !pubid.chars().all(is_pubid_char) {
            return Err(cur.err(format!("invalid public identifier: {}", show_string(pubid))));
        }
        if cur.eat_ws() && matches!(cur.peek(), Some('"' | '\'')) {
            let _ = read_quoted_literal(cur)?;
        }
    } else {
        return Err(cur.err("expected 'SYSTEM' or 'PUBLIC'"));
    }
    cur.eat_ws();
    if cur.peek() != Some('>') {
        return Err(cur.err("expected '>' at end of declaration"));
    }
    cur.bump();
    Ok(())
}

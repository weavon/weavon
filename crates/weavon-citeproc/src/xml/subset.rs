//! Document type declaration and internal subset parsing (XML 1.0).

use std::collections::HashMap;

use super::{
    Cursor, EntityDef, MAX_ENTITIES, RawError, is_pubid_char, limit_error, parse_char_ref,
};
use weavon_core::shared::show_string;
use weavon_core::shared::xml_scan::is_name_char;

const NO_DECLARATION: &str = "expected a markup declaration in the internal subset";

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
    cur.need_ws()?;
    let _name = cur.read_name()?;
    let had_ws = cur.eat_ws();
    if had_ws && (starts_with_keyword(cur, "SYSTEM") || starts_with_keyword(cur, "PUBLIC")) {
        parse_external_id(cur, false)?;
        cur.eat_ws();
    }
    if cur.peek() == Some('[') {
        cur.bump();
        parse_internal_subset(cur, entities)?;
        cur.eat_ws();
    }
    cur.expect('>', "expected '>' at end of document type declaration")
}

fn starts_with_keyword(cur: &Cursor<'_>, kw: &str) -> bool {
    let rest = cur.rest();
    let Some(after) = rest.strip_prefix(kw) else {
        return false;
    };
    after.chars().next().is_none_or(|c| !is_name_char(c))
}

/// Reads `SYSTEM` or `PUBLIC` and the literals. In a notation, the system
/// identifier after a public identifier is optional.
fn parse_external_id(cur: &mut Cursor<'_>, is_notation: bool) -> Result<(), RawError> {
    if cur.eat("PUBLIC") {
        cur.need_ws()?;
        let pubid = read_quoted_literal(cur)?;
        if !pubid.chars().all(is_pubid_char) {
            return Err(cur.err(format!("invalid public identifier: {}", show_string(pubid))));
        }
        if is_notation {
            if cur.eat_ws() && matches!(cur.peek(), Some('"' | '\'')) {
                read_quoted_literal(cur)?;
            }
            return Ok(());
        }
    } else if !cur.eat("SYSTEM") {
        return Err(cur.err("expected 'SYSTEM' or 'PUBLIC'"));
    }
    cur.need_ws()?;
    read_quoted_literal(cur)?;
    Ok(())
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
                cur.expect(';', "expected ';' after parameter entity reference")?;
                step(cur.offset() - start);
            }
            Some('<') => {
                let start = cur.offset();
                let result = parse_declaration(cur, entities);
                step(cur.offset() - start);
                result?;
            }
            _ => return Err(cur.err(NO_DECLARATION)),
        }
    }
}

fn parse_declaration(
    cur: &mut Cursor<'_>,
    entities: &mut HashMap<String, EntityDef>,
) -> Result<(), RawError> {
    if cur.eat("<!--") {
        cur.skip_comment()
    } else if cur.eat("<?") {
        cur.skip_pi(true)
    } else if cur.eat("<!ENTITY") {
        parse_entity_decl(cur, entities)
    } else if cur.eat("<!ELEMENT") {
        parse_element_decl(cur)
    } else if cur.eat("<!ATTLIST") {
        parse_attlist_decl(cur)
    } else if cur.eat("<!NOTATION") {
        parse_notation_decl(cur)
    } else {
        Err(cur.err(NO_DECLARATION))
    }
}

fn parse_entity_decl(
    cur: &mut Cursor<'_>,
    entities: &mut HashMap<String, EntityDef>,
) -> Result<(), RawError> {
    cur.need_ws()?;
    let is_pe = if cur.peek() == Some('%') {
        cur.bump();
        cur.need_ws()?;
        true
    } else {
        false
    };
    let name = cur.read_name()?;
    cur.need_ws()?;
    let def = match cur.peek() {
        Some(quote @ ('"' | '\'')) => {
            cur.bump();
            EntityDef::Internal(read_entity_value(cur, quote)?)
        }
        _ if cur.starts_with("SYSTEM") || cur.starts_with("PUBLIC") => {
            parse_external_id(cur, false)?;
            if !is_pe && cur.eat_ws() && starts_with_keyword(cur, "NDATA") {
                cur.advance_ascii(5);
                cur.need_ws()?;
                let _notation = cur.read_name()?;
            }
            EntityDef::External
        }
        _ => return Err(cur.err("expected 'SYSTEM' or 'PUBLIC'")),
    };
    cur.eat_ws();
    cur.expect('>', "expected '>' at end of declaration")?;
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
                    let name = cur.entity_name()?;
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
    cur.need_ws()?;
    let _name = cur.read_name()?;
    cur.need_ws()?;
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
    cur.expect('>', "expected '>' at end of declaration")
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
    cur.need_ws()?;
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
    cur.need_ws()?;
    let _name = cur.read_name()?;
    cur.need_ws()?;
    parse_external_id(cur, true)?;
    cur.eat_ws();
    cur.expect('>', "expected '>' at end of declaration")
}

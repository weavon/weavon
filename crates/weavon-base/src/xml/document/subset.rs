//! The document type declaration and its internal subset.

use super::*;

const NO_DECLARATION: &str = "expected a markup declaration in the internal subset";
const NO_END: &str = "expected '>' at end of declaration";
const NO_EXTERNAL_ID: &str = "expected 'SYSTEM' or 'PUBLIC'";

/// Reads a declaration after `<!DOCTYPE`.
pub(super) fn doctype(
    cur: &mut Cursor<'_>,
    entities: &mut Entities,
    quote: fn(&str) -> String,
) -> Parsed<()> {
    cur.need_space()?;
    cur.name()?;
    if cur.eat_space() && (at_keyword(cur, "SYSTEM") || at_keyword(cur, "PUBLIC")) {
        external_id(cur, false, quote)?;
        cur.eat_space();
    }
    if cur.eat("[") {
        while !cur.eat("]") {
            declaration(cur, entities, quote)?;
            cur.eat_space();
        }
    }
    cur.eat_space();
    cur.expect(">", "expected '>' at end of document type declaration")
}

fn at_keyword(cur: &Cursor<'_>, keyword: &str) -> bool {
    cur.rest()
        .strip_prefix(keyword)
        .is_some_and(|after| !after.starts_with(is_name_char))
}

/// Reads `SYSTEM` or `PUBLIC` and the literals. In a notation, the system
/// identifier after a public identifier is optional.
fn external_id(cur: &mut Cursor<'_>, is_notation: bool, quote: fn(&str) -> String) -> Parsed<()> {
    if cur.eat("PUBLIC") {
        cur.need_space()?;
        let id = literal(cur)?;
        if !id.chars().all(is_public_id_char) {
            return Err(cur.fault(format!("invalid public identifier: {}", quote(id))));
        }
        if is_notation {
            if cur.eat_space() && cur.at_quote() {
                literal(cur)?;
            }
            return Ok(());
        }
    } else if !cur.eat("SYSTEM") {
        return Err(cur.fault(NO_EXTERNAL_ID));
    }
    cur.need_space()?;
    literal(cur)?;
    Ok(())
}

fn literal<'a>(cur: &mut Cursor<'a>) -> Parsed<&'a str> {
    let end = if cur.quote("expected a quoted literal")? == '"' {
        "\""
    } else {
        "'"
    };
    cur.take_through(end, "unexpected end of input")
}

fn is_public_id_char(c: char) -> bool {
    matches!(
        c,
        'a'..='z' | '?'..='Z' | '\''..=';' | '#'..='%' | '!' | '=' | '_' | ' ' | '\r' | '\n'
    )
}

fn declaration(
    cur: &mut Cursor<'_>,
    entities: &mut Entities,
    quote: fn(&str) -> String,
) -> Parsed<()> {
    if cur.eat_space() {
        Ok(())
    } else if cur.rest().is_empty() {
        Err(cur.fault("expected ']' at end of internal subset"))
    } else if cur.eat("%") {
        cur.name()?;
        cur.expect(";", "expected ';' after parameter entity reference")
    } else if cur.eat("<!--") {
        cur.comment()
    } else if cur.eat("<?") {
        cur.instruction()
    } else if cur.eat("<!ENTITY") {
        entity(cur, entities, quote)
    } else if cur.eat("<!ELEMENT") {
        element(cur)
    } else if cur.eat("<!ATTLIST") {
        attribute_list(cur)
    } else if cur.eat("<!NOTATION") {
        cur.need_space()?;
        cur.name()?;
        cur.need_space()?;
        external_id(cur, true, quote)?;
        cur.eat_space();
        cur.expect(">", NO_END)
    } else {
        Err(cur.fault(NO_DECLARATION))
    }
}

fn entity(cur: &mut Cursor<'_>, entities: &mut Entities, quote: fn(&str) -> String) -> Parsed<()> {
    cur.need_space()?;
    let is_parameter = cur.eat("%");
    if is_parameter {
        cur.need_space()?;
    }
    let name = cur.name()?;
    cur.need_space()?;
    let value = match cur.peek() {
        Some(end @ ('"' | '\'')) => {
            cur.bump();
            Some(entity_value(cur, end)?)
        }
        _ => {
            external_id(cur, false, quote)?;
            if !is_parameter && cur.eat_space() && at_keyword(cur, "NDATA") {
                cur.eat("NDATA");
                cur.need_space()?;
                cur.name()?;
            }
            None
        }
    };
    cur.eat_space();
    cur.expect(">", NO_END)?;
    let Entities { internal, external } = entities;
    if is_parameter || internal.contains_key(name) || external.contains(name) {
        return Ok(());
    }
    if internal.len() + external.len() >= MAX_ENTITIES {
        return Err(limit_fault(
            "the input declares more than ",
            MAX_ENTITIES,
            " entities",
        ));
    }
    match value {
        Some(value) => {
            internal.insert(name.to_owned(), value);
        }
        None => {
            external.insert(name.to_owned());
        }
    }
    Ok(())
}

fn entity_value(cur: &mut Cursor<'_>, end: char) -> Parsed<String> {
    let mut out = String::new();
    loop {
        out.push_str(cur.take_before(&[end, '&']));
        if cur.eat("&#") {
            match cur.char_ref()? {
                // In an attribute value, only white space of a reference stays as it is.
                c @ ('\t' | '\n' | '\r') => out.push_str(&format!("&#{};", u32::from(c))),
                c => out.push(c),
            }
        } else if cur.eat("&") {
            out.push_str(&format!("&{};", cur.entity_name()?));
        } else if cur.rest().is_empty() {
            return Err(cur.fault("unexpected end of input"));
        } else {
            cur.bump();
            return Ok(out);
        }
    }
}

fn element(cur: &mut Cursor<'_>) -> Parsed<()> {
    cur.need_space()?;
    cur.name()?;
    cur.need_space()?;
    if at_keyword(cur, "EMPTY") {
        cur.eat("EMPTY");
    } else if at_keyword(cur, "ANY") {
        cur.eat("ANY");
    } else if cur.eat("(") {
        group(cur)?;
        if matches!(cur.peek(), Some('*' | '+' | '?')) {
            cur.bump();
        }
    } else {
        return Err(cur.fault("expected '(', 'EMPTY' or 'ANY' in element declaration"));
    }
    cur.eat_space();
    cur.expect(">", NO_END)
}

/// Reads a group after its `(`, up to the `)` that closes it.
fn group(cur: &mut Cursor<'_>) -> Parsed<()> {
    let mut depth = 1usize;
    while depth > 0 {
        cur.take_before(&['(', ')', '<', '>']);
        if cur.eat("(") {
            depth += 1;
        } else if cur.eat(")") {
            depth -= 1;
        } else if cur.rest().is_empty() {
            return Err(cur.fault("unexpected end of input"));
        } else {
            return Err(cur.fault("expected ')' in element declaration"));
        }
    }
    Ok(())
}

fn attribute_list(cur: &mut Cursor<'_>) -> Parsed<()> {
    cur.need_space()?;
    cur.name()?;
    loop {
        cur.take_before(&['>', '"', '\'', '(', '<']);
        if cur.eat(">") {
            return Ok(());
        } else if cur.eat("(") {
            group(cur)?;
        } else if cur.at_quote() {
            literal(cur)?;
        } else {
            return Err(cur.fault(NO_END));
        }
    }
}

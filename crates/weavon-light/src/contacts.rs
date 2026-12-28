//! The vCard reader (RFC 6350, RFC 2426 and vCard 2.1).

use std::borrow::Cow;

use weavon_ast::{Inline, Pandoc};
use weavon_core::shared::{IdentifierSet, percent_decode};
use weavon_core::{Context, Error, Result, Source, Sources};

use crate::lines::{Lines, Skipped, check_open};
use crate::records::{
    ContentLine, Field, Record, components, email_link, joined, lines_to_inlines, link, unescape,
    unfolded,
};

#[derive(Clone, Copy)]
enum Kind {
    Text,
    List,
    Parts,
    Email,
    Phone,
    Link,
    Date,
}

const FIELD_NAMES: &str = "NICKNAME\0Nickname\0\
ORG\0Organization\0\
TITLE\0Title\0\
ROLE\0Role\0\
EMAIL\0Email\0\
TEL\0Phone\0\
ADR\0Address\0\
URL\0URL\0\
IMPP\0Messaging\0\
X-SOCIALPROFILE\0Profile\0\
BDAY\0Birthday\0\
ANNIVERSARY\0Anniversary\0\
LANG\0Language\0\
CATEGORIES\0Categories";

const FIELD_KINDS: [Kind; 14] = [
    Kind::List,
    Kind::Parts,
    Kind::Text,
    Kind::Text,
    Kind::Email,
    Kind::Phone,
    Kind::Parts,
    Kind::Link,
    Kind::Text,
    Kind::Link,
    Kind::Date,
    Kind::Date,
    Kind::Text,
    Kind::List,
];

pub(crate) fn read(sources: &Sources, context: &mut Context) -> Result<Pandoc> {
    let mut doc = Pandoc::default();
    let mut ids = IdentifierSet::new();
    for source in &sources.0 {
        read_source(source, context, &mut ids, &mut doc)?;
    }
    Ok(doc)
}

fn read_source(
    source: &Source,
    context: &mut Context,
    ids: &mut IdentifierSet,
    doc: &mut Pandoc,
) -> Result<()> {
    let mut lines = Lines::new(&source.text);
    let mut skipped = Skipped::new(&source.name);
    let mut has_card = source.text.trim().is_empty();
    // A vCard 2.1 `AGENT` holds a card in the card.
    let mut depth = 0usize;
    let mut card = Record::default();
    while let Some(line) = unfolded(&mut lines, context)? {
        if line.trim().is_empty() {
            continue;
        }
        let Some(line) = ContentLine::parse(&line) else {
            skipped.report(&line, lines.number, context);
            continue;
        };
        if line.is("BEGIN", "VCARD") {
            depth += 1;
            check_open(depth, context.limits.max_nesting_depth)?;
            if depth == 1 {
                has_card = true;
                card = Record {
                    class: "contact",
                    fallback: "Contact",
                    ..Record::default()
                };
            }
        } else if line.is("END", "VCARD") && depth > 0 {
            depth -= 1;
            if depth == 0 {
                std::mem::take(&mut card).into_blocks(ids, &mut doc.blocks);
            }
        } else if depth == 1 {
            property(&line, &decoded(&line), &mut card);
        }
    }
    if depth > 0 {
        card.into_blocks(ids, &mut doc.blocks);
    }
    if !has_card {
        return Err(Error::Parse("The input has no VCARD object.".into()));
    }
    Ok(())
}

/// Decodes a quoted-printable value (RFC 2045). A `=` without two hexadecimal
/// digits after it is text.
fn decoded<'a>(line: &ContentLine<'a>) -> Cow<'a, str> {
    if !line.is_quoted_printable() {
        return Cow::Borrowed(line.value);
    }
    let mut parts = line.value.split('=');
    let mut escaped = parts.next().unwrap_or_default().replace('%', "%25");
    for part in parts {
        let is_byte = (part.as_bytes().get(..2))
            .is_some_and(|digits| digits.iter().all(u8::is_ascii_hexdigit));
        escaped.push(if is_byte { '%' } else { '=' });
        escaped.push_str(&part.replace('%', "%25"));
    }
    Cow::Owned(percent_decode(&escaped))
}

fn property(line: &ContentLine<'_>, value: &str, card: &mut Record) {
    let is = |name: &str| line.name.eq_ignore_ascii_case(name);
    if is("FN") {
        card.name = unescape(value);
        return;
    }
    if is("N") {
        if card.name.trim().is_empty() {
            card.name = full_name(value);
        }
        return;
    }
    if is("NOTE") {
        weavon_data::push2(&mut card.text, &unescape(value), "\n\n");
        return;
    }
    let mut parts = FIELD_NAMES.split('\0');
    for (order, &kind) in FIELD_KINDS.iter().enumerate() {
        let (Some(name), Some(label)) = (parts.next(), parts.next()) else {
            break;
        };
        if is(name) {
            card.fields.push(Field {
                order,
                label: weavon_data::concat2(label, &types(line)),
                value: field_value(value, kind),
            });
            break;
        }
    }
}

fn field_value(value: &str, kind: Kind) -> Vec<Inline> {
    let text = match kind {
        Kind::Text => unescape(value),
        Kind::List => joined(value, ','),
        Kind::Parts => joined(value, ';'),
        Kind::Email => return email_link(&unescape(value), ""),
        Kind::Link => return link(&unescape(value)),
        Kind::Phone => {
            let value = unescape(value);
            value.strip_prefix("tel:").unwrap_or(&value).to_owned()
        }
        Kind::Date => iso_date(value.trim()).unwrap_or_else(|| unescape(value)),
    };
    lines_to_inlines(&text)
}

/// Returns the name in the usual order. The value has the family name, the
/// given name, more names, the prefix and the suffix.
fn full_name(value: &str) -> String {
    let parts = components(value, ';');
    let part = |index: usize| parts.get(index).map_or("", |part| part.trim());
    let mut out = String::new();
    for word in [part(3), part(1), part(2), part(0), part(4)] {
        if !word.is_empty() {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(word);
        }
    }
    out
}

fn types(line: &ContentLine<'_>) -> String {
    const NAMES: [&str; 6] = ["home", "work", "cell", "mobile", "fax", "pager"];
    let mut out = String::new();
    for (key, value) in line.parameters() {
        if !key.is_empty() && !key.eq_ignore_ascii_case("TYPE") {
            continue;
        }
        for word in value.split(',') {
            let word = word.trim_matches(['"', ' ']);
            let name = NAMES.iter().find(|name| name.eq_ignore_ascii_case(word));
            if let Some(name) = name.filter(|name| !out.contains(**name)) {
                out.push_str(if out.is_empty() { " (" } else { ", " });
                out.push_str(name);
            }
        }
    }
    if !out.is_empty() {
        out.push(')');
    }
    out
}

/// Returns `19960415` as `1996-04-15`. A date without a year stays as it is.
fn iso_date(value: &str) -> Option<String> {
    if value.len() != 8 || !value.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    Some(weavon_data::concat5(
        value.get(..4)?,
        "-",
        value.get(4..6)?,
        "-",
        value.get(6..)?,
    ))
}

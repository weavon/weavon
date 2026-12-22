//! The vCard reader (RFC 6350, RFC 2426 and vCard 2.1).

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

const FIELDS: [(&str, &str, Kind); 14] = [
    ("NICKNAME", "Nickname", Kind::List),
    ("ORG", "Organization", Kind::Parts),
    ("TITLE", "Title", Kind::Text),
    ("ROLE", "Role", Kind::Text),
    ("EMAIL", "Email", Kind::Email),
    ("TEL", "Phone", Kind::Phone),
    ("ADR", "Address", Kind::Parts),
    ("URL", "URL", Kind::Link),
    ("IMPP", "Messaging", Kind::Text),
    ("X-SOCIALPROFILE", "Profile", Kind::Link),
    ("BDAY", "Birthday", Kind::Date),
    ("ANNIVERSARY", "Anniversary", Kind::Date),
    ("LANG", "Language", Kind::Text),
    ("CATEGORIES", "Categories", Kind::List),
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
    while let Some(line) = unfolded(&mut lines) {
        if line.trim().is_empty() {
            continue;
        }
        let Some(line) = ContentLine::parse(&line) else {
            skipped.report(&line, lines.number, context);
            continue;
        };
        if line.is("BEGIN", "VCARD") {
            context.check_deadline()?;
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
        } else {
            let value = decoded(&line, &mut lines);
            if depth == 1 {
                property(&line, value.as_deref().unwrap_or(line.value), &mut card);
            }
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

/// Decodes the quoted-printable value of a vCard 2.1 property. A `=` at the
/// end of a line continues the value on the next line.
fn decoded(line: &ContentLine<'_>, lines: &mut Lines<'_>) -> Option<String> {
    let is_quoted_printable =
        |(_, value): (&str, &str)| value.eq_ignore_ascii_case("QUOTED-PRINTABLE");
    if !line.parameters().any(is_quoted_printable) {
        return None;
    }
    let mut value = line.value.to_owned();
    while value.ends_with('=')
        && let Some(more) = lines.next()
    {
        value.pop();
        value.push_str(more);
    }
    Some(percent_decode(&value.replace('%', "%25").replace('=', "%")))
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
    let field = FIELDS.iter().zip(0..).find(|((name, ..), _)| is(name));
    if let Some((&(_, label, kind), order)) = field {
        card.fields.push(Field {
            order,
            label: weavon_data::concat2(label, &types(line)),
            value: field_value(value, kind),
        });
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
    let words = [part(3), part(1), part(2), part(0), part(4)];
    let words: Vec<&str> = words.into_iter().filter(|word| !word.is_empty()).collect();
    words.join(" ")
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

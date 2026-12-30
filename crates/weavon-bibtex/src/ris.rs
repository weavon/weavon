use std::collections::{HashMap, HashSet};
use weavon_archive::gather::Gather as _;

use crate::CrateResult as Result;
use weavon_ast::MetaValue;
use weavon_core::Context;

use crate::{EndOfInput, Fields, Located, Locations, diagnostic, names, sorted, string, words};

pub(crate) fn read(
    text: &str,
    locations: &Locations<'_>,
    context: &Context,
) -> Result<Vec<Located>> {
    let mut out = Vec::new();
    let mut fields = Vec::new();
    let mut start = 0;
    let mut used = HashSet::new();
    let mut counters = HashMap::new();
    let mut offset = text.len() - text.trim_start_matches('\u{feff}').len();
    let body = weavon_core::shared::str_from(text, offset);
    if body.starts_with(char::is_whitespace) {
        let start = text.len() - body.trim_start().len();
        if start == text.len() {
            return Ok(out);
        }
        return Err(diagnostic(
            text,
            start,
            Some("end of input"),
            locations,
            EndOfInput::Actual,
        ));
    }
    for (number, line) in body.split_inclusive('\n').enumerate() {
        if number.is_multiple_of(256) {
            crate::check_deadline(context)?;
        }
        if !(fields.is_empty() && line.trim().is_empty()) {
            if fields.is_empty() {
                start = offset;
            }
            let (tag, value) = tag_value(text, offset, line, fields.is_empty(), locations)?;
            if tag == "ER" {
                let end = offset + line.trim_end().len();
                out.push((start..end, reference(&fields, &mut used, &mut counters)));
                fields.clear();
            } else {
                fields.push((tag, value));
            }
        }
        offset += line.len();
    }
    if !fields.is_empty() {
        return Err(diagnostic(
            text,
            text.len(),
            None,
            locations,
            EndOfInput::Ris,
        ));
    }
    Ok(out)
}

fn tag_value<'a>(
    text: &str,
    offset: usize,
    line: &'a str,
    outside: bool,
    locations: &Locations<'_>,
) -> Result<(&'a str, &'a str)> {
    let error = |index, expected| {
        diagnostic(
            text,
            offset + index,
            expected,
            locations,
            EndOfInput::Actual,
        )
    };
    let mut chars = line.char_indices();
    for _ in 0..2 {
        match chars.next() {
            Some((_, c)) if c.is_ascii_uppercase() || c.is_ascii_digit() => {}
            Some((index, _)) => {
                let expected = (outside && index == 0).then_some("white space or end of input");
                return Err(error(index, expected));
            }
            None => return Err(error(line.len(), None)),
        }
    }
    let tag = weavon_core::shared::str_to(line, 2);
    let rest = weavon_core::shared::str_from(line, 2);
    let spaces = rest.trim_start_matches([' ', '\t']);
    if rest.len() == spaces.len() {
        return Err(error(2, None));
    }
    let Some(value) = spaces.strip_prefix('-') else {
        return Err(error(line.len() - spaces.len(), None));
    };
    Ok((tag, value.trim()))
}

/// Returns the name of the field that takes the first value of `tag`.
fn field_name(tag: &str) -> Option<&'static str> {
    Some(weavon_ast::match_name! { tag,
        "TY" => "type",
        "ID" => "id",
        "PY" | "Y1" => "issued",
        "SP" => "start page",
        "EP" => "end page",
        "TI" | "T1" => "title",
        "BT" | "T2" | "JO" | "JF" => "container-title",
        "VL" => "volume",
        "IS" => "issue",
        "PB" => "publisher",
        "PP" => "publisher-place",
        "DO" => "DOI",
        "SN" => "ISSN",
        "UR" => "url",
        "AB" => "abstract",
        "ET" => "edition",
        "LA" => "language",
        _ => return None,
    })
}

fn reference(
    fields: &[(&str, &str)],
    used: &mut HashSet<String>,
    counters: &mut HashMap<String, usize>,
) -> MetaValue {
    let mut first: Vec<(&str, &str)> = Vec::new();
    let mut authors = Vec::new();
    let mut editors = Vec::new();
    for &(tag, value) in fields {
        if matches!(tag, "AU" | "A1") {
            authors.push(value);
        } else if matches!(tag, "A2" | "ED") {
            editors.push(names::ris(value));
        } else if let Some(name) = field_name(tag)
            && !first.iter().any(|field| field.0 == name)
        {
            first.push((name, value));
        }
    }
    let mut take = |name| {
        let place = first.iter().position(|field| field.0 == name)?;
        Some(first.swap_remove(place).1)
    };
    let (kind_tag, given_id, date) = (take("type"), take("id"), take("issued"));
    let (start, end) = (take("start page"), take("end page"));
    let mut map = Fields::new();
    let base = given_id.map(str::to_owned).unwrap_or_else(|| {
        let mut id = String::new();
        for author in &authors {
            if let Some(part) = author.split([',', ' ']).next() {
                if !id.is_empty() {
                    id.push('_');
                }
                id.push_str(part);
            }
        }
        if let Some(date) = date {
            id.push('_');
            id.push_str(date);
        }
        id
    });
    let mut id = base.clone();
    if !used.insert(id.clone()) {
        let count = counters.entry(base.clone()).or_insert(0);
        loop {
            id = weavon_data::concat2(&base, &suffix(*count));
            *count += 1;
            if used.insert(id.clone()) {
                break;
            }
        }
    }
    string(&mut map, "id", &id);
    string(&mut map, "type", kind_tag.map_or("", kind));
    if let Some(date) = date {
        string(&mut map, "issued", date);
    }
    let mut author_vals = Vec::with_capacity(authors.len());
    for author in authors {
        author_vals.push(names::ris(author));
    }
    for (key, values) in [("author", author_vals), ("editor", editors)] {
        if !values.is_empty() {
            map.insert(
                weavon_core::shared::text_from(key),
                MetaValue::MetaList(values),
            );
        }
    }
    for (name, value) in first {
        map.insert(
            weavon_core::shared::text_from(name),
            MetaValue::MetaInlines(words(value)),
        );
    }
    if start.is_some() || end.is_some() {
        let start = start.unwrap_or("");
        let pages = end.map_or_else(
            || start.to_owned(),
            |end| weavon_data::concat3(start, "-", end),
        );
        map.insert(
            weavon_core::shared::text_from("page"),
            MetaValue::MetaInlines(words(&pages)),
        );
    }
    let keywords: Vec<_> = fields
        .iter()
        .rev()
        .filter(|(tag, _)| *tag == "KW")
        .map(|(_, value)| *value)
        .gather();
    if !keywords.is_empty() {
        string(&mut map, "keyword", &keywords.join(", "));
    }
    sorted(map)
}

fn suffix(index: usize) -> String {
    let code = index.saturating_add('a' as usize);
    u32::try_from(code)
        .ok()
        .and_then(char::from_u32)
        .map_or_else(|| index.to_string(), |c| c.to_string())
}

fn kind(code: &str) -> &'static str {
    let mut parts = weavon_data::cold::get(weavon_data::cold::BIBTEX_RIS).split('\0');
    while let (Some(k), Some(v)) = (parts.next(), parts.next()) {
        if k == code {
            return v;
        }
    }
    "misc"
}

use crate::{Error, Fuel, Result, charge};
use std::collections::BTreeMap;

pub(super) type Fields = BTreeMap<String, String>;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Kind {
    Names,
    List,
    Verbatim,
    Text,
    Month,
    /// Orders the entries and does not print.
    Sort,
    Keywords,
    Crossref,
}

/// The fields of the BibLaTeX data model that this profile carries.
#[rustfmt::skip]
const FIELDS: &[(Kind, &[&str])] = &[
    (Kind::Names, &[
        "afterword", "annotator", "author", "bookauthor", "commentator", "editor", "editora",
        "editorb", "editorc", "foreword", "holder", "introduction", "namea", "nameb", "namec",
        "shortauthor", "shorteditor", "translator",
    ]),
    (Kind::List, &[
        "institution", "language", "lista", "listb", "listc", "listd", "liste", "listf", "location",
        "organization", "origlanguage", "origlocation", "origpublisher", "publisher",
    ]),
    (Kind::Verbatim, &["doi", "eprint", "file", "url", "verba", "verbb", "verbc"]),
    (Kind::Text, &[
        "abstract", "addendum", "annotation", "authortype", "bookpagination", "booksubtitle",
        "booktitle", "booktitleaddon", "chapter", "edition", "editoratype", "editorbtype",
        "editorctype", "editortype", "eid", "entrysubtype", "eprintclass", "eprinttype",
        "eventtitle", "eventtitleaddon", "gender", "howpublished", "indexsorttitle", "indextitle",
        "isan", "isbn", "ismn", "isrn", "issn", "issue", "issuesubtitle", "issuetitle",
        "issuetitleaddon", "iswc", "journalsubtitle", "journaltitle", "journaltitleaddon", "label",
        "langid", "library", "mainsubtitle", "maintitle", "maintitleaddon", "nameaddon",
        "nameatype", "namebtype", "namectype", "note", "number", "origtitle", "pages", "pagetotal",
        "pagination", "part", "pubstate", "reprinttitle", "series", "shorthand", "shorthandintro",
        "shortjournal", "shortseries", "shorttitle", "subtitle", "title", "titleaddon", "type",
        "usera", "userb", "userc", "userd", "usere", "userf", "venue", "version", "volume",
        "volumes", "year",
    ]),
    (Kind::Month, &["month"]),
    (Kind::Sort, &["presort", "sortkey", "sortname", "sorttitle", "sortyear"]),
    (Kind::Keywords, &["keywords"]),
    (Kind::Crossref, &["crossref"]),
];

/// The BibTeX spelling of a BibLaTeX field.
const ALIASES: &[(&str, &str)] = &[
    ("address", "location"),
    ("annote", "annotation"),
    ("archiveprefix", "eprinttype"),
    ("hyphenation", "langid"),
    ("journal", "journaltitle"),
    ("key", "sortkey"),
    ("pdf", "file"),
    ("primaryclass", "eprintclass"),
    ("school", "institution"),
];

/// A date field and the prefix of the fields that hold its parts.
const DATES: &[(&str, &str)] = &[
    ("date", ""),
    ("eventdate", "event"),
    ("origdate", "orig"),
    ("urldate", "url"),
];

const DATE_PARTS: [&str; 6] = ["year", "month", "day", "endyear", "endmonth", "endday"];

/// An entry type, the BibLaTeX type for it and the value of its `type` field.
const TYPES: &[(&str, &str, Option<&str>)] = &[
    ("conference", "inproceedings", None),
    ("electronic", "online", None),
    ("mastersthesis", "thesis", Some("mathesis")),
    ("phdthesis", "thesis", Some("phdthesis")),
    ("techreport", "report", Some("techreport")),
    ("www", "online", None),
];

pub(super) const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

pub(super) fn kind(name: &str) -> Kind {
    let row = FIELDS.iter().find(|(_, names)| names.contains(&name));
    row.map_or(Kind::Text, |(kind, _)| *kind)
}

/// The profile carries the field into the output, the order or the inheritance.
pub(super) fn is_carried(name: &str) -> bool {
    FIELDS.iter().any(|(_, names)| names.contains(&name))
        || ALIASES.iter().any(|(alias, _)| *alias == name)
        || DATES.iter().any(|(date, _)| *date == name)
}

fn days(year: i32, month: u32) -> u32 {
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    match month {
        2 if leap => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// The year, the month and the day of one side of a date.
fn date(s: &str) -> Option<Vec<String>> {
    let digits = |s: &str, n| s.len() == n && s.bytes().all(|b| b.is_ascii_digit());
    let s = s.split_once('T').map_or(s, |(day, _)| day);
    let parts: Vec<_> = s.split('-').collect();
    let (year, rest) = parts.split_first()?;
    if !digits(year, 4) || rest.len() > 2 || !rest.iter().all(|p| digits(p, 2)) {
        return None;
    }
    let numbers: Vec<u32> = rest.iter().filter_map(|p| p.parse().ok()).collect();
    let month = numbers.first().copied().unwrap_or(1);
    let day = numbers.get(1).copied().unwrap_or(1);
    let known = (1..=12).contains(&month) && (1..=days(year.parse().ok()?, month)).contains(&day);
    known.then(|| {
        let numbers = numbers.iter().map(u32::to_string);
        std::iter::once((*year).to_owned()).chain(numbers).collect()
    })
}

/// Writes the parts of a date or a range. An open range has an empty end year.
fn dates(value: &str, prefix: &str, fields: &mut Fields) -> Option<()> {
    let (start, end) = match value.split_once('/') {
        Some((start, end)) => (start, Some(end)),
        None => (value, None),
    };
    let start = date(start.trim())?;
    let end = match end.map(str::trim) {
        None => Vec::new(),
        Some("" | "..") => vec![String::new()],
        Some(end) => date(end)?,
    };
    for (part, value) in DATE_PARTS.iter().zip(start) {
        fields.insert(format!("{prefix}{part}"), value);
    }
    for (part, value) in DATE_PARTS[3..].iter().zip(end) {
        fields.insert(format!("{prefix}{part}"), value);
    }
    Some(())
}

fn month(value: &str) -> Option<String> {
    let number = value.parse().ok().or_else(|| {
        let start = value.get(..3)?.to_ascii_lowercase();
        MONTHS.iter().position(|m| *m == start).map(|n| n + 1)
    });
    number
        .filter(|n| (1..=12).contains(n))
        .map(|n| n.to_string())
}

/// The value of a field. A blank value is the same as no field.
pub(super) fn stated<'a>(entry: &'a weavon_bst::Entry, name: &str) -> Option<&'a str> {
    entry.field(name).filter(|value| !value.trim().is_empty())
}

/// The entry type and the fields under their BibLaTeX names.
pub(super) fn own(
    entry: &weavon_bst::Entry,
    warn: &mut impl FnMut(String, &mut Fuel) -> Result<()>,
    f: &mut Fuel,
) -> Result<(String, Fields)> {
    let mut fields = Fields::new();
    let read = |fields: &mut Fields, from: &str, to: &str, f: &mut Fuel| -> Result<bool> {
        f.step(32)?;
        let Some(value) = stated(entry, from) else {
            return Ok(true);
        };
        charge(f, value.len().saturating_add(64), 3)?;
        let unique = !fields.contains_key(to);
        if unique {
            fields.insert(to.to_owned(), value.to_owned());
        }
        Ok(unique)
    };
    for name in FIELDS.iter().flat_map(|(_, names)| *names) {
        read(&mut fields, name, name, f)?;
    }
    let key = &entry.key;
    for (alias, name) in ALIASES {
        if !read(&mut fields, alias, name, f)? {
            let used = format!("Dropped field {alias} in {key} because {name} is present");
            warn(used, f)?;
        }
    }
    if let Some(value) = fields.remove("month") {
        match month(value.trim()) {
            Some(month) => {
                fields.insert("month".to_owned(), month);
            }
            None => warn(format!("Dropped month {value} in {key}"), f)?,
        }
    }
    for (name, prefix) in DATES {
        let Some(value) = stated(entry, name) else {
            continue;
        };
        let separate: Vec<_> = ["year", "month"]
            .iter()
            .filter_map(|part| fields.get(*part).filter(|_| prefix.is_empty()).cloned())
            .collect();
        if dates(value.trim(), prefix, &mut fields).is_none() {
            warn(format!("Dropped {name} {value} in {key}"), f)?;
            continue;
        }
        let kept = |value: &String| {
            ["year", "month"]
                .iter()
                .any(|p| fields.get(*p) == Some(value))
        };
        if !separate.iter().all(kept) {
            warn(format!("The date of {key} replaces its year and month"), f)?;
        }
    }
    let row = TYPES.iter().find(|(from, ..)| *from == entry.kind);
    let kind = row.map_or(entry.kind.as_str(), |(_, to, _)| *to).to_owned();
    if let Some((_, _, Some(value))) = row {
        fields
            .entry("type".to_owned())
            .or_insert_with(|| (*value).to_owned());
    }
    Ok((kind, fields))
}

/// The name that a parent field has in the child, from the inheritance rules in
/// the BibLaTeX manual. A field that does not pass to the child has none.
fn inherited<'a>(parent: &str, child: &str, field: &'a str) -> Option<&'a str> {
    const NEVER: [&str; 9] = [
        "crossref",
        "entrysubtype",
        "label",
        "presort",
        "shorthand",
        "shorthandintro",
        "sortkey",
        "keywords",
        "abstract",
    ];
    if NEVER.contains(&field) {
        return None;
    }
    let part = matches!(child, "inbook" | "bookinbook" | "suppbook");
    let article = matches!(child, "incollection" | "inreference" | "suppcollection");
    let to_main = match parent {
        "mvbook" => part || child == "book",
        "mvcollection" | "mvreference" => article || matches!(child, "collection" | "reference"),
        "mvproceedings" => matches!(child, "proceedings" | "inproceedings"),
        _ => false,
    };
    let to_book = match parent {
        "book" => part,
        "collection" | "reference" => article,
        "proceedings" => child == "inproceedings",
        _ => false,
    };
    let to_journal = parent == "periodical" && matches!(child, "article" | "suppperiodical");
    let renamed = match field {
        "title" if to_main => "maintitle",
        "subtitle" if to_main => "mainsubtitle",
        "titleaddon" if to_main => "maintitleaddon",
        "title" if to_book => "booktitle",
        "subtitle" if to_book => "booksubtitle",
        "titleaddon" if to_book => "booktitleaddon",
        "title" if to_journal => "journaltitle",
        "subtitle" if to_journal => "journalsubtitle",
        "titleaddon" if to_journal => "journaltitleaddon",
        "shorttitle" | "sorttitle" | "indextitle" | "indexsorttitle"
            if to_main || to_book || to_journal =>
        {
            return None;
        }
        other => other,
    };
    Some(renamed)
}

/// The prefix of the date that a field is a part of.
fn date_group(field: &str) -> Option<&'static str> {
    let is_part = |prefix: &str| {
        field
            .strip_prefix(prefix)
            .is_some_and(|part| DATE_PARTS.contains(&part))
    };
    let mut prefixes = DATES.iter().map(|(_, prefix)| *prefix);
    prefixes.find(|prefix| is_part(prefix))
}

/// Adds the fields of the parent that the child does not have. A child with its
/// own date takes no part of the date of the parent.
pub(super) fn inherit(
    (kind, fields): &mut (String, Fields),
    (parent_kind, parent): &(String, Fields),
    f: &mut Fuel,
) -> Result<()> {
    let dated: Vec<_> = fields.keys().filter_map(|k| date_group(k)).collect();
    let books = matches!(parent_kind.as_str(), "book" | "mvbook")
        && matches!(kind.as_str(), "inbook" | "bookinbook" | "suppbook");
    for (name, value) in parent {
        charge(f, value.len().saturating_add(64), 3)?;
        if date_group(name).is_some_and(|group| dated.contains(&group)) {
            continue;
        }
        let own = inherited(parent_kind, kind, name);
        let author = (books && name == "author").then_some("bookauthor");
        for to in own.into_iter().chain(author) {
            if !fields.contains_key(to) {
                fields.insert(to.to_owned(), value.clone());
            }
        }
    }
    Ok(())
}

/// The value for a `\verb` line, where TeX reads each character as it is.
pub(super) fn verbatim(value: &str) -> Result<&str> {
    if value.contains(char::is_control) {
        return Err(Error::Control);
    }
    Ok(value)
}

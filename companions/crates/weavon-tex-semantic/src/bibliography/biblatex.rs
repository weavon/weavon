use super::{
    Inputs, bst,
    control::{Control, Sort, read_control},
    databases,
    fields::{Fields, Kind, MONTHS, inherit, is_carried, kind, own, stated, verbatim},
    markup::{collation, members, text},
    names::Names,
};
use crate::{Error, Files, Fuel, Result, charge, scoped};
use std::collections::{BTreeMap, BTreeSet};
use weavon_base::BoundedVec;
use weavon_bst::{BstProgram, BstVm, Database, Entry, Output};

/// The number of cited children that adds their parent to the bibliography.
const MIN_CROSSREFS: usize = 2;

/// Writes the `.bbl` data for a BibLaTeX control file.
///
/// `Output::warnings` names each field that the output does not carry.
pub fn biblatex(control: &str, files: &Files, f: &mut Fuel) -> Result<Output> {
    let inputs = Inputs {
        written: &Files::new(),
        given: files,
        resources: &BTreeMap::new(),
    };
    scoped(f, |f| render(control, &inputs, f))
}

type Warnings = BoundedVec<String>;

/// Reads the databases with the month names that BibLaTeX defines.
fn read(source: &str, f: &mut Fuel) -> Result<(Database, Warnings)> {
    let mut style = String::from("ENTRY{}{}{}");
    for (n, month) in MONTHS.iter().enumerate() {
        style.push_str(&format!(" MACRO{{{month}}}{{\"{}\"}}", n + 1));
    }
    style.push_str(" READ");
    let program = BstProgram::parse(&style, f)?;
    let db = program.parse_bib(source, f)?;
    let notes = BstVm::new(&program).run_parsed(&bst::Aux::default(), &db, f)?;
    Ok((db, notes.warnings))
}

/// The names before an equals sign that this profile does not carry.
///
/// A field name follows a comma, so this list has each unknown field name of
/// the databases.
fn unknown_fields(source: &str, f: &mut Fuel) -> Result<BTreeSet<String>> {
    f.step(source.len().saturating_mul(2))?;
    let mut names = BTreeSet::new();
    for (at, _) in source.match_indices('=') {
        let before = source[..at].trim_end();
        let start = before.rfind(|c: char| c.is_whitespace() || "{}()=,#\"%".contains(c));
        let Some(start) = start else {
            continue;
        };
        let width = before[start..].chars().next().map_or(0, char::len_utf8);
        let word = &before[start + width..];
        let rest = before[..start + width].trim_end();
        f.step(word.len().saturating_add(256))?;
        let name = word.to_ascii_lowercase();
        if rest.ends_with(',') && !name.is_empty() && !is_carried(&name) {
            charge(f, name.len().saturating_add(64), 2)?;
            names.insert(name);
        }
    }
    Ok(names)
}

fn check_key(key: &str) -> Result<()> {
    let bad = |c: char| c.is_whitespace() || c.is_control() || r",{}\%#~".contains(c);
    if key.is_empty() || key.contains(bad) {
        return Err(Error::Control);
    }
    Ok(())
}

/// The entries with the fields that they inherit.
struct Library<'a> {
    by_key: BTreeMap<&'a str, &'a Entry>,
    unknown: BTreeSet<String>,
    resolved: BTreeMap<&'a str, (String, Fields)>,
    warnings: Warnings,
}

impl<'a> Library<'a> {
    fn entry(&self, key: &str, f: &mut Fuel) -> Result<Option<&'a Entry>> {
        f.step(key.len().saturating_mul(64))?;
        Ok(self.by_key.get(key).copied())
    }

    /// Resolves an entry after each parent that it needs.
    fn resolve(&mut self, entry: &'a Entry, f: &mut Fuel) -> Result<()> {
        let mut chain = Vec::new();
        let mut active = BTreeSet::new();
        let mut next = Some(entry);
        while let Some(entry) = next.take() {
            let key = entry.key.as_str();
            charge(f, 1, 1024)?;
            f.step(key.len().saturating_mul(64))?;
            if self.resolved.contains_key(key) {
                break;
            }
            if !active.insert(key) {
                return Err(bst::Error::CrossrefCycle.into());
            }
            chain.push(entry);
            if let Some(parent) = stated(entry, "crossref") {
                next = self.entry(parent.trim(), f)?;
                if next.is_none() {
                    let missing = format!("Missing crossref parent {parent} of {key}");
                    self.warnings.push(missing, f)?;
                }
            }
        }
        while let Some(entry) = chain.pop() {
            let warnings = &mut self.warnings;
            let mut warn = |message: String, f: &mut Fuel| -> Result<()> {
                charge(f, message.len(), 1)?;
                Ok(warnings.push(message, f)?)
            };
            let mut record = own(entry, &mut warn, f)?;
            for name in &self.unknown {
                f.step(name.len().saturating_mul(16))?;
                if stated(entry, name).is_some() {
                    warn(format!("Dropped field {name} in {}", entry.key), f)?;
                }
            }
            let parent = record.1.get("crossref").map(|key| key.trim());
            if let Some(parent) = parent.and_then(|key| self.resolved.get(key)) {
                inherit(&mut record, parent, f)?;
            }
            self.resolved.insert(&entry.key, record);
        }
        Ok(())
    }

    /// The cited entries, then each parent that enough of them share.
    fn select(
        &mut self,
        cites: &[String],
        db: &'a Database,
        f: &mut Fuel,
    ) -> Result<Vec<&'a Entry>> {
        let mut selected = Vec::new();
        let mut seen = BTreeSet::new();
        for key in cites {
            if key == "*" {
                for entry in db.entries() {
                    f.step(entry.key.len().saturating_add(1).saturating_mul(64))?;
                    if seen.insert(entry.key.as_str()) {
                        selected.push(entry);
                    }
                }
            } else {
                let entry = self.entry(key, f)?.ok_or(Error::MissingCitation)?;
                if seen.insert(&entry.key) {
                    selected.push(entry);
                }
            }
        }
        let mut children: BTreeMap<&str, usize> = BTreeMap::new();
        let mut parents = Vec::new();
        for entry in &selected {
            let Some(parent) = stated(entry, "crossref") else {
                continue;
            };
            let Some(parent) = self.entry(parent.trim(), f)? else {
                continue;
            };
            let count = children.entry(&parent.key).or_default();
            *count += 1;
            if *count == MIN_CROSSREFS && !seen.contains(parent.key.as_str()) {
                parents.push(parent);
            }
        }
        selected.extend(parents);
        Ok(selected)
    }
}

/// The values that decide the place of an entry, from the most significant one.
/// The title takes the place of the names in an entry without names.
#[derive(PartialEq, Eq, PartialOrd, Ord)]
struct Place<'a> {
    presort: String,
    names: Vec<[String; 4]>,
    second: String,
    third: String,
    key: &'a str,
}

fn place<'a>(key: &'a str, fields: &Fields, sort: Sort, f: &mut Fuel) -> Result<Place<'a>> {
    let get = |names: &[&str]| {
        let mut found = names.iter().filter_map(|name| fields.get(*name));
        found.next().map_or("", String::as_str)
    };
    let only = |first| vec![[first, String::new(), String::new(), String::new()]];
    let mut names = Vec::new();
    let people = get(&["sortname", "author", "editor", "translator"]);
    if !people.is_empty() {
        for name in Names::parse(people, f)?.people {
            names.push(name.sort_key(f)?);
        }
    }
    let title = collation(get(&["sorttitle", "title"]), f)?;
    if names.is_empty() {
        charge(f, title.len(), 1)?;
        names = only(title.clone());
    }
    let year = collation(get(&["sortyear", "year"]), f)?;
    let (second, third) = match sort {
        Sort::Nyt => (year, title),
        _ => (title, year),
    };
    let presort = match get(&["presort"]) {
        "" => "mm",
        stated => stated,
    };
    let presort = collation(presort, f)?;
    let sortkey = collation(get(&["sortkey"]), f)?;
    if !sortkey.is_empty() {
        return Ok(Place {
            presort,
            names: only(sortkey),
            second: String::new(),
            third: String::new(),
            key,
        });
    }
    Ok(Place {
        presort,
        names,
        second,
        third,
        key,
    })
}

fn write_entry(
    out: &mut String,
    key: &str,
    (entry_type, fields): &(String, Fields),
    f: &mut Fuel,
) -> Result<()> {
    out.push_str(&format!("  \\entry{{{key}}}{{{entry_type}}}{{}}\n"));
    let size = fields
        .values()
        .fold(256, |n: usize, v| n.saturating_add(v.len()));
    charge(f, size.saturating_add(fields.len().saturating_mul(96)), 4)?;
    f.step(fields.len().saturating_mul(512))?;
    let of = |wanted: Kind| fields.iter().filter(move |(name, _)| kind(name) == wanted);
    let more = |out: &mut String, name: &str, more: bool| {
        if more {
            out.push_str(&format!("    \\true{{more{name}}}\n"));
        }
    };
    for (name, value) in of(Kind::Names) {
        let names = Names::parse(value, f)?;
        out.push_str(&format!(
            "    \\name{{{name}}}{{{}}}{{}}{{",
            names.people.len()
        ));
        names.write(out);
        out.push_str("}\n");
        more(out, name, names.more);
    }
    for (name, value) in of(Kind::List) {
        let mut items = members(value);
        let others = items.len() > 1 && items.last() == Some(&"others");
        if others {
            items.pop();
        }
        out.push_str(&format!("    \\list{{{name}}}{{{}}}{{", items.len()));
        for item in items {
            out.push_str(&format!("{{{}}}", text(item, f)?));
        }
        out.push_str("}\n");
        more(out, name, others);
    }
    for (name, value) in fields {
        if matches!(kind(name), Kind::Text | Kind::Month) {
            let value = text(value, f)?;
            out.push_str(&format!("    \\field{{{name}}}{{{value}}}\n"));
        }
    }
    for (name, value) in of(Kind::Verbatim) {
        let value = verbatim(value)?;
        out.push_str(&format!(
            "    \\verb{{{name}}}\n    \\verb {value}\n    \\endverb\n"
        ));
    }
    for (_, value) in of(Kind::Keywords) {
        out.push_str(&format!("    \\keyw{{{}}}\n", text(value, f)?));
    }
    out.push_str("  \\endentry\n");
    Ok(())
}

pub(super) fn render(control: &str, inputs: &Inputs<'_>, f: &mut Fuel) -> Result<Output> {
    let Control {
        sort,
        sources,
        cites,
    } = read_control(control, f)?;
    let source = databases(sources.iter(), inputs, f)?;
    let (db, warnings) = read(&source, f)?;
    charge(f, db.entries().len(), 1024)?;
    let mut library = Library {
        by_key: BTreeMap::new(),
        unknown: unknown_fields(&source, f)?,
        resolved: BTreeMap::new(),
        warnings,
    };
    for entry in db.entries() {
        f.step(entry.key.len().saturating_mul(64))?;
        library.by_key.insert(&entry.key, entry);
    }
    let selected = library.select(&cites, &db, f)?;
    let mut rows = Vec::new();
    for entry in selected {
        check_key(&entry.key)?;
        check_key(&entry.kind)?;
        library.resolve(entry, f)?;
        let key = entry.key.as_str();
        let (_, fields) = library.resolved.get(key).ok_or(Error::Control)?;
        rows.push(place(key, fields, sort, f)?);
    }
    if sort != Sort::None {
        for row in &rows {
            let names = row.names.iter().flatten().map(String::len).sum::<usize>();
            let size = names + row.second.len() + row.third.len() + row.key.len();
            f.step(size.saturating_add(1).saturating_mul(64))?;
        }
        rows.sort_unstable();
    }
    let mut bbl = String::from("\\refsection{0}\n\\datalist[entry]{");
    bbl.push_str(match sort {
        Sort::Nty => "nty",
        Sort::Nyt => "nyt",
        Sort::None => "none",
    });
    bbl.push_str("}\n");
    for row in &rows {
        let record = library.resolved.get(row.key).ok_or(Error::Control)?;
        write_entry(&mut bbl, row.key, record, f)?;
    }
    bbl.push_str("\\enddatalist\n\\endrefsection\n\\endinput\n");
    Ok(Output {
        bbl,
        entries: rows.len(),
        warnings: library.warnings,
        log: Default::default(),
    })
}

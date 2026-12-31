mod biblatex;
mod control;
mod fields;
mod markup;
mod names;

use crate::{BudgetError, Error, Files, Fuel, Result, charge, origins::Member, path, scoped};
pub use biblatex::biblatex;
use std::collections::{BTreeMap, BTreeSet};
use weavon_bst::{self as bst, BstProgram, BstVm, Output, StandardStyle};

const MAX_BYTES: usize = 8 << 20;
const MAX_DEPTH: usize = 32;

/// The files that a bibliography program can read. A file that the job wrote
/// comes first, then a job file, then a package file.
pub(crate) struct Inputs<'a> {
    pub written: &'a Files,
    pub given: &'a Files,
    pub resources: &'a BTreeMap<String, Member>,
}

impl<'a> Inputs<'a> {
    fn get(&self, name: &str) -> Option<&'a str> {
        let local = self.written.get(name).or_else(|| self.given.get(name));
        local.map(String::as_str).or_else(|| {
            let member = self.resources.get(name)?;
            std::str::from_utf8(&member.data).ok()
        })
    }

    /// The bibliography that the auxiliary files of the job ask for.
    pub fn generate(&self, job: &str, f: &mut Fuel) -> Result<Option<Output>> {
        charge(f, job.len().saturating_add(4), 2)?;
        if let Some(control) = self.written.get(&format!("{job}.bcf")) {
            return scoped(f, |f| biblatex::render(control, self, f)).map(Some);
        }
        let aux = format!("{job}.aux");
        if self.written.contains_key(&aux) {
            return scoped(f, |f| self.bibtex(&aux, f));
        }
        Ok(None)
    }
}

/// An input that the bibliography program needs is absent or outside the
/// supported profile.
pub(crate) fn lacks_input(e: &Error) -> bool {
    use bst::Error::{MissingDatabase, MissingStyle, UnknownStyle};
    matches!(
        e,
        Error::Control | Error::Bibliography(MissingDatabase | MissingStyle | UnknownStyle)
    )
}

fn consume(left: &mut usize, n: usize) -> Result<()> {
    *left = left.checked_sub(n).ok_or(BudgetError::BytesExhausted)?;
    Ok(())
}

fn databases<'a>(
    names: impl Iterator<Item = &'a String>,
    inputs: &Inputs<'_>,
    f: &mut Fuel,
) -> Result<String> {
    let mut source = String::new();
    let mut left = MAX_BYTES;
    for name in names {
        path(name)?;
        charge(f, 1, 1024)?;
        let key = if name.ends_with(".bib") {
            name.clone()
        } else {
            format!("{name}.bib")
        };
        let s = inputs.get(&key).ok_or(bst::Error::MissingDatabase)?;
        consume(&mut left, s.len().saturating_add(1))?;
        charge(f, s.len().saturating_add(1), 3)?;
        source.push_str(s);
        source.push('\n');
    }
    if source.is_empty() {
        return Err(bst::Error::MissingDatabase.into());
    }
    Ok(source)
}

/// The BibTeX commands of an auxiliary file, as the byte offset, the name and
/// the argument.
///
/// A command starts a line or follows a complete command. Any other text, such
/// as a section title that names `\input`, is data.
struct Commands<'a> {
    text: &'a str,
    at: usize,
}

impl<'a> Iterator for Commands<'a> {
    type Item = (usize, &'a str, &'a str);

    fn next(&mut self) -> Option<Self::Item> {
        while self.at < self.text.len() {
            let at = self.at;
            let rest = &self.text[at..];
            let word = rest.strip_prefix('\\').map_or("", |s| {
                let end = s.find(|c: char| !c.is_ascii_alphabetic() && c != '@');
                &s[..end.unwrap_or(s.len())]
            });
            if matches!(
                word,
                "citation" | "bibdata" | "bibstyle" | "@input" | "input"
            ) {
                let tail = rest[1 + word.len()..].trim_start_matches([' ', '\t']);
                let argument = tail.strip_prefix('{').and_then(|s| s.split_once('}'));
                if let Some((argument, after)) = argument {
                    self.at = self.text.len() - after.len();
                    return Some((at, word, argument.trim()));
                }
            }
            let line = rest.find(['\r', '\n']).map_or(rest.len(), |i| i + 1);
            self.at = at + line;
        }
        None
    }
}

/// Spells each `\input` command as `\@input`, the only form that BibTeX reads.
fn normalize(text: &str) -> String {
    let mut out = String::new();
    let mut copied = 0;
    for (at, word, _) in (Commands { text, at: 0 }) {
        if word == "input" {
            out.push_str(&text[copied..at]);
            out.push_str("\\@");
            copied = at + 1;
        }
    }
    out.push_str(&text[copied..]);
    out
}

fn visit_aux(
    name: &str,
    files: &Files,
    active: &mut BTreeSet<String>,
    left: &mut usize,
    f: &mut Fuel,
) -> Result<()> {
    if active.len() >= MAX_DEPTH {
        return Err(BudgetError::DepthExceeded.into());
    }
    path(name)?;
    charge(f, 1, 1024)?;
    if !name.ends_with(".aux") {
        return Err(Error::InvalidPath);
    }
    if !active.insert(name.to_string()) {
        return Err(bst::Error::InputCycle.into());
    }
    let text = files.get(name).ok_or(bst::Error::MissingInput)?;
    consume(left, text.len())?;
    f.step(text.len())?;
    for (_, word, child) in (Commands { text, at: 0 }) {
        if word == "@input" {
            scoped(f, |f| visit_aux(child, files, active, left, f))?;
        }
    }
    active.remove(name);
    Ok(())
}

fn require_citations(aux: &bst::Aux, db: &bst::Database, f: &mut Fuel) -> Result<()> {
    for key in &aux.citations[..] {
        if key == "*" {
            continue;
        }
        let mut found = false;
        for entry in db.entries() {
            f.step(key.len().saturating_add(1))?;
            if entry.key.eq_ignore_ascii_case(key) {
                found = true;
                break;
            }
        }
        if !found {
            return Err(Error::MissingCitation);
        }
    }
    Ok(())
}

/// Runs BibTeX on the auxiliary file `root`.
///
/// A database or a style comes from `auxiliary` first and then from `files`. A
/// style file replaces the built-in style with the same name.
pub fn bibtex(
    root: &str,
    auxiliary: &Files,
    files: &Files,
    f: &mut Fuel,
) -> Result<Option<Output>> {
    let inputs = Inputs {
        written: auxiliary,
        given: files,
        resources: &BTreeMap::new(),
    };
    scoped(f, |f| inputs.bibtex(root, f))
}

impl Inputs<'_> {
    fn bibtex(&self, root: &str, f: &mut Fuel) -> Result<Option<Output>> {
        let mut normalized = Files::new();
        let mut left = MAX_BYTES;
        for (name, data) in self.written {
            if !name.ends_with(".aux") {
                continue;
            }
            path(name)?;
            consume(&mut left, data.len())?;
            charge(f, 1, 1536)?;
            charge(f, data.len(), 4)?;
            normalized.insert(name.clone(), normalize(data));
        }
        let mut traversal = MAX_BYTES;
        visit_aux(root, &normalized, &mut BTreeSet::new(), &mut traversal, f)?;
        charge(f, normalized.len(), 64)?;
        let list: Vec<_> = normalized
            .iter()
            .map(|(n, d)| (n.as_str(), d.as_str()))
            .collect();
        let source = normalized.get(root).ok_or(bst::Error::MissingInput)?;
        let aux = bst::parse_aux_with(source, &list, f)?;
        if aux.databases.is_empty() && aux.style.is_none() {
            return Ok(None);
        }
        let style = aux.style.as_deref().ok_or(bst::Error::MissingStyle)?;
        path(style)?;
        let source = databases(aux.databases.iter(), self, f)?;
        charge(f, 1, 1024)?;
        let style = style.strip_suffix(".bst").unwrap_or(style);
        let program = match (self.get(&format!("{style}.bst")), style) {
            (Some(text), _) => text,
            (None, "plain") => StandardStyle::Plain.source(),
            (None, "unsrt") => StandardStyle::Unsrt.source(),
            (None, "alpha") => StandardStyle::Alpha.source(),
            (None, "abbrv") => StandardStyle::Abbrv.source(),
            (None, _) => return Err(bst::Error::UnknownStyle.into()),
        };
        if program.len() > MAX_BYTES {
            return Err(BudgetError::BytesExhausted.into());
        }
        let program = BstProgram::parse(program, f)?;
        require_citations(&aux, &program.parse_bib(&source, f)?, f)?;
        Ok(Some(BstVm::new(&program).run(&aux, &source, f)?))
    }
}

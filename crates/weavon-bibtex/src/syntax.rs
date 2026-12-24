use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;
use weavon_ast::{SortCold as _, slicing::SliceExt as _};

use crate::CrateResult as Result;
use weavon_core::{Context, Error, Limits};

use crate::{EndOfInput, Locations, charge, depth_error, diagnostic};

/// The number of keys that a linear search can read without an index.
const SEARCH_LIMIT: usize = 32;

#[derive(Clone, Default)]
pub(crate) struct Values {
    items: Vec<(String, Arc<str>)>,
    /// The place of each key, when there are more than [`SEARCH_LIMIT`] keys.
    places: HashMap<String, usize>,
}

impl Values {
    fn place(&self, key: &str) -> Option<usize> {
        if self.places.is_empty() {
            self.items.iter().position(|(k, _)| k == key)
        } else {
            self.places.get(key).copied()
        }
    }

    pub(crate) fn get(&self, key: &str) -> Option<&Arc<str>> {
        Some(&self.items.get(self.place(key)?)?.1)
    }

    fn insert(&mut self, key: String, value: Arc<str>) {
        let place = self.place(&key);
        if let Some((_, existing)) = place.and_then(|place| self.items.get_mut(place)) {
            *existing = value;
            return;
        }
        self.items.push((key, value));
        if self.items.len() > SEARCH_LIMIT {
            let indexed = self.places.len();
            for (place, (key, _)) in self.items.iter().enumerate().skip(indexed) {
                self.places.insert(key.clone(), place);
            }
        }
    }

    pub(crate) fn values(&self) -> impl Iterator<Item = &Arc<str>> {
        self.items.iter().map(|(_, v)| v)
    }
}

impl<'a> IntoIterator for &'a Values {
    type Item = (&'a String, &'a Arc<str>);
    type IntoIter = std::iter::Map<
        std::slice::Iter<'a, (String, Arc<str>)>,
        fn(&'a (String, Arc<str>)) -> (&'a String, &'a Arc<str>),
    >;
    fn into_iter(self) -> Self::IntoIter {
        self.items.iter().map(|(k, v)| (k, v))
    }
}

pub(crate) struct Entry {
    pub kind: String,
    pub id: String,
    pub fields: Values,
    pub place: Range<usize>,
}

struct Parser<'a> {
    text: &'a str,
    offset: usize,
    bindings: Values,
    budget: u64,
    max_depth: usize,
    locations: &'a Locations<'a>,
}

pub(crate) fn parse(
    text: &str,
    limits: &Limits,
    latex: bool,
    locations: &Locations<'_>,
    context: &Context,
) -> Result<(Vec<Entry>, u64)> {
    let budget = (text.len() as u64)
        .saturating_mul(16)
        .saturating_add(1024 * 1024)
        .min(limits.max_input_size);
    let mut parser = Parser {
        text,
        offset: text.len() - text.trim_start_matches('\u{feff}').len(),
        bindings: Values::default(),
        budget,
        max_depth: limits.max_nesting_depth,
        locations,
    };
    let mut entries = Vec::new();
    while let Some(at) = parser.rest().find(['%', '@']) {
        parser.offset += at;
        if parser.eat('%') {
            parser.comment();
            continue;
        }
        crate::check_deadline(context)?;
        let start = parser.offset;
        parser.pop();
        if let Some((kind, id, fields)) = parser.entry()? {
            entries.push(Entry {
                kind,
                id,
                fields,
                place: start..parser.offset,
            });
        }
    }
    inherit(
        &mut entries,
        latex,
        limits.max_nesting_depth,
        &mut parser.budget,
    )?;
    Ok((entries, parser.budget))
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        weavon_core::shared::str_from(self.text, self.offset)
    }

    fn peek(&self) -> Option<char> {
        match self.text.as_bytes().get(self.offset) {
            Some(&byte) if byte.is_ascii() => Some(char::from(byte)),
            _ => self.rest().chars().next(),
        }
    }

    fn pop(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.offset += c.len_utf8();
        Some(c)
    }

    fn comment(&mut self) {
        let rest = self.rest();
        self.offset += rest.find('\n').unwrap_or(rest.len());
    }

    fn space(&mut self) {
        loop {
            match self.peek() {
                Some(c) if c.is_whitespace() => {
                    self.pop();
                }
                Some('%') => self.comment(),
                _ => break,
            }
        }
    }

    fn error(&self, expected: Option<&str>) -> crate::BoxError {
        diagnostic(
            self.text,
            self.offset,
            expected,
            self.locations,
            EndOfInput::Bib,
        )
    }

    fn eat(&mut self, c: char) -> bool {
        if self.peek() == Some(c) {
            self.pop();
            true
        } else {
            false
        }
    }

    fn require(&mut self, c: char) -> Result<()> {
        if self.eat(c) {
            Ok(())
        } else {
            Err(self.error(None))
        }
    }

    fn token(&mut self, excluded: &str) -> Result<&str> {
        let start = self.offset;
        while self.peek().is_some_and(|c| {
            c.is_ascii_alphanumeric() || !c.is_whitespace() && !excluded.contains(c)
        }) {
            self.pop();
        }
        if self.offset == start {
            return Err(self.error(None));
        }
        Ok(weavon_core::shared::str_range(
            self.text,
            start,
            self.offset,
        ))
    }

    fn identifier(&mut self) -> Result<&str> {
        self.token("{},=#()\"%@")
    }

    fn entry(&mut self) -> Result<Option<(String, String, Values)>> {
        self.space();
        let kind = self.identifier()?.to_lowercase();
        self.space();
        self.require('{')?;
        if kind == "comment" {
            self.group('}', false, &mut String::new())?;
            return Ok(None);
        }
        self.space();
        match kind.as_str() {
            "preamble" => {
                self.value(false)?;
                self.eat(',');
                self.space();
                self.require('}')?;
                return Ok(None);
            }
            "string" => {
                let start = self.offset;
                if self.binding()? {
                    return Ok(None);
                }
                self.offset = start;
            }
            _ => {}
        }
        let id = self.token("{},\"#%")?.to_owned();
        self.space();
        self.require(',')?;
        let mut fields = Values::default();
        loop {
            self.space();
            if self.eat('}') {
                break;
            }
            let key = self.identifier()?.to_lowercase();
            self.space();
            self.require('=')?;
            let value = self.value(weavon_ast::is_name!(
                key.as_str(),
                "url" | "doi" | "file" | "eprint"
            ))?;
            fields.insert(key, value);
            if self.eat('}') {
                break;
            }
            self.require(',')?;
        }
        Ok(Some((kind, id, fields)))
    }

    fn binding(&mut self) -> Result<bool> {
        let key = self.identifier()?.to_lowercase();
        self.space();
        self.require('=')?;
        let value = self.value(false)?;
        if !self.eat('}') {
            return Ok(false);
        }
        self.bindings.insert(key, value);
        Ok(true)
    }

    fn value(&mut self, literal: bool) -> Result<Arc<str>> {
        let mut out = String::new();
        loop {
            self.space();
            match self.peek() {
                Some(c @ ('{' | '"')) => {
                    self.pop();
                    self.group(if c == '{' { '}' } else { '"' }, literal, &mut out)?;
                }
                _ => {
                    let token = self.identifier()?.to_lowercase();
                    let part = self
                        .bindings
                        .get(&token)
                        .map_or(token.as_str(), AsRef::as_ref);
                    charge(&mut self.budget, part.len())?;
                    out.push_str(part);
                }
            }
            self.space();
            if !self.eat('#') {
                return Ok(out.into());
            }
        }
    }

    fn group(&mut self, end: char, literal: bool, out: &mut String) -> Result<()> {
        let mut depth = 0;
        loop {
            let rest = self.rest();
            let special = |byte: u8| matches!(byte, b'%' | b'{' | b'}' | b'\\' | b'"');
            let plain = rest.bytes().position(special).unwrap_or(rest.len());
            charge(&mut self.budget, plain)?;
            out.push_str(rest.at(..plain));
            self.offset += plain;
            let Some(c) = self.peek() else {
                return Err(self.error(None));
            };
            if c == end && depth == 0 {
                self.pop();
                return Ok(());
            }
            self.pop();
            match c {
                '%' if !literal => {
                    self.comment();
                    continue;
                }
                '{' => {
                    depth += 1;
                    if depth > self.max_depth {
                        return Err(depth_error());
                    }
                }
                '}' if depth > 0 => depth -= 1,
                '\\' => {
                    if let Some(next) = self
                        .peek()
                        .filter(|&next| next == end || matches!(next, '%' | '{' | '}' | '\\'))
                    {
                        self.pop();
                        charge(&mut self.budget, 2)?;
                        out.push(c);
                        out.push(next);
                        continue;
                    }
                }
                _ => {}
            }
            charge(&mut self.budget, c.len_utf8())?;
            out.push(c);
        }
    }
}

struct Frame {
    index: usize,
    parents: std::vec::IntoIter<(usize, bool)>,
    height: usize,
    fields: Values,
}

/// An entry that has the fields of its parents.
struct Complete {
    height: usize,
    /// The fields of an entry that names a parent.
    fields: Option<Values>,
}

const PARENT_KEYS: [&str; 2] = ["crossref", "xdata"];

fn inherit(entries: &mut [Entry], latex: bool, max_depth: usize, budget: &mut u64) -> Result<()> {
    let mut completed: Vec<Option<Complete>> = entries
        .iter()
        .map(|entry| {
            let alone = (PARENT_KEYS.iter()).all(|key| entry.fields.get(key).is_none());
            alone.then_some(Complete {
                height: 1,
                fields: None,
            })
        })
        .collect();
    if completed.iter().all(Option::is_some) {
        return Ok(());
    }
    // The last of the entries with the same identifier is the parent.
    let ids = entries.iter().map(|entry| entry.id.as_str());
    let mut by_id: Vec<(&str, usize)> = ids.zip(0..).collect();
    by_id.sort_cold_by(|a, b| a.0.cmp(b.0).then(b.1.cmp(&a.1)));
    by_id.dedup_by_key(|entry| entry.0);
    let frame = |index: usize, budget: &mut u64| -> Result<Frame> {
        let fields = &entries[index].fields;
        let mut parents = Vec::new();
        for key in PARENT_KEYS {
            if let Some(ids) = fields.get(key) {
                for id in ids.split(',') {
                    charge(budget, id.len().saturating_add(1))?;
                    let target = id.trim();
                    if let Ok(slot) = by_id.binary_search_by_key(&target, |&(k, _)| k) {
                        parents.push((by_id[slot].1, key == "crossref"));
                    }
                }
            }
        }
        Ok(Frame {
            index,
            parents: parents.into_iter(),
            height: 1,
            fields: Values::default(),
        })
    };
    let mut active = vec![false; entries.len()];
    for index in 0..entries.len() {
        if completed.at(index).is_some() {
            continue;
        }
        *active.at_mut(index) = true;
        let mut path = vec![frame(index, budget)?];
        while let Some(current) = path.last_mut() {
            if let Some(&(parent, crossref)) = current.parents.as_slice().first() {
                if let Some(complete) = completed.at(parent) {
                    let own = &entries.at(parent).fields;
                    let fields = complete.fields.as_ref().unwrap_or(own);
                    current.height = current.height.max(complete.height + 1);
                    if current.height > max_depth {
                        return Err(depth_error());
                    }
                    current.parents.next();
                    for (key, value) in fields {
                        if weavon_ast::is_name!(key.as_str(), "crossref" | "xref" | "xdata")
                            || latex && weavon_ast::is_name!(key.as_str(), "options" | "ids")
                        {
                            continue;
                        }
                        if latex
                            && crossref
                            && key == "shorttitle"
                            && entries.at(current.index).kind != entries.at(parent).kind
                        {
                            continue;
                        }
                        if latex
                            && crossref
                            && key == "author"
                            && matches!(entries[parent].kind.as_str(), "book" | "mvbook")
                            && weavon_ast::is_name!(
                                entries[current.index].kind.as_str(),
                                "book" | "inbook" | "bookinbook" | "suppbook"
                            )
                        {
                            charge(budget, "bookauthor".len().saturating_add(value.len()))?;
                            if current.fields.get("bookauthor").is_none() {
                                let author = Arc::clone(value);
                                current.fields.insert("bookauthor".into(), author);
                            }
                        }
                        let key = if latex && crossref {
                            inherited_key(&entries[current.index].kind, &entries[parent].kind, key)
                        } else {
                            key
                        };
                        charge(budget, key.len().saturating_add(value.len()))?;
                        current.fields.insert(key.into(), Arc::clone(value));
                    }
                } else {
                    if active.copy_at(parent) {
                        return Err(crate::BoxError::from(Error::App(
                            weavon_core::shared::text_from(
                                "the bibliography has an inheritance cycle",
                            ),
                        )));
                    }
                    *active.at_mut(parent) = true;
                    if path.len() >= max_depth {
                        return Err(depth_error());
                    }
                    path.push(frame(parent, budget)?);
                }
            } else if let Some(mut finished) = path.pop() {
                for (key, value) in &entries.at(finished.index).fields {
                    finished.fields.insert(key.clone(), Arc::clone(value));
                }
                *active.at_mut(finished.index) = false;
                *completed.at_mut(finished.index) = Some(Complete {
                    height: finished.height,
                    fields: Some(finished.fields),
                });
            }
        }
    }
    for (entry, complete) in entries.iter_mut().zip(completed) {
        if let Some(fields) = complete.and_then(|complete| complete.fields) {
            entry.fields = fields;
        }
    }
    Ok(())
}

fn inherited_key<'a>(child: &str, parent: &str, key: &'a str) -> &'a str {
    if weavon_ast::is_name!(
        child,
        "inbook"
            | "incollection"
            | "inreference"
            | "inproceedings"
            | "bookinbook"
            | "suppbook"
            | "suppcollection"
    ) && weavon_ast::is_name!(parent, "book" | "collection" | "reference" | "proceedings")
    {
        weavon_ast::match_name! { key,
            "title" => "booktitle",
            "subtitle" => "booksubtitle",
            "titleaddon" => "booktitleaddon",
            _ => key,
        }
    } else if weavon_ast::is_name!(
        parent,
        "mvbook" | "mvcollection" | "mvproceedings" | "mvreference"
    ) {
        weavon_ast::match_name! { key,
            "title" => "maintitle",
            "subtitle" => "mainsubtitle",
            "titleaddon" => "maintitleaddon",
            _ => key,
        }
    } else if parent == "periodical" && matches!(child, "article" | "suppperiodical") {
        match key {
            "title" => "journaltitle",
            "subtitle" => "journalsubtitle",
            _ => key,
        }
    } else {
        key
    }
}

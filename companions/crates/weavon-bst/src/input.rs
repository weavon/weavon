use super::*;
use core::cmp::Ordering;

#[derive(Debug, Default)]
pub struct Aux {
    pub citations: BoundedVec<String>,
    pub databases: BoundedVec<String>,
    pub style: Option<String>,
}

pub fn parse_aux(source: &str, fuel: &mut Fuel) -> Result<Aux> {
    parse_aux_with(source, &[], fuel)
}

/// Resolve input names exclusively against the supplied auxiliary files.
pub fn parse_aux_with(source: &str, files: &[(&str, &str)], fuel: &mut Fuel) -> Result<Aux> {
    scoped(fuel, |f| {
        let mut aux = Aux::default();
        let mut stack = BoundedVec::new();
        let mut file_id = None;
        let mut text = source;
        let mut pos = 0;
        f.enter()?;
        f.step(text.len())?;
        loop {
            f.step(1)?;
            if pos == text.len() {
                let Some((id, t, p)) = stack.pop() else { break };
                f.leave()?;
                (file_id, text, pos) = (id, t, p);
                continue;
            }
            let cmd = text[pos..].strip_prefix('\\').map_or("", |rest| {
                let len = rest
                    .bytes()
                    .take_while(|b| b.is_ascii_alphabetic() || *b == b'@')
                    .count();
                &rest[..len]
            });
            if !matches!(cmd, "citation" | "bibdata" | "bibstyle" | "@input") {
                pos += text[pos..]
                    .find(['\r', '\n'])
                    .map_or(text.len() - pos, |i| i + 1);
                continue;
            }
            let start = pos + 1;
            pos = start + cmd.len();
            let mut tail = text[pos..].trim_start_matches([' ', '\t']);
            tail = tail.strip_prefix('{').ok_or(Error::Aux(pos))?;
            let end = tail.find('}').ok_or(Error::Aux(pos))?;
            pos = text.len() - tail.len() + end + 1;
            if end == 0 && cmd == "citation" {
                continue;
            }
            if tail[..end].contains(['\r', '\n']) {
                return Err(Error::Aux(start));
            }
            let body = tail[..end].trim();
            if body.is_empty() || body.contains(['{', '\\']) {
                return Err(Error::Aux(start));
            }
            match cmd {
                "@input" => {
                    let mut found = None;
                    for (i, &(path, file)) in files.iter().enumerate() {
                        f.step(1 + path.len().min(body.len()))?;
                        if path == body {
                            found = Some((i, file));
                            break;
                        }
                    }
                    let (id, child) = found.ok_or(Error::MissingInput)?;
                    f.step(stack.len() + 1)?;
                    if file_id == Some(id)
                        || stack.iter().any(|&(ancestor, _, _)| ancestor == Some(id))
                    {
                        return Err(Error::InputCycle);
                    }
                    f.enter()?;
                    f.step(child.len())?;
                    stack.push((file_id, text, pos), f)?;
                    (file_id, text, pos) = (Some(id), child, 0);
                }
                "bibstyle" => {
                    if aux.style.is_some() || body.contains(',') {
                        return Err(Error::Aux(start));
                    }
                    aux.style = Some(copy(body, f)?);
                }
                _ => {
                    let list = if cmd == "citation" {
                        &mut aux.citations
                    } else {
                        &mut aux.databases
                    };
                    'items: for key in body.split(',').map(str::trim) {
                        if key.is_empty() || key.contains(char::is_whitespace) {
                            return Err(Error::Aux(start));
                        }
                        for old in list.iter() {
                            if equal(old, key, f)? {
                                continue 'items;
                            }
                        }
                        list.push(copy(key, f)?, f)?;
                    }
                }
            }
        }
        Ok(aux)
    })
}

type Fields = BoundedVec<(String, String)>;

#[derive(Debug)]
pub struct Entry {
    pub key: String,
    pub kind: String,
    fields: Fields,
}

impl Entry {
    pub fn field(&self, name: &str) -> Option<&str> {
        self.fields
            .iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(name))
            .map(|(_, v)| v.as_str())
    }

    pub(crate) fn lookup(&self, name: &str, f: &mut Fuel) -> Result<Option<&str>> {
        for (k, v) in self.fields.iter() {
            if equal(k, name, f)? {
                return Ok(Some(v));
            }
        }
        Ok(None)
    }
}

#[derive(Debug, Default)]
pub struct Database {
    entries: BoundedVec<Entry>,
    keys: BoundedVec<usize>,
    pub preamble: String,
    pub(crate) warnings: BoundedVec<String>,
}

fn folded(a: &str, b: &str) -> Ordering {
    a.bytes()
        .map(|b| b.to_ascii_lowercase())
        .cmp(b.bytes().map(|b| b.to_ascii_lowercase()))
}

pub(crate) struct Selection<'a> {
    pub order: BoundedVec<usize>,
    pub keys: BoundedVec<Option<&'a str>>,
}

impl Database {
    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    fn index(&mut self, offsets: BoundedVec<usize>, merge: bool, f: &mut Fuel) -> Result<()> {
        let rounds = self
            .keys
            .len()
            .checked_ilog2()
            .map_or(1, |x| x as usize + 2);
        for row in self.entries.iter() {
            f.step((row.key.len() + 1).saturating_mul(rounds))?;
        }
        self.keys.sort_unstable_by(|&a, &b| {
            folded(&self.entries[a].key, &self.entries[b].key).then(a.cmp(&b))
        });
        let mut unique = 0;
        for i in 0..self.keys.len() {
            let idx = self.keys[i];
            if unique > 0 {
                let first = &self.entries[self.keys[unique - 1]].key;
                let key = &self.entries[idx].key;
                if equal(first, key, f)? {
                    if !merge && first != key {
                        return Err(Error::DuplicateKey(offsets[idx]));
                    }
                    continue;
                }
            }
            self.keys.swap(unique, i);
            unique += 1;
        }
        if unique == self.keys.len() {
            return Ok(());
        }
        let (kept, duplicates) = self.keys.split_at_mut(unique);
        f.step(duplicates.len().saturating_mul(rounds))?;
        duplicates.sort_unstable();
        let mut duplicates = duplicates.iter().copied().peekable();
        let mut positions = offsets;
        let mut next = 0;
        for (i, position) in positions.iter_mut().enumerate() {
            f.step(1)?;
            if duplicates.next_if_eq(&i).is_some() {
                warn(
                    &mut self.warnings,
                    &["Duplicate entry ", &self.entries[i].key],
                    f,
                )?;
            } else {
                self.entries.swap(next, i);
                *position = next;
                next += 1;
            }
        }
        for i in kept {
            *i = positions[*i];
        }
        while self.keys.len() > unique {
            self.keys.pop();
            self.entries.pop();
        }
        Ok(())
    }

    pub(crate) fn find(&self, key: &str, f: &mut Fuel) -> Result<Option<usize>> {
        let rounds = self
            .keys
            .len()
            .checked_ilog2()
            .map_or(1, |x| x as usize + 2);
        f.step((key.len() + 1).saturating_mul(rounds))?;
        Ok(self
            .keys
            .binary_search_by(|&i| folded(&self.entries[i].key, key))
            .ok()
            .map(|i| self.keys[i]))
    }

    pub(crate) fn select<'a>(
        &'a self,
        aux: &'a Aux,
        min: usize,
        warnings: &mut BoundedVec<String>,
        f: &mut Fuel,
    ) -> Result<Selection<'a>> {
        let mut order = BoundedVec::new();
        let mut keys = BoundedVec::new();
        let mut counts = BoundedVec::new();
        keys.try_reserve_exact(self.entries.len(), f)?;
        counts.try_reserve_exact(self.entries.len(), f)?;
        for _ in self.entries.iter() {
            f.step(1)?;
            keys.push(None, f)?;
            counts.push(0usize, f)?;
        }
        for key in aux.citations.iter() {
            f.step(1)?;
            if key == "*" {
                for (i, spelling) in keys.iter_mut().enumerate() {
                    f.step(1)?;
                    if spelling.is_none() {
                        order.push(i, f)?;
                        *spelling = Some(self.entries[i].key.as_str());
                    }
                }
            } else if let Some(i) = self.find(key, f)? {
                if keys[i].is_none() {
                    order.push(i, f)?;
                }
                keys[i] = Some(key.as_str());
            } else {
                warn(warnings, &["Missing citation ", key], f)?;
            }
        }
        let mut parents = BoundedVec::new();
        for &i in order.iter() {
            f.step(1)?;
            if let Some(k) = self.entries[i].lookup("crossref", f)?
                && let Some(p) = self.find(k, f)?
                && keys[p].is_none()
            {
                if counts[p] == 0 {
                    parents.push(p, f)?;
                }
                counts[p] += 1;
            }
        }
        for &i in parents.iter() {
            f.step(1)?;
            if counts[i] >= min {
                order.push(i, f)?;
                keys[i] = Some(self.entries[i].key.as_str());
            }
        }
        Ok(Selection { order, keys })
    }
}

struct Reader<'a> {
    input: &'a str,
    pos: usize,
    definitions: Fields,
    warnings: BoundedVec<String>,
    macros: &'a [(&'a str, &'a str)],
}

impl<'a> Reader<'a> {
    fn rest(&self) -> &'a str {
        &self.input[self.pos..]
    }

    fn space(&mut self) {
        self.pos = self.input.len() - self.rest().trim_start().len();
    }

    fn take(&mut self, c: char) -> bool {
        self.space();
        if self.rest().starts_with(c) {
            self.pos += c.len_utf8();
            true
        } else {
            false
        }
    }

    fn require(&mut self, c: char) -> Result<()> {
        if self.take(c) {
            Ok(())
        } else {
            Err(Error::Bib(self.pos))
        }
    }

    fn word(&mut self) -> Result<&'a str> {
        self.space();
        let start = self.pos;
        let len = self
            .rest()
            .split_once(|c: char| c.is_whitespace() || "{}()=,#\"%".contains(c))
            .map_or(self.rest().len(), |(word, _)| word.len());
        if len == 0 {
            return Err(Error::Bib(start));
        }
        self.pos += len;
        Ok(&self.input[start..self.pos])
    }

    fn delimited(&mut self, close: char, f: &mut Fuel) -> Result<&'a str> {
        let start = self.pos;
        let base = f.depth();
        for (i, c) in self.rest().char_indices() {
            if c == close && f.depth() == base {
                self.pos = start + i + 1;
                return Ok(&self.input[start..start + i]);
            }
            if c == '{' {
                f.enter()?;
            } else if c == '}' {
                if f.depth() == base {
                    return Err(Error::Bib(start + i));
                }
                f.leave()?;
            }
        }
        Err(Error::Bib(start))
    }

    fn value(&mut self, f: &mut Fuel) -> Result<String> {
        let mut out = String::new();
        loop {
            f.step(1)?;
            let raw = if self.take('{') {
                self.delimited('}', f)?
            } else if self.take('"') {
                self.delimited('"', f)?
            } else {
                let key = self.word()?;
                if key.as_bytes()[0].is_ascii_digit() {
                    if !key.bytes().all(|c| c.is_ascii_digit()) {
                        return Err(Error::Bib(self.pos));
                    }
                    key
                } else {
                    let mut value = None;
                    for (name, val) in self.definitions.iter().rev() {
                        if equal(name, key, f)? {
                            value = Some(val.as_str());
                            break;
                        }
                    }
                    if value.is_none() {
                        for &(name, val) in self.macros {
                            if equal(name, key, f)? {
                                value = Some(val);
                                break;
                            }
                        }
                    }
                    if let Some(text) = value {
                        text
                    } else {
                        warn(&mut self.warnings, &["Undefined string macro ", key], f)?;
                        ""
                    }
                }
            };
            f.step(raw.len())?;
            for c in raw.chars() {
                if c.is_ascii_whitespace() {
                    if !out.ends_with(' ') {
                        put(&mut out, ' ', f)?;
                    }
                } else {
                    put(&mut out, c, f)?;
                }
            }
            if !self.take('#') {
                break;
            }
        }
        Ok(out)
    }

    fn read(mut self, merge: bool, f: &mut Fuel) -> Result<Database> {
        let mut db = Database::default();
        let mut offsets = BoundedVec::new();
        while let Some(n) = self.rest().find('@') {
            self.pos += n + 1;
            f.step(1)?;
            let mut kind = copy(self.word()?, f)?;
            kind.make_ascii_lowercase();
            if kind == "comment" {
                continue;
            }
            let close = if self.take('{') {
                '}'
            } else if self.take('(') {
                ')'
            } else {
                return Err(Error::Bib(self.pos));
            };
            f.enter()?;
            match kind.as_str() {
                "string" => {
                    let name = self.word()?;
                    if name.as_bytes()[0].is_ascii_digit() {
                        return Err(Error::Bib(self.pos - name.len()));
                    }
                    let key = copy(name, f)?;
                    self.require('=')?;
                    let value = self.value(f)?;
                    self.definitions.push((key, value), f)?;
                    self.take(',');
                    self.require(close)?;
                }
                "preamble" => {
                    let value = self.value(f)?;
                    append(&mut db.preamble, &value, f)?;
                    self.take(',');
                    self.require(close)?;
                }
                _ => {
                    self.space();
                    offsets.push(self.pos, f)?;
                    let end = self
                        .rest()
                        .find(|c: char| c == ',' || c == close || c.is_whitespace())
                        .filter(|&n| n > 0)
                        .ok_or(Error::Bib(self.pos))?;
                    let key = copy(&self.rest()[..end], f)?;
                    self.pos += end;
                    let mut fields = Fields::new();
                    'fields: while !self.take(close) {
                        self.require(',')?;
                        if self.take(close) {
                            break;
                        }
                        let mut field = copy(self.word()?, f)?;
                        field.make_ascii_lowercase();
                        self.require('=')?;
                        let mut value = self.value(f)?;
                        if value.ends_with(' ') {
                            value.pop();
                        }
                        if value.starts_with(' ') {
                            value.remove(0);
                        }
                        for (name, _) in fields.iter() {
                            if equal(name, &field, f)? {
                                warn(
                                    &mut self.warnings,
                                    &["Duplicate field ", &field, " in ", &key],
                                    f,
                                )?;
                                continue 'fields;
                            }
                        }
                        fields.push((field, value), f)?;
                    }
                    db.keys.push(db.entries.len(), f)?;
                    db.entries.push(Entry { kind, key, fields }, f)?;
                }
            }
            f.leave()?;
        }
        db.warnings = self.warnings;
        db.index(offsets, merge, f)?;
        Ok(db)
    }
}

pub(crate) fn read_bib(
    source: &str,
    macros: &[(&str, &str)],
    merge: bool,
    f: &mut Fuel,
) -> Result<Database> {
    f.step(source.len())?;
    scoped(f, |f| {
        Reader {
            input: source,
            pos: 0,
            definitions: Fields::new(),
            warnings: BoundedVec::new(),
            macros,
        }
        .read(merge, f)
    })
}

/// Read a standalone database. Use the program's parser to expand style macros.
pub fn parse_bib(source: &str, f: &mut Fuel) -> Result<Database> {
    read_bib(source, &[], false, f)
}

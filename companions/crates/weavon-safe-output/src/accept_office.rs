use crate::{
    Assets,
    GrammarId::{self, *},
    accept_zip::{Entry, directory},
    artifact,
    cursor::{Cursor, Error, Parse, ensure, filled},
    embedded,
    grammar::{Rules, acyclic, decimal, fields, within},
    xml::{Lexer, Tag, Token},
};
use core::ops::Range;
use weavon_base::{BoundedVec, Fuel};

const COMMON: &str = include_str!("../grammar/office.txt");
const FORBIDDEN: [char; 8] = ['[', ']', ':', '*', '?', '/', '\\', '\''];
const SUFFIXES: [char; 4] = ['*', '+', '!', '^'];
const UNIT: &str = "\0";
const MARKS: [char; 6] = ['+', '~', '-', '^', '<', '@'];
const RELATION: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/";

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Role {
    Count,
    Each,
    Define,
    Expect,
    Refer,
    Back,
    Index,
}

type Key = (usize, &'static str);

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Fact<'a> {
    key: Key,
    value: &'a str,
    role: Role,
    order: usize,
    at: usize,
}

#[derive(Default)]
struct Frame<'a> {
    name: &'a str,
    groups: &'static str,
    seen: u64,
    children: u64,
    expected: Option<u64>,
    next: u64,
    own: Range<usize>,
}

impl Frame<'_> {
    fn admit(&mut self, name: &str) -> Option<&'static str> {
        loop {
            let (group, rest) = self.groups.split_once(' ').unwrap_or((self.groups, ""));
            if group.is_empty() || group.starts_with('#') {
                return None;
            }
            let names = group.trim_end_matches(SUFFIXES);
            let hit = names.split('|').find(|n| n.split('/').next() == Some(name));
            if hit.is_some() && (self.seen == 0 || group.ends_with(['*', '+'])) {
                self.seen += 1;
                self.children += 1;
                if group.ends_with('^') {
                    self.groups = "";
                }
                return hit;
            }
            if self.seen == 0 && group.ends_with(['+', '!']) {
                return None;
            }
            (self.groups, self.seen) = (rest, 0);
        }
    }

    fn complete(&self) -> bool {
        let mut groups = self.groups.split(' ');
        let first = groups.next().unwrap_or_default();
        let open = |g: &str| g.ends_with(['+', '!']) || g.starts_with('#') && !g.starts_with("#?");
        (self.seen > 0 || !open(first))
            && !groups.any(open)
            && self.expected.is_none_or(|n| n == self.children)
    }
}

type Cell = (u32, u32);

#[derive(Default)]
struct Part<'p> {
    index: usize,
    scope: usize,
    source: Option<usize>,
    frames: BoundedVec<Frame<'p>>,
    root: Option<Tag<'p>>,
    origin: (usize, bool),
    expected: Option<u64>,
    cell: Cell,
    filled: BoundedVec<Cell>,
    merged: BoundedVec<(Cell, Cell)>,
    result: Option<i64>,
}

struct Walk<'p> {
    rules: &'p Rules,
    files: &'p [Entry<'p>],
    fuel: &'p mut Fuel,
    facts: BoundedVec<Fact<'p>>,
    typed: BoundedVec<u8>,
    edges: BoundedVec<(usize, usize)>,
    main: Option<usize>,
    part: Part<'p>,
}

fn meets((a, b): (Cell, Cell), (c, d): (Cell, Cell)) -> bool {
    a.0 <= d.0 && c.0 <= b.0 && a.1 <= d.1 && c.1 <= b.1
}

fn folded(s: &str) -> impl Iterator<Item = char> {
    s.chars().flat_map(char::to_lowercase)
}

fn hex(s: &str, len: usize) -> bool {
    s.len() == len && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn cell(s: &str) -> Option<Cell> {
    let digits = s.find(|c: char| c.is_ascii_digit())?;
    let (letters, digits) = s.split_at(digits);
    let column = letters.bytes().try_fold(0u32, |n, b| {
        let digit = b.is_ascii_uppercase().then(|| u32::from(b - b'@'))?;
        n.checked_mul(26)?.checked_add(digit)
    })?;
    let row = decimal(digits.as_bytes()).filter(|n| (1..=1_048_576).contains(n))?;
    let inside = (1..=16_384).contains(&column);
    inside.then_some((row as u32, column))
}

fn area(s: &str) -> Option<(Cell, Cell)> {
    let (from, to) = s.split_once(':').unwrap_or((s, s));
    let (a, b) = (cell(from)?, cell(to)?);
    (a.0 <= b.0 && a.1 <= b.1).then_some((a, b))
}

fn format(s: &str) -> bool {
    let shown = |s: &str| s.contains(['0', 'y', 'm', 'd', 'h', 's']);
    s.len() <= 64 && s.chars().all(|c| "0#?,.%/:-+E ymdhs;".contains(c)) && s.split(';').all(shown)
}

fn number(s: &str) -> bool {
    let s = s.strip_prefix('-').unwrap_or(s);
    let (mantissa, exponent) = s.split_once('E').unwrap_or((s, "1"));
    let (whole, fraction) = mantissa.split_once('.').unwrap_or((mantissa, "1"));
    let exponent = exponent.strip_prefix(['+', '-']).unwrap_or(exponent);
    decimal(whole.as_bytes()).is_some()
        && fraction.bytes().all(|b| b.is_ascii_digit())
        && !fraction.is_empty()
        && !fraction.ends_with('0')
        && decimal(exponent.as_bytes()).is_some_and(|n| n <= 308)
}

fn formula(s: &str) -> Option<i64> {
    let at = s.find(['+', '-', '*'])?;
    let (left, right) = s.split_at(at);
    let operand = |s: &str| decimal(s.as_bytes())?.try_into().ok();
    let (x, y): (i64, i64) = (operand(left)?, operand(right.get(1..)?)?);
    match right.as_bytes().first()? {
        b'+' => x.checked_add(y),
        b'-' => x.checked_sub(y),
        _ => x.checked_mul(y),
    }
}

fn folder(path: &str) -> &str {
    let end = path.rfind('/').map_or(0, |i| i + 1);
    path.get(..end).unwrap_or_default()
}

fn locate(files: &[Entry<'_>], dir: &str, name: &str) -> Option<usize> {
    let mut names = files.iter().map(|e| e.name.strip_prefix(dir));
    names.position(|n| n == Some(name))
}

fn resolve(files: &[Entry<'_>], source: &str, mut target: &str) -> Option<usize> {
    let mut dir = folder(source);
    while let Some(rest) = target.strip_prefix("../") {
        target = rest;
        dir = folder(dir.strip_suffix('/')?);
    }
    locate(files, dir, target)
}

impl<'p> Walk<'p> {
    fn mark(&mut self, word: &'static str, value: &'p str, at: usize) -> Parse<bool> {
        let (mark, kind) = word.split_at_checked(1).unwrap_or_default();
        let (scope, role) = match mark {
            "*" => (0, Role::Count),
            "&" => (0, Role::Each),
            "+" => (0, Role::Define),
            "~" => (self.part.scope, Role::Define),
            "-" => (0, Role::Refer),
            "@" => (self.part.scope, Role::Refer),
            "^" => (0, Role::Back),
            "<" => (0, Role::Index),
            _ => return Ok(false),
        };
        self.note((scope, kind), value, role, at)?;
        Ok(true)
    }

    fn note(&mut self, key: Key, value: &'p str, role: Role, at: usize) -> Parse<()> {
        let (start, stored) = self.part.origin;
        let fact = Fact {
            key,
            value,
            role,
            order: self.facts.len(),
            at: if stored { start + at } else { start },
        };
        Ok(self.facts.push(fact, self.fuel)?)
    }

    fn typed(&mut self, kind: &'static str, value: &'p str, at: usize) -> Parse<()> {
        for part in kind.trim_start_matches('?').split('&') {
            if self.mark(part, value, at)? {
                continue;
            }
            let mut fits = false;
            for kind in part.split('|') {
                fits = fits || self.fits(kind, value)?;
            }
            ensure(fits, at)?;
        }
        Ok(())
    }

    fn fits(&mut self, kind: &'static str, value: &str) -> Parse<bool> {
        let number = decimal(value.as_bytes()).filter(|n| *n <= u32::MAX.into());
        let part = &mut self.part;
        let mut spare = Frame::default();
        let parent = part.frames.last_mut().unwrap_or(&mut spare);
        let trimmed = value.trim() == value;
        Ok(match kind {
            "%text" => true,
            "%trim" => trimmed,
            "%label" => trimmed && (1..=255).contains(&value.len()),
            "%sheet" => {
                self.fuel.step(self.facts.len())?;
                let mut names = self.facts.iter().filter(|f| f.key.1 == "sheet");
                let fresh = names.all(|f| !folded(f.value).eq(folded(value)));
                fresh && (1..=31).contains(&value.len()) && !value.contains(FORBIDDEN)
            }
            "%name" => {
                let letter = |c: char| c.is_alphanumeric() || "_-".contains(c);
                (1..=64).contains(&value.len()) && value.chars().all(letter)
            }
            "%uint" => number.is_some(),
            "%int" => {
                let digits = value.strip_prefix('-').unwrap_or(value);
                value != "-0" && decimal(digits.as_bytes()).is_some_and(|n| n < 1 << 31)
            }
            "%hex6" => hex(value, 6),
            "%hex8" => hex(value, 8),
            "%format" => format(value),
            "%size" => {
                let points = value.parse().is_ok_and(|n| (1.0..410.0).contains(&n));
                self::number(value) && points
            }
            "%children" => {
                part.expected = number;
                number.is_some()
            }
            "%siblings" => {
                parent.expected = number.map(|n| n + 1);
                number.is_some()
            }
            "%position" => number.is_some_and(|n| n + 1 == parent.seen),
            "%rising" | "%reach" => {
                let slack = u64::from(kind == "%reach");
                let ok = number.is_some_and(|n| parent.next <= n + slack);
                parent.next = number.map_or(0, |n| n + 1);
                ok
            }
            "%cell" => {
                let place = cell(value).filter(|c| c.0 == part.cell.0);
                let place = place.filter(|c| u64::from(c.1) >= parent.next);
                part.cell = place.unwrap_or_default();
                parent.next = u64::from(part.cell.1) + 1;
                place.is_some()
            }
            "%row" => {
                part.cell = (number.unwrap_or_default() as u32, 0);
                number.is_some_and(|n| within("1-1048576", n))
            }
            "%range" => area(value).is_some(),
            "%merge" => {
                let Some(new) = area(value).filter(|r| r.0 != r.1) else {
                    return Ok(false);
                };
                self.fuel.step(part.filled.len() + part.merged.len())?;
                let hidden = |c: &Cell| *c != new.0 && meets(new, (*c, *c));
                let clear = !part.filled.iter().any(hidden)
                    && !part.merged.iter().any(|old| meets(new, *old));
                part.merged.push(new, self.fuel)?;
                clear
            }
            "%number" => {
                let result = part.result.take();
                self::number(value) && result.is_none_or(|n| value.parse() == Ok(n))
            }
            "%formula" => {
                part.result = formula(value);
                part.result.is_some()
            }
            _ if kind.starts_with('%') => {
                let mut names = self.rules.all(kind).iter().flat_map(|r| r.1.split('|'));
                names.any(|name| name == value)
            }
            _ => kind == value || number.is_some_and(|n| within(kind, n)),
        })
    }

    fn select(&mut self, tag: Tag<'p>) -> Option<&'static str> {
        let part = &mut self.part;
        let key = match part.frames.last_mut() {
            Some(parent) => parent.admit(tag.name)?,
            None => Some(self.files.get(part.index)?.part.root).filter(|r| *r == tag.name)?,
        };
        let root = part.root.get_or_insert(tag);
        let bound = |name: &str| {
            let prefix = name.split_once(':').map_or("", |p| p.0);
            let mut names = root.attributes().map(|a| a.0.strip_prefix("xmlns:"));
            ["", "xml", "xmlns"].contains(&prefix) || names.any(|n| n == Some(prefix))
        };
        let names = tag.attributes().map(|a| a.0);
        let count = names.clone().take(24).count();
        if count == 24 || !names.chain([tag.name]).all(bound) {
            return None;
        }
        self.rules.select(key, count, |name, kind| {
            let value = tag.get(name)?;
            let kind = kind.split('&').next().unwrap_or_default();
            let number = decimal(value.as_bytes());
            let fits =
                |k: &str| k == value || k.contains('%') || number.is_some_and(|n| within(k, n));
            Some(kind.starts_with(MARKS) || kind.split('|').any(fits))
        })
    }

    fn open(&mut self, tag: Tag<'p>, at: usize) -> Parse<()> {
        self.fuel.step(1)?;
        let start = self.facts.len();
        let rule = self.select(tag).ok_or(Error::Syntax(at))?;
        for (name, kind) in fields(rule) {
            if let Some(value) = tag.get(name) {
                self.typed(kind, value, at)?;
            }
        }
        let (head, groups) = rule.split_once("> ").unwrap_or((rule, ""));
        for word in head.split(' ') {
            let Some(key) = word.strip_prefix('=') else {
                self.mark(word, UNIT, at)?;
                continue;
            };
            let outer = self.part.frames.iter_mut().nth_back(1);
            if let Some((outer, groups)) = outer.zip(self.rules.all(key).first()) {
                outer.groups = groups.1;
            }
        }
        let frame = Frame {
            name: tag.name,
            groups,
            expected: self.part.expected.take(),
            own: start..self.facts.len(),
            ..Frame::default()
        };
        self.part.frames.push(frame, self.fuel)?;
        self.fuel.enter()?;
        match tag.name {
            "Default" | "Override" => self.content_type(tag, at)?,
            "Relationship" => self.relationship(tag, at)?,
            _ => (),
        }
        if tag.empty {
            self.close(tag.name, at)
        } else {
            Ok(())
        }
    }

    fn close(&mut self, name: &str, at: usize) -> Parse<()> {
        let frame = self.part.frames.pop().ok_or(Error::Syntax(at))?;
        self.fuel.leave()?;
        let order = self.facts.len();
        let own = self.facts.get_mut(frame.own.clone()).unwrap_or_default();
        own.iter_mut().for_each(|f| f.order = order);
        let cell = frame.name == "c";
        if cell && frame.children > 0 {
            self.part.filled.push(self.part.cell, self.fuel)?;
        }
        let pending = cell && self.part.result.is_some();
        ensure(frame.name == name && frame.complete() && !pending, at)?;
        Ok(())
    }

    fn text(&mut self, text: &'p str, at: usize) -> Parse<()> {
        let frame = self.part.frames.last_mut();
        let frame = frame.filter(|f| f.seen == 0 && !text.is_empty());
        let frame = frame.ok_or(Error::Syntax(at))?;
        let kind = frame.groups.strip_prefix('#').ok_or(Error::Syntax(at))?;
        frame.seen = 1;
        self.typed(kind, text, at)
    }

    fn document(&mut self, data: &'p [u8]) -> Parse<()> {
        let mut lexer = Lexer::new(data)?;
        loop {
            let at = lexer.c.pos();
            match lexer.token()? {
                Token::Open(tag) => self.open(tag, at)?,
                Token::Close(name) => self.close(name, at)?,
                Token::Text(text) => self.text(text, at)?,
            }
            if self.part.frames.is_empty() {
                return ensure(data.len() == lexer.c.pos(), lexer.c.pos());
            }
        }
    }

    fn content_type(&mut self, tag: Tag<'p>, at: usize) -> Parse<()> {
        self.fuel.step(self.files.len())?;
        let [mime, name, extension] =
            ["ContentType", "PartName", "Extension"].map(|name| tag.get(name));
        let mut found = name.is_none();
        for (file, slot) in self.files.iter().zip(self.typed.iter_mut()) {
            let same = Some(file.part.mime) == mime;
            let suffix = file.name.rsplit_once('.').map(|p| p.1);
            if name.and_then(|n| n.strip_prefix('/')) == Some(file.name) {
                found = same && *slot < 2;
                *slot = 2;
            } else if same && suffix == extension {
                *slot = (*slot).max(1);
            }
        }
        ensure(found, at)
    }

    fn target(&self, kind: &str, path: &str) -> Option<(usize, &'p Entry<'p>)> {
        let from = self.part.source.and_then(|i| self.files.get(i));
        let to = resolve(self.files, from.map_or("", |e| e.name), path)?;
        let entry = self.files.get(to)?;
        let main = entry.part.kind == "officeDocument";
        let bound = kind.strip_prefix(RELATION) == Some(entry.part.kind);
        (bound && main == from.is_none()).then_some((to, entry))
    }

    fn relationship(&mut self, tag: Tag<'p>, at: usize) -> Parse<()> {
        self.fuel.step(self.files.len())?;
        let [id, kind, path] = ["Id", "Type", "Target"].map(|n| tag.get(n).unwrap_or_default());
        let (to, entry) = self.target(kind, path).ok_or(Error::Syntax(at))?;
        let scope = self.part.scope;
        self.note((scope, "id"), id, Role::Define, at)?;
        self.note((scope, "target"), path, Role::Define, at)?;
        let Some(from) = self.part.source else {
            self.main = Some(to);
            return self.note((scope, entry.part.kind), "", Role::Define, at);
        };
        self.edges.push((from, to), self.fuel)?;
        let root = self.files.get(from).map(|e| e.part.root);
        let owned = entry.part.parents.split('|').any(|p| Some(p) == root);
        let (value, role) = match owned {
            true => ("", Role::Define),
            false => (id, Role::Expect),
        };
        self.note((scope, entry.part.kind), value, role, at)
    }
}

fn settle(facts: &mut [Fact<'_>], fuel: &mut Fuel) -> Parse<()> {
    let rounds = facts.len().max(1).ilog2() as usize + 1;
    for fact in facts.iter() {
        let size = fact.value.len() + 1;
        fuel.step(size.saturating_mul(rounds))?;
    }
    facts.sort_unstable();
    for group in facts.chunk_by(|a, b| a.key == b.key) {
        let counted = |f: &&Fact<'_>| matches!(f.role, Role::Count | Role::Each);
        let total = group.iter().filter(counted).count();
        let mut used = 0;
        let values = group.chunk_by(|a, b| a.value == b.value);
        for (first, rest) in values.filter_map(<[_]>::split_first) {
            let known = |f: &Fact<'_>| match f.role {
                Role::Refer => true,
                Role::Back => first.order <= f.order,
                _ => false,
            };
            let failed = match first.role {
                Role::Count | Role::Each => None,
                Role::Expect if rest.is_empty() => Some(first),
                Role::Define | Role::Expect => rest.iter().find(|f| !known(f)),
                Role::Index => {
                    used += 1;
                    let index = decimal(first.value.as_bytes());
                    index.is_none_or(|n| n >= total as u64).then_some(first)
                }
                Role::Refer | Role::Back => Some(first),
            };
            if let Some(fact) = failed {
                return Err(Error::Syntax(fact.at));
            }
        }
        if let Some(first) = group.first() {
            ensure(first.role != Role::Each || used == total, first.at)?;
        }
    }
    Ok(())
}

fn media(root: &str) -> Option<(GrammarId, &'static [u8])> {
    Some(match root {
        "png" => (SafeImageV1, b"\x89PNG"),
        "jpeg" => (SafeImageV1, b"\xff\xd8"),
        "ttf" => (SafeFontV1, b"\0\x01\0\0"),
        "otf" => (SafeFontV1, b"OTTO"),
        _ => return None,
    })
}

pub fn package(
    g: GrammarId,
    c: &mut Cursor<'_>,
    assets: &mut Assets,
    fuel: &mut Fuel,
) -> Parse<()> {
    let rules = Rules::load(&[COMMON, artifact(g)], fuel)?;
    let files = directory(&rules, c, fuel)?;
    let mut walk = Walk {
        rules: &rules,
        files: &files,
        typed: filled(0, files.len(), fuel)?,
        fuel,
        facts: BoundedVec::new(),
        edges: BoundedVec::new(),
        main: None,
        part: Part::default(),
    };
    for (index, entry) in files.iter().enumerate() {
        let (root, data) = (entry.part.root, entry.bytes());
        let origin = (entry.start, entry.decoded.is_none());
        if let Some((grammar, signature)) = media(root) {
            ensure(data.starts_with(signature), entry.start)?;
            embedded(grammar, data, origin, None, assets, walk.fuel)?;
            continue;
        }
        let path = entry.name.split_once("_rels/").unwrap_or_default();
        let name = path.1.strip_suffix(".rels").unwrap_or_default();
        let source = locate(&files, path.0, name);
        ensure(source.is_some() || name.is_empty(), entry.start)?;
        walk.part = Part {
            index,
            scope: match root {
                "Relationships" => source.unwrap_or(files.len()) + 1,
                _ => index + 1,
            },
            source,
            origin,
            ..Part::default()
        };
        walk.document(data).map_err(|e| e.at(origin.0, origin.1))?;
    }
    settle(&mut walk.facts, walk.fuel)?;
    let mut levels = filled(0, files.len(), walk.fuel)?;
    let main = walk.main.and_then(|i| levels.get_mut(i));
    *main.ok_or(c.err())? = 1;
    let closed = acyclic(&walk.edges, &mut levels, walk.fuel)?;
    for (entry, (typed, level)) in files.iter().zip(walk.typed.iter().zip(levels.iter())) {
        let linked = matches!(entry.part.root, "Types" | "Relationships") || *level > 0;
        let typed = *typed > 0 || entry.part.root == "Types";
        ensure(closed && linked && typed, entry.start)?;
    }
    Ok(())
}

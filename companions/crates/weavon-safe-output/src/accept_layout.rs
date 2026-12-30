use crate::{
    cursor::{Cursor, Error, Parse, ensure},
    grammar::{Rules, decimal, within},
};
use weavon_base::{BoundedVec, Fuel};

const LOOSE: u16 = u16::MAX;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
struct Node {
    start: usize,
    token: &'static str,
    args: [u16; 2],
    end: usize,
}

impl Node {
    fn same(&self, other: &Self) -> bool {
        self.token != "Text"
            && (self.start, self.token, self.args) == (other.start, other.token, other.args)
    }
}

pub struct Vars([u16; 128]);

impl Vars {
    pub fn get(&self, name: u8) -> u16 {
        self.0.get(usize::from(name)).copied().unwrap_or(0)
    }
    fn set(&mut self, name: u8, value: u16) {
        if let Some(slot) = self.0.get_mut(usize::from(name)) {
            *slot = value;
        }
    }
}

pub struct Layout<'a, 'f> {
    rules: Rules,
    file: &'a [u8],
    fuel: &'f mut Fuel,
    pub vars: Vars,
    nodes: BoundedVec<Node>,
    base: usize,
    end: usize,
    last: Option<u32>,
    names: u32,
}

impl<'a, 'f> Layout<'a, 'f> {
    pub fn new(rules: Rules, file: &'a [u8], fuel: &'f mut Fuel) -> Self {
        Self {
            rules,
            file,
            fuel,
            vars: Vars([0; 128]),
            nodes: BoundedVec::new(),
            base: 0,
            end: 0,
            last: None,
            names: 0,
        }
    }

    fn count(&self, term: &str) -> Option<u16> {
        if let Some((name, bit)) = term.split_once('&') {
            return Some(u16::from(self.count(name)? & self.count(bit)? != 0));
        }
        if let Some((from, less)) = term.split_once('-') {
            return self.count(from)?.checked_sub(self.count(less)?);
        }
        match term.as_bytes() {
            [name @ (b'a'..=b'z' | b'A'..=b'Z')] => Some(self.vars.get(*name)),
            digits => decimal(digits)?.try_into().ok(),
        }
    }

    fn allows(&self, kind: &str, value: u16) -> bool {
        kind.split('|').any(|k| {
            if let Some(mask) = k.strip_prefix('&') {
                return u16::from_str_radix(mask, 16).is_ok_and(|m| value & !m == 0);
            }
            if let Some(limit) = k.strip_prefix('<') {
                return self.count(limit).is_some_and(|n| value < n);
            }
            if let Some(equal) = k.strip_prefix('@') {
                return self.count(equal) == Some(value);
            }
            matches!(k, "" | "u") || within(k, value.into())
        })
    }

    fn follow(&mut self, c: &Cursor<'_>, value: u32, limit: u32) -> Parse<()> {
        let ordered = self.last.replace(value) < Some(value);
        c.require(ordered && value < limit)
    }

    fn link(&mut self, start: usize, token: &'static str, end: usize) -> Parse<()> {
        let node = Node {
            start,
            token,
            args: [LOOSE; 2],
            end,
        };
        Ok(self.nodes.push(node, self.fuel)?)
    }

    fn structure(&mut self, token: &'static str, c: &mut Cursor<'_>) -> Parse<()> {
        let offset = if token.contains('^') {
            c.be32()? as usize
        } else {
            c.be16()?.into()
        };
        if offset == 0 {
            return c.require(token.contains('?'));
        }
        let start = self.base.checked_add(offset).ok_or(c.err())?;
        c.require(start < self.end)?;
        self.link(start, token, self.end)
    }

    fn field(&mut self, token: &'static str, c: &mut Cursor<'_>) -> Parse<()> {
        let glyphs = u32::from(self.vars.get(b'G'));
        match token.as_bytes() {
            [b'A'..=b'Z', b'a'..=b'z' | b'A'..=b'Z', ..] => self.structure(token, c),
            b">G" => {
                let glyph = c.be16()?.into();
                self.follow(c, glyph, glyphs)
            }
            b">c" => {
                let code = u32::from(c.byte()?) << 16 | u32::from(c.be16()?);
                self.follow(c, code, 0x110000)
            }
            b"b" => {
                let more = u32::from(c.byte()?);
                let end = self.last.unwrap_or(0) + more;
                self.last = Some(end);
                c.require(end < 0x110000)
            }
            b"]G" => {
                let end = c.be16()?;
                let start = self.last.replace(end.into()).unwrap_or(0) as u16;
                c.require(start <= end && u32::from(end) < glyphs)?;
                self.vars.set(b'k', self.vars.get(b't'));
                self.vars.set(b't', self.vars.get(b't') + (end - start + 1));
                Ok(())
            }
            b"~" => {
                let len = c.be32()? as usize;
                c.require(len == self.end - self.base)
            }
            b"tag" => {
                let tag = c.take(4)?;
                c.require(tag.iter().all(|b| *b == 0 || (32..127).contains(b)))
            }
            b"record" => self.record(c),
            b"string" => self.string(c),
            b"index" => {
                let index = u32::from(c.be16()?);
                c.require(index <= 258 + self.names)?;
                self.names += u32::from(index == 258 + self.names);
                Ok(())
            }
            b"labels" => {
                for _ in 0..self.names {
                    let len = c.byte()?;
                    let label = c.take(len.into())?;
                    let glyph = |b: &u8| b.is_ascii_alphanumeric() || b"._-".contains(b);
                    c.require((1..=63).contains(&len) && label.iter().all(glyph))?;
                }
                Ok(())
            }
            b"deltas" => {
                let [start, end, format] = b"sef".map(|n| usize::from(self.vars.get(n)));
                let sizes = end.checked_sub(start).ok_or(c.err())? + 1;
                let bits = sizes << format;
                let packed = c.take(2 * bits.div_ceil(16))?;
                let spare = (16 - bits % 16) % 16;
                let tail = packed.last_chunk::<2>().copied().unwrap_or_default();
                c.require(u32::from(u16::from_be_bytes(tail)) & ((1 << spare) - 1) == 0)
            }
            b"segments" => self.segments(c),
            b"group" => {
                let (start, end, glyph) = (c.be32()?, c.be32()?, c.be32()?);
                self.follow(c, start, 0x110000)?;
                self.last = Some(end);
                c.require(start <= end && end < 0x110000)?;
                c.require(glyph < glyphs && end - start < glyphs - glyph)
            }
            [b's', b'u', b'm', b':', name] => {
                let expected = self.vars.get(b'x');
                c.require(expected == LOOSE || expected == self.vars.get(*name))
            }
            [b'%', name] => {
                let format = self.vars.get(*name);
                c.require(format < 256)?;
                c.take(2 * (format & 15).count_ones() as usize)?;
                for _ in 0..(format >> 4).count_ones() {
                    self.structure("Device?", c)?;
                }
                Ok(())
            }
            _ => {
                let (name, kind) = token.split_once('=').unwrap_or(("", token));
                let value = c.be16()?;
                c.require(self.allows(kind, value))?;
                if let Some(name) = name.bytes().next() {
                    self.vars.set(name, value);
                }
                Ok(())
            }
        }
    }

    fn fields(
        &mut self,
        mut rule: &'static str,
        run: bool,
        c: &mut Cursor<'_>,
    ) -> Parse<&'static str> {
        while !rule.is_empty() {
            let (token, rest) = rule.split_once(' ').unwrap_or((rule, ""));
            rule = rest;
            if token == ")" {
                break;
            }
            if let Some(term) = token.strip_suffix("*(") {
                let count = if run { self.count(term) } else { Some(0) };
                let after = self.fields(rule, false, c)?;
                for _ in 0..count.ok_or(c.err())? {
                    self.fields(rule, true, c)?;
                }
                rule = after;
            } else if run {
                self.fuel.step(1)?;
                self.field(token, c)?;
            }
        }
        Ok(rule)
    }

    fn segments(&mut self, c: &mut Cursor<'_>) -> Parse<()> {
        let (length, language) = (c.be16()?, c.be16()?);
        let double = c.be16()?;
        c.require(language == 0 && double > 0 && double.is_multiple_of(2))?;
        c.require(u32::from(length) == 16 + 4 * u32::from(double))?;
        search(c, 2, double / 2)?;
        let from = c.pos();
        c.take(4 * usize::from(double) + 2)?;
        let mut next = 0;
        for i in 0..usize::from(double / 2) {
            let [start, end, glyph] = segment(self.file, from, double.into(), i)?;
            let last = i + 1 == usize::from(double / 2);
            c.require(start >= next && start <= end && last == (end == 65535))?;
            let (size, limit) = (end - start, u32::from(self.vars.get(b'G')));
            c.require(if last {
                start == end && glyph == 0
            } else {
                glyph < limit && size < limit - glyph
            })?;
            next = end + 1;
        }
        Cursor::within(self.file, from + usize::from(double), self.end)?.literal(&[0, 0])
    }

    fn record(&mut self, c: &mut Cursor<'_>) -> Parse<()> {
        let pair = c.be32()?;
        self.follow(c, pair, u32::MAX)?;
        let token = match pair {
            0x3 | 0x30001 => "Bmp^",
            0x4 | 0x3000a => "Full^",
            0x5 => "Variations^",
            _ => return Err(c.err()),
        };
        self.structure(token, c)
    }

    fn string(&mut self, c: &mut Cursor<'_>) -> Parse<()> {
        let (platform, encoding) = (c.be16()?, c.be16()?);
        c.take(4)?;
        let len = usize::from(c.be16()?);
        let start = self.base + usize::from(self.vars.get(b's')) + usize::from(c.be16()?);
        c.require((1..=512).contains(&len))?;
        let end = start + len;
        let text = Cursor::within(self.file, start, self.end)?.take(len)?;
        let (pairs, odd) = text.as_chunks::<2>();
        let units = pairs.iter().map(|b| u16::from_be_bytes(*b));
        c.require(match (platform, encoding) {
            (1, 0..=32) => text.iter().all(|b| *b >= 32 && *b != 127),
            (0, 0..=4) | (3, 0 | 1 | 10) => {
                let mut chars = char::decode_utf16(units);
                odd.is_empty() && chars.all(|r| r.is_ok_and(|c| !c.is_control()))
            }
            _ => false,
        })?;
        self.link(start, "Text", end)
    }

    fn visit(&mut self, index: usize) -> Parse<()> {
        let node = *self.nodes.get(index).ok_or(Error::Syntax(self.base))?;
        if node.token == "Text" {
            return Ok(());
        }
        let key = node.token.split([':', '^', '?']).next().unwrap_or_default();
        let mut c = Cursor::within(self.file, node.start, self.end)?;
        let rule = self.rules.all(key).iter().map(|r| r.1).find(|rule| {
            let mut probe = Cursor::new(c.rest());
            rule.split(' ')
                .map_while(|t| t.parse::<u16>().ok())
                .all(|n| probe.be16().is_ok_and(|v| v == n))
        });
        self.base = node.start;
        self.last = None;
        for (name, value) in b"xyt".iter().zip(node.args.into_iter().chain([0])) {
            self.vars.set(*name, value);
        }
        let from = self.nodes.len();
        self.fields(rule.ok_or(c.err())?, true, &mut c)?;
        for i in from..self.nodes.len() {
            let token = self.nodes.get(i).map_or("", |n| n.token);
            let mut args = token.split(':').skip(1).map(|t| self.count(t));
            let args = [(); 2].map(|_| args.next().flatten().unwrap_or(LOOSE));
            if let Some(child) = self.nodes.get_mut(i) {
                child.args = args;
            }
        }
        if let Some(node) = self.nodes.get_mut(index) {
            node.end = c.pos();
        }
        Ok(())
    }

    pub fn table(&mut self, key: &'static str, start: usize, end: usize) -> Parse<()> {
        while self.nodes.pop().is_some() {}
        (self.end, self.names) = (end, 0);
        self.link(start, key, end)?;
        let mut from = 0;
        while from < self.nodes.len() {
            let to = self.nodes.len();
            order(self.nodes.get_mut(from..to).unwrap_or_default(), self.fuel)?;
            let mut previous = None::<Node>;
            for i in from..to {
                match (self.nodes.get_mut(i), previous) {
                    (Some(node), Some(p)) if p.same(node) => node.end = p.end,
                    _ => self.visit(i)?,
                }
                previous = self.nodes.get(i).copied();
            }
            from = to;
        }
        order(&mut self.nodes, self.fuel)?;
        let (mut at, mut size) = (start, 0);
        for node in self.nodes.iter() {
            let repeat = node.start + size == at && node.end == at;
            ensure(repeat || node.start == at, at)?;
            size = node.end - node.start;
            at = node.end;
        }
        ensure(at == end, at)?;
        self.agree()
    }

    fn agree(&mut self) -> Parse<()> {
        let find = |token| self.nodes.iter().filter(move |n| n.token == token);
        for token in ["Bmp^", "Full^"] {
            let ends = find(token).next().zip(find(token).next_back());
            let (first, last) = ends.map_or((0, 0), |(a, b)| (a.start, b.start));
            ensure(first == last, last)?;
        }
        for (bmp, full) in find("Bmp^").flat_map(|b| find("Full^").map(move |f| (b, f))) {
            let mut c = Cursor::within(self.file, bmp.start + 6, bmp.end)?;
            let double = usize::from(c.be16()?);
            c.take(6)?;
            let mut groups = Cursor::within(self.file, full.start + 16, full.end)?;
            self.fuel.step(double)?;
            for i in 0..double / 2 - 1 {
                for value in segment(self.file, c.pos(), double, i)? {
                    groups.literal(&value.to_be_bytes())?;
                }
            }
            ensure(
                groups.rest().is_empty() || groups.be32()? > 65534,
                groups.pos(),
            )?;
        }
        Ok(())
    }
}

pub fn search(c: &mut Cursor<'_>, unit: u16, count: u16) -> Parse<()> {
    let selector = count.ilog2() as u16;
    let range = unit << selector;
    for value in [range, selector, unit * count - range] {
        c.literal(&value.to_be_bytes())?;
    }
    Ok(())
}

fn order(nodes: &mut [Node], fuel: &mut Fuel) -> Parse<()> {
    let rounds = nodes.len().max(1).ilog2() as usize + 1;
    fuel.step(nodes.len().saturating_mul(rounds))?;
    nodes.sort_unstable();
    Ok(())
}

fn segment(file: &[u8], from: usize, double: usize, i: usize) -> Parse<[u32; 3]> {
    let read = |column: usize, gap| {
        Cursor::within(file, from + column * double + gap + 2 * i, file.len())?.be16()
    };
    let (end, start, delta) = (read(0, 0)?, read(1, 2)?, read(2, 2)?);
    ensure(read(3, 2)? == 0, from + 3 * double + 2 + 2 * i)?;
    Ok([start.into(), end.into(), start.wrapping_add(delta).into()])
}

use crate::{
    codec::{crc32, inflate},
    cursor::{Cursor, Parse, ensure},
    grammar::{Rules, decimal},
};
use weavon_base::{BoundedBuf, BoundedVec, Fuel};

const STAMP: [u8; 4] = [0, 0, 0x21, 0];

pub struct Part {
    pub root: &'static str,
    pub kind: &'static str,
    pub mime: &'static str,
    pub parents: &'static str,
}

pub struct Entry<'a> {
    pub name: &'a str,
    pub part: Part,
    header: &'a [u8],
    offset: usize,
    pub start: usize,
    pub raw: &'a [u8],
    pub decoded: Option<BoundedBuf>,
}

impl Entry<'_> {
    pub fn bytes(&self) -> &[u8] {
        self.decoded.as_deref().unwrap_or(self.raw)
    }
}

fn matches(pattern: &str, name: &str) -> bool {
    let Some(at) = pattern.find(['#', '*']) else {
        return pattern == name;
    };
    let (prefix, suffix) = pattern.split_at(at);
    let (kind, suffix) = suffix.split_at_checked(1).unwrap_or_default();
    let stem = name.strip_prefix(prefix);
    let word = |b: u8| b.is_ascii_alphanumeric() || b"_-".contains(&b);
    let stem = stem.and_then(|s| s.strip_suffix(suffix));
    stem.is_some_and(|s| match kind {
        "#" => decimal(s.as_bytes()) > Some(0),
        _ => (1..=64).contains(&s.len()) && s.bytes().all(word),
    })
}

fn part(rules: &Rules, name: &str) -> Option<Part> {
    rules.all("part").iter().find_map(|(_, rule)| {
        let mut words = rule.split(' ');
        let mut word = || words.next().unwrap_or_default();
        let known = matches(word(), name);
        known.then(|| Part {
            root: word(),
            kind: word(),
            mime: word(),
            parents: word(),
        })
    })
}

pub fn directory<'a>(
    rules: &Rules,
    c: &mut Cursor<'a>,
    fuel: &mut Fuel,
) -> Parse<BoundedVec<Entry<'a>>> {
    let mut files = BoundedVec::<Entry>::new();
    while c.eat(b"PK\x03\x04") {
        let from = c.pos();
        let version = c.le16()?;
        c.require(matches!(version, 10 | 20))?;
        c.literal(&[0, 0])?;
        let method = c.le16()?;
        c.require(matches!(method, 0 | 8))?;
        c.literal(&STAMP)?;
        let crc = c.le32()?;
        let packed = c.le32()? as usize;
        let size = c.le32()? as usize;
        let length = c.le16()?;
        c.literal(&[0, 0])?;
        let header = c.since(from)?;
        let name = core::str::from_utf8(c.take(length.into())?).map_err(|_| c.err())?;
        fuel.step(files.len() + rules.all("part").len())?;
        c.require(files.len() < 65534 && files.iter().all(|e| !e.name.eq_ignore_ascii_case(name)))?;
        let part = part(rules, name).ok_or(c.err())?;
        let start = c.pos();
        let raw = c.take(packed)?;
        let decoded = match method {
            0 => None,
            _ => Some(inflate(raw, false, Some(size), fuel).map_err(|e| e.at(start, true))?),
        };
        let entry = Entry {
            name,
            part,
            header,
            offset: from - 4,
            start,
            raw,
            decoded,
        };
        fuel.step(entry.bytes().len())?;
        c.require(entry.bytes().len() == size && crc32(entry.bytes()) == crc)?;
        files.push(entry, fuel)?;
    }
    let central = c.pos();
    for e in files.iter() {
        c.literal(b"PK\x01\x02\x14\0")?;
        c.literal(e.header)?;
        c.literal(&[0; 10])?;
        let offset = c.le32()? as usize;
        c.require(offset == e.offset)?;
        c.literal(e.name.as_bytes())?;
    }
    let len = c.pos() - central;
    c.literal(b"PK\x05\x06\0\0\0\0")?;
    for _ in 0..2 {
        c.literal(&(files.len() as u16).to_le_bytes())?;
    }
    ensure(c.le32()? as usize == len, c.pos())?;
    ensure(c.le32()? as usize == central, c.pos())?;
    c.literal(&[0; 2])?;
    Ok(files)
}

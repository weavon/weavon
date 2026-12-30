use crate::{
    GrammarId::SafeFontV1,
    accept_cff::outline_set,
    accept_layout::{Layout, Vars, search},
    artifact,
    cursor::{Cursor, Parse, ensure, filled},
    grammar::{Rules, acyclic},
};
use weavon_base::{BoundedVec, Fuel};

const OUTLINES: [&str; 4] = ["glyf", "loca", "CFF ", "CFF2"];
const TABLES: [&str; 14] = [
    "maxp", "head", "hhea", "hmtx", "vhea", "vmtx", "OS/2", "name", "post", "cmap", "GDEF", "GSUB",
    "GPOS", "MATH",
];

struct Table<'a> {
    tag: &'a [u8],
    offset: usize,
    len: usize,
    sum: u32,
}

fn checksum(bytes: &[u8], head: bool) -> u32 {
    let mut sum = 0u32;
    for (i, chunk) in bytes.chunks(4).enumerate() {
        if !(head && i == 2) {
            let word = chunk.iter().fold(0u32, |a, b| (a << 8) | u32::from(*b));
            sum = sum.wrapping_add(word << ((4 - chunk.len()) * 8));
        }
    }
    sum
}

fn axis(c: &mut Cursor<'_>, flags: &[u8], short: u8, same: u8) -> Parse<(i16, i16)> {
    let (mut at, mut least, mut most) = (0i16, i16::MAX, i16::MIN);
    let mut flags = flags.iter();
    while let Some(&flag) = flags.next() {
        let repeat = if flag & 8 == 0 { None } else { flags.next() };
        for _ in 0..=repeat.copied().unwrap_or(0) {
            let delta = match (flag & short != 0, flag & same != 0) {
                (true, true) => c.byte()?.into(),
                (true, false) => -i16::from(c.byte()?),
                (false, true) => 0,
                (false, false) => i16::from_be_bytes(c.array()?),
            };
            at = at.checked_add(delta).ok_or(c.err())?;
            (least, most) = (least.min(at), most.max(at));
        }
    }
    Ok(if least > most { (0, 0) } else { (least, most) })
}

fn contours(g: &mut Cursor<'_>, limits: (u16, u16), count: u16) -> Parse<[i16; 4]> {
    let mut points = 0u16;
    for _ in 0..count {
        let end = g.be16()?;
        g.require(end >= points && end < limits.0)?;
        points = end + 1;
    }
    g.require(count <= limits.1 && count < 0x8000)?;
    g.literal(&[0, 0])?;
    let start = g.pos();
    while points > 0 {
        let flag = g.byte()?;
        let repeat = if flag & 8 == 0 { 0 } else { g.byte()? };
        g.require(flag & 128 == 0)?;
        points = points.checked_sub(1 + u16::from(repeat)).ok_or(g.err())?;
    }
    let flags = g.since(start)?;
    let (left, right) = axis(g, flags, 2, 16)?;
    let (bottom, top) = axis(g, flags, 4, 32)?;
    Ok([left, bottom, right, top])
}

fn components(
    g: &mut Cursor<'_>,
    vars: &Vars,
    mut child: impl FnMut(u16) -> Parse<()>,
) -> Parse<()> {
    let mut obsolete = 16;
    for _ in 0..vars.get(b'N') {
        let flags = g.be16()?;
        g.require(flags & 16 <= obsolete)?;
        obsolete = flags & 16;
        let id = g.be16()?;
        g.require(flags & !0x1efd == 2 && flags & 0x1800 != 0x1800 && id < vars.get(b'G'))?;
        child(id)?;
        g.take(if flags & 1 == 0 { 2 } else { 4 })?;
        g.take(match flags & 0xc8 {
            0 => 0,
            8 => 2,
            64 => 4,
            128 => 8,
            _ => return Err(g.err()),
        })?;
        if flags & 32 == 0 {
            return Ok(());
        }
    }
    Err(g.err())
}

fn outlines(mut glyf: Cursor<'_>, mut loca: Cursor<'_>, vars: &Vars, fuel: &mut Fuel) -> Parse<()> {
    let count = vars.get(b'G');
    let [west, south, east, north] = b"ABXY".map(|n| vars.get(n) as i16);
    let mut edges = BoundedVec::new();
    let mut previous = 0;
    for i in 0..=usize::from(count) {
        fuel.step(1)?;
        let end = if vars.get(b'O') == 0 {
            usize::from(loca.be16()?) * 2
        } else {
            loca.be32()? as usize
        };
        loca.require(i != 0 || end == 0)?;
        let len = end.checked_sub(previous).ok_or(loca.err())?;
        previous = end;
        if len == 0 {
            continue;
        }
        let mut g = glyf.split(len)?;
        let kind = g.be16()?;
        let words: [[u8; 2]; 4] = [g.array()?, g.array()?, g.array()?, g.array()?];
        let size = words.map(i16::from_be_bytes);
        let [left, bottom, right, top] = size;
        g.require(west <= left && left <= right && right <= east)?;
        g.require(south <= bottom && bottom <= top && top <= north)?;
        if kind == u16::MAX {
            components(&mut g, vars, |id| Ok(edges.push((i - 1, id.into()), fuel)?))?;
        } else {
            let limits = (vars.get(b'P'), vars.get(b'C'));
            let end = contours(&mut g, limits, kind)?;
            g.require(end == size)?;
        }
        g.require(g.rest().len() <= 3 && g.rest().iter().all(|b| *b == 0))?;
    }
    loca.require(loca.rest().is_empty())?;
    glyf.require(glyf.rest().is_empty())?;
    if edges.is_empty() {
        return Ok(());
    }
    let mut levels = filled(1, count.into(), fuel)?;
    let closed = acyclic(&edges, &mut levels, fuel)?;
    let depth = levels.iter().max().map_or(0, |n| u16::from(n - 1));
    glyf.require(closed && depth <= vars.get(b'E'))
}

fn directory<'a>(c: &mut Cursor<'a>, fuel: &mut Fuel) -> Parse<BoundedVec<Table<'a>>> {
    let count = c.be16()?;
    c.require((1..=32).contains(&count))?;
    search(c, 16, count)?;
    let mut tables = BoundedVec::new();
    tables.try_reserve_exact(count.into(), fuel)?;
    let mut previous: &[u8] = b"";
    for _ in 0..count {
        let tag = c.take(4)?;
        let mut known = TABLES.iter().chain(&OUTLINES);
        c.require(previous < tag && known.any(|t| t.as_bytes() == tag))?;
        previous = tag;
        let sum = c.be32()?;
        let offset = c.be32()? as usize;
        let len = c.be32()? as usize;
        c.require(len > 0 || tag == b"glyf")?;
        let table = Table {
            tag,
            offset,
            len,
            sum,
        };
        tables.push(table, fuel)?;
    }
    tables.sort_unstable_by_key(|t| (t.offset, t.len));
    for t in tables.iter() {
        c.require(t.offset == c.pos())?;
        let bytes = c.take(t.len)?;
        c.require(checksum(bytes, t.tag == b"head") == t.sum)?;
        let padding = (4 - t.len % 4) % 4;
        ensure(c.take(padding)?.iter().all(|&b| b == 0), c.pos())?;
    }
    Ok(tables)
}

pub fn font(c: &mut Cursor<'_>, fuel: &mut Fuel) -> Parse<()> {
    let file = c.rest();
    let kind = c.take(4)?;
    let outline = kind == [0, 1, 0, 0];
    c.require(outline || kind == b"OTTO")?;
    let tables = directory(c, fuel)?;
    let find = |tag: &str| {
        let table = tables.iter().find(|t| t.tag == tag.as_bytes());
        table.map(|t| (t.offset, t.offset + t.len))
    };
    let window = |tag: &str| {
        let (start, end) = find(tag).ok_or(c.err())?;
        Cursor::within(file, start, end)
    };
    ensure(checksum(file, false) == 0xb1b0afba, window("head")?.pos())?;
    let rules = Rules::load(&[artifact(SafeFontV1)], fuel)?;
    let mut layout = Layout::new(rules, file, fuel);
    for (i, tag) in TABLES.into_iter().enumerate() {
        match find(tag) {
            Some((start, end)) => layout.table(tag, start, end)?,
            None => c.require(i > 3 && tag != "cmap")?,
        }
    }
    let vars = layout.vars;
    c.require(find("vhea").is_some() == find("vmtx").is_some())?;
    window("maxp")?.literal(if outline { &[0, 1] } else { &[0, 0] })?;
    match OUTLINES.map(|tag| find(tag).is_some()) {
        [true, true, false, false] if outline => {
            outlines(window("glyf")?, window("loca")?, &vars, fuel)
        }
        [false, false, compact, variable] if !outline && compact != variable => {
            let mut table = window(if variable { "CFF2" } else { "CFF " })?;
            outline_set(&mut table, variable, vars.get(b'G'), fuel)
        }
        _ => Err(c.err()),
    }
}

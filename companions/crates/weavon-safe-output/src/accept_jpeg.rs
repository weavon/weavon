use crate::{
    codec::Huffman,
    cursor::{Cursor, Parse, ensure, filled},
};
use weavon_base::{BoundedVec, Fuel};

pub type Dimensions = (usize, usize, usize);

const UNSENT: u8 = 255;
const INTERVAL: u16 = 1 << 15;

struct Component {
    across: usize,
    down: usize,
    quant: u8,
    level: i32,
    precision: [u8; 64],
    nonzero: BoundedVec<u64>,
}

struct Frame<'f> {
    fuel: &'f mut Fuel,
    expected: Option<Dimensions>,
    jfif: bool,
    width: usize,
    height: usize,
    progressive: bool,
    components: BoundedVec<Component>,
    tables: [[Option<Huffman>; 4]; 2],
    quant: u8,
    idle: u16,
    interval: usize,
}

struct Scan {
    parts: [(usize, usize, usize); 4],
    count: usize,
    low: usize,
    high: usize,
    refine: bool,
    shift: u8,
}

struct Entropy<'c, 'a> {
    c: &'c mut Cursor<'a>,
    hold: u8,
    count: u8,
    run: usize,
    scan: &'c Scan,
    progressive: bool,
}

impl Entropy<'_, '_> {
    fn bit(&mut self) -> Parse<usize> {
        if self.count == 0 {
            self.hold = self.c.byte()?;
            self.count = 8;
            if self.hold == 255 {
                self.c.literal(&[0])?;
            }
        }
        self.count -= 1;
        Ok(usize::from(self.hold >> self.count & 1))
    }
    fn bits(&mut self, n: usize) -> Parse<usize> {
        (0..n).try_fold(0, |value, _| Ok(2 * value + self.bit()?))
    }
    fn symbol(&mut self, table: Option<&Huffman>) -> Parse<usize> {
        let table = table.ok_or(self.c.err())?;
        table.decode(|| self.bit())?.ok_or(self.c.err())
    }
    fn finish(&mut self) -> Parse<()> {
        let padding = (1 << self.count) - 1;
        self.c
            .require(self.run == 0 && self.hold & padding == padding)?;
        self.count = 0;
        Ok(())
    }

    fn direct(&mut self, table: Option<&Huffman>, level: &mut i32) -> Parse<()> {
        let size = self.symbol(table)?;
        let raw = self.bits(size)? as i32;
        let negative = 2 * raw < 1 << size;
        *level += raw - if negative { (1 << size) - 1 } else { 0 };
        self.c.require((-2048..=2047).contains(level))
    }

    fn band(&mut self, table: Option<&Huffman>, marks: &mut u64) -> Parse<()> {
        let (mut k, high) = (self.scan.low.max(1), self.scan.high);
        let mut fresh = 0;
        while k <= high && self.run == 0 {
            let symbol = self.symbol(table)?;
            let (mut zeros, size) = (symbol >> 4, symbol & 15);
            if size == 0 && zeros < 15 {
                self.c.require(self.progressive || zeros == 0)?;
                self.run = (1 << zeros) + self.bits(zeros)?;
                break;
            }
            self.c.require(!self.scan.refine || size <= 1)?;
            self.bits(size)?;
            while k <= high {
                if *marks >> k & 1 == 1 {
                    self.bit()?;
                } else if zeros == 0 {
                    break;
                } else {
                    zeros -= 1;
                }
                k += 1;
            }
            self.c.require(k <= high)?;
            fresh |= u64::from(size > 0) << k;
            k += 1;
        }
        if self.run > 0 {
            let band = *marks & (u64::MAX >> (63 - high));
            for _ in 0..(band >> k).count_ones() {
                self.bit()?;
            }
            self.run -= 1;
        }
        *marks |= fresh;
        Ok(())
    }
}

impl Frame<'_> {
    fn tables(&mut self, c: &mut Cursor<'_>, quant: bool) -> Parse<()> {
        while !c.rest().is_empty() {
            let info = c.byte()?;
            let (class, id) = (usize::from(info >> 4), usize::from(info & 15));
            c.require(class <= 1 && id <= 3)?;
            if quant {
                c.require(class == 0 && self.quant >> id & 1 == 0)?;
                let values = c.take(64)?;
                c.require(values.iter().all(|n| *n != 0))?;
                self.quant |= 1 << id;
                self.idle |= 1 << id;
                continue;
            }
            let bit = 16 << (4 * class + id);
            c.require(self.idle & bit == 0)?;
            self.idle |= bit;
            let counts = c.array::<16>()?.map(u16::from);
            let count = usize::from(counts.iter().sum::<u16>());
            let values = c.take(count.min(257))?;
            let mut seen = [false; 256];
            for &value in values {
                let valid = match class {
                    0 => value <= 11,
                    _ => value & 15 <= 10,
                };
                let slot = seen.get_mut(usize::from(value)).ok_or(c.err())?;
                c.require(valid && !core::mem::replace(slot, true))?;
            }
            let table = Huffman::new(counts, values.iter().map(|n| u16::from(*n)));
            c.require(count > 0 && table.free().is_some_and(|n| n > 0))?;
            let slot = self.tables.get_mut(class).and_then(|t| t.get_mut(id));
            *slot.ok_or(c.err())? = Some(table);
        }
        Ok(())
    }

    fn header(&mut self, c: &mut Cursor<'_>) -> Parse<()> {
        c.require(self.components.is_empty())?;
        c.literal(&[8])?;
        self.height = c.be16()?.into();
        self.width = c.be16()?.into();
        let count = c.byte()?;
        let size = (self.width, self.height, usize::from(count));
        c.require(self.width > 0 && self.height > 0)?;
        c.require(matches!((count, self.jfif), (1 | 3, _) | (4, false)))?;
        c.require(self.expected.is_none_or(|e| e == size))?;
        self.components.try_reserve_exact(count.into(), self.fuel)?;
        for id in 1..=count {
            c.literal(&[id])?;
            let [factors, quant] = c.array()?;
            let (across, down) = (usize::from(factors >> 4), usize::from(factors & 15));
            c.require((1..=4).contains(&across) && (1..=4).contains(&down) && quant <= 3)?;
            let component = Component {
                across,
                down,
                quant,
                level: 0,
                precision: [UNSENT; 64],
                nonzero: BoundedVec::new(),
            };
            self.components.push(component, self.fuel)?;
        }
        let (across, down) = self.factors();
        let mut parts = self.components.iter();
        c.require(parts.all(|p| across.is_multiple_of(p.across) && down.is_multiple_of(p.down)))
    }

    fn factors(&self) -> (usize, usize) {
        let across = self.components.iter().map(|p| p.across).max();
        let down = self.components.iter().map(|p| p.down).max();
        (across.unwrap_or(1), down.unwrap_or(1))
    }

    fn scan(&mut self, c: &mut Cursor<'_>) -> Parse<Scan> {
        let count = usize::from(c.byte()?);
        c.require((1..=self.components.len()).contains(&count))?;
        let mut parts = [(0, 0, 0); 4];
        let mut previous = 0;
        for part in parts.iter_mut().take(count) {
            let [id, table] = c.array()?;
            c.require(id > previous)?;
            previous = id;
            *part = (id.into(), usize::from(table >> 4), usize::from(table & 15));
        }
        let [low, high, successive] = c.array()?;
        let (before, shift) = (successive >> 4, successive & 15);
        c.require(if self.progressive {
            low <= high
                && high <= 63
                && (low == 0) == (high == 0)
                && (low == 0 || count == 1)
                && shift <= 13
                && (before == 0 || before == shift + 1)
        } else {
            [low, high, successive] == [0, 63, 0]
        })?;
        let (dc, ac) = (low == 0 && before == 0, high > 0);
        let limit = if self.progressive { 3 } else { 1 };
        let fits = |used, table| table <= if used { limit } else { 0 };
        let mut blocks = 0;
        for &(id, d, a) in parts.iter().take(count) {
            let component = self.components.get_mut(id - 1).ok_or(c.err())?;
            blocks += component.across * component.down;
            let known = self.quant >> component.quant & 1 == 1;
            c.require(known && fits(dc, d) && fits(ac, a))?;
            c.require(low == 0 || component.precision.first() != Some(&UNSENT))?;
            self.idle &= !(1 << component.quant);
            self.idle &= !(u16::from(dc) << (4 + d));
            self.idle &= !(u16::from(ac) << (8 + a));
            let from = if before == 0 { UNSENT } else { before };
            let band = component.precision.iter_mut().take(1 + usize::from(high));
            for sent in band.skip(low.into()) {
                c.require(*sent == from)?;
                *sent = shift;
            }
        }
        c.require(count == 1 || blocks <= 10)?;
        self.idle &= !INTERVAL;
        Ok(Scan {
            parts,
            count,
            low: low.into(),
            high: high.into(),
            refine: before > 0,
            shift,
        })
    }

    fn entropy(&mut self, c: &mut Cursor<'_>, scan: &Scan) -> Parse<()> {
        let (across, down) = self.factors();
        let mut e = Entropy {
            c,
            hold: 0,
            count: 0,
            run: 0,
            scan,
            progressive: self.progressive,
        };
        let parts = scan.parts.get(..scan.count).unwrap_or_default();
        let (mut columns, mut rows) = (self.width, self.height);
        if let &[(id, ..)] = parts {
            let component = self.components.get_mut(id - 1).ok_or(e.c.err())?;
            columns *= component.across;
            rows *= component.down;
            let units = columns.div_ceil(8 * across) * rows.div_ceil(8 * down);
            if scan.low > 0 && scan.shift > 0 && component.nonzero.is_empty() {
                self.fuel.step(units)?;
                component.nonzero = filled(0, units, self.fuel)?;
            }
        }
        let [dc, ac] = &self.tables;
        for unit in 0..columns.div_ceil(8 * across) * rows.div_ceil(8 * down) {
            if unit > 0 && self.interval > 0 && unit.is_multiple_of(self.interval) {
                e.finish()?;
                let marker = 208 + ((unit / self.interval - 1) % 8) as u8;
                e.c.literal(&[255, marker])?;
                self.components.iter_mut().for_each(|p| p.level = 0);
            }
            for &(id, d, a) in parts {
                let component = self.components.get_mut(id - 1).ok_or(e.c.err())?;
                let blocks = match scan.count {
                    1 => 1,
                    _ => component.across * component.down,
                };
                for _ in 0..blocks {
                    self.fuel.step(1)?;
                    if scan.low == 0 && scan.refine {
                        e.bit()?;
                    } else if scan.low == 0 {
                        let table = dc.get(d).and_then(Option::as_ref);
                        e.direct(table, &mut component.level)?;
                    }
                    if scan.high > 0 {
                        let table = ac.get(a).and_then(Option::as_ref);
                        let mut blank = 0;
                        let marks = component.nonzero.get_mut(unit).unwrap_or(&mut blank);
                        e.band(table, marks)?;
                    }
                }
            }
        }
        e.finish()?;
        self.components.iter_mut().for_each(|p| p.level = 0);
        Ok(())
    }
}

fn density(s: &mut Cursor<'_>) -> Parse<()> {
    s.literal(b"JFIF\0\x01")?;
    let [minor, units] = s.array()?;
    s.require(minor <= 2 && units <= 2)?;
    ensure(s.be16()? > 0 && s.be16()? > 0, s.pos())?;
    s.literal(&[0, 0])
}

pub fn jpeg(c: &mut Cursor<'_>, fuel: &mut Fuel, expected: Option<Dimensions>) -> Parse<()> {
    c.literal(&[255, 216])?;
    let mut frame = Frame {
        fuel,
        expected,
        jfif: false,
        width: 0,
        height: 0,
        progressive: false,
        components: BoundedVec::new(),
        tables: [const { [const { None }; 4] }; 2],
        quant: 0,
        idle: 0,
        interval: 0,
    };
    loop {
        c.literal(&[255])?;
        let tag = c.byte()?;
        if tag == 217 {
            let sent = |p: &Component| p.precision == [0; 64];
            let complete = !frame.components.is_empty() && frame.components.iter().all(sent);
            return c.require(complete && frame.idle == 0);
        }
        let size = c.be16()?.checked_sub(2).ok_or(c.err())?;
        let start = c.pos();
        let mut segment = Cursor::new(c.take(size.into())?);
        let s = &mut segment;
        let mut scan = None;
        let result = (|| {
            s.require(size > 0)?;
            match tag {
                224 if start == 6 => {
                    frame.jfif = true;
                    density(s)?;
                }
                219 | 196 => frame.tables(s, tag == 219)?,
                221 => {
                    let interval = s.be16()?.into();
                    s.require(frame.idle & INTERVAL == 0 && interval != frame.interval)?;
                    frame.interval = interval;
                    frame.idle |= INTERVAL;
                }
                192 | 194 => {
                    frame.progressive = tag == 194;
                    frame.header(s)?;
                }
                218 => scan = Some(frame.scan(s)?),
                _ => return Err(s.err()),
            }
            s.require(s.rest().is_empty())
        })();
        result.map_err(|e| e.at(start, true))?;
        if let Some(scan) = scan {
            frame.entropy(c, &scan)?;
        }
    }
}

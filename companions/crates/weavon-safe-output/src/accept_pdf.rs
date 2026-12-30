use crate::{
    Assets,
    GrammarId::*,
    artifact,
    codec::inflate,
    cursor::{Cursor, Error, Parse, ensure, filled},
    embedded,
    grammar::{Rules, decimal, fields, within},
};
use weavon_base::{BoundedVec, Fuel};

type Entries<'a> = BoundedVec<(&'a [u8], Cursor<'a>)>;

struct Object<'a> {
    offset: usize,
    entries: Entries<'a>,
    stream: Option<(usize, &'a [u8])>,
}

struct Name<'a> {
    owner: usize,
    kind: u8,
    name: &'a [u8],
    target: usize,
    used: bool,
}

struct Document<'a, 'f> {
    rules: Rules,
    objects: &'a [Object<'a>],
    roles: BoundedVec<(&'static str, usize)>,
    names: BoundedVec<Name<'a>>,
    queue: BoundedVec<usize>,
    items: u64,
    saves: u8,
    fuel: &'f mut Fuel,
}

fn ws(c: &mut Cursor<'_>) {
    c.run(|b| b" \n\r\t".contains(&b));
}

fn eol(c: &mut Cursor<'_>) -> Parse<()> {
    c.eat(b"\r");
    c.literal(b"\n")
}

fn word<'a>(c: &mut Cursor<'a>) -> Parse<&'a [u8]> {
    let word = c.run(|b| b.is_ascii_graphic() && !b"()<>[]{}/%#".contains(&b));
    c.require(!word.is_empty())?;
    Ok(word)
}

fn name<'a>(c: &mut Cursor<'a>) -> Parse<&'a [u8]> {
    c.literal(b"/")?;
    word(c)
}

fn small(s: &[u8]) -> Option<usize> {
    Some(u32::try_from(decimal(s)?).ok()? as usize)
}

fn uint(c: &mut Cursor<'_>) -> Parse<usize> {
    small(word(c)?).ok_or(c.err())
}

fn real(s: &[u8]) -> Option<f64> {
    let digits = s.strip_prefix(b"-").unwrap_or(s);
    let plain = digits.iter().all(|b| *b == b'.' || b.is_ascii_digit());
    let s = core::str::from_utf8(s).ok()?;
    s.parse().ok().filter(|_| plain && s.len() <= 20)
}

fn atom<'a>(c: &mut Cursor<'a>) -> Parse<&'a [u8]> {
    let start = c.pos();
    c.eat(b"/");
    word(c)?;
    c.eat(b" 0 R");
    c.since(start)
}

fn reference(s: &[u8]) -> Option<usize> {
    small(s.strip_suffix(b" 0 R")?)?.checked_sub(1)
}

fn text(c: &mut Cursor<'_>) -> Parse<()> {
    if c.eat(b"<") {
        let digits = c.run(|b| b.is_ascii_hexdigit());
        c.require(digits.len().is_multiple_of(2))?;
        return c.literal(b">");
    }
    c.literal(b"(")?;
    loop {
        match c.byte()? {
            b')' => return Ok(()),
            b'\\' => {
                ensure(b"()\\nrtbf".contains(&c.byte()?), c.pos())?;
            }
            b'(' | 0..=31 => return Err(c.err()),
            _ => (),
        }
    }
}

fn dictionary<'a>(c: &mut Cursor<'a>, levels: u8, fuel: &mut Fuel) -> Parse<Entries<'a>> {
    let mut entries = Entries::new();
    c.require(levels > 0)?;
    fuel.enter()?;
    fuel.step(1)?;
    c.literal(b"<<")?;
    loop {
        ws(c);
        if c.eat(b">>") {
            fuel.leave()?;
            return Ok(entries);
        }
        let key = name(c)?;
        fuel.step(entries.len())?;
        c.require(key.len() <= 64 && entries.len() < 256 && lookup(&entries, key).is_none())?;
        ws(c);
        let start = c.pos();
        if c.rest().starts_with(b"<<") {
            dictionary(c, levels - 1, fuel)?;
        } else if c.eat(b"[") {
            ws(c);
            while !c.eat(b"]") {
                atom(c)?;
                ws(c);
            }
        } else {
            atom(c)?;
        }
        let value = c.span(start)?;
        fuel.step(value.rest().len())?;
        entries.push((key, value), fuel)?;
    }
}

fn lookup<'a>(entries: &Entries<'a>, key: &[u8]) -> Option<Cursor<'a>> {
    entries.iter().find(|e| e.0 == key).map(|e| e.1)
}

impl<'a> Document<'a, '_> {
    fn field(&self, index: usize, key: &str) -> &'a [u8] {
        let object = self.objects.get(index);
        let value = object.and_then(|o| lookup(&o.entries, key.as_bytes()));
        value.map_or(b"", |v| v.rest())
    }

    fn size(&self, index: usize, key: &str) -> usize {
        small(self.field(index, key)).unwrap_or_default()
    }

    fn role(&self, i: usize) -> (&'static str, usize) {
        self.roles.get(i).copied().unwrap_or(("", i))
    }

    fn assign(&mut self, s: &[u8], role: &'static str, owner: usize) -> Parse<Option<usize>> {
        let (mode, role) = role.split_at_checked(1).unwrap_or_default();
        let target = reference(s);
        let slot = target.and_then(|i| self.roles.get_mut(i));
        let Some((target, slot)) = target.zip(slot) else {
            return Ok(None);
        };
        if slot.0.is_empty() {
            *slot = (role, owner);
            self.queue.push(target, self.fuel)?;
        } else if mode != "*" || slot.0 != role {
            return Ok(None);
        }
        Ok(Some(target))
    }

    fn fits(&mut self, kind: &'static str, s: &[u8], i: usize) -> Parse<bool> {
        let (number, owner) = (decimal(s), self.role(i).1);
        Ok(match kind {
            "%uint" => number.is_some(),
            "%number" => real(s).is_some(),
            "%alpha" => real(s).is_some_and(|x| 0.0 < x && x <= 1.0),
            "%font" => {
                let known = |b: &u8| b.is_ascii_alphanumeric() || b"/-+_".contains(b);
                s.starts_with(b"/") && s.len() <= 64 && s.iter().all(known)
            }
            "%base" => self.field(owner, "BaseFont") == s,
            "%size" => number == Some(self.objects.len() as u64 + 1),
            "%items" => self.items > 0 && number == Some(self.items),
            "%from" => {
                let ok = self.items > 0 && number.is_some_and(|n| n < 256);
                self.items = self.items.saturating_add(number.unwrap_or(256));
                ok
            }
            "%upto" => number.is_some_and(|n| n < 256 && n + 1 == self.items),
            "^Pages" => reference(s) == Some(owner),
            _ if kind.starts_with(['@', '*']) => self.assign(s, kind, i)?.is_some(),
            _ => kind.as_bytes() == s || number.is_some_and(|n| within(kind, n)),
        })
    }

    fn typed(&mut self, kind: &'static str, mut v: Cursor<'a>, i: usize) -> Parse<()> {
        if let Some(role) = kind.strip_prefix('{') {
            let entries = dictionary(&mut v, 2, self.fuel)?;
            return self.check(role, &entries, v.pos(), i);
        }
        if let Some((kind, prefixes, role)) = names(kind) {
            for (name, value) in dictionary(&mut v, 1, self.fuel)?.iter() {
                let digits = |p: &str| name.strip_prefix(p.as_bytes()).and_then(decimal);
                let target = self.assign(value.rest(), role, i)?;
                let known = prefixes.split(',').any(|p| digits(p).is_some());
                let name = Name {
                    owner: i,
                    kind,
                    name,
                    target: target.filter(|_| known).ok_or(value.err())?,
                    used: false,
                };
                self.names.push(name, self.fuel)?;
            }
            return Ok(());
        }
        if kind == "%rect" {
            let mut sides = [0.0; 4];
            v.literal(b"[")?;
            for side in &mut sides {
                ws(&mut v);
                *side = real(atom(&mut v)?).ok_or(v.err())?;
            }
            let [left, bottom, right, top] = sides;
            ws(&mut v);
            v.literal(b"]")?;
            return v.require(left < right && bottom < top);
        }
        let list = v.eat(b"[");
        if list {
            self.items = 0;
        }
        loop {
            ws(&mut v);
            if list && v.eat(b"]") {
                return Ok(());
            }
            let s = atom(&mut v)?;
            let mut fits = false;
            for kind in kind.split('|') {
                let kind = if list {
                    kind.strip_prefix('[')
                } else {
                    Some(kind)
                };
                if let Some(kind) = kind.filter(|_| !fits) {
                    fits = self.fits(kind, s, i)?;
                }
            }
            v.require(fits)?;
            if !list {
                return Ok(());
            }
            self.items += 1;
        }
    }

    fn check(&mut self, role: &str, entries: &Entries<'a>, at: usize, i: usize) -> Parse<()> {
        let rule = self.rules.select(role, entries.len(), |key, kind| {
            let value = lookup(entries, key.as_bytes())?;
            let same = |k: &str| k.as_bytes() == value.rest();
            Some(!kind.starts_with('/') || kind.split('|').any(same))
        });
        for (key, kind) in fields(rule.ok_or(Error::Syntax(at))?) {
            if let Some(value) = lookup(entries, key.as_bytes()) {
                self.typed(kind.strip_prefix('?').unwrap_or(kind), value, i)?;
            }
        }
        Ok(())
    }

    fn connect(&mut self) -> Parse<()> {
        while let Some(i) = self.queue.pop() {
            let Some(object) = self.objects.get(i) else {
                continue;
            };
            let (role, owner) = self.role(i);
            self.check(role, &object.entries, object.offset, i)?;
            let sized = |i| !self.field(i, "MediaBox").is_empty();
            ensure(role != "Page" || sized(i) || sized(owner), object.offset)?;
        }
        let mut objects = self.objects.iter().zip(self.roles.iter());
        let lost = objects.find(|(_, role)| role.0.is_empty());
        lost.map_or(Ok(()), |(o, _)| Err(Error::Syntax(o.offset)))
    }

    fn stream(&mut self, i: usize, assets: &mut Assets) -> Parse<()> {
        let Some((start, data)) = self.objects.get(i).and_then(|o| o.stream) else {
            return Ok(());
        };
        let (role, owner) = self.role(i);
        let image = self.field(i, "Subtype") == b"/Image";
        let filter = self.field(i, "Filter");
        let [width, height, bits] =
            ["Width", "Height", "BitsPerComponent"].map(|key| self.size(i, key));
        let channels = match self.field(i, "ColorSpace") {
            b"/DeviceGray" => 1,
            b"/DeviceRGB" => 3,
            _ => 4,
        };
        if filter == b"/DCTDecode" {
            let frame = Some((width, height, channels));
            return embedded(SafeImageV1, data, (start, true), frame, assets, self.fuel);
        }
        let row = width * bits * channels;
        let size = match role {
            "FontFile2" => Some(self.size(i, "Length1")),
            _ if image => {
                let size = u32::try_from(row.div_ceil(8) as u64 * height as u64);
                Some(size.map_err(|_| Error::Syntax(start))? as usize)
            }
            _ => None,
        };
        let stored = filter.is_empty();
        let decoded;
        let bytes = if stored {
            data
        } else {
            decoded = inflate(data, true, size, self.fuel).map_err(|e| e.at(start, true))?;
            &decoded
        };
        let spare = 255u8.checked_shr((row % 8) as u32).unwrap_or_default();
        let clear = |r: &[u8]| r.last().is_some_and(|b| b & spare == 0);
        let ok = match role {
            "FontFile2" => bytes.starts_with(&[0, 1, 0, 0]),
            "FontFile3" => bytes.starts_with(b"OTTO"),
            _ if image && row % 8 > 0 => {
                self.fuel.step(height)?;
                bytes.chunks(row.div_ceil(8)).all(clear)
            }
            _ => true,
        };
        ensure(ok && size.is_none_or(|n| n == bytes.len()), start)?;
        if role.starts_with("FontFile") {
            return embedded(SafeFontV1, bytes, (start, stored), None, assets, self.fuel);
        }
        if image {
            return Ok(());
        }
        let scope = if role == "XObject" {
            i
        } else if self.field(owner, "Resources").is_empty() {
            self.role(owner).1
        } else {
            owner
        };
        self.content(bytes, scope).map_err(|e| e.at(start, stored))
    }

    fn content(&mut self, data: &[u8], scope: usize) -> Parse<()> {
        self.fuel.step(data.len())?;
        let mut c = Cursor::new(data);
        let mut state = "page";
        let mut args = [(0u8, 0f64); 6];
        let mut count = 0;
        loop {
            ws(&mut c);
            let mut value = 0.0;
            let kind = match c.rest().first() {
                None => return c.require(state == "page" && self.saves == 0 && count == 0),
                Some(b'(' | b'<') => {
                    text(&mut c)?;
                    b's'
                }
                Some(b'[') => {
                    c.take(1)?;
                    ws(&mut c);
                    while !c.eat(b"]") {
                        if matches!(c.rest().first(), Some(b'(' | b'<')) {
                            text(&mut c)?;
                        } else {
                            real(word(&mut c)?).ok_or(c.err())?;
                        }
                        ws(&mut c);
                    }
                    b'a'
                }
                Some(b'/') => {
                    let key = name(&mut c)?;
                    self.fuel.step(self.names.len())?;
                    let mut names = self.names.iter_mut();
                    let name = names.find(|n| n.owner == scope && n.name == key);
                    let name = name.ok_or(c.err())?;
                    name.used = true;
                    name.kind
                }
                Some(_) => {
                    let s = word(&mut c)?;
                    let Some(number) = real(s) else {
                        let op = core::str::from_utf8(s).unwrap_or_default();
                        let args = args.get(..count).unwrap_or_default();
                        state = self.operator(op, state, args)?.ok_or(c.err())?;
                        count = 0;
                        continue;
                    };
                    value = number;
                    b'n'
                }
            };
            *args.get_mut(count).ok_or(c.err())? = (kind, value);
            count += 1;
        }
    }

    fn operator(
        &mut self,
        op: &str,
        state: &'static str,
        args: &[(u8, f64)],
    ) -> Parse<Option<&'static str>> {
        let rule = self.rules.all(op).first().map_or("", |r| r.1);
        let mut parts = rule.split(' ');
        let mut part = || parts.next().unwrap_or_default();
        let (from, to, operands) = (part(), part(), part());
        let ok = from.split('|').any(|s| s == state)
            && operands.len() == args.len()
            && operands.bytes().zip(args).all(operand)
            && (!matches!(op, "cm" | "Tm") || invertible(args))
            && (op != "q" || self.saves < 28)
            && (op != "Q" || self.saves > 0);
        if ok && op == "q" {
            self.fuel.enter()?;
            self.saves += 1;
        } else if ok && op == "Q" {
            self.fuel.leave()?;
            self.saves -= 1;
        }
        Ok(ok.then_some(if to == "=" { state } else { to }))
    }

    fn settle(&self) -> Parse<()> {
        let form = |i: usize| self.field(i, "Subtype") == b"/Form";
        let bad = |n: &&Name<'_>| !n.used || form(n.owner) && form(n.target);
        let owner = self.names.iter().find(bad).map(|n| n.owner);
        let object = owner.and_then(|i| self.objects.get(i));
        object.map_or(Ok(()), |o| Err(Error::Syntax(o.offset)))
    }
}

fn names(kind: &'static str) -> Option<(u8, &'static str, &'static str)> {
    let mut parts = kind.strip_prefix('<')?.split(':');
    let kind = parts.next()?.bytes().next()?;
    Some((kind, parts.next()?, parts.next()?))
}

fn operand((pattern, &(kind, x)): (u8, &(u8, f64))) -> bool {
    match pattern {
        _ if kind == pattern => true,
        _ if kind != b'n' => false,
        b'u' => (0.0..=1.0).contains(&x),
        b'z' => x != 0.0,
        b'p' => x >= 0.0,
        b'e' => [0.0, 1.0, 2.0].contains(&x),
        _ => false,
    }
}

fn invertible(args: &[(u8, f64)]) -> bool {
    matches!(args, [(_, a), (_, b), (_, c), (_, d), ..] if a * d != b * c)
}

fn xref(c: &mut Cursor<'_>, objects: &[Object<'_>]) -> Parse<()> {
    c.literal(b"xref")?;
    eol(c)?;
    c.literal(b"0 ")?;
    ensure(uint(c)? == objects.len() + 1, c.pos())?;
    eol(c)?;
    let rows = objects.iter().map(|o| (o.offset, b" 00000 n"));
    for (offset, kind) in core::iter::once((0, b" 65535 f")).chain(rows) {
        for place in (0..10).rev() {
            c.literal(&[b'0' + (offset as u64 / 10u64.pow(place) % 10) as u8])?;
        }
        c.literal(kind)?;
        if !c.eat(b"\r\n") {
            c.literal(b" \n")?;
        }
    }
    Ok(())
}

pub fn pdf(c: &mut Cursor<'_>, assets: &mut Assets, fuel: &mut Fuel) -> Parse<()> {
    c.literal(b"%PDF-")?;
    let version = c.take(3)?;
    let known: [&[u8]; 5] = [b"1.4", b"1.5", b"1.6", b"1.7", b"2.0"];
    c.require(known.contains(&version))?;
    eol(c)?;
    if c.eat(b"%") {
        let marker = c.run(|b| b >= 128);
        c.require(marker.len() == 4)?;
        eol(c)?;
    }
    let mut objects = BoundedVec::new();
    while !c.rest().starts_with(b"xref") {
        let offset = c.pos();
        ensure(uint(c)? == objects.len() + 1, c.pos())?;
        c.literal(b" 0 obj")?;
        ws(c);
        let entries = dictionary(c, 3, fuel)?;
        ws(c);
        let mut stream = None;
        if let Some(mut length) = lookup(&entries, b"Length") {
            let length = uint(&mut length)?;
            c.literal(b"stream")?;
            eol(c)?;
            stream = Some((c.pos(), c.take(length)?));
            eol(c)?;
            c.literal(b"endstream")?;
            ws(c);
        }
        c.literal(b"endobj")?;
        eol(c)?;
        let object = Object {
            offset,
            entries,
            stream,
        };
        objects.push(object, fuel)?;
    }
    let start = c.pos();
    xref(c, &objects)?;
    c.literal(b"trailer")?;
    ws(c);
    let trailer = dictionary(c, 1, fuel)?;
    ws(c);
    c.literal(b"startxref")?;
    eol(c)?;
    ensure(uint(c)? == start, c.pos())?;
    eol(c)?;
    c.literal(b"%%EOF")?;
    if !c.rest().is_empty() {
        eol(c)?;
    }
    let count = objects.len();
    let mut document = Document {
        rules: Rules::load(&[artifact(SafePdfV1)], fuel)?,
        objects: &objects,
        roles: filled(("", count), count, fuel)?,
        names: BoundedVec::new(),
        queue: BoundedVec::new(),
        items: 0,
        saves: 0,
        fuel,
    };
    document.check("Trailer", &trailer, start, count)?;
    document.connect()?;
    for i in 0..count {
        document.stream(i, assets)?;
    }
    document.settle()
}

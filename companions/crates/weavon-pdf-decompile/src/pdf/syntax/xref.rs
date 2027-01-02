use super::*;
use alloc::collections::BTreeSet;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Location {
    Free,
    Direct(usize, u32),
    Packed(u32, u32),
}
type Index = BTreeMap<u32, Location>;

fn direct<'a>(
    data: &'a [u8],
    at: usize,
    index: &Index,
    f: &mut Fuel,
) -> Result<((u32, u32), Object<'a>)> {
    let mut p = Lexer(data.get(at..).ok_or(BAD)?);
    read_object(data, &mut p, index, f)
}

pub(super) fn fragment<'a>(data: &'a [u8], f: &mut Fuel) -> Result<(Objects<'a>, Option<Value>)> {
    let mut p = Lexer(data);
    let mut index = Index::new();
    let mut objects = Objects(BTreeMap::new());
    let mut root = None;
    loop {
        p.skip(f)?;
        if p.0.is_empty() {
            return Ok((objects, root));
        }
        if p.eat(b"trailer") {
            let trailer = p.read(true, f)?;
            if trailer.get("Encrypt").is_some() {
                return Err(Error::Unsupported("encrypted PDF"));
            }
            if let Some(&Value::Ref(i, g)) = trailer.get("Root") {
                root = Some(Value::Ref(i, g));
            }
            p.skip(f)?;
            if !p.0.is_empty() {
                return Err(BAD);
            }
            return Ok((objects, root));
        }
        let pos = data.len() - p.0.len();
        let (key, obj) = read_object(data, &mut p, &index, f)?;
        insert(&mut index, key.0, Location::Direct(pos, key.1), f)?;
        if obj.value.is("Type", "Catalog") {
            root = Some(Value::Ref(key.0, key.1));
        }
        if objects.0.insert(key, obj).is_some() {
            return Err(BAD);
        }
    }
}

fn read_object<'a>(
    data: &'a [u8],
    p: &mut Lexer<'a>,
    index: &Index,
    f: &mut Fuel,
) -> Result<((u32, u32), Object<'a>)> {
    let key = (p.uint(f)?, p.uint(f)?);
    if p.token(f)? != "obj" {
        return Err(BAD);
    }
    let value = p.read(true, f)?;
    p.skip(f)?;
    let stream = if p.eat(b"stream") {
        if !p.eat(b"\r\n") && !p.eat(b"\n") && !p.eat(b"\r") {
            return Err(BAD);
        }
        let size = match value.get("Length").ok_or(BAD)? {
            Value::Ref(id, g) => {
                let Some(&Location::Direct(pos, generation)) = index.get(id) else {
                    return Err(BAD);
                };
                if *g != generation {
                    return Err(BAD);
                }
                let mut length = Lexer(data.get(pos..).ok_or(BAD)?);
                if length.uint(f)? != *id || length.uint(f)? != *g || length.token(f)? != "obj" {
                    return Err(BAD);
                }
                let n = length.uint(f)?;
                if length.token(f)? != "endobj" {
                    return Err(BAD);
                }
                n
            }
            n => n.int()?,
        } as usize;
        let bytes = p.0.get(..size).ok_or(BAD)?;
        p.0 = &p.0[size..];
        if p.token(f)? != "endstream" {
            return Err(BAD);
        }
        Some(bytes)
    } else {
        None
    };
    if p.token(f)? != "endobj" {
        return Err(BAD);
    }
    Ok((key, Object { value, stream }))
}
fn insert(index: &mut Index, id: u32, where_: Location, f: &mut Fuel) -> Result<()> {
    charge(f, 1, 384, 32)?;
    if index.len() >= 500_000 {
        return Err(Error::Limit);
    }
    index.entry(id).or_insert(where_);
    Ok(())
}
fn classic(p: &mut Lexer<'_>, index: &mut Index, f: &mut Fuel) -> Result<Value> {
    loop {
        p.skip(f)?;
        if p.eat(b"trailer") {
            return p.read(true, f);
        }
        let first = p.uint(f)?;
        for n in 0..p.uint(f)? {
            let offset = p.uint(f)?;
            let g = p.uint(f)?;
            let loc = match p.token(f)? {
                "f" => Location::Free,
                "n" => Location::Direct(offset as usize, g),
                _ => return Err(BAD),
            };
            insert(index, first.checked_add(n).ok_or(BAD)?, loc, f)?;
        }
    }
}
fn unpack(data: &[u8], columns: usize, predictor: u32, f: &mut Fuel) -> Result<Vec<u8>> {
    charge(f, data.len(), 1, 8)?;
    if predictor == 1 {
        return Ok(data.to_vec());
    }
    if !(10..=15).contains(&predictor) || !data.len().is_multiple_of(columns + 1) {
        return Err(Error::Unsupported("xref predictor"));
    }
    let mut out = Vec::<u8>::with_capacity(data.len());
    for row in data.chunks_exact(columns + 1) {
        for (i, &x) in row[1..].iter().enumerate() {
            let prior = if out.len() >= columns {
                out[out.len() - columns]
            } else {
                0
            };
            let left = if i > 0 { out[out.len() - 1] } else { 0 };
            let base = match row[0] {
                0 => 0,
                1 => left,
                2 => prior,
                3 => ((u16::from(prior) + u16::from(left)) / 2) as u8,
                4 => {
                    let c = if i > 0 && out.len() > columns {
                        out[out.len() - columns - 1]
                    } else {
                        0
                    };
                    let estimate = i32::from(left) + i32::from(prior) - i32::from(c);
                    [left, prior, c]
                        .into_iter()
                        .min_by_key(|&v| estimate.abs_diff(i32::from(v)))
                        .ok_or(BAD)?
                }
                _ => return Err(BAD),
            };
            out.push(x.wrapping_add(base))
        }
    }
    Ok(out)
}
fn cross_stream(data: &[u8], offset: usize, index: &mut Index, f: &mut Fuel) -> Result<Value> {
    let (key, obj) = direct(data, offset, index, f)?;
    let desc = &obj.value;
    if !desc.is("Type", "XRef") {
        return Err(BAD);
    }
    let [a, b, c] = desc.get("W").ok_or(BAD)?.array()? else {
        return Err(BAD);
    };
    let sizes = [a.int()? as usize, b.int()? as usize, c.int()? as usize];
    let stride = sizes
        .iter()
        .try_fold(0usize, |acc, &n| acc.checked_add(n))
        .ok_or(BAD)?;
    if stride == 0 || sizes.iter().any(|&n| n > 8) {
        return Err(BAD);
    }
    let mut ranges = Vec::new();
    if let Some(v) = desc.get("Index") {
        for pair in v.array()?.chunks(2) {
            let [first, count] = pair else {
                return Err(BAD);
            };
            ranges.push((first.int()?, count.int()?));
        }
    } else {
        ranges.push((0, desc.get("Size").ok_or(BAD)?.int()?))
    }
    let parms = desc.get("DecodeParms").map(|v| {
        if let Value::Array(a) = v {
            a.first().unwrap_or(v)
        } else {
            v
        }
    });
    let predictor = parms
        .and_then(|v| v.get("Predictor"))
        .map(Value::int)
        .transpose()?
        .unwrap_or(1);
    let mut objects = Objects(BTreeMap::new());
    objects.0.insert(key, obj);
    let bytes = objects.stream(&Value::Ref(key.0, key.1), f)?;
    let rows = unpack(&bytes, stride, predictor, f)?;
    let mut chunks = rows.chunks_exact(stride);
    for (first, count) in ranges {
        for n in 0..count {
            let mut row = chunks.next().ok_or(BAD)?;
            let mut fields = [0u32; 3];
            for (field, size) in fields.iter_mut().zip(sizes) {
                let (v, rest) = row.split_at(size);
                row = rest;
                for &byte in v {
                    *field = field
                        .checked_mul(256)
                        .and_then(|x| x.checked_add(u32::from(byte)))
                        .ok_or(BAD)?;
                }
            }
            let [kind, pos, g] = fields;
            let loc = match if sizes[0] == 0 { 1 } else { kind } {
                0 => Location::Free,
                1 => Location::Direct(pos as usize, g),
                2 => Location::Packed(pos, g),
                _ => return Err(BAD),
            };
            insert(index, first.checked_add(n).ok_or(BAD)?, loc, f)?;
        }
    }
    if !chunks.remainder().is_empty() || chunks.next().is_some() {
        return Err(BAD);
    }
    Ok(objects.0.remove(&key).ok_or(BAD)?.value)
}
pub(super) fn load<'a>(data: &'a [u8], f: &mut Fuel) -> Result<(Objects<'a>, Value)> {
    if data.len() > 128 * 1024 * 1024 {
        return Err(Error::Limit);
    }
    charge(f, data.len(), 0, 6)?;
    if !data.starts_with(b"%PDF-") || !data.trim_ascii_end().ends_with(b"%%EOF") {
        return Err(BAD);
    }
    let start = data
        .windows(9)
        .rposition(|s| s == b"startxref")
        .ok_or(BAD)?;
    let mut next = Some(Lexer(&data[start + 9..]).uint(f)?);
    let mut visited = BTreeSet::new();
    let mut root = None;
    let mut index = Index::new();
    while let Some(pos) = next {
        if visited.len() >= 64 || !visited.insert(pos) || pos as usize >= start {
            return Err(BAD);
        }
        let mut p = Lexer(&data[pos as usize..]);
        p.skip(f)?;
        let trailer = if p.eat(b"xref") {
            classic(&mut p, &mut index, f)?
        } else {
            cross_stream(data, pos as usize, &mut index, f)?
        };
        if trailer.get("Encrypt").is_some() {
            return Err(Error::Unsupported("encrypted PDF"));
        }
        if trailer.get("XRefStm").is_some() {
            return Err(Error::Unsupported("hybrid reference"));
        }
        if root.is_none()
            && let Some(&Value::Ref(i, g)) = trailer.get("Root")
        {
            root = Some(Value::Ref(i, g))
        }
        next = trailer.get("Prev").map(Value::int).transpose()?;
    }
    let mut objects = Objects(BTreeMap::new());
    let mut packed = BTreeSet::new();
    for (&id, &loc) in &index {
        match loc {
            Location::Direct(pos, g) => {
                let (key, obj) = direct(data, pos, &index, f)?;
                if key != (id, g) {
                    return Err(BAD);
                }
                objects.0.insert(key, obj);
            }
            Location::Packed(stream, _) => {
                packed.insert(stream);
            }
            Location::Free => {}
        }
    }
    for stream in packed {
        let id = Value::Ref(stream, 0);
        let raw = objects.stream(&id, f)?;
        let obj = objects.resolve(&id)?;
        if !obj.is("Type", "ObjStm") {
            return Err(BAD);
        }
        let n = obj.get("N").ok_or(BAD)?.int()?;
        let first = obj.get("First").ok_or(BAD)?.int()? as usize;
        let mut header = Lexer(raw.get(..first).ok_or(BAD)?);
        let mut last = None;
        let mut rising = true;
        for j in 0..n {
            charge(f, 1, 384, 32)?;
            let key = header.uint(f)?;
            let offset = header.uint(f)?;
            rising &= last.replace(offset).is_none_or(|last| last < offset);
            let at = first.checked_add(offset as usize).ok_or(BAD)?;
            if index.get(&key) != Some(&Location::Packed(stream, j)) {
                continue;
            }
            let value = Lexer(raw.get(at..).ok_or(BAD)?).read(true, f)?;
            objects.0.insert(
                (key, 0),
                Object {
                    value,
                    stream: None,
                },
            );
        }
        if !rising {
            return Err(BAD);
        }
    }
    Ok((objects, root.ok_or(BAD)?))
}

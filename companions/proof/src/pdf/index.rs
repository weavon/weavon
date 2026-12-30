use super::*;

#[derive(Clone, Copy)]
enum Location {
    Plain(usize),
    Packed(usize, usize),
    Free,
}

#[derive(Default)]
struct Index {
    entries: BTreeMap<usize, Location>,
    offsets: BTreeSet<usize>,
    sections: BTreeSet<usize>,
    root: Option<usize>,
}

fn stream_bytes<'a>(t: &mut Tokens<'a>, length: usize) -> Result<&'a [u8]> {
    let raw =
        t.0.strip_prefix(b"\r\n")
            .or_else(|| t.0.strip_prefix(b"\n"))
            .ok_or(Invalid)?;
    let (stream, rest) = raw.split_at_checked(length).ok_or(Invalid)?;
    t.0 = rest;
    check(t.take(b"endstream"))?;
    Ok(stream)
}

fn numbers(input: &[u8], limit: usize) -> Result<Vec<usize>> {
    let mut t = Tokens(input);
    check(t.take(b"["))?;
    let mut result = Vec::new();
    while !t.take(b"]") {
        if result.len() >= limit {
            return Err(Limit);
        }
        result.push(num(t.pop()?)?);
    }
    Ok(result)
}

impl Index {
    fn record(
        &mut self,
        id: usize,
        loc: Location,
        seen: &mut BTreeSet<usize>,
        f: &mut Fuel,
    ) -> Result<()> {
        if self.entries.len() >= 100_000 {
            return Err(Limit);
        }
        f.reserve(192)?;
        check(seen.insert(id))?;
        if let Location::Plain(at) = loc {
            check(at > 0 && id > 0)?;
            self.offsets.insert(at);
        }
        self.entries.entry(id).or_insert(loc);
        Ok(())
    }

    fn section(
        &mut self,
        source: &[u8],
        at: usize,
        supplement: bool,
        f: &mut Fuel,
    ) -> Result<Option<usize>> {
        if self.sections.len() >= 64 {
            return Err(Limit);
        }
        check(self.sections.insert(at))?;
        self.offsets.insert(at);
        let mut t = Tokens(source.get(at..).ok_or(Invalid)?);
        let mut seen = BTreeSet::new();
        let trailer = if t.take(b"xref") {
            check(!supplement)?;
            let mut table = Vec::new();
            while !t.take(b"trailer") {
                let first = num(t.pop()?)?;
                let len = num(t.pop()?)?;
                if len > 100_000 - table.len() {
                    return Err(Limit);
                }
                f.reserve(len * std::mem::size_of::<(usize, Location)>())?;
                for i in 0..len {
                    let pos = num(t.pop()?)?;
                    let generation = num(t.pop()?)?;
                    let loc = match t.pop()? {
                        b"n" if generation == 0 => Location::Plain(pos),
                        b"f" => Location::Free,
                        _ => return Err(Unsupported),
                    };
                    table.push((first.checked_add(i).ok_or(Invalid)?, loc));
                }
            }
            let trailer = t.value(0)?;
            if let Some(link) = get(trailer, b"/XRefStm")? {
                self.section(source, num(link)?, true, f)?;
            }
            for (id, loc) in table {
                self.record(id, loc, &mut seen, f)?;
            }
            trailer
        } else {
            let id = num(t.pop()?)?;
            check(id > 0 && t.take(b"0") && t.take(b"obj"))?;
            let dict = t.value(0)?;
            check(required(dict, b"/Type")? == b"/XRef" && t.take(b"stream"))?;
            let bytes = stream_bytes(&mut t, num(required(dict, b"/Length")?)?)?;
            check(t.take(b"endobj"))?;
            let data = match filters::single(dict, b"/Filter")? {
                Some(b"/FlateDecode" | b"/Fl") => {
                    Cow::Owned(filters::flate(bytes, dict, 8 << 20, f)?)
                }
                None => Cow::Borrowed(bytes),
                _ => return Err(Unsupported),
            };
            let widths = numbers(required(dict, b"/W")?, 3)?;
            check(
                widths.len() == 3
                    && widths.iter().all(|&w| w <= 8)
                    && widths.iter().sum::<usize>() > 0,
            )?;
            let size = num(required(dict, b"/Size")?)?;
            let ranges = match get(dict, b"/Index")? {
                Some(v) => numbers(v, 200_000)?,
                None => vec![0, size],
            };
            check(ranges.len().is_multiple_of(2))?;
            let mut raw = &data[..];
            let mut field = |width, default| {
                let (v, tail) = raw.split_at_checked(width).ok_or(Invalid)?;
                raw = tail;
                Ok::<usize, Error>(if width == 0 {
                    default
                } else {
                    v.iter().fold(0usize, |n, &b| (n << 8) | usize::from(b))
                })
            };
            for &[start, count] in ranges.as_chunks::<2>().0 {
                let end = start.checked_add(count).ok_or(Invalid)?;
                check(end <= size)?;
                for key in start..end {
                    let kind = field(widths[0], 1)?;
                    let a = field(widths[1], 0)?;
                    let b = field(widths[2], 0)?;
                    let loc = match kind {
                        0 => Location::Free,
                        1 if b == 0 => Location::Plain(a),
                        2 if key > 0 && a > 0 => Location::Packed(a, b),
                        _ => return Err(Unsupported),
                    };
                    self.record(key, loc, &mut seen, f)?;
                }
            }
            check(raw.is_empty())?;
            dict
        };
        if get(trailer, b"/Encrypt")?.is_some()
            || (supplement && get(trailer, b"/XRefStm")?.is_some())
        {
            return Err(Unsupported);
        }
        if supplement {
            return Ok(None);
        }
        if self.root.is_none() {
            self.root = get(trailer, b"/Root")?.map(object_id).transpose()?;
        }
        get(trailer, b"/Prev")?.map(num).transpose()
    }

    fn object<'a>(&self, source: &'a [u8], id: usize, at: usize) -> Result<Tokens<'a>> {
        let end = self
            .offsets
            .range(at + 1..)
            .next()
            .copied()
            .unwrap_or(source.len());
        let mut t = Tokens(source.get(at..end).ok_or(Invalid)?);
        check(num(t.pop()?)? == id && t.take(b"0") && t.take(b"obj"))?;
        Ok(t)
    }
}

pub(super) fn load<'a>(
    source: &'a [u8],
    records: Vec<Record<'a>>,
    storage: &'a mut Vec<(usize, Vec<u8>)>,
    f: &mut Fuel,
) -> Result<(Pdf<'a>, usize)> {
    check(source.starts_with(b"%PDF-"))?;
    f.step(source.len())?;
    let offset = source
        .windows(9)
        .rposition(|v| v == b"startxref")
        .ok_or(Unsupported)?;
    let mut tail = Tokens(&source[offset + 9..]);
    let xref = num(tail.pop()?)?;
    check(xref < offset && tail.0.trim_ascii() == b"%%EOF")?;
    let mut index = Index::default();
    let mut next = Some(xref);
    while let Some(at) = next {
        next = index.section(&source[..offset], at, false, f)?;
    }
    let mut pdf = Pdf {
        objects: BTreeMap::new(),
        records,
        used: BTreeSet::new(),
        remaining: 256 << 20,
    };
    let mut packed: BTreeMap<usize, BTreeMap<usize, usize>> = BTreeMap::new();
    let mut lengths = Vec::new();
    for (&id, &loc) in &index.entries {
        match loc {
            Location::Free => {}
            Location::Packed(container, slot) => check(
                packed
                    .entry(container)
                    .or_default()
                    .insert(slot, id)
                    .is_none(),
            )?,
            Location::Plain(at) => {
                check(at < offset)?;
                let mut t = index.object(source, id, at)?;
                let value = t.value(0)?;
                let mut obj = Object {
                    value,
                    stream: None,
                };
                if t.take(b"stream") {
                    let length = required(value, b"/Length")?;
                    if let Ok(n) = num(length) {
                        obj.stream = Some(stream_bytes(&mut t, n)?);
                    } else {
                        lengths.push((id, object_id(length)?, t));
                        pdf.objects.insert(id, obj);
                        continue;
                    }
                }
                check(t.take(b"endobj"))?;
                pdf.objects.insert(id, obj);
            }
        }
    }
    let mut deferred = Vec::new();
    for (id, length, mut t) in lengths {
        if let Some(object) = pdf.objects.get(&length) {
            let data = stream_bytes(&mut t, num(object.value)?)?;
            check(t.take(b"endobj"))?;
            pdf.objects.get_mut(&id).ok_or(Invalid)?.stream = Some(data);
        } else {
            deferred.push((id, length, t))
        }
    }
    for (container, mut wanted) in packed {
        let dict = pdf.dict(container)?;
        check(required(dict, b"/Type")? == b"/ObjStm")?;
        let n = num(required(dict, b"/N")?)?;
        let first = num(required(dict, b"/First")?)?;
        if n > 100_000 {
            return Err(Limit);
        }
        let data = pdf.stream(container, f)?;
        let (header, body) = data.split_at_checked(first).ok_or(Invalid)?;
        let mut h = Tokens(header);
        f.reserve(n * 16)?;
        f.step(data.len())?;
        let mut offsets = Vec::with_capacity(n);
        for _ in 0..n {
            offsets.push((num(h.pop()?)?, num(h.pop()?)?));
        }
        check(!h.more())?;
        for (slot, &(id, start)) in offsets.iter().enumerate() {
            let end = offsets.get(slot + 1).map_or(body.len(), |p| p.1);
            let mut t = Tokens(body.get(start..end).ok_or(Invalid)?);
            if let Some(key) = wanted.remove(&slot) {
                check(key == id)?;
                let v = t.value(0)?;
                check(!t.more())?;
                f.reserve(v.len())?;
                storage.push((id, v.to_vec()));
            }
        }
        check(wanted.is_empty())?;
    }
    for (id, value) in storage.iter() {
        check(
            pdf.objects
                .insert(
                    *id,
                    Object {
                        value,
                        stream: None,
                    },
                )
                .is_none(),
        )?;
    }
    for (id, length, mut t) in deferred {
        let data = stream_bytes(&mut t, num(pdf.dict(length)?)?)?;
        check(t.take(b"endobj"))?;
        pdf.objects.get_mut(&id).ok_or(Invalid)?.stream = Some(data);
    }
    Ok((pdf, index.root.ok_or(Invalid)?))
}

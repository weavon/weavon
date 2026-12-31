use super::{content::Part, filters::Predictor, inflate::Inflate, *};

pub(super) const DECODED_BYTES: usize = 256 << 20;

type Span = (u32, u32);

#[derive(Clone, Copy)]
enum Place {
    Plain(u32),
    Packed(u32, u32),
    Free,
}

#[derive(Clone, Copy)]
struct Entry {
    id: u32,
    /// The newest section comes first and wins.
    section: u32,
    place: Place,
}

/// Where each object is. The bytes of an object stay in the source.
#[derive(Clone, Copy)]
enum Object {
    Plain(Span, Option<Span>),
    /// An object stream and the place of the value in its decoded bytes.
    Packed(u32, Span),
}

#[derive(Default)]
pub(super) struct Index {
    entries: Vec<Entry>,
    offsets: Vec<u32>,
    sections: BTreeSet<usize>,
    recorded: u32,
    root: Option<usize>,
}

fn small(n: usize) -> Result<u32> {
    u32::try_from(n).map_err(|_| Limit)
}
fn slice(data: &[u8], (start, end): Span) -> Result<&[u8]> {
    data.get(start as usize..end as usize).ok_or(Invalid)
}
fn span(data: &[u8], part: &[u8]) -> Result<Span> {
    let start = part.as_ptr() as usize - data.as_ptr() as usize;
    Ok((small(start)?, small(start + part.len())?))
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
    /// Follow the cross-reference sections from the newest to the oldest.
    pub fn read(source: &[u8], f: &mut Fuel) -> Result<Self> {
        check(source.starts_with(b"%PDF-"))?;
        f.step(source.len())?;
        let offset = source
            .windows(9)
            .rposition(|v| v == b"startxref")
            .ok_or(Unsupported)?;
        let mut tail = Tokens(&source[offset + 9..]);
        let xref = num(tail.pop()?)?;
        check(xref < offset && tail.0.trim_ascii() == b"%%EOF")?;
        let mut index = Self::default();
        let mut next = Some(xref);
        while let Some(at) = next {
            next = index.section(&source[..offset], at, false, f)?;
        }
        index.entries.sort_unstable_by_key(|x| (x.id, x.section));
        let twice = |x: &[Entry]| (x[0].id, x[0].section) == (x[1].id, x[1].section);
        check(!index.entries.windows(2).any(twice))?;
        index.entries.dedup_by_key(|x| x.id);
        if index.entries.len() > 100_000 {
            return Err(Limit);
        }
        let inside = |x: &Entry| !matches!(x.place, Place::Plain(at) if at as usize >= offset);
        check(index.entries.iter().all(inside))?;
        index.offsets.sort_unstable();
        index.offsets.dedup();
        Ok(index)
    }

    fn record(&mut self, id: usize, place: Place, f: &mut Fuel) -> Result<()> {
        if self.entries.len() >= 400_000 {
            return Err(Limit);
        }
        f.reserve(size_of::<Entry>() * 2)?;
        // Some writers list an unused object at offset 0.
        let place = match place {
            Place::Plain(0) => Place::Free,
            place => place,
        };
        if let Place::Plain(at) = place {
            check(id > 0)?;
            self.offsets.push(at);
        }
        self.entries.push(Entry {
            id: small(id)?,
            section: self.recorded,
            place,
        });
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
        self.offsets.push(small(at)?);
        let mut t = Tokens(source.get(at..).ok_or(Invalid)?);
        let trailer = if t.take(b"xref") {
            check(!supplement)?;
            let mut table = Vec::new();
            while !t.take(b"trailer") {
                let first = num(t.pop()?)?;
                let len = num(t.pop()?)?;
                if len > 100_000 - table.len() {
                    return Err(Limit);
                }
                f.reserve(len * size_of::<(usize, Place)>())?;
                for i in 0..len {
                    let at = small(num(t.pop()?)?)?;
                    let generation = num(t.pop()?)?;
                    let place = match t.pop()? {
                        b"n" if generation == 0 => Place::Plain(at),
                        b"f" => Place::Free,
                        _ => return Err(Unsupported),
                    };
                    table.push((first.checked_add(i).ok_or(Invalid)?, place));
                }
            }
            let trailer = t.value(0)?;
            if let Some(link) = get(trailer, b"/XRefStm")? {
                self.section(source, num(link)?, true, f)?;
            }
            self.recorded += 1;
            for (id, place) in table {
                self.record(id, place, f)?;
            }
            trailer
        } else {
            self.recorded += 1;
            self.stream(&mut t, f)?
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

    /// Read a cross-reference stream and return its dictionary.
    fn stream<'a>(&mut self, t: &mut Tokens<'a>, f: &mut Fuel) -> Result<&'a [u8]> {
        let id = num(t.pop()?)?;
        check(id > 0 && t.take(b"0") && t.take(b"obj"))?;
        let dict = t.value(0)?;
        check(required(dict, b"/Type")? == b"/XRef" && t.take(b"stream"))?;
        let bytes = stream_bytes(t, num(required(dict, b"/Length")?)?)?;
        check(t.take(b"endobj"))?;
        // The index finds the objects, so nothing here can be a reference.
        let data = match filters::single(dict, b"/Filter", &mut Ok)? {
            Some(b"/FlateDecode" | b"/Fl") => {
                let predictor = Predictor::of(dict, &mut Ok)?;
                Cow::Owned(filters::flate(bytes, 0, predictor, 8 << 20, f)?)
            }
            None => Cow::Borrowed(bytes),
            _ => return Err(Unsupported),
        };
        let widths = numbers(required(dict, b"/W")?, 3)?;
        check(
            widths.len() == 3 && widths.iter().all(|&w| w <= 8) && widths.iter().sum::<usize>() > 0,
        )?;
        // Some updates state the size of the update, so `/Index` alone counts.
        let ranges = match get(dict, b"/Index")? {
            Some(v) => numbers(v, 200_000)?,
            None => vec![0, num(required(dict, b"/Size")?)?],
        };
        check(ranges.len().is_multiple_of(2))?;
        let mut raw = &data[..];
        // Some writers add bytes after the last entry.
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
            for key in start..start.checked_add(count).ok_or(Invalid)? {
                let kind = field(widths[0], 1)?;
                let a = field(widths[1], 0)?;
                let b = field(widths[2], 0)?;
                let place = match kind {
                    0 => Place::Free,
                    1 if b == 0 => Place::Plain(small(a)?),
                    2 if key > 0 && a > 0 => Place::Packed(small(a)?, small(b)?),
                    _ => return Err(Unsupported),
                };
                self.record(key, place, f)?;
            }
        }
        Ok(dict)
    }

    pub fn cells(&self) -> Vec<OnceCell<Vec<u8>>> {
        self.streams()
            .into_iter()
            .map(|_| OnceCell::new())
            .collect()
    }
    fn streams(&self) -> BTreeSet<u32> {
        let packed = |x: &Entry| match x.place {
            Place::Packed(stream, _) => Some(stream),
            _ => None,
        };
        self.entries.iter().filter_map(packed).collect()
    }

    /// Check each object of the source and note its place.
    pub fn open<'a>(
        self,
        source: &'a [u8],
        records: Vec<Record<'a>>,
        cells: &'a [OnceCell<Vec<u8>>],
        f: &mut Fuel,
    ) -> Result<(Pdf<'a>, usize)> {
        let streams = Vec::from_iter(self.streams());
        f.reserve(self.entries.len() * size_of::<(u32, Object)>())?;
        let mut pdf = Pdf {
            source,
            objects: Vec::with_capacity(self.entries.len()),
            streams,
            cells,
            records,
            used: BTreeSet::new(),
            remaining: DECODED_BYTES,
        };
        let mut packed = Vec::new();
        let mut lengths = Vec::new();
        for entry in &self.entries {
            let object = pdf.objects.len();
            match entry.place {
                Place::Free => {}
                Place::Packed(stream, slot) => {
                    let cell = pdf.streams.binary_search(&stream).map_err(|_| Invalid)?;
                    packed.push((cell as u32, slot, object as u32));
                    pdf.objects
                        .push((entry.id, Object::Packed(cell as u32, MISSING)));
                }
                Place::Plain(at) => {
                    let next = self.offsets.partition_point(|&x| x <= at);
                    let end = self.offsets.get(next).map_or(source.len(), |&x| x as usize);
                    let mut t = Tokens(source.get(at as usize..end).ok_or(Invalid)?);
                    check(num(t.pop()?)? == entry.id as usize && t.take(b"0") && t.take(b"obj"))?;
                    let value = span(source, t.value(0)?)?;
                    if t.take(b"stream") {
                        lengths.push((object, t));
                    } else {
                        check(t.take(b"endobj"))?;
                    }
                    pdf.objects.push((entry.id, Object::Plain(value, None)));
                }
            }
        }
        // An object stream can hold the length of another stream.
        lengths.retain(|&(object, t)| pdf.measure(object, t, f) != Ok(()));
        packed.sort_unstable();
        check(
            !packed
                .windows(2)
                .any(|x| (x[0].0, x[0].1) == (x[1].0, x[1].1)),
        )?;
        for wanted in packed.chunk_by(|a, b| a.0 == b.0) {
            pdf.unpack(wanted, f)?;
        }
        for (object, t) in lengths {
            pdf.measure(object, t, f)?;
        }
        Ok((pdf, self.root.ok_or(Invalid)?))
    }
}

/// The place of an object whose stream is still unread. No value is empty.
const MISSING: Span = (0, 0);

pub(crate) struct Pdf<'a> {
    source: &'a [u8],
    objects: Vec<(u32, Object)>,
    /// The object streams in ascending order, and their bytes after the first use.
    streams: Vec<u32>,
    cells: &'a [OnceCell<Vec<u8>>],
    records: Vec<Record<'a>>,
    used: BTreeSet<Digest32>,
    remaining: usize,
}

impl<'a> Pdf<'a> {
    fn object(&self, id: usize) -> Result<Object> {
        let at = self.objects.binary_search_by_key(&id, |x| x.0 as usize);
        Ok(self.objects[at.map_err(|_| Invalid)?].1)
    }

    pub fn dict(&mut self, id: usize, f: &mut Fuel) -> Result<&'a [u8]> {
        match self.object(id)? {
            Object::Plain(value, _) => slice(self.source, value),
            Object::Packed(_, MISSING) => Err(Invalid),
            Object::Packed(at, value) => {
                let cell = &self.cells[at as usize];
                if cell.get().is_none() {
                    let id = self.streams[at as usize] as usize;
                    let data = self.decode(id, DECODED_BYTES, f)?.into_owned();
                    f.reserve(data.len())?;
                    cell.get_or_init(|| data);
                }
                slice(cell.get().ok_or(Invalid)?, value)
            }
        }
    }

    /// Follow a reference. Any other value stands for itself, and a missing object is null.
    pub fn resolve(&mut self, v: &'a [u8], f: &mut Fuel) -> Result<&'a [u8]> {
        if !(v.ends_with(b"R") && v[0].is_ascii_digit()) {
            return Ok(v);
        }
        match object_id(v)? {
            id if self.object(id).is_ok() => self.dict(id, f),
            _ => Ok(b"null"),
        }
    }

    /// The value of a key, which can be a reference in any dictionary. Null is no value.
    pub fn get(&mut self, d: &'a [u8], key: &[u8], f: &mut Fuel) -> Result<Option<&'a [u8]>> {
        let value = get(d, key)?.map(|v| self.resolve(v, f)).transpose()?;
        Ok(value.filter(|v| v != b"null"))
    }

    /// The stream of a key. A name in its place is no stream.
    pub fn link(&mut self, d: &'a [u8], key: &[u8], f: &mut Fuel) -> Result<Option<usize>> {
        match self.get(d, key, f)? {
            Some(value) if !value.starts_with(b"/") => object_id(required(d, key)?).map(Some),
            _ => Ok(None),
        }
    }

    pub fn required(&mut self, d: &'a [u8], key: &[u8], f: &mut Fuel) -> Result<&'a [u8]> {
        self.get(d, key, f)?.ok_or(Invalid)
    }

    pub fn stream(&mut self, id: usize, f: &mut Fuel) -> Result<Cow<'a, [u8]>> {
        let decoded = self.decode(id, self.remaining, f)?;
        self.count(decoded.len())?;
        Ok(decoded)
    }

    /// Open a content stream. Only a filter with a predictor needs all of its bytes.
    pub(super) fn part(&mut self, id: usize, f: &mut Fuel) -> Result<Part<'a>> {
        let Object::Plain(dict, Some(stream)) = self.object(id)? else {
            return Err(Invalid);
        };
        let (dict, bytes) = (slice(self.source, dict)?, slice(self.source, stream)?);
        let look = &mut |v| self.resolve(v, f);
        let packed = matches!(
            filters::single(dict, b"/Filter", look)?,
            Some(b"/FlateDecode" | b"/Fl")
        );
        if packed && filters::single(dict, b"/DecodeParms", look)?.is_none() {
            f.step(bytes.len())?;
            return Ok(Part::Packed(Inflate::new(bytes)?));
        }
        Ok(Part::Whole(self.stream(id, f)?, 0))
    }

    /// Charge decoded bytes to the limit of the whole document.
    pub fn count(&mut self, bytes: usize) -> Result<()> {
        self.remaining = self.remaining.checked_sub(bytes).ok_or(Limit)?;
        Ok(())
    }

    pub fn is_exhausted(&self) -> bool {
        self.records.len() == self.used.len()
    }

    fn decode(&mut self, id: usize, limit: usize, f: &mut Fuel) -> Result<Cow<'a, [u8]>> {
        let Object::Plain(dict, Some(stream)) = self.object(id)? else {
            return Err(Invalid);
        };
        let (dict, bytes) = (slice(self.source, dict)?, slice(self.source, stream)?);
        f.step(bytes.len())?;
        let look = &mut |v| self.resolve(v, f);
        let filter = filters::single(dict, b"/Filter", look)?;
        let predictor = Predictor::of(dict, look)?;
        match filter {
            None => Ok(Cow::Borrowed(bytes)),
            Some(b"/FlateDecode" | b"/Fl") => {
                // A font states its size. One allocation then replaces a series of growing ones.
                let stated = self.get(dict, b"/Length1", f)?.and_then(|v| num(v).ok());
                let size = stated.unwrap_or(0).min(bytes.len() * 8);
                filters::flate(bytes, size, predictor, limit, f).map(Cow::Owned)
            }
            Some(b"/BrotliDecode" | b"/Brotli") => {
                let key = Sha256::digest(bytes);
                let i = self
                    .records
                    .binary_search_by_key(&key, |r| r.key)
                    .map_err(|_| Invalid)?;
                let out = self.records[i].bytes;
                filters::brotli(bytes, out, limit, f)?;
                self.used.insert(key);
                predictor.undo(Cow::Borrowed(out), f)
            }
            _ => Err(Unsupported),
        }
    }

    /// Find the stream of an object. `t` starts after its keyword.
    fn measure(&mut self, object: usize, mut t: Tokens<'a>, f: &mut Fuel) -> Result<()> {
        let Object::Plain(value, _) = self.objects[object].1 else {
            return Err(Invalid);
        };
        let length = num(self.required(slice(self.source, value)?, b"/Length", f)?)?;
        let stream = span(self.source, stream_bytes(&mut t, length)?)?;
        check(t.take(b"endobj"))?;
        self.objects[object].1 = Object::Plain(value, Some(stream));
        Ok(())
    }

    /// Check the wanted objects of one object stream and note their places.
    fn unpack(&mut self, wanted: &[(u32, u32, u32)], f: &mut Fuel) -> Result<()> {
        let cell = wanted[0].0;
        let id = self.streams[cell as usize] as usize;
        let dict = self.dict(id, f)?;
        check(required(dict, b"/Type")? == b"/ObjStm")?;
        let n = num(required(dict, b"/N")?)?;
        let first = num(required(dict, b"/First")?)?;
        if n > 100_000 {
            return Err(Limit);
        }
        let data = self.stream(id, f)?;
        let (header, body) = data.split_at_checked(first).ok_or(Invalid)?;
        let mut h = Tokens(header);
        f.reserve(n * 16)?;
        f.step(data.len())?;
        let mut offsets = Vec::with_capacity(n);
        for _ in 0..n {
            offsets.push((num(h.pop()?)?, num(h.pop()?)?));
        }
        check(!h.more())?;
        let mut wanted = wanted.iter().peekable();
        for (slot, &(id, start)) in offsets.iter().enumerate() {
            let end = offsets.get(slot + 1).map_or(body.len(), |p| p.1);
            let mut t = Tokens(body.get(start..end).ok_or(Invalid)?);
            if let Some(&(_, _, object)) = wanted.next_if(|x| x.1 as usize == slot) {
                let object = &mut self.objects[object as usize];
                check(object.0 as usize == id)?;
                let value = span(&data, t.value(0)?)?;
                check(!t.more())?;
                object.1 = Object::Packed(cell, value);
            }
        }
        check(wanted.next().is_none())
    }
}

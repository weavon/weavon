use super::{Error, Format, Fuel, Metadata, Result, from_utf8, xml};
use crate::BudgetError;
use alloc::borrow::Cow;
use core::ops::Range;
use weavon_base::{BoundedBuf, BoundedVec};

mod syntax;
use syntax::{date, get, number, reference, stream, token, value};

enum Source {
    Null,
    File,
    Stream(Range<u32>),
    Packed,
}

struct Object {
    id: u32,
    generation: u32,
    position: u32,
    body: Range<u32>,
    source: Source,
}

struct Table<'a> {
    file: &'a [u8],
    info: Option<&'a [u8]>,
    root: Option<&'a [u8]>,
    objects: BoundedVec<Object>,
    packed: BoundedBuf,
}

fn slice<'a>(data: &'a [u8], span: &Range<u32>) -> &'a [u8] {
    &data[span.start as usize..span.end as usize]
}

fn sort(objects: &mut [Object], fuel: &mut Fuel) -> Result<()> {
    let rounds = (usize::BITS - objects.len().leading_zeros()) as usize;
    fuel.step(
        objects
            .len()
            .checked_mul(rounds)
            .ok_or(BudgetError::Overflow)?,
    )?;
    objects.sort_unstable_by_key(|o| (o.id, o.position));
    Ok(())
}

fn lookup(objects: &[Object], (id, generation): (u32, u32)) -> Option<&Object> {
    let end = objects.partition_point(|o| o.id <= id);
    objects[..end]
        .last()
        .filter(|o| o.id == id && o.generation == generation)
}

impl<'a> Table<'a> {
    fn parse(file: &'a [u8], fuel: &mut Fuel) -> Result<Self> {
        if !file.starts_with(b"%PDF-") {
            return Err(Error::InvalidMetadata);
        }
        u32::try_from(file.len()).map_err(|_| BudgetError::Overflow)?;
        fuel.step(file.len())?;
        let mut table = Self {
            file,
            info: None,
            root: None,
            objects: BoundedVec::new(),
            packed: BoundedBuf::new(),
        };
        let mut integers = None;
        let mut last = &[][..];
        let mut rooted = None;
        let mut s = file;
        let mut previous = (None, None);
        while let Some(t) = token(&mut s) {
            let trailer = match t {
                b"trailer" => Some(value(&mut s).ok_or(Error::InvalidMetadata)?),
                b"obj" => {
                    let (Some(id), Some(generation)) = previous else {
                        return Err(Error::InvalidMetadata);
                    };
                    let body = value(&mut s).ok_or(Error::InvalidMetadata)?;
                    let end = file.len() - s.len();
                    let position = (end - body.len()) as u32;
                    let mut next = s;
                    let source = if body == b"endobj" {
                        Source::Null
                    } else if token(&mut next) == Some(b"stream") {
                        s = next;
                        Source::Stream(stream(&mut s, body, file, &mut integers, fuel)?)
                    } else {
                        Source::File
                    };
                    let xref = matches!(source, Source::Stream(_))
                        && get(body, b"/Type") == Some(b"/XRef");
                    table.objects.push(
                        Object {
                            id,
                            generation,
                            position,
                            body: position..end as u32,
                            source,
                        },
                        fuel,
                    )?;
                    xref.then_some(body)
                }
                _ => None,
            };
            if let Some(dict) = trailer {
                last = dict;
                if get(dict, b"/Root").is_some() {
                    rooted = Some((dict, file.len() - s.len()));
                }
            }
            previous = (previous.1, number(t));
        }
        let (trailer, end) = rooted.unwrap_or((last, file.len()));
        if get(trailer, b"/Encrypt").is_some() || get(last, b"/Encrypt").is_some() {
            return Err(Error::InvalidMetadata);
        }
        table.info = get(trailer, b"/Info");
        table.root = get(trailer, b"/Root");
        sort(&mut table.objects, fuel)?;
        if integers.is_some() {
            table.verify_lengths(fuel)?;
        }
        table.expand(fuel)?;
        if table.root.is_some()
            && get(last, b"/Root").is_none()
            && let Some(info) = table.info.and_then(reference)
            && get(last, b"/Info").and_then(reference) == Some(info)
            && table.redefined_after(info, end)
        {
            table.root = None;
        }
        Ok(table)
    }

    fn redefined_after(&self, target: (u32, u32), end: usize) -> bool {
        let first = self.objects.partition_point(|o| o.id < target.0);
        self.objects
            .get(first)
            .is_some_and(|o| o.id == target.0 && (o.position as usize) < end)
            && lookup(&self.objects, target).is_some_and(|o| o.position as usize >= end)
    }

    fn verify_lengths(&self, fuel: &mut Fuel) -> Result<()> {
        for o in self.objects.iter() {
            if let Source::Stream(span) = &o.source
                && let Some(target) = get(self.body(o), b"/Length").and_then(reference)
            {
                fuel.step((usize::BITS - self.objects.len().leading_zeros()) as usize)?;
                let object = lookup(&self.objects, target).ok_or(Error::InvalidMetadata)?;
                fuel.step(object.body.len())?;
                if number(self.body(object)) != Some(span.end - span.start) {
                    return Err(Error::InvalidMetadata);
                }
            }
        }
        Ok(())
    }

    fn expand(&mut self, fuel: &mut Fuel) -> Result<()> {
        let n = self.objects.len();
        for i in 0..n {
            let o = &self.objects[i];
            if i + 1 < n && self.objects[i + 1].id == o.id {
                continue;
            }
            let Source::Stream(span) = &o.source else {
                continue;
            };
            let dict = slice(self.file, &o.body);
            if get(dict, b"/Type") != Some(b"/ObjStm") {
                continue;
            }
            let position = o.position;
            let data = decode(dict, slice(self.file, span), fuel)?;
            fuel.step(data.len())?;
            let first = get(dict, b"/First")
                .and_then(number)
                .ok_or(Error::InvalidMetadata)?;
            let count = get(dict, b"/N")
                .and_then(number)
                .ok_or(Error::InvalidMetadata)?;
            let (mut header, body) = data
                .split_at_checked(first as usize)
                .ok_or(Error::InvalidMetadata)?;
            let base = self.packed.len();
            let end = base
                .checked_add(body.len())
                .and_then(|n| u32::try_from(n).ok())
                .ok_or(BudgetError::Overflow)?;
            self.packed.extend_from_slice(body, fuel)?;
            for k in 0..count {
                let id = token(&mut header)
                    .and_then(number)
                    .ok_or(Error::InvalidMetadata)?;
                let offset = token(&mut header)
                    .and_then(number)
                    .ok_or(Error::InvalidMetadata)?;
                let start = (base as u32)
                    .checked_add(offset)
                    .filter(|&v| v < end)
                    .ok_or(Error::InvalidMetadata)?;
                if k > 0 {
                    let j = self.objects.len() - 1;
                    if start <= self.objects[j].body.start {
                        return Err(Error::InvalidMetadata);
                    }
                    self.objects[j].body.end = start;
                }
                self.objects.push(
                    Object {
                        id,
                        generation: 0,
                        position,
                        body: start..end,
                        source: Source::Packed,
                    },
                    fuel,
                )?;
            }
        }
        if self.objects.len() > n {
            sort(&mut self.objects, fuel)?;
        }
        Ok(())
    }

    fn lookup(&self, raw: &[u8]) -> Option<&Object> {
        lookup(&self.objects, reference(raw)?)
    }

    fn body(&self, object: &Object) -> &[u8] {
        match object.source {
            Source::Null => b"null",
            Source::Packed => slice(&self.packed, &object.body),
            _ => slice(self.file, &object.body),
        }
    }

    fn info(&self, meta: &mut Metadata) {
        let Some(target) = self.info else {
            return;
        };
        let Some(info) = self.lookup(target) else {
            meta.invalid = target != b"null";
            return;
        };
        let dict = self.body(info);
        for (key, modified) in [(b"/ModDate".as_slice(), true), (b"/CreationDate", false)] {
            let Some(raw) = get(dict, key) else { continue };
            let raw = self.lookup(raw).map_or(raw, |o| self.body(o).trim_ascii());
            if let Some(s) = date(raw, &mut [0; 98]) {
                meta.record(modified, s);
            } else {
                meta.invalid = true;
            }
        }
    }

    fn xmp(&self, meta: &mut Metadata, fuel: &mut Fuel) -> Result<()> {
        let Some(root) = self.root.and_then(|r| self.lookup(r)) else {
            return Ok(());
        };
        let catalog = self.body(root);
        if get(catalog, b"/Type") != Some(b"/Catalog") {
            return Ok(());
        }
        let Some(target) = get(catalog, b"/Metadata") else {
            return Ok(());
        };
        let packet = self.lookup(target).ok_or(Error::InvalidMetadata)?;
        let dict = self.body(packet);
        if get(dict, b"/Type") != Some(b"/Metadata") || get(dict, b"/Subtype") != Some(b"/XML") {
            return Ok(());
        }
        let Source::Stream(span) = &packet.source else {
            return Err(Error::InvalidMetadata);
        };
        let data = decode(dict, slice(self.file, span), fuel)?;
        xml::read(Format::Xmp, data.trim_ascii(), meta, fuel)
    }
}

fn decode<'a>(dict: &[u8], raw: &'a [u8], fuel: &mut Fuel) -> Result<Cow<'a, [u8]>> {
    let Some(mut filter) = get(dict, b"/Filter") else {
        return Ok(Cow::Borrowed(raw));
    };
    if let [b'[', inside @ .., b']'] = filter {
        filter = inside.trim_ascii();
    }
    if !matches!(filter, b"/FlateDecode" | b"/Fl") {
        return Err(Error::InvalidMetadata);
    }
    let mut inflater = flate2::Decompress::new(true);
    let mut bytes = BoundedVec::new();
    let mut buf = [0; 8192];
    loop {
        let offset = inflater.total_in() as usize;
        let before = inflater.total_out() as usize;
        let status = inflater
            .decompress(&raw[offset..], &mut buf, flate2::FlushDecompress::None)
            .map_err(|_| Error::InvalidMetadata)?;
        let n = inflater.total_out() as usize - before;
        fuel.step(n + 1)?;
        bytes.extend_from_slice(&buf[..n], fuel)?;
        if status == flate2::Status::StreamEnd {
            if !matches!(
                &raw[inflater.total_in() as usize..],
                b"" | b"\r" | b"\n" | b"\r\n"
            ) {
                return Err(Error::InvalidMetadata);
            }
            return Ok(Cow::Owned(bytes.into_vec()));
        }
        if n == 0 && inflater.total_in() as usize == offset {
            return Err(Error::InvalidMetadata);
        }
    }
}

pub(super) fn read(file: &[u8], meta: &mut Metadata, fuel: &mut Fuel) -> Result<()> {
    let table = Table::parse(file, fuel)?;
    table.info(meta);
    let mut combined = *meta;
    match table.xmp(&mut combined, fuel) {
        Ok(()) => *meta = combined,
        Err(Error::InvalidMetadata) => meta.invalid = true,
        Err(e) => return Err(e),
    }
    Ok(())
}

use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, VecDeque};
use std::io::Write;

use weavon_core::byte_source::ByteSource;
use weavon_core::shared::Sha256Hasher;

use crate::dests::NamedDests;
use crate::doc::CosDoc;
use crate::error::{CosError, Result, skip_damage};
use crate::limits::{CosLimits, Limit};
use crate::object::{Dict, Indirect, ObjRef, Object, PdfString};
use crate::serialize::{MaxLen, TooLong, write_capped, write_dict, write_dict_capped};
use crate::xref::Version;

const COPY_CHUNK: usize = 64 * 1024;
const MAX_TABLE_OFFSET: u64 = 9_999_999_999;
const BINARY_MARK: &[u8] = b"%\xE2\xE3\xCF\xD3\n";
const STREAM_END: &[u8] = b"\nendstream\nendobj\n";
const ID_LEN: usize = 16;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Unreadable {
    Null,
    Error,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NamedLinks {
    Keep,
    Resolve,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Source<'a, 's> {
    pub(crate) index: usize,
    pub(crate) doc: &'a CosDoc<'s>,
}

enum Body<'s> {
    Object(Vec<u8>),
    Stream {
        head: Vec<u8>,
        src: &'s dyn ByteSource,
        offset: u64,
        len: u64,
    },
}

impl Body<'_> {
    fn len(&self) -> u64 {
        match self {
            Body::Object(bytes) => bytes.len() as u64,
            Body::Stream { head, len, .. } => {
                (head.len() as u64 + STREAM_END.len() as u64).saturating_add(*len)
            }
        }
    }
}

pub(crate) struct Trailer {
    pub(crate) root: ObjRef,
    pub(crate) info: Option<ObjRef>,
    /// The first string of the `/ID` of the source, which stays when the
    /// new file is the same document (ISO 32000-1, 14.4).
    pub(crate) first_id: Option<PdfString>,
}

pub(crate) struct Copier<'a, 's> {
    limits: &'a CosLimits,
    unreadable: Unreadable,
    named_links: NamedLinks,
    redirects: BTreeMap<(usize, ObjRef), Object>,
    copied: BTreeMap<(usize, ObjRef), ObjRef>,
    queue: VecDeque<(Source<'a, 's>, ObjRef, ObjRef)>,
    bodies: BTreeMap<u32, Body<'s>>,
    planned_len: u64,
    dests: BTreeMap<usize, NamedDests>,
}

impl<'a, 's> Copier<'a, 's> {
    pub(crate) fn new(
        limits: &'a CosLimits,
        unreadable: Unreadable,
        named_links: NamedLinks,
    ) -> Self {
        Copier {
            limits,
            unreadable,
            named_links,
            redirects: BTreeMap::new(),
            copied: BTreeMap::new(),
            queue: VecDeque::new(),
            bodies: BTreeMap::new(),
            planned_len: 0,
            dests: BTreeMap::new(),
        }
    }

    pub(crate) fn reserve(&mut self) -> Result<ObjRef> {
        self.limits.check()?;
        let num = u32::try_from(self.bodies.len() + 1)
            .ok()
            .filter(|&num| num < self.limits.max_objects)
            .ok_or(CosError::Limit(Limit::Objects))?;
        let r = ObjRef::new(num, 0);
        self.put(r, &Object::Null)?;
        Ok(r)
    }

    pub(crate) fn put(&mut self, r: ObjRef, object: &Object) -> Result<()> {
        let bytes = self.object_bytes(r, object)?;
        self.set_body(r.num, Body::Object(bytes))
    }

    /// Returns the bytes of object `r`, and stops with
    /// [`Limit::OutputLen`] as soon as they pass the room that the other
    /// objects leave, before they take more memory.
    fn object_bytes(&self, r: ObjRef, object: &Object) -> Result<Vec<u8>> {
        let mut out = format!("{} 0 obj\n", r.num).into_bytes();
        write_capped(object, &mut out, &self.room(r.num)).map_err(output_len)?;
        out.extend_from_slice(b"\nendobj\n");
        Ok(out)
    }

    fn room(&self, num: u32) -> MaxLen {
        let replaced = self.bodies.get(&num).map_or(0, Body::len);
        let used = self.planned_len.saturating_sub(replaced);
        let room = self.limits.max_output_len.saturating_sub(used);
        MaxLen(usize::try_from(room).unwrap_or(usize::MAX))
    }

    fn set_body(&mut self, num: u32, body: Body<'s>) -> Result<()> {
        let added = body.len();
        let replaced = self.bodies.insert(num, body).map_or(0, |old| old.len());
        self.planned_len = self
            .planned_len
            .saturating_sub(replaced)
            .saturating_add(added);
        if self.planned_len > self.limits.max_output_len {
            return Err(CosError::Limit(Limit::OutputLen));
        }
        Ok(())
    }

    pub(crate) fn redirect(&mut self, source: Source<'a, 's>, from: ObjRef, to: Object) {
        self.redirects.insert((source.index, from), to);
    }

    pub(crate) fn enqueue(&mut self, source: Source<'a, 's>, from: ObjRef) -> Result<ObjRef> {
        if let Some(&to) = self.copied.get(&(source.index, from)) {
            return Ok(to);
        }
        let to = self.reserve()?;
        self.copied.insert((source.index, from), to);
        self.queue.push_back((source, from, to));
        Ok(to)
    }

    pub(crate) fn remap(&mut self, source: Source<'a, 's>, object: &Object) -> Result<Object> {
        Ok(match object {
            Object::Ref(r) => match self.redirects.get(&(source.index, *r)) {
                Some(to) => to.clone(),
                None => Object::Ref(self.enqueue(source, *r)?),
            },
            Object::Array(items) => {
                let mut copy = Vec::with_capacity(items.len());
                for item in items {
                    copy.push(self.remap(source, item)?);
                }
                Object::Array(copy)
            }
            Object::Dict(dict) => Object::Dict(self.remap_dict(source, dict)?),
            other => other.clone(),
        })
    }

    pub(crate) fn remap_dict(&mut self, source: Source<'a, 's>, dict: &Dict) -> Result<Dict> {
        let dest = self.named_dest(source, dict)?;
        let mut copy = Vec::with_capacity(dict.len());
        for (key, value) in dict.iter() {
            let value = match &dest {
                Some((dest_key, explicit)) if key.as_bytes() == *dest_key => explicit,
                _ => value,
            };
            copy.push((key.clone(), self.remap(source, value)?));
        }
        Ok(copy.into_iter().collect())
    }

    fn named_dest(
        &mut self,
        source: Source<'a, 's>,
        dict: &Dict,
    ) -> Result<Option<(&'static [u8], Object)>> {
        if self.named_links == NamedLinks::Keep {
            return Ok(None);
        }
        let key: &'static [u8] = if dict.has_name(b"S", b"GoTo") {
            b"D"
        } else {
            b"Dest"
        };
        let Some(name @ (Object::String(_) | Object::Name(_))) = dict.get(key) else {
            return Ok(None);
        };
        let dests = match self.dests.entry(source.index) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(NamedDests::read(source.doc, self.limits)?),
        };
        let Some(dest) = dests.get(name) else {
            return Ok(None);
        };
        let explicit = match skip_damage(source.doc.resolve(dest))? {
            Some(Indirect::Object(Object::Dict(dict))) => dict.get(b"D").cloned(),
            Some(Indirect::Object(array @ Object::Array(_))) => Some(array),
            _ => None,
        };
        Ok(explicit.map(|explicit| (key, explicit)))
    }

    pub(crate) fn copy_info(&mut self, source: Source<'a, 's>) -> Result<Option<ObjRef>> {
        match source.doc.trailer().get(b"Info") {
            Some(Object::Ref(r)) => self.enqueue(source, *r).map(Some),
            Some(info @ Object::Dict(_)) => {
                let r = self.reserve()?;
                let info = self.remap(source, info)?;
                self.put(r, &info)?;
                Ok(Some(r))
            }
            _ => Ok(None),
        }
    }

    pub(crate) fn drain(&mut self) -> Result<()> {
        while let Some((source, from, to)) = self.queue.pop_front() {
            self.limits.check()?;
            let found = match self.unreadable {
                Unreadable::Null => skip_damage(source.doc.get_object(from))?,
                Unreadable::Error => Some(source.doc.get_object(from)?),
            };
            let body = match found {
                None => Body::Object(self.object_bytes(to, &Object::Null)?),
                Some(Indirect::Object(object))
                    if self.is_annot_of_dropped_page(source, &object) =>
                {
                    Body::Object(self.object_bytes(to, &Object::Null)?)
                }
                Some(Indirect::Object(object)) => {
                    let object = self.remap(source, &object)?;
                    Body::Object(self.object_bytes(to, &object)?)
                }
                Some(Indirect::Stream(stream)) if is_file_structure(&stream.dict) => {
                    Body::Object(self.object_bytes(to, &Object::Null)?)
                }
                Some(Indirect::Stream(stream)) => {
                    let len = i64::try_from(stream.data_len)
                        .map_err(|_| CosError::Overflow("a stream is longer than an integer"))?;
                    let mut dict = stream.dict;
                    dict.insert("Length", Object::Int(len));
                    let dict = self.remap_dict(source, &dict)?;
                    let mut head = format!("{} 0 obj\n", to.num).into_bytes();
                    write_dict_capped(&dict, &mut head, &self.room(to.num)).map_err(output_len)?;
                    head.extend_from_slice(b"\nstream\n");
                    Body::Stream {
                        head,
                        src: source.doc.source(),
                        offset: stream.data_offset,
                        len: stream.data_len,
                    }
                }
            };
            self.set_body(to.num, body)?;
        }
        Ok(())
    }

    fn is_annot_of_dropped_page(&self, source: Source<'a, 's>, object: &Object) -> bool {
        let Object::Dict(dict) = object else {
            return false;
        };
        let dropped = |page| self.redirects.get(&(source.index, page)) == Some(&Object::Null);
        dict.get(b"Subtype").is_some()
            && dict.get(b"Rect").is_some()
            && dict.get_ref(b"P").is_some_and(dropped)
    }

    pub(crate) fn write(
        self,
        version: Version,
        trailer: &Trailer,
        out: &mut dyn Write,
    ) -> Result<()> {
        let mut header = format!("%PDF-{version}\n").into_bytes();
        header.extend_from_slice(BINARY_MARK);
        let mut offsets = Vec::with_capacity(self.bodies.len());
        let mut end = header.len() as u64;
        for body in self.bodies.values() {
            offsets.push(end);
            end = end.saturating_add(body.len());
        }
        if offsets.last().is_some_and(|&last| last > MAX_TABLE_OFFSET) {
            return Err(CosError::Overflow(
                "an object offset has more than the 10 digits of a cross-reference table",
            ));
        }
        let size = self.bodies.len() + 1;
        let mut xref = format!("xref\n0 {size}\n0000000000 65535 f\r\n").into_bytes();
        for offset in &offsets {
            xref.extend_from_slice(format!("{offset:010} 00000 n\r\n").as_bytes());
        }
        let placeholder = PdfString::hex(vec![0; ID_LEN]);
        let tail_len = trailer_bytes(trailer, size, &placeholder, end).len() as u64;
        let total = end
            .saturating_add(xref.len() as u64)
            .saturating_add(tail_len);
        if total > self.limits.max_output_len {
            return Err(CosError::Limit(Limit::OutputLen));
        }
        let mut sink = Sink {
            out,
            hasher: Sha256Hasher::new(),
        };
        sink.emit(&header)?;
        let mut chunk = Vec::new();
        for body in self.bodies.values() {
            self.limits.check()?;
            match body {
                Body::Object(bytes) => sink.emit(bytes)?,
                Body::Stream {
                    head,
                    src,
                    offset,
                    len,
                } => {
                    sink.emit(head)?;
                    copy_range(*src, *offset, *len, &mut chunk, self.limits, &mut sink)?;
                    sink.emit(STREAM_END)?;
                }
            }
        }
        sink.emit(&xref)?;
        let digest: Vec<u8> = sink.hasher.finish().into_iter().take(ID_LEN).collect();
        let digest = PdfString::hex(digest);
        self.limits.check()?;
        sink.out
            .write_all(&trailer_bytes(trailer, size, &digest, end))?;
        Ok(())
    }
}

struct Sink<'o> {
    out: &'o mut dyn Write,
    hasher: Sha256Hasher,
}

impl Sink<'_> {
    fn emit(&mut self, bytes: &[u8]) -> Result<()> {
        self.hasher.update(bytes);
        self.out.write_all(bytes)?;
        Ok(())
    }
}

fn copy_range(
    src: &dyn ByteSource,
    offset: u64,
    len: u64,
    chunk: &mut Vec<u8>,
    limits: &CosLimits,
    sink: &mut Sink<'_>,
) -> Result<()> {
    let mut done = 0u64;
    while done < len {
        limits.check()?;
        let count = usize::try_from(len - done).map_or(COPY_CHUNK, |rest| rest.min(COPY_CHUNK));
        chunk.resize(count, 0);
        src.read_exact_at(offset.saturating_add(done), chunk)?;
        sink.emit(chunk)?;
        done += count as u64;
    }
    Ok(())
}

fn trailer_bytes(trailer: &Trailer, size: usize, id: &PdfString, xref_offset: u64) -> Vec<u8> {
    let first = trailer.first_id.as_ref().unwrap_or(id);
    let mut dict = Dict::new();
    dict.insert("Size", Object::Int(size as i64));
    dict.insert("Root", Object::Ref(trailer.root));
    if let Some(info) = trailer.info {
        dict.insert("Info", Object::Ref(info));
    }
    dict.insert(
        "ID",
        Object::Array(vec![
            Object::String(first.clone()),
            Object::String(id.clone()),
        ]),
    );
    let mut out = b"trailer\n".to_vec();
    write_dict(&dict, &mut out);
    out.extend_from_slice(format!("\nstartxref\n{xref_offset}\n%%EOF\n").as_bytes());
    out
}

fn output_len(_: TooLong) -> CosError {
    CosError::Limit(Limit::OutputLen)
}

fn is_file_structure(dict: &Dict) -> bool {
    dict.has_name(b"Type", b"XRef") || dict.has_name(b"Type", b"ObjStm")
}

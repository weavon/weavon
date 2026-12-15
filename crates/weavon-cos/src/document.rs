use std::collections::{HashMap, VecDeque};

use weavon_core::byte_source::{BoundedByteSource, ByteSource, SliceSource};

use crate::error::{CosError, CosErrorKind};
use crate::filter;
use crate::lexer::{Lexer, Token};
use crate::limits::CosLimits;
use crate::object::{CosStream, CosValue, Dict, ObjId, StreamData};
use crate::parser::{self, Parser, RawBody};
use crate::xref::{self, Entry, Section, XrefKind, XrefRevision};

const HEADER_WINDOW: u64 = 1024;
const TAIL_WINDOW: u64 = 4096;
const MAX_CACHED_STREAMS: usize = 64;

static EMPTY: Dict = Dict::new();

struct ObjectStream {
    number: u32,
    data: Vec<u8>,
    first: u64,
    objects: Vec<PackedObject>,
}

struct PackedObject {
    number: u32,
    /// The offset of the object after `/First`.
    offset: u64,
}

/// An open PDF file.
///
/// The document reads the header, the tail and the cross-reference
/// sections when it opens. It reads each object, and each row of a
/// cross-reference table, only when a caller asks for it. All reads
/// together take at most [`CosLimits::max_read_bytes`] bytes.
pub struct CosDocument<S> {
    source: BoundedByteSource<S>,
    limits: CosLimits,
    header_offset: u64,
    revisions: Vec<XrefRevision>,
    sections: Vec<Section>,
    entries: HashMap<u32, Option<Entry>>,
    object_streams: VecDeque<ObjectStream>,
    object_stream_bytes: u64,
    loading: Vec<ObjId>,
}

impl<'a> CosDocument<SliceSource<&'a [u8]>> {
    /// Opens the PDF file in `bytes`.
    ///
    /// # Errors
    ///
    /// The errors of [`CosDocument::open`].
    pub fn open_bytes(bytes: &'a [u8], limits: CosLimits) -> Result<Self, CosError> {
        CosDocument::open(SliceSource(bytes), limits)
    }
}

impl<S: ByteSource> CosDocument<S> {
    /// Opens the PDF file in `source`. It reads the header, the tail and
    /// the cross-reference sections of each revision.
    ///
    /// # Errors
    ///
    /// [`CosErrorKind::Encrypted`] for an encrypted file,
    /// [`CosErrorKind::Limit`] when the file reaches a limit,
    /// [`CosErrorKind::Cycle`] for a `/Prev` chain with a cycle,
    /// [`CosErrorKind::Io`] when the source fails, and
    /// [`CosErrorKind::Malformed`] for each other fault.
    pub fn open(source: S, limits: CosLimits) -> Result<Self, CosError> {
        if source.len() > limits.max_file_bytes {
            return Err(CosError::limit(format!(
                "the file is larger than max_file_bytes, {} bytes",
                limits.max_file_bytes
            )));
        }
        let source = BoundedByteSource::new(source, limits.max_read_bytes);
        let header = find_header(&source)?;
        let startxref = find_startxref(&source)?;
        let (header_offset, (revisions, sections)) =
            match xref::read_chain(&source, header, startxref, &limits) {
                Ok(chain) => (header, chain),
                // ISO 32000-1, 7.5.4, counts each offset from the first byte
                // of the file.
                Err(error) if header > 0 && error.kind() == CosErrorKind::Malformed => (
                    0,
                    xref::read_chain(&source, 0, startxref, &limits).map_err(|_| error)?,
                ),
                Err(error) => return Err(error),
            };
        let document = CosDocument {
            source,
            limits,
            header_offset,
            revisions,
            sections,
            entries: HashMap::new(),
            object_streams: VecDeque::new(),
            object_stream_bytes: 0,
            loading: Vec::new(),
        };
        if document.trailer().contains_key(&b"Encrypt"[..]) {
            return Err(CosError::new(
                CosErrorKind::Encrypted,
                "the file is encrypted, and the reader reads no encrypted file",
            ));
        }
        Ok(document)
    }

    /// Returns the limits.
    pub fn limits(&self) -> &CosLimits {
        &self.limits
    }

    /// Returns the trailer of the newest revision.
    pub fn trailer(&self) -> &Dict {
        self.revisions
            .first()
            .map_or(&EMPTY, |revision| &revision.trailer)
    }

    /// Returns the revisions, newest first. The last item is the first
    /// revision of the file.
    pub fn revisions(&self) -> &[XrefRevision] {
        &self.revisions
    }

    /// Returns the form of the newest cross-reference section.
    pub fn xref_kind(&self) -> XrefKind {
        self.revisions
            .first()
            .map_or(XrefKind::Table, |revision| revision.kind)
    }

    /// Returns the number of bytes that all reads of the source took.
    pub fn bytes_read(&self) -> u64 {
        self.limits.max_read_bytes - self.source.remaining()
    }

    pub(crate) fn header_offset(&self) -> u64 {
        self.header_offset
    }

    pub(crate) fn entry(&mut self, number: u32) -> Result<Option<Entry>, CosError> {
        if let Some(&entry) = self.entries.get(&number) {
            return Ok(entry);
        }
        let mut found = None;
        for section in &self.sections {
            if let Some(entry) = section.entry(&self.source, number)? {
                found = Some(entry);
                break;
            }
        }
        self.entries.insert(number, found);
        Ok(found)
    }

    /// Returns the value of the indirect object `id`.
    ///
    /// The value of a stream holds the place of its bytes, so a large
    /// stream costs no read until [`CosDocument::stream_bytes`] or
    /// [`CosDocument::decode_stream`].
    ///
    /// # Errors
    ///
    /// [`CosErrorKind::NotFound`] when the newest entry of the object is
    /// free or missing, or has a different generation. The errors of
    /// [`CosDocument::open`] for the bytes of the object.
    pub fn get_object(&mut self, id: ObjId) -> Result<CosValue, CosError> {
        if self.loading.contains(&id) {
            return Err(CosError::cycle(format!(
                "object {id} needs its own value, for example as its own /Length"
            )));
        }
        if self.loading.len() >= self.limits.max_nesting_depth {
            return Err(CosError::limit(
                "the objects that one read needs nest too deep",
            ));
        }
        self.loading.push(id);
        let value = self.load(id);
        self.loading.pop();
        value
    }

    /// Returns `value`, or the value that its chain of references ends
    /// at. A reference to a missing or free object gives
    /// [`CosValue::Null`], by ISO 32000-1, 7.3.10.
    ///
    /// # Errors
    ///
    /// [`CosErrorKind::Cycle`] for a chain of references with a cycle, and
    /// the errors of [`CosDocument::get_object`] other than
    /// [`CosErrorKind::NotFound`].
    pub fn resolve(&mut self, value: &CosValue) -> Result<CosValue, CosError> {
        let &CosValue::Ref(mut id) = value else {
            return Ok(value.clone());
        };
        let mut seen = Vec::new();
        loop {
            if seen.contains(&id) {
                return Err(CosError::cycle(format!(
                    "the chain of references comes back to {id}"
                )));
            }
            if seen.len() >= self.limits.max_nesting_depth {
                return Err(CosError::limit(format!(
                    "a chain of references is longer than max_nesting_depth, {}",
                    self.limits.max_nesting_depth
                )));
            }
            seen.push(id);
            match self.get_object(id) {
                Ok(CosValue::Ref(next)) => id = next,
                Ok(value) => return Ok(value),
                Err(error) if error.kind() == CosErrorKind::NotFound => return Ok(CosValue::Null),
                Err(error) => return Err(error),
            }
        }
    }

    /// Returns the bytes of `stream` before its filters are reversed.
    ///
    /// # Errors
    ///
    /// [`CosErrorKind::Limit`] for a stream larger than
    /// [`CosLimits::max_stream_bytes`], or the error of the read.
    pub fn stream_bytes(&self, stream: &CosStream) -> Result<Vec<u8>, CosError> {
        self.raw_bytes(stream, self.limits.max_stream_bytes)
    }

    /// Returns the bytes of `stream` after each filter of `/Filter` is
    /// reversed.
    ///
    /// # Errors
    ///
    /// [`CosErrorKind::UnsupportedFilter`] for a filter that the crate does
    /// not decode, for example `DCTDecode`. [`CosErrorKind::Limit`] when an
    /// output is larger than [`CosLimits::max_stream_bytes`].
    pub fn decode_stream(&mut self, stream: &CosStream) -> Result<Vec<u8>, CosError> {
        self.decode_with_limit(stream, self.limits.max_stream_bytes)
    }

    fn raw_bytes(&self, stream: &CosStream, limit: u64) -> Result<Vec<u8>, CosError> {
        match &stream.data {
            StreamData::Range { offset, length } => {
                parser::read_range(&self.source, *offset, *length, limit)
            }
            StreamData::Owned(bytes) if bytes.len() as u64 <= limit => Ok(bytes.clone()),
            StreamData::Owned(_) => Err(CosError::limit(format!(
                "a stream is larger than max_stream_bytes, {limit} bytes"
            ))),
        }
    }

    fn decode_with_limit(&mut self, stream: &CosStream, limit: u64) -> Result<Vec<u8>, CosError> {
        let names = self.resolve_items(stream.dict.get(&b"Filter"[..]))?;
        let parms = self.resolve_items(stream.dict.get(&b"DecodeParms"[..]))?;
        let filters = filter::filters(names.as_ref(), parms.as_ref())?;
        filter::decode(self.raw_bytes(stream, limit)?, &filters, limit)
    }

    fn resolve_items(&mut self, value: Option<&CosValue>) -> Result<Option<CosValue>, CosError> {
        let Some(value) = value else {
            return Ok(None);
        };
        Ok(Some(match self.resolve(value)? {
            CosValue::Array(items) => CosValue::Array(
                items
                    .iter()
                    .map(|item| self.resolve(item))
                    .collect::<Result<_, _>>()?,
            ),
            other => other,
        }))
    }

    fn load(&mut self, id: ObjId) -> Result<CosValue, CosError> {
        match self.entry(id.number())? {
            Some(Entry::InFile { offset, generation }) if generation == id.generation() => {
                self.load_at(offset, id)
            }
            Some(Entry::InStream { stream, index }) if id.generation() == 0 => {
                self.load_packed(stream, index, id)
            }
            _ => Err(CosError::not_found(format!(
                "the document has no object {id}"
            ))),
        }
    }

    fn load_at(&mut self, offset: u64, id: ObjId) -> Result<CosValue, CosError> {
        let at = offset.checked_add(self.header_offset).ok_or_else(|| {
            CosError::malformed(format!("the offset of object {id} is outside the file"))
        })?;
        let raw = parser::read_indirect(&self.source, at, &self.limits)?;
        if raw.id != id {
            return Err(CosError::malformed(format!(
                "the cross-reference entry of {id} points to object {}",
                raw.id
            ))
            .at(at));
        }
        let (dict, start) = match raw.body {
            RawBody::Value(value) => return Ok(value),
            RawBody::Stream { dict, data_start } => (dict, data_start),
        };
        let length = match dict.get(&b"Length"[..]) {
            Some(CosValue::Ref(length)) => self.get_object(*length)?,
            Some(length) => length.clone(),
            None => CosValue::Null,
        };
        let length = length
            .as_i64()
            .and_then(|length| u64::try_from(length).ok())
            .ok_or_else(|| {
                CosError::malformed("the /Length of a stream is not a non-negative integer").at(at)
            })?;
        parser::stream_end(&self.source, start, length, &self.limits)?;
        Ok(CosValue::Stream(CosStream {
            dict,
            data: StreamData::Range {
                offset: start,
                length,
            },
        }))
    }

    fn load_packed(&mut self, stream: u32, index: u32, id: ObjId) -> Result<CosValue, CosError> {
        let cached = match self
            .object_streams
            .iter()
            .position(|cached| cached.number == stream)
        {
            Some(position) => position,
            None => {
                let decoded = self.decode_object_stream(stream)?;
                self.cache(decoded)
            }
        };
        let Some(object_stream) = self.object_streams.get(cached) else {
            return Err(CosError::not_found(format!(
                "the document has no object {id}"
            )));
        };
        let wanted = |object: &&PackedObject| object.number == id.number();
        let offset = usize::try_from(index)
            .ok()
            .and_then(|index| object_stream.objects.get(index))
            .filter(wanted)
            .or_else(|| object_stream.objects.iter().find(wanted))
            .map(|object| object.offset)
            .ok_or_else(|| {
                CosError::not_found(format!("object stream {stream} has no object {id}"))
            })?;
        let data = SliceSource(object_stream.data.as_slice());
        let at = object_stream.first.saturating_add(offset);
        Parser::new(&data, at, &self.limits).value()
    }

    fn cache(&mut self, decoded: ObjectStream) -> usize {
        let size = decoded.data.len() as u64;
        while self.object_stream_bytes + size > self.limits.max_objstm_bytes
            || self.object_streams.len() >= MAX_CACHED_STREAMS
        {
            let Some(old) = self.object_streams.pop_front() else {
                break;
            };
            self.object_stream_bytes -= old.data.len() as u64;
        }
        self.object_stream_bytes += size;
        self.object_streams.push_back(decoded);
        self.object_streams.len() - 1
    }

    fn decode_object_stream(&mut self, number: u32) -> Result<ObjectStream, CosError> {
        let invalid = |what: &str| CosError::malformed(format!("object stream {number} {what}"));
        if !matches!(self.entry(number)?, Some(Entry::InFile { .. })) {
            return Err(invalid("is not an object in the file"));
        }
        let id = ObjId::new(number, 0).ok_or_else(|| invalid("has the number 0"))?;
        let CosValue::Stream(stream) = self.get_object(id)? else {
            return Err(invalid("is not a stream"));
        };
        if stream.dict.get(&b"Type"[..]).and_then(CosValue::as_name) != Some(b"ObjStm") {
            return Err(invalid("has no /Type /ObjStm"));
        }
        let int = |key: &[u8]| stream.dict.get(key).and_then(CosValue::as_i64);
        let count = int(b"N")
            .and_then(|count| u32::try_from(count).ok())
            .ok_or_else(|| invalid("has no valid /N"))?;
        if count > self.limits.max_objects {
            return Err(CosError::limit(format!(
                "object stream {number} has more objects than max_objects"
            )));
        }
        let first = int(b"First")
            .and_then(|first| u64::try_from(first).ok())
            .ok_or_else(|| invalid("has no valid /First"))?;
        let limit = self
            .limits
            .max_stream_bytes
            .min(self.limits.max_objstm_bytes);
        let data = self.decode_with_limit(&stream, limit)?;
        let header = usize::try_from(first)
            .ok()
            .and_then(|first| data.get(..first))
            .ok_or_else(|| invalid("has a /First after its data"))?;
        let header = SliceSource(header);
        let mut lexer = Lexer::new(&header, 0, 32);
        let mut objects = Vec::new();
        for _ in 0..count {
            let mut pair = [0u64; 2];
            for value in &mut pair {
                *value = match lexer.next_token()? {
                    Some((_, Token::Int(int))) => u64::try_from(int).ok(),
                    _ => None,
                }
                .ok_or_else(|| invalid("has a header that is not pairs of integers"))?;
            }
            let number = u32::try_from(pair[0])
                .map_err(|_| invalid("names an object number out of range"))?;
            objects.push(PackedObject {
                number,
                offset: pair[1],
            });
        }
        Ok(ObjectStream {
            number,
            data,
            first,
            objects,
        })
    }
}

fn find_header(source: &dyn ByteSource) -> Result<u64, CosError> {
    let window = parser::read_range(source, 0, source.len().min(HEADER_WINDOW), HEADER_WINDOW)?;
    window
        .windows(5)
        .position(|bytes| bytes == b"%PDF-")
        .map(|at| at as u64)
        .ok_or_else(|| {
            CosError::malformed(format!(
                "the file has no %PDF- header in its first {HEADER_WINDOW} bytes"
            ))
        })
}

fn find_startxref(source: &dyn ByteSource) -> Result<u64, CosError> {
    let size = source.len().min(TAIL_WINDOW);
    let start = source.len() - size;
    let tail = parser::read_range(source, start, size, TAIL_WINDOW)?;
    let at = tail
        .windows(9)
        .rposition(|bytes| bytes == b"startxref")
        .ok_or_else(|| {
            CosError::malformed(format!(
                "the file has no startxref in its last {TAIL_WINDOW} bytes"
            ))
        })?;
    let tail = SliceSource(tail.as_slice());
    let mut lexer = Lexer::new(&tail, at as u64 + 9, 32);
    match lexer.next_token()? {
        Some((_, Token::Int(offset))) => u64::try_from(offset).ok(),
        _ => None,
    }
    .ok_or_else(|| {
        CosError::malformed("startxref is not followed by an offset").at(start + at as u64)
    })
}

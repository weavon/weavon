//! The PDF file structure: the cross-reference sections, the indirect
//! objects, the object streams and the page tree.
//!
//! The reader supports classic `xref` tables and PDF 1.5 cross-reference
//! streams. It follows `/Prev` chains with cycle detection. When the
//! cross-reference data is broken, it scans the file for objects one
//! time. Fixed limits bound the work and the memory for hostile input,
//! also when the caller sets no deadline. The object cache keeps each
//! object and each failure until the cache is too large.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use weavon_ast::SortCold as _;
use weavon_ast::slicing::EditExt as _;

use weavon_core::byte_source::ByteSource;
use weavon_core::{Context, Password};

use crate::PdfResult as Result;

use super::budget::{MAX_CMAP_TEXT, MAX_FONT_WORK, Steps};
use super::decrypt::Decryptor;
use super::filters::{self, FilterError};
use super::parser::{Dict, Lexer, Object, Parser, Stream, Token, find, parse_error, rfind};

mod entries;
mod input;
mod limits;
mod object_parts;
mod sections;
#[cfg(test)]
mod tests;

use input::{FIRST_WINDOW, Input};
use object_parts::ObjectParts;

/// The largest input that the reader accepts, also when the context limit
/// is higher.
pub(crate) const MAX_INPUT: usize = 256 << 20;
/// The largest decoded size of one stream.
pub(crate) const MAX_STREAM: usize = 16 << 20;
/// The largest decoded size of all streams of one document.
pub(crate) const MAX_DECODED: usize = 64 << 20;
/// The largest number of sections in a `/Prev` chain.
const MAX_XREF_SECTIONS: usize = 64;
/// The largest number of cross-reference entries.
const MAX_ENTRIES: usize = 1 << 20;
/// The largest number of indirect objects that the reader loads.
const MAX_OBJECTS: usize = 1 << 20;
const MAX_PAGE_TREE_TOKENS: usize = 1 << 20;
/// The largest number of pages.
pub(crate) const MAX_PAGES: usize = 10_000;
/// The largest number of page tree nodes.
const MAX_PAGE_NODES: usize = 100_000;
/// The largest depth of the page tree.
const MAX_PAGE_DEPTH: usize = 64;
const WINDOW_MARGIN: usize = 64;
const MAX_CACHED_OBJECTS: usize = 1024;
const MAX_CACHED_TOKENS: usize = 1 << 20;
const MAX_CACHED_STREAM_BYTES: usize = 4 << 20;
/// More than [`MAX_DECODED`], so only streams with very many objects go over
/// it.
const MAX_LIVE_STREAM_BYTES: usize = 96 << 20;

#[derive(Clone, Copy, Debug)]
enum Entry {
    /// An object at a byte offset.
    Offset(usize),
    /// An object in an object stream: the stream number and the index.
    Packed { stream: u32, index: u32 },
}

/// A decoded object stream.
struct ObjectStream {
    data: Vec<u8>,
    first: usize,
    /// The object number and the offset after `/First` of each object.
    objects: Vec<(u32, u32)>,
    by_number: Vec<(u32, u32)>,
}

#[derive(Clone, Default)]
struct Inherited {
    resources: Option<Object>,
    media_box: Option<Object>,
    crop_box: Option<Object>,
    rotate: Option<Object>,
}

#[derive(Clone)]
pub(crate) struct PageNode {
    object: Object,
    inherited: Rc<Inherited>,
}

/// One page of the page tree with its inherited attributes.
pub(crate) struct Page {
    /// The object number of the page dictionary.
    pub(crate) id: Option<u32>,
    pub(crate) dict: Rc<Dict>,
    pub(crate) resources: Rc<Dict>,
    /// The media box: lower-left x, lower-left y, upper-right x and
    /// upper-right y.
    pub(crate) media_box: [f64; 4],
    pub(crate) crop_box: Option<[f64; 4]>,
    pub(crate) rotate: i64,
}

/// The filters of a stream and their parameters. `crypt` is the `/Name` of
/// a first `/Crypt` filter, which is not in `names`.
pub(crate) struct Filters {
    pub(crate) names: Vec<Rc<str>>,
    pub(crate) parms: Vec<Option<Dict>>,
    pub(crate) crypt: Option<Rc<str>>,
}

type PageVisitor<'v, 'a> = dyn FnMut(&mut Document<'a>, PageNode, Rc<Dict>) -> Result<()> + 'v;

/// An open PDF file.
pub(crate) struct Document<'a> {
    input: Input<'a>,
    context: &'a Context,
    max_depth: usize,
    header_offset: usize,
    entries: entries::Entries,
    pub(crate) trailer: Dict,
    crypt: Option<Decryptor>,
    /// Each loaded object, or the error of its parse.
    cache: crate::U32Map<Result<Object>>,
    object_streams: crate::U32Map<Rc<ObjectStream>>,
    object_stream_bytes: usize,
    cached_tokens: usize,
    /// The tokens that all objects can still have.
    pub(crate) tokens_left: usize,
    /// The value of `tokens_left` at the start of a part of the work.
    pub(crate) part_tokens: usize,
    visits: usize,
    /// Whether a limit stopped a part of the work.
    pub(crate) limited: bool,
    resolving: Vec<u32>,
    loaded: usize,
    /// The bytes that all streams can still decode to.
    decode_budget: usize,
    /// The bytes that the object parser lexed.
    lexed: usize,
    /// The known `endstream` positions, sorted by key: the first `endstream` at or
    /// after each key, or `None` when the file has no `endstream` there.
    endstreams: Vec<(usize, Option<usize>)>,
    /// The CMap and width entries that all fonts can still process.
    pub(crate) font_work: usize,
    /// The bytes of text that all `/ToUnicode` CMaps can still keep.
    pub(crate) cmap_text: usize,
    /// `true` when a limit dropped a part of a CMap of the document.
    pub(crate) cmap_truncated: bool,
}

fn empty_dict() -> Rc<Dict> {
    Rc::new(Dict::new())
}

/// One cross-reference section.
struct Section {
    trailer: Dict,
    prev: Option<usize>,
    xref_stream: Option<usize>,
}

impl<'a> Document<'a> {
    /// Opens a file. An encrypted file opens with `password`, as the user
    /// password or as the owner password.
    pub(crate) fn open(bytes: &'a [u8], context: &'a Context, password: &Password) -> Result<Self> {
        Self::open_input(Input::Memory(bytes), context, password)
    }

    pub(crate) fn open_source(
        source: &'a dyn ByteSource,
        context: &'a Context,
        password: &Password,
    ) -> Result<Self> {
        let len = usize::try_from(source.len()).unwrap_or(usize::MAX);
        Self::open_input(Input::Source { source, len }, context, password)
    }

    fn open_input(input: Input<'a>, context: &'a Context, password: &Password) -> Result<Self> {
        let mut document = Self::open_raw_input(input, context)?;
        if document.is_encrypted() {
            let encrypt = document
                .trailer
                .get("Encrypt")
                .cloned()
                .unwrap_or(Object::Null);
            let reference = encrypt.ref_id();
            let mut dict = match document.resolve(&encrypt)? {
                Object::Dict(dict) => document.resolve_values(&dict)?,
                _ => Dict::new(),
            };
            if let Some(Object::Dict(filters)) = dict.get("CF").cloned() {
                let filters = document.resolve_values(&filters)?;
                dict.insert("CF".into(), Object::Dict(Rc::new(filters)));
            }
            let ids = document.trailer.get("ID").cloned().unwrap_or(Object::Null);
            let id = match document
                .resolve(&ids)?
                .as_array()
                .and_then(<[Object]>::first)
            {
                Some(first) => document.resolve(first)?,
                None => Object::Null,
            };
            let id = id.as_bytes().unwrap_or_default();
            document.crypt = Some(Decryptor::new(&dict, id, reference, password, context)?);
            document.cache.clear();
            document.object_streams.clear();
        }
        Ok(document)
    }

    /// Opens a file without rejecting `/Encrypt`, so compliance checkers can
    /// inspect the trailer and report encryption as a structured failure.
    pub(crate) fn open_raw(bytes: &'a [u8], context: &'a Context) -> Result<Self> {
        Self::open_raw_input(Input::Memory(bytes), context)
    }

    fn open_raw_input(input: Input<'a>, context: &'a Context) -> Result<Self> {
        let len = input.len();
        if len as u64 > context.limits.max_input_size || len > MAX_INPUT {
            return Err(parse_error(say!(
                "the input exceeds {} bytes",
                context.limits.max_input_size.min(MAX_INPUT as u64)
            )));
        }
        let head = input.window(0, 1024)?;
        let Some(header_offset) = find(&head[..head.len().min(1024)], b"%PDF-", 0) else {
            return Err(parse_error(note!(
                "the input is not a PDF file: no %PDF- header"
            )));
        };
        let mut document = Document {
            input,
            context,
            max_depth: context.limits.max_nesting_depth.clamp(1, 64),
            header_offset,
            entries: entries::Entries::default(),
            trailer: Dict::new(),
            crypt: None,
            cache: crate::U32Map::new(),
            object_streams: crate::U32Map::new(),
            object_stream_bytes: 0,
            cached_tokens: 0,
            tokens_left: usize::MAX,
            part_tokens: usize::MAX,
            visits: 0,
            limited: false,
            resolving: Vec::new(),
            loaded: 0,
            decode_budget: MAX_DECODED,
            lexed: 0,
            endstreams: Vec::new(),
            font_work: MAX_FONT_WORK,
            cmap_text: MAX_CMAP_TEXT,
            cmap_truncated: false,
        };
        if !document.read_xref()? || !document.trailer.contains_key("Root") {
            document.reconstruct()?;
        }
        if !document.trailer.contains_key("Root") {
            return Err(parse_error(note!("the file has no document catalog")));
        }
        Ok(document)
    }

    /// Returns `true` when the trailer contains a non-null `/Encrypt` entry.
    pub(crate) fn is_encrypted(&self) -> bool {
        self.trailer
            .get("Encrypt")
            .is_some_and(|encrypt| !encrypt.is_null())
    }

    /// Returns the data of a stream before its filters other than
    /// `/Crypt`, or `None` when the data of an encrypted stream does not
    /// decrypt.
    pub(crate) fn encoded_stream_bytes(
        &mut self,
        stream: &Stream,
    ) -> Result<Option<Cow<'a, [u8]>>> {
        let filters = self.stream_filters(&stream.dict)?;
        self.decrypted(stream, filters.crypt.as_deref())
    }

    /// Returns the data of a stream after its `/Crypt` filter `crypt`, or
    /// `None` when the data of an encrypted stream does not decrypt. Data
    /// over the stream limit is an error before the decryption.
    pub(crate) fn decrypted(
        &mut self,
        stream: &Stream,
        crypt: Option<&str>,
    ) -> Result<Option<Cow<'a, [u8]>>> {
        let raw = self.input.bytes(stream.data.clone())?.unwrap_or_default();
        let Some((id, generation)) = stream.crypt else {
            return Ok(Some(raw));
        };
        let kind = self.lookup(&stream.dict, "Type")?;
        let cipher = match &self.crypt {
            Some(decryptor) => decryptor.stream_cipher(kind.as_name(), crypt, id, generation)?,
            None => None,
        };
        match cipher {
            Some(_) if raw.len() > MAX_STREAM => Err(self.decode_limit()),
            Some(cipher) => Ok(cipher.decrypt(&raw, self.context)?.map(Cow::Owned)),
            None => Ok(Some(raw)),
        }
    }

    pub(crate) fn max_depth(&self) -> usize {
        self.max_depth
    }

    pub(crate) fn check_deadline(&self) -> Result<()> {
        Ok(self.context.check_deadline()?)
    }

    /// Returns a step count for the work of one font: at most `max` steps,
    /// and at most the font work that the document has left.
    pub(crate) fn font_steps(&self, max: usize) -> Steps<'a> {
        Steps::new(self.font_work.min(max), Some(self.context))
    }

    /// Takes the steps of `steps` from the font work of the document.
    pub(crate) fn spend_font_steps(&mut self, steps: &Steps<'_>) {
        self.font_work = self.font_work.saturating_sub(steps.done());
    }

    /// Returns the number of source bytes so far: the file and the
    /// decoded streams.
    pub(crate) fn source_bytes(&self) -> usize {
        let decoded = MAX_DECODED - self.decode_budget;
        self.input.len().saturating_add(decoded)
    }

    // Objects.

    /// Returns indirect object `id`. A missing object is `null`. The cache
    /// keeps each result, an error too, until it is too large.
    pub(crate) fn get(&mut self, id: u32) -> Result<Object> {
        if let Some(cached) = self.cache.get(&id) {
            return cached.clone();
        }
        self.load(id, None)
    }

    fn load(&mut self, id: u32, mut parts: Option<&mut ObjectParts>) -> Result<Object> {
        if self.resolving.contains(&id) {
            return Err(parse_error(say!("object {} refers to itself", id)));
        }
        let Some(entry) = self.entries.get(id) else {
            return Ok(Object::Null);
        };
        self.loaded += 1;
        if self.loaded > MAX_OBJECTS {
            return Err(self.object_limit());
        }
        if self.resolving.len() >= 32 {
            return Err(parse_error(note!("indirect objects nest too deeply")));
        }
        self.resolving.push(id);
        let result = match entry {
            Entry::Offset(offset) => self
                .parse_indirect_at(offset, Some(id), parts.as_deref_mut())
                .or_else(|error| match offset.checked_add(self.header_offset) {
                    Some(moved) if self.header_offset > 0 => {
                        self.parse_indirect_at(moved, Some(id), parts.as_deref_mut())
                    }
                    _ => Err(error),
                }),
            Entry::Packed { stream, index } => self.packed(stream, index, id, parts.as_deref_mut()),
        };
        self.resolving.pop();
        if self.cached_tokens > MAX_CACHED_TOKENS {
            self.cache.clear();
            self.cached_tokens = 0;
        }
        if !parts.is_some_and(|parts| parts.is_large) {
            self.cache.insert(id, result.clone());
        }
        result
    }

    /// Returns the object that `object` refers to, or a copy of `object`.
    pub(crate) fn resolve(&mut self, object: &Object) -> Result<Object> {
        let mut current = object.clone();
        for _ in 0..8 {
            match current {
                Object::Ref(id, _) => current = self.get(id)?,
                other => return Ok(other),
            }
        }
        Ok(Object::Null)
    }

    /// Returns the resolved value of `key` in `dict`, or `null`.
    pub(crate) fn lookup(&mut self, dict: &Dict, key: &str) -> Result<Object> {
        match dict.get(key) {
            Some(value) => self.resolve(value),
            None => Ok(Object::Null),
        }
    }

    /// Returns the resolved dictionary of `key` in `dict`, or an empty
    /// dictionary.
    pub(crate) fn lookup_dict(&mut self, dict: &Dict, key: &str) -> Result<Rc<Dict>> {
        Ok(self
            .lookup(dict, key)?
            .shared_dict()
            .cloned()
            .unwrap_or_else(empty_dict))
    }

    fn parse_indirect_at(
        &mut self,
        offset: usize,
        expect: Option<u32>,
        mut parts: Option<&mut ObjectParts>,
    ) -> Result<Object> {
        if offset >= self.input.len() {
            return Err(parse_error(note!("an object offset is outside the file")));
        }
        self.check_lexed()?;
        let mut size = FIRST_WINDOW;
        let (object, generation, end, data, tokens, full) = loop {
            let window = self.input.window(offset, size)?;
            let mut parser = self.object_parser(&window, offset - window.base);
            let header = (
                parser.lexer.next(),
                parser.lexer.next(),
                parser.lexer.next(),
            );
            let (object, generation) = match header {
                (
                    Ok(Some(Token::Int(id))),
                    Ok(Some(Token::Int(generation))),
                    Ok(Some(Token::Keyword(b"obj"))),
                ) => {
                    let generation = u16::try_from(generation).unwrap_or_default();
                    if expect.is_some_and(|expect| i64::from(expect) != id) {
                        (
                            Err(parse_error(note!("an object number does not match"))),
                            generation,
                        )
                    } else {
                        let object = self.read_object(&mut parser, parts.as_deref_mut());
                        (object, generation)
                    }
                }
                _ => (Err(parse_error(note!("an object header is not valid"))), 0),
            };
            let end = parser.lexer.pos;
            let mut read = end;
            let mut data = None;
            if let Ok(Object::Dict(_)) = object {
                while window
                    .get(read)
                    .is_some_and(|&b| super::parser::is_white(b))
                {
                    read += 1;
                }
                if window.get(read..).is_some_and(|s| s.starts_with(b"stream")) {
                    let mut position = read + 6;
                    if window.get(position) == Some(&b'\r') {
                        position += 1;
                    }
                    if window.get(position) == Some(&b'\n') {
                        position += 1;
                    }
                    data = Some(window.base + position);
                }
                read += b"stream\r\n".len();
            }
            if window.reaches_end || read + WINDOW_MARGIN <= window.len() {
                let Lexer { tokens, .. } = parser.lexer;
                let full = parser.lexer.at_token_limit();
                break (object, generation, window.base + end, data, tokens, full);
            }
            size = size.saturating_mul(4);
        };
        self.charge_read(offset..end, tokens, full, parts.as_deref())?;
        let mut object = object?;
        let crypt = match (&self.crypt, expect) {
            (Some(crypt), Some(id)) => {
                crypt.object(&mut object, id, generation, self.context)?;
                Some((id, generation))
            }
            _ => None,
        };
        let Object::Dict(dict) = object else {
            return Ok(object);
        };
        let Some(start) = data else {
            return Ok(Object::Dict(dict));
        };
        let length = match dict.get("Length") {
            Some(Object::Ref(id, _)) => {
                let id = *id;
                self.get(id).ok().and_then(|length| length.as_i64())
            }
            Some(length) => length.as_i64(),
            None => None,
        };
        let declared = length
            .and_then(|length| usize::try_from(length).ok())
            .and_then(|length| start.checked_add(length))
            .filter(|&end| end <= self.input.len());
        let end = match declared {
            Some(end) if self.endstream_at(end)? => end,
            _ => {
                let Some(end) = self.endstream_after(start)? else {
                    return Err(parse_error(note!("a stream has no endstream")));
                };
                let eol = self.input.bytes(end.saturating_sub(2).max(start)..end)?;
                let eol = eol.as_deref().unwrap_or_default();
                end - match eol {
                    [.., b'\r', b'\n'] => 2,
                    [.., b'\n' | b'\r'] => 1,
                    _ => 0,
                }
            }
        };
        Ok(Object::Stream(Rc::new(Stream {
            dict,
            data: start..end,
            crypt,
        })))
    }

    fn endstream_at(&self, at: usize) -> Result<bool> {
        let mut size = FIRST_WINDOW;
        loop {
            let window = self.input.window(at, size)?;
            let mut position = at - window.base;
            while window
                .get(position)
                .is_some_and(|&b| super::parser::is_white(b))
            {
                position += 1;
            }
            if window.reaches_end || position + b"endstream".len() <= window.len() {
                return Ok(window
                    .get(position..)
                    .is_some_and(|s| s.starts_with(b"endstream")));
            }
            size = size.saturating_mul(4);
        }
    }

    fn object_stream(&mut self, id: u32) -> Result<Rc<ObjectStream>> {
        if let Some(stream) = self.object_streams.get(&id) {
            return Ok(Rc::clone(stream));
        }
        let Object::Stream(stream) = self.get(id)? else {
            return Err(parse_error(note!("an object stream is not a stream")));
        };
        let count = stream.dict.get("N").and_then(Object::as_i64).unwrap_or(0);
        let first = stream
            .dict
            .get("First")
            .and_then(Object::as_i64)
            .unwrap_or(0);
        let mut data = self.decode_strict(&stream)?;
        data.shrink_to_fit();
        let (Ok(count), Ok(first)) = (usize::try_from(count), usize::try_from(first)) else {
            return Err(parse_error(note!("an object stream header is not valid")));
        };
        if first > data.len() || count > data.len() / 2 + 1 {
            return Err(parse_error(note!("an object stream header is not valid")));
        }
        let Some(head) = data.get(..first) else {
            return Err(parse_error(note!("an object stream header is not valid")));
        };
        let mut parser = Parser::new(head, 0, 1);
        let mut objects = Vec::new();
        for _ in 0..count {
            if objects.len() >= MAX_OBJECTS {
                return Err(self.object_limit());
            }
            let (Ok(Some(Token::Int(packed))), Ok(Some(Token::Int(offset)))) =
                (parser.lexer.next(), parser.lexer.next())
            else {
                break;
            };
            let (Ok(packed), Ok(offset)) = (u32::try_from(packed), u32::try_from(offset)) else {
                break;
            };
            objects.push((packed, offset));
        }
        objects.shrink_to_fit();
        let mut by_number = objects.clone();
        by_number.sort_cold_by_key(|&(packed, _)| packed);
        if self.object_stream_bytes > MAX_LIVE_STREAM_BYTES {
            self.object_streams.clear();
            self.object_stream_bytes = 0;
        }
        self.object_stream_bytes += data.len() + 2 * std::mem::size_of_val(objects.as_slice());
        let stream = Rc::new(ObjectStream {
            data,
            first,
            objects,
            by_number,
        });
        self.object_streams.insert(id, Rc::clone(&stream));
        Ok(stream)
    }

    fn packed(
        &mut self,
        stream: u32,
        index: u32,
        id: u32,
        mut parts: Option<&mut ObjectParts>,
    ) -> Result<Object> {
        let stream = self.object_stream(stream)?;
        let offset = match stream.objects.get(index as usize) {
            Some(&(packed, offset)) if packed == id => offset,
            _ => {
                let first = stream.by_number.partition_point(|&(packed, _)| packed < id);
                match stream.by_number.get(first) {
                    Some(&(packed, offset)) if packed == id => offset,
                    _ => return Ok(Object::Null),
                }
            }
        };
        let start = stream.first.saturating_add(offset as usize);
        if start >= stream.data.len() {
            return Err(parse_error(note!("an object stream offset is not valid")));
        }
        self.check_lexed()?;
        let mut parser = self.object_parser(&stream.data, start);
        let object = self.read_object(&mut parser, parts.as_deref_mut());
        let full = parser.lexer.at_token_limit();
        let Lexer { pos, tokens, .. } = parser.lexer;
        self.charge_read(start..pos, tokens, full, parts.as_deref())?;
        object
    }

    // Streams.

    /// Decodes a stream. The outer error is a limit or the deadline. The
    /// inner error is a filter that is not supported or data that is not
    /// valid: the caller can skip the stream.
    pub(crate) fn decode_stream(
        &mut self,
        stream: &Stream,
    ) -> Result<std::result::Result<Vec<u8>, String>> {
        self.check_deadline()?;
        let Filters {
            names: filters,
            parms,
            crypt,
        } = self.stream_filters(&stream.dict)?;
        if filters.is_empty() && stream.data.len() > self.decode_budget {
            return Err(self.decode_limit());
        }
        let Some(raw) = self.decrypted(stream, crypt.as_deref())? else {
            return Ok(Err(cold!("the encrypted stream data is not valid").into()));
        };
        match filters::decode(&raw, &filters, &parms, MAX_STREAM, &mut self.decode_budget) {
            Ok(data) => Ok(Ok(data)),
            Err(FilterError::Limit) => Err(self.decode_limit()),
            Err(FilterError::Other(message)) => Ok(Err(message)),
        }
    }

    /// Returns the filters of a stream with their parameters, with each
    /// indirect reference resolved. A first `/Crypt` filter (ISO 32000-1,
    /// 7.4.10) goes to `crypt`, as the document applies it when it reads
    /// the data.
    pub(crate) fn stream_filters(&mut self, dict: &Dict) -> Result<Filters> {
        let mut names = Vec::new();
        match self.lookup(dict, "Filter")? {
            Object::Name(name) => names.push(name),
            Object::Array(items) => {
                for item in items.iter().take(filters::MAX_FILTERS + 1) {
                    if let Object::Name(name) = self.resolve(item)? {
                        names.push(name);
                    }
                }
            }
            _ => {}
        }
        let mut parms = Vec::new();
        let parms_object = match dict.get("DecodeParms") {
            Some(_) => self.lookup(dict, "DecodeParms")?,
            None => self.lookup(dict, "DP")?,
        };
        match parms_object {
            Object::Dict(dict) => parms.push(Some(self.resolve_values(&dict)?)),
            Object::Array(items) => {
                for item in items.iter().take(filters::MAX_FILTERS) {
                    parms.push(match self.resolve(item)? {
                        Object::Dict(dict) => Some(self.resolve_values(&dict)?),
                        _ => None,
                    });
                }
            }
            _ => {}
        }
        let mut crypt = None;
        if names.first().is_some_and(|name| &**name == "Crypt") {
            names.remove(0);
            let parms = if parms.is_empty() {
                None
            } else {
                parms.remove_at(0)
            };
            crypt = Some(match parms.as_ref().and_then(|parms| parms.get("Name")) {
                Some(Object::Name(name)) => name.clone(),
                Some(name) if self.crypt.is_some() && !name.is_null() => {
                    return Err(parse_error(note!(
                        "the /Name of a /Crypt filter is no name"
                    )));
                }
                _ => "Identity".into(),
            });
        }
        Ok(Filters {
            names,
            parms,
            crypt,
        })
    }

    /// Decodes a stream. Each failure is an error.
    pub(crate) fn decode_strict(&mut self, stream: &Stream) -> Result<Vec<u8>> {
        self.decode_stream(stream)?.map_err(parse_error)
    }

    fn resolve_values(&mut self, dict: &Dict) -> Result<Dict> {
        let mut out = Dict::new();
        for (key, value) in dict {
            let value = self.resolve(value)?;
            out.insert(key.clone(), value);
        }
        Ok(out)
    }

    // Document parts.

    /// Returns the document catalog.
    pub(crate) fn catalog(&mut self) -> Result<Rc<Dict>> {
        let root = self.trailer.get("Root").cloned().unwrap_or(Object::Null);
        match self.resolve(&root)? {
            Object::Dict(dict) => Ok(dict),
            _ => Err(parse_error(note!(
                "the document catalog is not a dictionary"
            ))),
        }
    }

    /// Returns the document information dictionary, if any.
    pub(crate) fn info(&mut self) -> Result<Option<Rc<Dict>>> {
        let info = self.trailer.get("Info").cloned().unwrap_or(Object::Null);
        Ok(match self.resolve(&info) {
            Ok(Object::Dict(dict)) => Some(dict),
            _ => None,
        })
    }

    /// Returns the pages in order. A cycle in the page tree is an error.
    pub(crate) fn pages(&mut self) -> Result<Vec<Page>> {
        let mut pages = Vec::new();
        let left = self.tokens_left;
        let cap = left.min(MAX_PAGE_TREE_TOKENS);
        self.tokens_left = cap;
        let walked = self.walk_pages(&mut |document, node, dict| {
            pages.push(document.page_of(&node, dict)?);
            Ok(())
        });
        self.tokens_left += left - cap;
        walked.map(|()| pages)
    }

    pub(crate) fn page_nodes(&mut self) -> Result<Vec<PageNode>> {
        let mut nodes = Vec::new();
        self.walk_pages(&mut |document, node, _| {
            nodes.push(node);
            document.trim_cache();
            Ok(())
        })?;
        Ok(nodes)
    }

    pub(crate) fn page(&mut self, node: &PageNode) -> Result<Page> {
        let Some(dict) = self.resolve(&node.object)?.shared_dict().cloned() else {
            return Err(parse_error(note!("a page is not a dictionary")));
        };
        self.page_of(node, dict)
    }

    pub(crate) fn trim_cache(&mut self) {
        if self.cache.len() > MAX_CACHED_OBJECTS {
            self.cache.clear();
            self.cached_tokens = 0;
        }
        if self.object_stream_bytes > MAX_CACHED_STREAM_BYTES {
            self.object_streams.clear();
            self.object_stream_bytes = 0;
        }
    }

    /// Each node of the tree is one entry on the stack. The node limit
    /// applies before the kids of a node go on the stack. The inherited
    /// attributes are shared objects, so a node with many kids copies
    /// pointers only.
    fn walk_pages(&mut self, leaf: &mut PageVisitor<'_, 'a>) -> Result<()> {
        let catalog = self.catalog()?;
        let Some(root) = catalog.get("Pages").cloned() else {
            return Err(parse_error(note!(
                "the document catalog has no /Pages tree"
            )));
        };
        let mut leaves = 0usize;
        let mut visited = HashSet::new();
        let mut stack = vec![(root, Rc::new(Inherited::default()), 0usize)];
        let mut nodes = 0usize;
        let mut saw_valid_root = false;
        let mut declared_count: i64 = 0;
        while let Some((node, inherited, depth)) = stack.pop() {
            self.check_deadline()?;
            nodes += 1;
            if depth > MAX_PAGE_DEPTH {
                return Err(parse_error(say!(
                    "the page tree is deeper than {} levels",
                    MAX_PAGE_DEPTH
                )));
            }
            let id = node.ref_id();
            if let Some(id) = id
                && !visited.insert(id)
            {
                return Err(parse_error(note!("the /Pages tree has a cycle")));
            }
            let Some(dict) = self.resolve(&node)?.shared_dict().cloned() else {
                if depth == 0 {
                    return Err(parse_error(note!(
                        "the /Pages root object is missing or not a dictionary"
                    )));
                }
                continue;
            };
            let kind = dict.get("Type").and_then(Object::as_name);
            let kids = dict.get("Kids").cloned();
            if depth == 0 {
                if kind != Some("Pages") && kind != Some("Page") && kids.is_none() {
                    return Err(parse_error(note!(
                        "the /Pages root is not a valid page tree dictionary"
                    )));
                }
                saw_valid_root = true;
                declared_count = dict.get("Count").and_then(Object::as_i64).unwrap_or(0);
            }
            if kind == Some("Pages") || (kind != Some("Page") && kids.is_some()) {
                let kids = match kids {
                    Some(kids) => self.resolve(&kids)?,
                    None => {
                        if depth == 0 && declared_count > 0 {
                            return Err(parse_error(note!(
                                "the /Pages root declares pages but has no /Kids array"
                            )));
                        }
                        Object::Null
                    }
                };
                let kids = match kids.as_array() {
                    Some(arr) => arr,
                    None if kids.is_null() => &[],
                    None => {
                        return Err(parse_error(note!("the /Pages /Kids entry is not an array")));
                    }
                };
                if nodes + stack.len() + kids.len() > MAX_PAGE_NODES {
                    return Err(parse_error(say!(
                        "the page tree has more than {} nodes",
                        MAX_PAGE_NODES
                    )));
                }
                let mut inherited = inherited;
                self.inherit(&mut inherited, &dict);
                for kid in kids.iter().rev() {
                    stack.push((kid.clone(), Rc::clone(&inherited), depth + 1));
                }
                continue;
            }
            if leaves >= MAX_PAGES {
                return Err(parse_error(say!(
                    "the document has more than {} pages",
                    MAX_PAGES
                )));
            }
            leaves += 1;
            leaf(
                self,
                PageNode {
                    object: node,
                    inherited,
                },
                dict,
            )?;
        }
        if !saw_valid_root {
            return Err(parse_error(note!("the /Pages tree is missing or invalid")));
        }
        Ok(())
    }

    /// A null value is the same as no entry, so the node keeps the value of
    /// its parent (ISO 32000-1, 7.3.9).
    fn inherit(&mut self, inherited: &mut Rc<Inherited>, dict: &Dict) {
        let mut own = |key| {
            let value = dict.get(key)?;
            let null = self.resolve(value).is_ok_and(|value| value.is_null());
            (!null).then(|| value.clone())
        };
        if let Some(resources) = own("Resources") {
            Rc::make_mut(inherited).resources = Some(resources);
        }
        if let Some(media_box) = own("MediaBox") {
            Rc::make_mut(inherited).media_box = Some(media_box);
        }
        if let Some(crop_box) = own("CropBox") {
            Rc::make_mut(inherited).crop_box = Some(crop_box);
        }
        if let Some(rotate) = own("Rotate") {
            Rc::make_mut(inherited).rotate = Some(rotate);
        }
    }

    fn page_of(&mut self, node: &PageNode, dict: Rc<Dict>) -> Result<Page> {
        let mut inherited = Rc::clone(&node.inherited);
        self.inherit(&mut inherited, &dict);
        let resources = match &inherited.resources {
            Some(resources) => match self.resolve(resources)? {
                Object::Dict(dict) => dict,
                _ => empty_dict(),
            },
            None => empty_dict(),
        };
        let media_box = match &inherited.media_box {
            Some(media_box) => self.rectangle(media_box)?,
            None => None,
        }
        .unwrap_or([0.0, 0.0, 612.0, 792.0]);
        // `read_pdf` does not use these entries, so a broken one counts
        // as absent and does not stop the document.
        let crop_box = match &inherited.crop_box {
            Some(crop_box) => self.rectangle(crop_box).ok().flatten(),
            None => None,
        };
        let rotate = match &inherited.rotate {
            Some(rotate) => self.resolve(rotate).ok().and_then(|rotate| rotate.as_i64()),
            None => None,
        };
        Ok(Page {
            id: node.object.ref_id(),
            dict,
            resources,
            media_box,
            crop_box,
            rotate: rotate.unwrap_or(0),
        })
    }

    pub(crate) fn rectangle(&mut self, object: &Object) -> Result<Option<[f64; 4]>> {
        let object = self.resolve(object)?;
        let Some(items) = object.as_array() else {
            return Ok(None);
        };
        if items.len() != 4 {
            return Ok(None);
        }
        let mut out = [0.0; 4];
        for (slot, item) in out.iter_mut().zip(items) {
            match self.resolve(item)?.as_f64() {
                Some(value) => *slot = value,
                None => return Ok(None),
            }
        }
        Ok(Some(out))
    }
}

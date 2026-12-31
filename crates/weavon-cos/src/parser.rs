//! Objects from tokens (ISO 32000-1, 7.3).

use crate::gather::Put as _;
use std::ops::Range;
use std::result::Result as ReadResult;

use weavon_core::byte_source::SliceSource;

use crate::cursor::Cursor;
use crate::error::{CosError, CosResult, Fault, Result, skip_damage};
use crate::limits::{CosLimits, Limit};
use crate::map::CosSet;
use crate::object::{Dict, Name, ObjRef, Object, PdfString};
use crate::raw::{RawNumber, RawObject};
use crate::read::{ImportFault, ReadFault};
use crate::revision::AnomalyKind;
use crate::syntax::{Lexer, ParsePolicy, Token};

pub(crate) enum Parsed {
    Object(Object),
    Stream { dict: Dict, data_offset: u64 },
}

/// Parses one direct object from `bytes`. Indirect references stay
/// references, and a stream keyword after the object is an error. With
/// [`ParsePolicy::Repair`], the bytes after the object do not count.
///
/// # Errors
///
/// [`CosError::Malformed`] when `bytes` do not start with one object, or
/// [`CosError::Limit`] when the object passes a limit.
pub fn parse_object(bytes: &[u8], limits: &CosLimits) -> CosResult<Object> {
    Ok(parse(bytes, limits)?)
}

/// Reads a direct object with every dictionary entry and the original
/// spelling of each number. The same limits and trailing byte rules apply
/// as for [`parse_object`]. A number need not fit in a machine type.
///
/// # Errors
///
/// The errors of [`parse_object`]. In repair mode a numeric word must
/// still be a complete number.
pub fn parse_raw_object(bytes: &[u8], limits: &CosLimits) -> CosResult<RawObject> {
    Ok(parse(bytes, limits)?)
}

/// Reads one object starting at `offset`, skipping space and comments.
/// Returns the object and the offset just past it, before any trailing
/// space, comments or keywords.
///
/// # Errors
///
/// The errors of [`parse_object`] for the object at `offset`.
pub fn parse_object_at(
    bytes: &[u8],
    offset: usize,
    limits: &CosLimits,
) -> CosResult<(Object, usize)> {
    Ok(parse_at(bytes, offset, limits)?)
}

/// Reads one object as [`parse_object_at`] does, keeping every dictionary
/// entry and the original spelling of each number. Use this after an
/// indirect object header or a `trailer` keyword.
///
/// # Errors
///
/// The errors of [`parse_raw_object`] for the object at `offset`.
pub fn parse_raw_object_at(
    bytes: &[u8],
    offset: usize,
    limits: &CosLimits,
) -> CosResult<(RawObject, usize)> {
    Ok(parse_at(bytes, offset, limits)?)
}

fn parse_at<T: Build>(bytes: &[u8], offset: usize, limits: &CosLimits) -> Result<(T, usize)> {
    let src = SliceSource(bytes);
    let mut cur = Cursor::new(&src, offset as u64, limits);
    let object = Parser::new(&mut cur).object(0)?;
    Ok((object, cur.pos() as usize))
}

pub(crate) fn parse<T: Build>(bytes: &[u8], limits: &CosLimits) -> Result<T> {
    let src = SliceSource(bytes);
    let mut cur = Cursor::new(&src, 0, limits);
    let object = Parser::new(&mut cur).object(0)?;
    if limits.policy == ParsePolicy::Repair {
        return Ok(object);
    }
    let end = cur.pos();
    match cur.next_token()? {
        None => Ok(object),
        Some(_) => Err(Fault::malformed(end, "more bytes follow the object")),
    }
}

fn header_numbers(
    number: Option<Token<'_>>,
    generation: Option<Token<'_>>,
    keyword: Option<Token<'_>>,
) -> Option<(i64, i64)> {
    match (number, generation, keyword) {
        (Some(Token::Int(n)), Some(Token::Int(g)), Some(Token::Keyword(b"obj"))) => Some((n, g)),
        _ => None,
    }
}

pub(crate) fn parse_header(cur: &mut Cursor<'_>) -> Result<ObjRef> {
    let start = cur.pos();
    let Some((num, generation)) =
        header_numbers(cur.next_token()?, cur.next_token()?, cur.next_token()?)
    else {
        return Err(Fault::malformed(
            start,
            "an indirect object does not start with N G obj",
        ));
    };
    object_ref(num, generation, cur.limits().policy)
        .ok_or_else(|| Fault::malformed(start, "an object number or a generation is out of range"))
}

pub(crate) fn parse_indirect(cur: &mut Cursor<'_>) -> Result<(ObjRef, Parsed)> {
    let r = parse_header(cur)?;
    let policy = cur.limits().policy;
    let object = Parser::new(cur).object(0)?;
    let after = cur.mark();
    let after_object = cur.pos();
    if !matches!(cur.next_token()?, Some(Token::Keyword(b"stream"))) {
        cur.reset(after);
        return Ok((r, Parsed::Object(object)));
    }
    let Object::Dict(dict) = object else {
        return Err(Fault::malformed(
            after_object,
            "a stream keyword follows an object that is not a dictionary",
        ));
    };
    let eol = cur.pos();
    if cur.peek()? == Some(b'\r') {
        cur.advance();
    }
    if cur.peek()? == Some(b'\n') {
        cur.advance();
    } else if policy == ParsePolicy::Strict {
        return Err(Fault::malformed(
            eol,
            "the stream keyword is not followed by CR LF or LF",
        ));
    }
    Ok((
        r,
        Parsed::Stream {
            dict,
            data_offset: cur.pos(),
        },
    ))
}

/// The repair policy does not compare the generations.
pub(crate) fn check_object(
    found: ObjRef,
    wanted: ObjRef,
    policy: ParsePolicy,
    offset: u64,
) -> Result<()> {
    let same_generation = found.generation == wanted.generation || policy == ParsePolicy::Repair;
    if found.num != wanted.num || !same_generation {
        return Err(Fault::malformed(
            offset,
            "the object at the offset of an entry has another number",
        ));
    }
    Ok(())
}

fn object_ref(num: i64, generation: i64, policy: ParsePolicy) -> Option<ObjRef> {
    Some(ObjRef::new(
        u32::try_from(num).ok()?,
        policy.generation(generation)?,
    ))
}

/// Constructs each value as its closing token is read, without an intermediate tree.
pub trait Value: Sized {
    /// The null object.
    const NULL: Self;
    /// Constructs a boolean.
    const BOOL: fn(bool) -> Self;
    /// Constructs a name from its decoded bytes.
    const NAME: fn(Name) -> Self;
    /// Constructs a string from its decoded bytes and syntax.
    const STRING: fn(PdfString) -> Self;
    /// Constructs an array in source order.
    const ARRAY: fn(Vec<Self>) -> Self;
    /// Constructs an indirect reference.
    const REF: fn(ObjRef) -> Self;

    /// Receives all entries in source order, including repeated keys.
    fn dict(entries: Vec<(Name, Self)>) -> Self;
}

pub(crate) trait Build: Value {
    fn next(cur: &mut Cursor<'_>) -> Result<Option<Token<'static>>>;
    fn number(cur: &Cursor<'_>, value: Object) -> Result<Self>;
}

impl Value for Object {
    const NULL: Self = Self::Null;
    const BOOL: fn(bool) -> Self = Self::Bool;
    const NAME: fn(Name) -> Self = Self::Name;
    const STRING: fn(PdfString) -> Self = Self::String;
    const ARRAY: fn(Vec<Self>) -> Self = Self::Array;
    const REF: fn(ObjRef) -> Self = Self::Ref;

    fn dict(entries: Vec<(Name, Self)>) -> Self {
        Self::Dict(entries.into_iter().collect())
    }
}

impl Build for Object {
    fn next(cur: &mut Cursor<'_>) -> Result<Option<Token<'static>>> {
        cur.next_token()
    }

    fn number(_: &Cursor<'_>, value: Object) -> Result<Self> {
        Ok(value)
    }
}

pub(crate) struct Parser<'c, 'a> {
    cur: &'c mut Cursor<'a>,
    limits: &'a CosLimits,
    entries: usize,
}

impl<'c, 'a> Parser<'c, 'a> {
    pub(crate) fn new(cur: &'c mut Cursor<'a>) -> Self {
        let limits = cur.limits();
        Parser {
            cur,
            limits,
            entries: 0,
        }
    }

    pub(crate) fn object<T: Build>(&mut self, depth: usize) -> Result<T> {
        let (start, token) = <Self as Values<T>>::next(self, Slot::Object)?;
        self.value(token, start, depth)
    }

    fn int_or_ref<T: Build>(&mut self, num: i64) -> Result<T> {
        let number = T::number(self.cur, Object::Int(num))?;
        let after = self.cur.mark();
        if let Some(Token::Int(generation)) = self.lookahead::<T>()?
            && let Some(Token::Keyword(b"R")) = self.lookahead::<T>()?
            && let Some(r) = object_ref(num, generation, self.limits.policy)
        {
            return Ok(T::REF(r));
        }
        self.cur.reset(after);
        Ok(number)
    }

    fn lookahead<T: Build>(&mut self) -> Result<Option<Token<'static>>> {
        skip_damage(T::next(self.cur)).map(Option::flatten)
    }
}

enum Slot {
    Object,
    Array,
    Key,
    AfterKey,
}

struct EntryStart<'a> {
    key: Name,
    key_start: u64,
    after_key: u64,
    token: Token<'a>,
}

trait Values<'a, T: Value>: Sized {
    type Error;
    fn entry_start(&mut self) -> ReadResult<Option<EntryStart<'a>>, Self::Error>;

    fn next(&mut self, slot: Slot) -> ReadResult<(u64, Token<'a>), Self::Error>;
    fn scalar(&mut self, token: Token<'a>, start: u64) -> ReadResult<T, Self::Error>;
    fn pos(&self) -> u64;
    fn token_start(&self, before: u64) -> u64 {
        before
    }

    fn enter(&self, _depth: usize) -> ReadResult<(), Self::Error> {
        Ok(())
    }

    fn check_depth(&self, _depth: usize) -> ReadResult<(), Self::Error> {
        Ok(())
    }

    fn recording(&self) -> bool {
        false
    }

    fn note(&mut self, _kind: AnomalyKind, _start: u64) -> ReadResult<(), Self::Error> {
        Ok(())
    }

    fn value(&mut self, token: Token<'a>, start: u64, depth: usize) -> ReadResult<T, Self::Error> {
        self.check_depth(depth)?;
        Ok(match token {
            Token::Name(name) => T::NAME(name),
            Token::String(string) => T::STRING(string),
            Token::ArrayOpen => self.array(depth)?,
            Token::DictOpen => self.dict(depth)?,
            Token::Keyword(b"true") => T::BOOL(true),
            Token::Keyword(b"false") => T::BOOL(false),
            Token::Keyword(b"null") => T::NULL,
            _ => self.scalar(token, start)?,
        })
    }

    fn array(&mut self, depth: usize) -> ReadResult<T, Self::Error> {
        self.enter(depth)?;
        let mut items = Vec::new();
        while let Some((start, token)) = self.array_item()? {
            items.put(self.value(token, start, depth + 1)?);
        }
        Ok(T::ARRAY(items))
    }

    fn array_item(&mut self) -> ReadResult<Option<(u64, Token<'a>)>, Self::Error> {
        let (start, token) = self.next(Slot::Array)?;
        Ok((!matches!(token, Token::ArrayClose)).then_some((start, token)))
    }

    fn dict(&mut self, depth: usize) -> ReadResult<T, Self::Error> {
        let mut entries = Vec::new();
        let mut keys = self.recording().then(CosSet::new);
        self.entries(depth, |reader, entry| {
            if let Some(keys) = &mut keys
                && !keys.insert(entry.key.clone())
            {
                reader.note(AnomalyKind::DuplicateKey, entry.key_start)?;
            }
            entries.put((entry.key, entry.value));
            Ok(())
        })?;
        Ok(T::dict(entries))
    }

    fn named_entry(
        &mut self,
        bad_key: fn(u64) -> Self::Error,
    ) -> ReadResult<Option<EntryStart<'a>>, Self::Error> {
        let (start, token) = self.next(Slot::Key)?;
        let key_start = self.token_start(start);
        let key = match token {
            Token::DictClose => return Ok(None),
            Token::Keyword(b">") => {
                self.note(AnomalyKind::Broken, key_start)?;
                return Ok(None);
            }
            Token::Name(key) => key,
            _ => return Err(bad_key(start)),
        };
        let (after_key, token) = self.next(Slot::AfterKey)?;
        Ok(Some(EntryStart {
            key,
            key_start,
            after_key,
            token,
        }))
    }

    fn entries(
        &mut self,
        depth: usize,
        mut visit: impl FnMut(&mut Self, Entry<T>) -> ReadResult<(), Self::Error>,
    ) -> ReadResult<(), Self::Error> {
        self.enter(depth)?;
        while let Some(first) = self.entry_start()? {
            let value_start = self.token_start(first.after_key);
            let value = self.value(first.token, first.after_key, depth + 1)?;
            let entry = Entry {
                key: first.key,
                value,
                key_start: first.key_start,
                span: value_start..self.pos(),
            };
            visit(self, entry)?;
        }
        Ok(())
    }
}

impl<T: Build> Values<'static, T> for Parser<'_, '_> {
    type Error = Fault;

    fn entry_start(&mut self) -> Result<Option<EntryStart<'static>>> {
        <Self as Values<T>>::named_entry(self, |start| {
            Fault::malformed(start, "a dictionary key is not a name")
        })
    }

    fn next(&mut self, slot: Slot) -> Result<(u64, Token<'static>)> {
        let start = self.cur.pos();
        let token = T::next(self.cur)?;
        let token = match (slot, token) {
            (Slot::Object, None) => Err("the input ends before an object"),
            (Slot::Array, None) => Err("an array has no closing bracket"),
            (Slot::Key, None) => Err("a dictionary has no closing brackets"),
            (Slot::AfterKey, None | Some(Token::DictClose)) => Err("a dictionary key has no value"),
            (Slot::Array, Some(Token::ArrayClose)) => Ok(Token::ArrayClose),
            (Slot::Key, Some(token @ Token::Name(_))) | (Slot::Array, Some(token)) => {
                self.entries += 1;
                if self.entries > self.limits.max_entries {
                    return Err(Fault::limit(Limit::Entries));
                }
                Ok(token)
            }
            (_, Some(token)) => Ok(token),
        }
        .map_err(|reason| Fault::malformed(start, reason))?;
        Ok((start, token))
    }

    fn scalar(&mut self, token: Token<'static>, start: u64) -> Result<T> {
        match token {
            Token::Int(value) => self.int_or_ref(value),
            Token::Real(value) => T::number(self.cur, Object::Real(value)),
            _ => Err(Fault::malformed(start, "a token that starts no object")),
        }
    }

    fn pos(&self) -> u64 {
        self.cur.pos()
    }

    fn token_start(&self, _: u64) -> u64 {
        self.cur.token_start()
    }

    fn enter(&self, depth: usize) -> Result<()> {
        if depth >= self.limits.max_depth {
            return Err(Fault::limit(Limit::Depth));
        }
        Ok(())
    }

    fn recording(&self) -> bool {
        self.cur.is_recording()
    }

    fn note(&mut self, kind: AnomalyKind, start: u64) -> Result<()> {
        self.cur.note(kind, start)
    }
}

struct Import<'a> {
    lexer: Lexer<'a>,
    max_depth: usize,
}

/// Reads one value for page import and returns the first byte after it.
/// Numbers retain their spelling. References use generation zero.
/// The outer value has depth zero. An empty container can close at the limit.
///
/// # Errors
///
/// Returns the parse fault at the first invalid value or incomplete token.
pub fn import_value_at(
    bytes: &[u8],
    offset: usize,
    max_depth: usize,
) -> ReadResult<(RawObject, usize), ImportFault> {
    let mut input = Import {
        lexer: Lexer::new(bytes, offset, ParsePolicy::Repair),
        max_depth,
    };
    let (start, token) = input.next(Slot::Object)?;
    let value = input.value(token, start, 0)?;
    Ok((value, input.lexer.pos))
}

impl<'a> Values<'a, RawObject> for Import<'a> {
    type Error = ImportFault;

    fn entry_start(&mut self) -> ReadResult<Option<EntryStart<'a>>, ImportFault> {
        self.named_entry(|_| ImportFault::Key)
    }

    fn next(&mut self, slot: Slot) -> ReadResult<(u64, Token<'a>), ImportFault> {
        let (span, token) = self
            .lexer
            .next_spanned()
            .map_err(|_| ImportFault::EndString)?
            .ok_or(match slot {
                Slot::Object | Slot::AfterKey => ImportFault::EndObject,
                Slot::Key => ImportFault::Key,
                Slot::Array => ImportFault::EndArray,
            })?;
        Ok((span.start as u64, token))
    }

    fn scalar(&mut self, token: Token<'a>, start: u64) -> ReadResult<RawObject, ImportFault> {
        let start = start as usize;
        if !matches!(token, Token::Int(_) | Token::Real(_)) {
            return Err(ImportFault::Unexpected(start));
        }
        self.lexer.word();
        let word = &self.lexer.data[start..self.lexer.pos];
        let text = std::str::from_utf8(word).map_err(|_| ImportFault::BadNumber(None))?;
        if text.parse::<f64>().is_err() {
            return Err(ImportFault::BadNumber(Some(start)));
        }
        if let Ok(number) = text.parse::<u32>() {
            let mut ahead = self.lexer.clone();
            if let Ok(Some(Token::Int(0..))) = ahead.read_token()
                && let Ok(Some(Token::Keyword(b"R"))) = ahead.read_token()
            {
                self.lexer.pos = ahead.pos;
                return Ok(RawObject::Ref(ObjRef::new(number, 0)));
            }
        }
        Ok(RawObject::Number(RawNumber(text.into())))
    }

    fn pos(&self) -> u64 {
        self.lexer.pos as u64
    }

    fn check_depth(&self, depth: usize) -> ReadResult<(), ImportFault> {
        if depth > self.max_depth {
            return Err(ImportFault::Depth);
        }
        Ok(())
    }
}

struct Entry<T> {
    key: Name,
    value: T,
    key_start: u64,
    span: Range<u64>,
}

pub(crate) fn entry_span(
    cur: &mut Cursor<'_>,
    r: ObjRef,
    key: &[u8],
) -> Result<Option<Range<u64>>> {
    let start = cur.pos();
    check_object(parse_header(cur)?, r, cur.limits().policy, start)?;
    if !matches!(cur.next_token()?, Some(Token::DictOpen)) {
        return Ok(None);
    }
    let mut span = None;
    Parser::new(cur).entries(0, |_, entry: Entry<Object>| {
        if entry.key.as_bytes() == key {
            span = Some(entry.span);
        }
        Ok(())
    })?;
    Ok(span)
}
/// A repair lexer with a token budget for a single input window.
/// Seeking the lexer never refunds tokens.
pub struct Counted<'a> {
    source: Lexer<'a>,
    tokens: usize,
    max_tokens: usize,
    max_depth: usize,
}

impl<'a> Counted<'a> {
    /// Starts at byte `pos` with no tokens spent.
    #[inline(never)]
    pub fn new(data: &'a [u8], pos: usize, max_depth: usize, max_tokens: usize) -> Self {
        Self {
            source: Lexer::new(data, pos, ParsePolicy::Repair),
            tokens: 0,
            max_tokens,
            max_depth,
        }
    }

    /// Accesses the lexer for uncharged work such as skipping image data.
    pub fn lexer(&mut self) -> &mut Lexer<'a> {
        &mut self.source
    }

    /// Returns the next byte position.
    pub fn pos(&self) -> usize {
        self.source.pos
    }

    /// Counts returned tokens, including speculative reads.
    pub fn tokens(&self) -> usize {
        self.tokens
    }

    /// Returns whether the next token read would exceed the budget.
    pub fn at_token_limit(&self) -> bool {
        self.tokens >= self.max_tokens
    }

    /// Changes the absolute limit without resetting the count.
    pub fn set_token_limit(&mut self, absolute: usize) {
        self.max_tokens = absolute;
    }

    /// Reads one token, or returns `None` at the end of the window.
    ///
    /// # Errors
    ///
    /// Returns [`ReadFault::Tokens`] before reading past the limit or
    /// [`ReadFault::Lex`] for an incomplete string.
    pub fn next_token(&mut self) -> ReadResult<Option<Token<'a>>, ReadFault<'a>> {
        if self.at_token_limit() {
            return Err(ReadFault::Tokens);
        }
        let token = self.source.read_token().map_err(|error| match *error {
            CosError::Malformed { offset, .. }
                if self.source.data.get(offset as usize) == Some(&b'<') =>
            {
                ReadFault::Lex(crate::StringForm::Hex)
            }
            _ => ReadFault::Lex(crate::StringForm::Literal),
        })?;
        self.tokens += usize::from(token.is_some());
        Ok(token)
    }

    /// Reads all three header tokens and returns the generation, or zero if it is out of range.
    ///
    /// # Errors
    ///
    /// Returns [`ReadFault::Header`] for a malformed header or [`ReadFault::Number`]
    /// when the object number differs from `expected`.
    pub fn header(&mut self, expected: Option<u32>) -> ReadResult<u16, ReadFault<'a>> {
        let mut next = || self.next_token().ok().flatten();
        let (num, generation) = header_numbers(next(), next(), next()).ok_or(ReadFault::Header)?;
        if expected.is_some_and(|expected| i64::from(expected) != num) {
            return Err(ReadFault::Number);
        }
        Ok(u16::try_from(generation).unwrap_or_default())
    }

    /// Reads an array element's first token or consumes the closing bracket.
    ///
    /// # Errors
    ///
    /// Returns [`ReadFault::EndArray`] at EOF or a token read error.
    pub fn item(&mut self) -> ReadResult<Option<Token<'a>>, ReadFault<'a>> {
        Ok(<Self as Values<Object>>::array_item(self)?.map(|(_, token)| token))
    }

    /// Reads a key and its value's first token, skipping stray keys.
    /// A closing delimiter ends the dictionary even after a dangling name.
    ///
    /// # Errors
    ///
    /// Returns [`ReadFault::EndDict`] at EOF or a token read error.
    pub fn entry(&mut self) -> ReadResult<Option<(Name, Token<'a>)>, ReadFault<'a>> {
        Ok(self.read_entry()?.map(|entry| (entry.key, entry.token)))
    }

    #[inline(never)]
    fn read_entry(&mut self) -> ReadResult<Option<EntryStart<'a>>, ReadFault<'a>> {
        loop {
            let key_start = self.pos() as u64;
            let key = match self.next_token()?.ok_or(ReadFault::EndDict)? {
                Token::Name(key) => key,
                Token::DictClose => return Ok(None),
                _ => continue,
            };
            let after_key = self.pos() as u64;
            let token = self.next_token()?.ok_or(ReadFault::EndDict)?;
            if matches!(token, Token::DictClose) {
                return Ok(None);
            }
            return Ok(Some(EntryStart {
                key: Name::new(key.into_string_lossy()),
                key_start,
                after_key,
                token,
            }));
        }
    }

    /// Skips the data after an inline image's ID operator. Stops just
    /// after the first delimited EI or at the end of the window.
    pub fn skip_inline_image_data(&mut self) {
        let data = self.source.data;
        self.source.pos =
            crate::content::find_end(data, self.pos()).map_or(data.len(), |(_, end)| end);
    }

    /// Checks the zero-based depth of an opening delimiter.
    ///
    /// # Errors
    ///
    /// Returns [`ReadFault::Depth`] at or beyond the configured limit.
    pub fn check_depth(&self, depth: usize) -> ReadResult<(), ReadFault<'a>> {
        if depth >= self.max_depth {
            return Err(ReadFault::Depth(self.max_depth));
        }
        Ok(())
    }

    /// Reads a direct object. Dictionary keys compare as lossy UTF-8.
    ///
    /// # Errors
    ///
    /// Returns [`ReadFault::End`] at EOF or the error of [`Self::value_from`].
    pub fn object(&mut self) -> ReadResult<Object, ReadFault<'a>> {
        self.object_as()
    }

    /// Reads a value whose first token has already been charged.
    ///
    /// # Errors
    ///
    /// Returns the first syntax, depth or token error.
    pub fn value_from(
        &mut self,
        first: Token<'a>,
        depth: usize,
    ) -> ReadResult<Object, ReadFault<'a>> {
        self.value_as(first, depth)
    }

    /// Reads an object directly into the caller's representation.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::object`].
    pub fn object_as<T: Value + From<i64> + From<f64>>(&mut self) -> ReadResult<T, ReadFault<'a>> {
        let first = self.next_token()?.ok_or(ReadFault::End)?;
        self.value_as(first, 0)
    }

    /// Reads a value directly into the caller's representation after its first token.
    ///
    /// # Errors
    ///
    /// Returns the same errors as [`Self::value_from`].
    pub fn value_as<T: Value + From<i64> + From<f64>>(
        &mut self,
        first: Token<'a>,
        depth: usize,
    ) -> ReadResult<T, ReadFault<'a>> {
        self.value(first, 0, depth)
    }

    fn required(&mut self, slot: Slot) -> ReadResult<(u64, Token<'a>), ReadFault<'a>> {
        let start = self.pos() as u64;
        let token = self.next_token()?.ok_or(match slot {
            Slot::Object => ReadFault::End,
            Slot::Array => ReadFault::EndArray,
            Slot::Key | Slot::AfterKey => ReadFault::EndDict,
        })?;
        Ok((start, token))
    }

    fn lookahead(&mut self) -> ReadResult<Option<Token<'a>>, ReadFault<'a>> {
        match self.next_token() {
            Err(ReadFault::Lex(_)) => Ok(None),
            result => result,
        }
    }
}

impl<'a, T: Value + From<i64> + From<f64>> Values<'a, T> for Counted<'a> {
    type Error = ReadFault<'a>;

    fn entry_start(&mut self) -> ReadResult<Option<EntryStart<'a>>, ReadFault<'a>> {
        self.read_entry()
    }

    fn next(&mut self, slot: Slot) -> ReadResult<(u64, Token<'a>), ReadFault<'a>> {
        self.required(slot)
    }

    fn scalar(&mut self, token: Token<'a>, _: u64) -> ReadResult<T, ReadFault<'a>> {
        match token {
            Token::Int(value) => {
                let after = self.pos();
                if let Ok(id) = u32::try_from(value)
                    && let Some(Token::Int(generation)) = self.lookahead()?
                    && let Ok(generation) = u16::try_from(generation)
                    && let Some(Token::Keyword(b"R")) = self.lookahead()?
                {
                    return Ok(T::REF(ObjRef::new(id, generation)));
                }
                self.source.pos = after;
                Ok(T::from(value))
            }
            Token::Real(value) => Ok(T::from(value)),
            Token::Keyword(word) => Err(ReadFault::Keyword(&word[..word.len().min(32)])),
            _ => Err(ReadFault::Closing),
        }
    }

    fn pos(&self) -> u64 {
        self.source.pos as u64
    }

    fn enter(&self, depth: usize) -> ReadResult<(), ReadFault<'a>> {
        self.check_depth(depth)
    }
}

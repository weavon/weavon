//! Objects from tokens (ISO 32000-1, 7.3).

use std::ops::Range;
use std::result::Result as ReadResult;

use weavon_core::byte_source::SliceSource;

use crate::cursor::Cursor;
use crate::error::{CosError, Result, skip_damage};
use crate::limits::{CosLimits, Limit};
use crate::map::CosSet;
use crate::object::{Dict, Name, ObjRef, Object, PdfString};
use crate::raw::{RawNumber, RawObject};
use crate::read::ImportFault;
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
pub fn parse_object(bytes: &[u8], limits: &CosLimits) -> Result<Object> {
    parse(bytes, limits)
}

/// Reads a direct object with every dictionary entry and the original
/// spelling of each number. The same limits and trailing byte rules apply
/// as for [`parse_object`]. A number need not fit in a machine type.
///
/// # Errors
///
/// The errors of [`parse_object`]. In repair mode a numeric word must
/// still be a complete number.
pub fn parse_raw_object(bytes: &[u8], limits: &CosLimits) -> Result<RawObject> {
    parse(bytes, limits)
}

/// Reads one object starting at `offset`, skipping space and comments.
/// Returns the object and the offset just past it, before any trailing
/// space, comments or keywords.
///
/// # Errors
///
/// The errors of [`parse_object`] for the object at `offset`.
pub fn parse_object_at(bytes: &[u8], offset: usize, limits: &CosLimits) -> Result<(Object, usize)> {
    parse_at(bytes, offset, limits)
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
) -> Result<(RawObject, usize)> {
    parse_at(bytes, offset, limits)
}

fn parse_at<T: Build>(bytes: &[u8], offset: usize, limits: &CosLimits) -> Result<(T, usize)> {
    let src = SliceSource(bytes);
    let mut cur = Cursor::new(&src, offset as u64, limits);
    let object = Parser::new(&mut cur).object(0)?;
    Ok((object, cur.pos() as usize))
}

fn parse<T: Build>(bytes: &[u8], limits: &CosLimits) -> Result<T> {
    let src = SliceSource(bytes);
    let mut cur = Cursor::new(&src, 0, limits);
    let object = Parser::new(&mut cur).object(0)?;
    if limits.policy == ParsePolicy::Repair {
        return Ok(object);
    }
    let end = cur.pos();
    match cur.next_token()? {
        None => Ok(object),
        Some(_) => Err(CosError::malformed(end, "more bytes follow the object")),
    }
}

pub(crate) fn parse_header(cur: &mut Cursor<'_>) -> Result<ObjRef> {
    let start = cur.pos();
    let header = (cur.next_token()?, cur.next_token()?, cur.next_token()?);
    let (Some(Token::Int(num)), Some(Token::Int(generation)), Some(Token::Keyword(b"obj"))) =
        header
    else {
        return Err(CosError::malformed(
            start,
            "an indirect object does not start with N G obj",
        ));
    };
    object_ref(num, generation, cur.limits().policy).ok_or_else(|| {
        CosError::malformed(start, "an object number or a generation is out of range")
    })
}

pub(crate) fn parse_indirect(cur: &mut Cursor<'_>) -> Result<(ObjRef, Parsed)> {
    let r = parse_header(cur)?;
    let policy = cur.limits().policy;
    let object = Parser::new(cur).object(0)?;
    let after = cur.mark();
    let after_object = cur.pos();
    if cur.next_token()? != Some(Token::Keyword(b"stream")) {
        cur.reset(after);
        return Ok((r, Parsed::Object(object)));
    }
    let Object::Dict(dict) = object else {
        return Err(CosError::malformed(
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
        return Err(CosError::malformed(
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
        return Err(CosError::malformed(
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

pub(crate) trait Build: Sized {
    const NULL: Self;
    const BOOL: fn(bool) -> Self;
    const NAME: fn(Name) -> Self;
    const STRING: fn(PdfString) -> Self;
    const ARRAY: fn(Vec<Self>) -> Self;
    const REF: fn(ObjRef) -> Self;

    fn next(cur: &mut Cursor<'_>) -> Result<Option<Token<'static>>>;
    fn dict(entries: Vec<(Name, Self)>) -> Self;
    fn number(cur: &Cursor<'_>, value: Object) -> Result<Self>;
}

impl Build for Object {
    const NULL: Self = Self::Null;
    const BOOL: fn(bool) -> Self = Self::Bool;
    const NAME: fn(Name) -> Self = Self::Name;
    const STRING: fn(PdfString) -> Self = Self::String;
    const ARRAY: fn(Vec<Self>) -> Self = Self::Array;
    const REF: fn(ObjRef) -> Self = Self::Ref;

    fn next(cur: &mut Cursor<'_>) -> Result<Option<Token<'static>>> {
        cur.next_token()
    }

    fn dict(entries: Vec<(Name, Self)>) -> Self {
        Self::Dict(entries.into_iter().collect())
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

trait Values<'a, T: Build>: Sized {
    type Error;

    fn next(&mut self, slot: Slot) -> ReadResult<(u64, Token<'a>), Self::Error>;
    fn scalar(&mut self, token: Token<'a>, start: u64) -> ReadResult<T, Self::Error>;
    fn bad_key(start: u64) -> Self::Error;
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
            Token::ArrayOpen => self.array(depth + 1)?,
            Token::DictOpen => self.dict(depth + 1)?,
            Token::Keyword(b"true") => T::BOOL(true),
            Token::Keyword(b"false") => T::BOOL(false),
            Token::Keyword(b"null") => T::NULL,
            _ => self.scalar(token, start)?,
        })
    }

    fn array(&mut self, depth: usize) -> ReadResult<T, Self::Error> {
        self.enter(depth)?;
        let mut items = Vec::new();
        loop {
            let (start, token) = self.next(Slot::Array)?;
            if token == Token::ArrayClose {
                return Ok(T::ARRAY(items));
            }
            items.push(self.value(token, start, depth)?);
        }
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
            entries.push((entry.key, entry.value));
            Ok(())
        })?;
        Ok(T::dict(entries))
    }

    fn entries(
        &mut self,
        depth: usize,
        mut visit: impl FnMut(&mut Self, Entry<T>) -> ReadResult<(), Self::Error>,
    ) -> ReadResult<(), Self::Error> {
        self.enter(depth)?;
        loop {
            let (start, token) = self.next(Slot::Key)?;
            let key_start = self.token_start(start);
            let key = match token {
                Token::DictClose => return Ok(()),
                Token::Keyword(b">") => return self.note(AnomalyKind::Broken, key_start),
                Token::Name(key) => key,
                _ => return Err(Self::bad_key(start)),
            };
            let (after_key, token) = self.next(Slot::AfterKey)?;
            let value_start = self.token_start(after_key);
            let value = self.value(token, after_key, depth)?;
            let entry = Entry {
                key,
                value,
                key_start,
                span: value_start..self.pos(),
            };
            visit(self, entry)?;
        }
    }
}

impl<T: Build> Values<'static, T> for Parser<'_, '_> {
    type Error = CosError;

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
                    return Err(CosError::Limit(Limit::Entries));
                }
                Ok(token)
            }
            (_, Some(token)) => Ok(token),
        }
        .map_err(|reason| CosError::malformed(start, reason))?;
        Ok((start, token))
    }

    fn scalar(&mut self, token: Token<'static>, start: u64) -> Result<T> {
        match token {
            Token::Int(value) => self.int_or_ref(value),
            Token::Real(value) => T::number(self.cur, Object::Real(value)),
            _ => Err(CosError::malformed(start, "a token that starts no object")),
        }
    }

    fn bad_key(start: u64) -> CosError {
        CosError::malformed(start, "a dictionary key is not a name")
    }

    fn pos(&self) -> u64 {
        self.cur.pos()
    }

    fn token_start(&self, _: u64) -> u64 {
        self.cur.token_start()
    }

    fn enter(&self, depth: usize) -> Result<()> {
        if depth > self.limits.max_depth {
            return Err(CosError::Limit(Limit::Depth));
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
            if let Ok(Some(Token::Int(0..))) = ahead.next_token()
                && let Ok(Some(Token::Keyword(b"R"))) = ahead.next_token()
            {
                self.lexer.pos = ahead.pos;
                return Ok(RawObject::Ref(ObjRef::new(number, 0)));
            }
        }
        Ok(RawObject::Number(RawNumber(text.into())))
    }

    fn bad_key(_: u64) -> ImportFault {
        ImportFault::Key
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
    if cur.next_token()? != Some(Token::DictOpen) {
        return Ok(None);
    }
    let mut span = None;
    Parser::new(cur).entries(1, |_, entry: Entry<Object>| {
        if entry.key.as_bytes() == key {
            span = Some(entry.span);
        }
        Ok(())
    })?;
    Ok(span)
}

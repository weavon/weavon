//! Objects from tokens (ISO 32000-1, 7.3).

use std::collections::HashSet;
use std::ops::Range;

use weavon_core::byte_source::SliceSource;

use crate::cursor::Cursor;
use crate::error::{CosError, Result, skip_damage};
use crate::limits::{CosLimits, Limit};
use crate::object::{Dict, Name, ObjRef, Object};
use crate::revision::AnomalyKind;
use crate::syntax::{ParsePolicy, Token};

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

    pub(crate) fn object(&mut self, depth: usize) -> Result<Object> {
        let start = self.cur.pos();
        match self.cur.next_token()? {
            Some(token) => self.value(token, start, depth),
            None => Err(CosError::malformed(
                start,
                "the input ends before an object",
            )),
        }
    }

    fn value(&mut self, token: Token<'_>, start: u64, depth: usize) -> Result<Object> {
        Ok(match token {
            Token::Int(value) => self.int_or_ref(value)?,
            Token::Real(value) => Object::Real(value),
            Token::Name(name) => Object::Name(name),
            Token::String(string) => Object::String(string),
            Token::ArrayOpen => self.array(depth + 1)?,
            Token::DictOpen => Object::Dict(self.dict(depth + 1)?),
            Token::Keyword(b"true") => Object::Bool(true),
            Token::Keyword(b"false") => Object::Bool(false),
            Token::Keyword(b"null") => Object::Null,
            _ => return Err(CosError::malformed(start, "a token that starts no object")),
        })
    }

    fn int_or_ref(&mut self, num: i64) -> Result<Object> {
        let after = self.cur.mark();
        if let Some(Token::Int(generation)) = self.lookahead()?
            && let Some(Token::Keyword(b"R")) = self.lookahead()?
            && let Some(r) = object_ref(num, generation, self.limits.policy)
        {
            return Ok(Object::Ref(r));
        }
        self.cur.reset(after);
        Ok(Object::Int(num))
    }

    fn lookahead(&mut self) -> Result<Option<Token<'static>>> {
        skip_damage(self.cur.next_token()).map(Option::flatten)
    }

    fn enter(&mut self, depth: usize) -> Result<()> {
        if depth > self.limits.max_depth {
            return Err(CosError::Limit(Limit::Depth));
        }
        Ok(())
    }

    fn count_entry(&mut self) -> Result<()> {
        self.entries += 1;
        if self.entries > self.limits.max_entries {
            return Err(CosError::Limit(Limit::Entries));
        }
        Ok(())
    }

    fn array(&mut self, depth: usize) -> Result<Object> {
        self.enter(depth)?;
        let mut items = Vec::new();
        loop {
            let start = self.cur.pos();
            match self.cur.next_token()? {
                Some(Token::ArrayClose) => return Ok(Object::Array(items)),
                Some(token) => {
                    self.count_entry()?;
                    items.push(self.value(token, start, depth)?);
                }
                None => {
                    return Err(CosError::malformed(
                        start,
                        "an array has no closing bracket",
                    ));
                }
            }
        }
    }

    fn dict(&mut self, depth: usize) -> Result<Dict> {
        let mut entries: Vec<(Name, Object)> = Vec::new();
        let mut keys = self.cur.is_recording().then(HashSet::new);
        self.entries(depth, |cur, entry| {
            if let Some(keys) = &mut keys
                && !keys.insert(entry.key.clone())
            {
                cur.note(AnomalyKind::DuplicateKey, entry.key_start)?;
            }
            entries.push((entry.key, entry.value));
            Ok(())
        })?;
        Ok(entries.into_iter().collect())
    }

    fn entries(
        &mut self,
        depth: usize,
        mut visit: impl FnMut(&mut Cursor<'a>, Entry) -> Result<()>,
    ) -> Result<()> {
        self.enter(depth)?;
        loop {
            let start = self.cur.pos();
            let token = self.cur.next_token()?;
            let key_start = self.cur.token_start();
            match token {
                Some(Token::DictClose) => return Ok(()),
                Some(Token::Keyword(b">")) => {
                    return self.cur.note(AnomalyKind::Broken, key_start);
                }
                Some(Token::Name(key)) => {
                    self.count_entry()?;
                    let after_key = self.cur.pos();
                    let token = self.cur.next_token()?;
                    let value_start = self.cur.token_start();
                    let value = match token {
                        Some(Token::DictClose) | None => {
                            return Err(CosError::malformed(
                                after_key,
                                "a dictionary key has no value",
                            ));
                        }
                        Some(token) => self.value(token, after_key, depth)?,
                    };
                    let entry = Entry {
                        key,
                        value,
                        key_start,
                        span: value_start..self.cur.pos(),
                    };
                    visit(self.cur, entry)?;
                }
                Some(_) => {
                    return Err(CosError::malformed(start, "a dictionary key is not a name"));
                }
                None => {
                    return Err(CosError::malformed(
                        start,
                        "a dictionary has no closing brackets",
                    ));
                }
            }
        }
    }
}

struct Entry {
    key: Name,
    value: Object,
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
    Parser::new(cur).entries(1, |_, entry| {
        if entry.key.as_bytes() == key {
            span = Some(entry.span);
        }
        Ok(())
    })?;
    Ok(span)
}

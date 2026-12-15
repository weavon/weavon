use std::collections::VecDeque;

use weavon_core::byte_source::ByteSource;

use crate::error::CosError;
use crate::lexer::{Lexer, Token};
use crate::limits::CosLimits;
use crate::object::{CosValue, Dict, ObjId};

enum Frame {
    Array(Vec<CosValue>),
    Dict(Dict, Option<Vec<u8>>),
}

pub(crate) struct Parser<'s> {
    lexer: Lexer<'s>,
    peeked: VecDeque<(u64, Token)>,
    peek_error: Option<CosError>,
    max_depth: usize,
    max_dict: usize,
    max_array: usize,
}

impl<'s> Parser<'s> {
    pub(crate) fn new(source: &'s dyn ByteSource, offset: u64, limits: &CosLimits) -> Self {
        Parser::from_lexer(Lexer::new(source, offset, limits.max_token_bytes), limits)
    }

    pub(crate) fn from_lexer(lexer: Lexer<'s>, limits: &CosLimits) -> Self {
        Parser {
            lexer,
            peeked: VecDeque::new(),
            peek_error: None,
            max_depth: limits.max_nesting_depth,
            max_dict: limits.max_dict_entries,
            max_array: limits.max_array_items,
        }
    }

    /// Returns the lexer at the end of the last token that the caller read.
    ///
    /// # Errors
    ///
    /// [`crate::CosErrorKind::Malformed`] when the parser has read tokens
    /// ahead that the caller has not read.
    pub(crate) fn lexer(&mut self) -> Result<&mut Lexer<'s>, CosError> {
        if self.peeked.is_empty() && self.peek_error.is_none() {
            Ok(&mut self.lexer)
        } else {
            Err(CosError::malformed(
                "the parser holds tokens that the caller has not read",
            ))
        }
    }

    pub(crate) fn next_token(&mut self) -> Result<Option<(u64, Token)>, CosError> {
        if let Some(token) = self.peeked.pop_front() {
            return Ok(Some(token));
        }
        if let Some(error) = self.peek_error.take() {
            return Err(error);
        }
        self.lexer.next_token()
    }

    fn peek(&mut self, index: usize) -> Option<&Token> {
        while self.peeked.len() <= index && self.peek_error.is_none() {
            match self.lexer.next_token() {
                Ok(Some(token)) => self.peeked.push_back(token),
                Ok(None) => break,
                Err(error) => self.peek_error = Some(error),
            }
        }
        self.peeked.get(index).map(|(_, token)| token)
    }

    pub(crate) fn expect_keyword(&mut self, keyword: &[u8]) -> Result<u64, CosError> {
        let offset = self.lexer.offset();
        match self.next_token()? {
            Some((at, token)) if token.is_keyword(keyword) => Ok(at),
            Some((at, _)) => Err(CosError::malformed(format!(
                "the keyword {} is missing",
                String::from_utf8_lossy(keyword)
            ))
            .at(at)),
            None => Err(CosError::malformed(format!(
                "the file ends before the keyword {}",
                String::from_utf8_lossy(keyword)
            ))
            .at(offset)),
        }
    }

    pub(crate) fn expect_uint<T: TryFrom<i64>>(&mut self, what: &str) -> Result<T, CosError> {
        let offset = self.lexer.offset();
        match self.next_token()? {
            Some((at, Token::Int(value))) => T::try_from(value)
                .map_err(|_| CosError::malformed(format!("{what} is out of range")).at(at)),
            Some((at, _)) => Err(CosError::malformed(format!("{what} is not an integer")).at(at)),
            None => Err(CosError::malformed(format!("the file ends before {what}")).at(offset)),
        }
    }

    pub(crate) fn object_header(&mut self) -> Result<ObjId, CosError> {
        let offset = self.lexer.offset();
        let number: u32 = self.expect_uint("an object number")?;
        let generation: u16 = self.expect_uint("a generation")?;
        self.expect_keyword(b"obj")?;
        ObjId::new(number, generation)
            .ok_or_else(|| CosError::malformed("an indirect object has the number 0").at(offset))
    }

    pub(crate) fn value(&mut self) -> Result<CosValue, CosError> {
        let mut stack: Vec<Frame> = Vec::new();
        loop {
            let offset = self.lexer.offset();
            let Some((at, token)) = self.next_token()? else {
                return Err(
                    CosError::malformed("the file ends in the middle of a value").at(offset),
                );
            };
            let value = match token {
                Token::Int(number) => self.int_or_ref(number, at)?,
                Token::Real(value) => CosValue::Real(value),
                Token::Name(name) => CosValue::Name(name),
                Token::String(bytes) => CosValue::String(bytes),
                Token::ArrayOpen | Token::DictOpen => {
                    if stack.len() >= self.max_depth {
                        return Err(CosError::limit(format!(
                            "the nesting of arrays and dictionaries is deeper than max_nesting_depth, {}",
                            self.max_depth
                        ))
                        .at(at));
                    }
                    stack.push(match token {
                        Token::ArrayOpen => Frame::Array(Vec::new()),
                        _ => Frame::Dict(Dict::new(), None),
                    });
                    continue;
                }
                Token::ArrayClose => match stack.pop() {
                    Some(Frame::Array(items)) => CosValue::Array(items),
                    _ => return Err(CosError::malformed("a ] closes no array").at(at)),
                },
                Token::DictClose => match stack.pop() {
                    Some(Frame::Dict(dict, None)) => CosValue::Dict(dict),
                    Some(Frame::Dict(_, Some(_))) => {
                        return Err(CosError::malformed("a dictionary key has no value").at(at));
                    }
                    _ => return Err(CosError::malformed("a >> closes no dictionary").at(at)),
                },
                Token::Keyword(word) => match word.as_slice() {
                    b"true" => CosValue::Bool(true),
                    b"false" => CosValue::Bool(false),
                    b"null" => CosValue::Null,
                    _ => {
                        return Err(CosError::malformed(format!(
                            "the keyword {} is not a value",
                            String::from_utf8_lossy(&word)
                        ))
                        .at(at));
                    }
                },
            };
            match stack.last_mut() {
                None => return Ok(value),
                Some(Frame::Array(items)) => {
                    if items.len() >= self.max_array {
                        return Err(CosError::limit(format!(
                            "an array has more items than max_array_items, {}",
                            self.max_array
                        ))
                        .at(at));
                    }
                    items.push(value);
                }
                Some(Frame::Dict(dict, key)) => match (key.take(), value) {
                    (None, CosValue::Name(name)) => *key = Some(name),
                    (None, _) => {
                        return Err(CosError::malformed("a dictionary key is not a name").at(at));
                    }
                    (Some(name), value) => {
                        if dict.len() >= self.max_dict {
                            return Err(CosError::limit(format!(
                                "a dictionary has more entries than max_dict_entries, {}",
                                self.max_dict
                            ))
                            .at(at));
                        }
                        dict.insert(name, value);
                    }
                },
            }
        }
    }

    fn int_or_ref(&mut self, number: i64, at: u64) -> Result<CosValue, CosError> {
        let Some(&Token::Int(generation)) = self.peek(0) else {
            return Ok(CosValue::Int(number));
        };
        if !self.peek(1).is_some_and(|token| token.is_keyword(b"R")) {
            return Ok(CosValue::Int(number));
        }
        self.peeked.drain(..2);
        let parts = u32::try_from(number)
            .ok()
            .zip(u16::try_from(generation).ok());
        // Object 0 holds no value, so a reference to it is the null object
        // of ISO 32000-1, 7.3.10.
        parts
            .map(|(number, generation)| {
                ObjId::new(number, generation).map_or(CosValue::Null, CosValue::Ref)
            })
            .ok_or_else(|| {
                CosError::malformed(format!(
                    "the reference {number} {generation} R is not valid"
                ))
                .at(at)
            })
    }
}

pub(crate) struct RawObject {
    pub(crate) id: ObjId,
    pub(crate) body: RawBody,
}

pub(crate) enum RawBody {
    Value(CosValue),
    Stream { dict: Dict, data_start: u64 },
}

pub(crate) fn read_indirect(
    source: &dyn ByteSource,
    offset: u64,
    limits: &CosLimits,
) -> Result<RawObject, CosError> {
    let mut parser = Parser::new(source, offset, limits);
    let id = parser.object_header()?;
    let value = parser.value()?;
    let stream = matches!(value, CosValue::Dict(_))
        && matches!(parser.next_token(), Ok(Some((_, token))) if token.is_keyword(b"stream"));
    let body = match value {
        CosValue::Dict(dict) if stream => RawBody::Stream {
            dict,
            data_start: parser.lexer()?.stream_data_start()?,
        },
        value => RawBody::Value(value),
    };
    Ok(RawObject { id, body })
}

pub(crate) fn stream_end(
    source: &dyn ByteSource,
    start: u64,
    length: u64,
    limits: &CosLimits,
) -> Result<u64, CosError> {
    let end = start
        .checked_add(length)
        .filter(|&end| end <= source.len())
        .ok_or_else(|| {
            CosError::malformed("the stream /Length goes past the end of the file").at(start)
        })?;
    let mut lexer = Lexer::new(source, end, limits.max_token_bytes);
    match lexer.next_token() {
        Ok(Some((_, token))) if token.is_keyword(b"endstream") => Ok(lexer.offset()),
        Ok(_) => Err(CosError::malformed(
            "the stream data does not end at endstream, so its /Length is wrong",
        )
        .at(end)),
        Err(error) => Err(error),
    }
}

pub(crate) fn read_range(
    source: &dyn ByteSource,
    offset: u64,
    length: u64,
    limit: u64,
) -> Result<Vec<u8>, CosError> {
    let size = usize::try_from(length)
        .ok()
        .filter(|_| length <= limit)
        .ok_or_else(|| {
            CosError::limit(format!(
                "a stream is larger than max_stream_bytes, {limit} bytes"
            ))
            .at(offset)
        })?;
    let mut bytes = Vec::new();
    bytes
        .try_reserve_exact(size)
        .map_err(|_| CosError::limit("the memory for a stream is not available").at(offset))?;
    bytes.resize(size, 0);
    source
        .read_exact_at(offset, &mut bytes)
        .map_err(|error| CosError::from(error).at(offset))?;
    Ok(bytes)
}

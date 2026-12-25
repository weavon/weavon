use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;

use weavon_core::Context;

use super::super::budget::Steps;
use super::super::parser::{Dict, Object, Parser, Token, parse_error};
use super::Document;
use super::entries::Entries;
use crate::PdfResult as Result;

/// macOS keeps the freed memory of a larger object in the process.
const MAX_KEPT_TOKENS: usize = 1 << 17;

/// The entries of a stream that PDF/A-2 has rules for.
fn is_kept(key: &str) -> bool {
    matches!(
        key,
        "DecodeParms" | "F" | "FDecodeParms" | "FFilter" | "Filter" | "Length" | "Metadata"
    )
}

pub(super) struct ObjectParts {
    first_beyond_size: u32,
    pub(super) is_large: bool,
    bytes_read_again: usize,
    kept_tokens: usize,
    kept_bytes: usize,
    kept: Vec<Object>,
    seen: HashSet<(u32, bool)>,
}

impl ObjectParts {
    fn new(first_beyond_size: u32, is_large: bool) -> Self {
        ObjectParts {
            first_beyond_size,
            is_large,
            bytes_read_again: 0,
            kept_tokens: 0,
            kept_bytes: 0,
            kept: Vec::new(),
            seen: HashSet::new(),
        }
    }

    pub(super) fn read(
        &mut self,
        parser: &mut Parser<'_>,
        entries: &Entries,
        context: &Context,
    ) -> Result<Object> {
        *self = ObjectParts::new(self.first_beyond_size, false);
        let start = parser.lexer.pos;
        parser.lexer.max_tokens = parser.lexer.tokens + MAX_KEPT_TOKENS;
        let object = parser.object();
        if !parser.lexer.at_token_limit() {
            return object;
        }
        *self = ObjectParts::new(self.first_beyond_size, true);
        self.bytes_read_again = parser.lexer.pos - start;
        parser.lexer.pos = start;
        parser.lexer.max_tokens = usize::MAX;
        let mut scan = Scan {
            parts: self,
            entries,
            steps: Steps::new(usize::MAX, Some(context)),
        };
        match parser.lexer.next()? {
            Some(Token::DictOpen) => scan.dictionary(parser),
            Some(token) => scan.value(parser, token, 0).map(|_| Object::Null),
            None => Err(parse_error(note!("unexpected end of data"))),
        }
    }
}

struct Scan<'s> {
    parts: &'s mut ObjectParts,
    entries: &'s Entries,
    steps: Steps<'s>,
}

impl Scan<'_> {
    fn dictionary(&mut self, parser: &mut Parser<'_>) -> Result<Object> {
        let mut kept = Dict::new();
        while let Some((key, token)) = parser.entry()? {
            if !is_kept(&key) {
                self.value(parser, token, 1)?;
                continue;
            }
            let (tokens, start) = (parser.lexer.tokens, parser.lexer.pos);
            parser.lexer.max_tokens = tokens + (MAX_KEPT_TOKENS - self.parts.kept_tokens);
            kept.insert(key, parser.object_from(token, 1)?);
            self.parts.kept_tokens += parser.lexer.tokens - tokens;
            self.parts.kept_bytes += parser.lexer.pos - start;
            parser.lexer.max_tokens = usize::MAX;
        }
        Ok(Object::Dict(Rc::new(kept)))
    }

    fn value<'d>(
        &mut self,
        parser: &mut Parser<'d>,
        token: Token<'d>,
        depth: usize,
    ) -> Result<Option<Object>> {
        self.steps.step()?;
        match token {
            Token::ArrayOpen => {
                parser.check_depth(depth)?;
                while let Some(token) = parser.item()? {
                    self.value(parser, token, depth + 1)?;
                }
            }
            Token::DictOpen => {
                parser.check_depth(depth)?;
                let mut metadata = None;
                while let Some((key, token)) = parser.entry()? {
                    let value = self.value(parser, token, depth + 1)?;
                    if key == "Metadata" {
                        metadata = value;
                    }
                }
                if let Some(metadata) = metadata {
                    self.keep(metadata, true);
                }
            }
            token => {
                let value = parser.object_from(token, depth)?;
                if value.ref_id().is_some() {
                    self.keep(value.clone(), false);
                    return Ok(Some(value));
                }
            }
        }
        Ok(None)
    }

    fn keep(&mut self, reference: Object, is_metadata: bool) {
        let Some(id) = reference.ref_id() else {
            return;
        };
        let is_needed = is_metadata || id >= self.parts.first_beyond_size;
        if !is_needed
            || self.entries.get(id).is_none()
            || !self.parts.seen.insert((id, is_metadata))
        {
            return;
        }
        self.parts.kept.push(if is_metadata {
            let mut dict = Dict::new();
            dict.insert("Metadata".to_owned(), reference);
            Object::Dict(Rc::new(dict))
        } else {
            reference
        });
    }
}

impl Document<'_> {
    pub(super) fn read_object(
        &self,
        parser: &mut Parser<'_>,
        parts: Option<&mut ObjectParts>,
    ) -> Result<Object> {
        match parts {
            Some(parts) => parts.read(parser, &self.entries, self.context),
            None => parser.object(),
        }
    }

    pub(super) fn charge_read(
        &mut self,
        range: Range<usize>,
        tokens: usize,
        at_limit: bool,
        parts: Option<&ObjectParts>,
    ) -> Result<()> {
        self.charge_lexed(range.start, range.end)?;
        let Some(parts) = parts.filter(|parts| parts.is_large) else {
            return self.charge_tokens(tokens, range.len(), at_limit);
        };
        self.charge_lexed(0, parts.bytes_read_again)?;
        self.charge_tokens(parts.kept_tokens, parts.kept_bytes, at_limit)
    }

    pub(crate) fn object_parts(&mut self, id: u32, first_beyond_size: u32) -> Result<Vec<Object>> {
        if let Some(cached) = self.cache.get(&id) {
            return cached.clone().map(|object| vec![object]);
        }
        let mut parts = ObjectParts::new(first_beyond_size, false);
        let object = self.load(id, Some(&mut parts))?;
        parts.kept.push(object);
        Ok(parts.kept)
    }
}

use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;
use weavon_archive::gather::one;

use weavon_core::Context;
use weavon_cos::{
    ObjRef, Token,
    read::{Counted, ReadFault},
};

use super::super::budget::Steps;
use super::super::parser::{Dict, Object, read_error};
use super::Document;
use super::entries::Entries;
use crate::PdfResult as Result;

/// macOS keeps the freed memory of a larger object in the process.
const MAX_KEPT_TOKENS: usize = 1 << 17;

/// The entries of a stream that PDF/A-2 has rules for.
fn is_kept(key: &str) -> bool {
    weavon_ast::is_name!(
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
        parser: &mut Counted<'_>,
        entries: &Entries,
        context: &Context,
    ) -> Result<Object> {
        *self = ObjectParts::new(self.first_beyond_size, false);
        let start = parser.pos();
        parser.set_token_limit(parser.tokens() + MAX_KEPT_TOKENS);
        let object = parser.object_as::<Object>().map_err(read_error);
        if !parser.at_token_limit() {
            return object;
        }
        *self = ObjectParts::new(self.first_beyond_size, true);
        self.bytes_read_again = parser.pos() - start;
        parser.lexer().pos = start;
        parser.set_token_limit(usize::MAX);
        let mut scan = Scan {
            parts: self,
            entries,
            steps: Steps::new(usize::MAX, Some(context)),
        };
        match parser.next_token().map_err(read_error)? {
            Some(Token::DictOpen) => scan.dictionary(parser),
            Some(token) => scan.value(parser, token, 0).map(|_| Object::Null),
            None => Err(read_error(ReadFault::End)),
        }
    }
}

struct Scan<'s> {
    parts: &'s mut ObjectParts,
    entries: &'s Entries,
    steps: Steps<'s>,
}

impl Scan<'_> {
    fn dictionary(&mut self, parser: &mut Counted<'_>) -> Result<Object> {
        let mut kept = Dict::new();
        while let Some((key, token)) = parser.entry().map_err(read_error)? {
            let key = key.into_string_lossy();
            if !is_kept(&key) {
                self.value(parser, token, 1)?;
                continue;
            }
            let (tokens, start) = (parser.tokens(), parser.pos());
            parser.set_token_limit(tokens + (MAX_KEPT_TOKENS - self.parts.kept_tokens));
            kept.insert(key, parser.value_as(token, 1).map_err(read_error)?);
            self.parts.kept_tokens += parser.tokens() - tokens;
            self.parts.kept_bytes += parser.pos() - start;
            parser.set_token_limit(usize::MAX);
        }
        Ok(Object::Dict(Rc::new(kept)))
    }

    fn value<'d>(
        &mut self,
        parser: &mut Counted<'d>,
        token: Token<'d>,
        depth: usize,
    ) -> Result<Option<ObjRef>> {
        self.steps.step()?;
        match token {
            Token::ArrayOpen => {
                parser.check_depth(depth).map_err(read_error)?;
                while let Some(token) = parser.item().map_err(read_error)? {
                    self.value(parser, token, depth + 1)?;
                }
            }
            Token::DictOpen => {
                parser.check_depth(depth).map_err(read_error)?;
                let mut metadata = None;
                while let Some((key, token)) = parser.entry().map_err(read_error)? {
                    let value = self.value(parser, token, depth + 1)?;
                    if key.as_bytes() == b"Metadata" {
                        metadata = value;
                    }
                }
                if let Some(metadata) = metadata {
                    self.keep(metadata, true);
                }
            }
            token => {
                let value = parser
                    .value_as::<Object>(token, depth)
                    .map_err(read_error)?;
                if let Object::Ref(id, generation) = value {
                    let reference = ObjRef::new(id, generation);
                    self.keep(reference, false);
                    return Ok(Some(reference));
                }
            }
        }
        Ok(None)
    }

    fn keep(&mut self, reference: ObjRef, is_metadata: bool) {
        let id = reference.num;
        let is_needed = is_metadata || id >= self.parts.first_beyond_size;
        if !is_needed
            || self.entries.get(id).is_none()
            || !self.parts.seen.insert((id, is_metadata))
        {
            return;
        }
        let reference = Object::Ref(id, reference.generation);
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
        parser: &mut Counted<'_>,
        parts: Option<&mut ObjectParts>,
    ) -> Result<Object> {
        match parts {
            Some(parts) => parts.read(parser, &self.entries, self.context),
            None => parser.object_as::<Object>().map_err(read_error),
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
            return cached.clone().map(one);
        }
        let mut parts = ObjectParts::new(first_beyond_size, false);
        let object = self.load(id, Some(&mut parts))?;
        parts.kept.push(object);
        Ok(parts.kept)
    }
}

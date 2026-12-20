use super::{
    Document, MAX_CACHED_TOKENS, MAX_DECODED, MAX_OBJECTS, MAX_STREAM, Parser, parse_error,
};
use crate::{BoxError, PdfResult as Result};

const MAX_OBJECT_TOKENS: usize = 1 << 20;
/// The largest number of entries that [`Document::visit`] counts.
const MAX_VISITS: usize = 1 << 20;
/// The object parser can lex each byte of the file and of the decoded
/// streams this number of times. A valid file parses each object one
/// time. Hostile input with objects that do not end cannot make the work
/// quadratic.
const LEX_FACTOR: usize = 4;
/// The bytes that the object parser can lex in addition.
const LEX_BASE: usize = 1 << 20;
/// The tokens that each object costs in addition.
const OBJECT_TOKENS: usize = 4;
/// The bytes of an object that cost one more token.
const TOKEN_BYTES: usize = 16;

impl Document<'_> {
    #[cold]
    #[inline(never)]
    pub(super) fn limit(&mut self, message: String) -> BoxError {
        self.limited = true;
        parse_error(message)
    }

    #[cold]
    #[inline(never)]
    pub(super) fn decode_limit(&mut self) -> BoxError {
        self.limit(weavon_ast::join_text!(
            "a stream decodes to more than ",
            MAX_STREAM,
            " bytes, or all streams to more than ",
            MAX_DECODED,
            " bytes"
        ))
    }

    #[cold]
    #[inline(never)]
    pub(super) fn object_limit(&mut self) -> BoxError {
        self.limit(weavon_ast::join_text!(
            "the file has more than ",
            MAX_OBJECTS,
            " indirect objects"
        ))
    }

    fn lex_limit(&self) -> usize {
        LEX_FACTOR
            .saturating_mul(self.source_bytes())
            .saturating_add(LEX_BASE)
    }

    /// Returns an error when the object parser has used its work.
    pub(super) fn check_lexed(&mut self) -> Result<()> {
        if self.lexed > self.lex_limit() {
            return Err(self.limit(weavon_ast::join_text!(
                "the objects need more parse work than ",
                LEX_FACTOR,
                " times the file size"
            )));
        }
        Ok(())
    }

    /// Adds the bytes from `from` to `to` to the parse work.
    pub(super) fn charge_lexed(&mut self, from: usize, to: usize) -> Result<()> {
        self.lexed = self.lexed.saturating_add(to.saturating_sub(from));
        self.check_lexed()
    }

    pub(super) fn object_parser<'d>(&self, data: &'d [u8], pos: usize) -> Parser<'d> {
        let mut parser = Parser::new(data, pos, self.max_depth);
        parser.lexer.max_tokens = MAX_OBJECT_TOKENS.min(self.tokens_left);
        parser
    }

    /// Counts `count` entries of dictionaries and arrays that a walk visits.
    /// Returns `false` when the part of the work has too many.
    #[inline(never)]
    pub(crate) fn visit(&mut self, count: usize) -> bool {
        self.visits = self.visits.saturating_add(count);
        self.limited |= self.visits > MAX_VISITS;
        self.visits <= MAX_VISITS
    }

    /// Starts a part of the work with new limits. The caller must keep no
    /// object of the part before it.
    #[inline(never)]
    pub(crate) fn start_part(&mut self) {
        self.visits = 0;
        if self.cached_tokens > MAX_CACHED_TOKENS / 2 {
            self.cache.clear();
            self.cached_tokens = 0;
        }
        self.tokens_left = self.part_tokens.saturating_sub(self.cached_tokens);
    }

    #[inline(never)]
    pub(super) fn charge_tokens(
        &mut self,
        tokens: usize,
        bytes: usize,
        at_limit: bool,
    ) -> Result<()> {
        let tokens = OBJECT_TOKENS + tokens + bytes / TOKEN_BYTES;
        self.cached_tokens = self.cached_tokens.saturating_add(tokens);
        self.tokens_left = self.tokens_left.saturating_sub(tokens);
        if at_limit {
            return Err(self.limit("the objects have too many tokens".to_owned()));
        }
        Ok(())
    }
}

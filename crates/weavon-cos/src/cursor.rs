use crate::gather::Put as _;
use std::io;

use weavon_core::byte_source::ByteSource;

use crate::error::{Fault, Result};
use crate::limits::{CosLimits, Limit};
use crate::revision::{Anomaly, AnomalyKind};
use crate::syntax::{Lexer, Token, is_whitespace};

const WINDOW: usize = 4096;
const SEARCH_CHUNK: usize = 64 * 1024;
const KEYWORDS: [&[u8]; 14] = [
    b"true",
    b"false",
    b"null",
    b"R",
    b"obj",
    b"stream",
    b"endstream",
    b"endobj",
    b"xref",
    b"trailer",
    b"startxref",
    b"n",
    b"f",
    b">",
];

pub(crate) struct Cursor<'a> {
    src: &'a dyn ByteSource,
    limits: &'a CosLimits,
    len: u64,
    pos: u64,
    start: u64,
    window: Vec<u8>,
    token_start: u64,
    notes: Option<Vec<Anomaly>>,
}

pub(crate) struct Mark {
    pos: u64,
    notes: usize,
}

impl<'a> Cursor<'a> {
    #[inline(never)]
    pub(crate) fn new(src: &'a dyn ByteSource, pos: u64, limits: &'a CosLimits) -> Self {
        Cursor {
            src,
            limits,
            len: src.len(),
            pos,
            start: 0,
            window: Vec::new(),
            token_start: pos,
            notes: None,
        }
    }

    pub(crate) fn recording(
        src: &'a dyn ByteSource,
        pos: u64,
        limits: &'a CosLimits,
        notes: Vec<Anomaly>,
    ) -> Self {
        Cursor {
            notes: Some(notes),
            ..Cursor::new(src, pos, limits)
        }
    }

    pub(crate) fn is_recording(&self) -> bool {
        self.notes.is_some()
    }

    pub(crate) fn into_notes(self) -> Vec<Anomaly> {
        self.notes.unwrap_or_default()
    }

    pub(crate) fn note(&mut self, kind: AnomalyKind, start: u64) -> Result<()> {
        let span = start..self.pos;
        let Some(notes) = &mut self.notes else {
            return Ok(());
        };
        if notes.len() == self.limits.max_entries {
            return Err(Fault::limit(Limit::Entries));
        }
        notes.put(Anomaly { span, kind });
        Ok(())
    }

    pub(crate) fn limits(&self) -> &'a CosLimits {
        self.limits
    }

    pub(crate) fn pos(&self) -> u64 {
        self.pos
    }

    pub(crate) fn seek(&mut self, pos: u64) {
        self.pos = pos;
    }

    pub(crate) fn mark(&self) -> Mark {
        Mark {
            pos: self.pos,
            notes: self.notes.as_ref().map_or(0, Vec::len),
        }
    }

    /// Goes back to `mark` and drops the anomalies after it.
    pub(crate) fn reset(&mut self, mark: Mark) {
        self.pos = mark.pos;
        if let Some(notes) = &mut self.notes {
            notes.truncate(mark.notes);
        }
    }

    pub(crate) fn peek(&mut self) -> Result<Option<u8>> {
        if let Some(byte) = self.buffered() {
            return Ok(Some(byte));
        }
        if self.pos >= self.len {
            return Ok(None);
        }
        self.fill(WINDOW)?;
        Ok(self.buffered())
    }

    fn fill(&mut self, len: usize) -> Result<()> {
        self.limits.check()?;
        let want = usize::try_from(self.len - self.pos).map_or(len, |rest| rest.min(len));
        self.window.resize(want, 0);
        self.src.read_exact_at(self.pos, &mut self.window)?;
        self.start = self.pos;
        Ok(())
    }

    pub(crate) fn skip_space(&mut self) -> Result<()> {
        while let Some(byte) = self.peek()? {
            if byte == b'%' {
                let start = self.pos;
                while self
                    .peek()?
                    .is_some_and(|byte| !matches!(byte, b'\r' | b'\n'))
                {
                    self.advance();
                }
                self.note(AnomalyKind::Comment, start)?;
            } else if is_whitespace(byte) {
                self.advance();
            } else {
                break;
            }
        }
        Ok(())
    }

    pub(crate) fn skip_white(&mut self) -> Result<()> {
        while self.peek()?.is_some_and(is_whitespace) {
            self.advance();
        }
        Ok(())
    }

    pub(crate) fn eat(&mut self, text: &[u8]) -> Result<bool> {
        for &byte in text {
            if self.peek()? != Some(byte) {
                return Ok(false);
            }
            self.advance();
        }
        Ok(true)
    }

    pub(crate) fn token_start(&self) -> u64 {
        self.token_start
    }

    pub(crate) fn next_token(&mut self) -> Result<Option<Token<'static>>> {
        self.next_value_token::<false>()
    }

    pub(crate) fn token_bytes(&self) -> &[u8] {
        let from = (self.token_start - self.start) as usize;
        let to = (self.pos - self.start) as usize;
        &self.window[from..to]
    }

    pub(crate) fn next_value_token<const RAW: bool>(&mut self) -> Result<Option<Token<'static>>> {
        self.skip_space()?;
        self.token_start = self.pos;
        self.lex(|lexer| {
            Ok(lexer.value_token::<RAW>()?.map(|token| match token {
                Token::Int(value) => Token::Int(value),
                Token::Real(value) => Token::Real(value),
                Token::Name(name) => Token::Name(name),
                Token::String(string) => Token::String(string),
                Token::ArrayOpen => Token::ArrayOpen,
                Token::ArrayClose => Token::ArrayClose,
                Token::DictOpen => Token::DictOpen,
                Token::DictClose => Token::DictClose,
                Token::Keyword(word) => {
                    let known = KEYWORDS.iter().find(|&&known| known == word);
                    Token::Keyword(known.copied().unwrap_or_default())
                }
            }))
        })
    }

    pub(crate) fn operator(&mut self) -> Result<Vec<u8>> {
        self.lex(|lexer| lexer.operator().map(<[u8]>::to_vec))
    }

    fn lex<T>(&mut self, read: impl Fn(&mut Lexer<'_>) -> Result<T>) -> Result<T> {
        let limits = self.limits;
        let max_window = limits.max_string_len.saturating_mul(4).max(WINDOW);
        self.peek()?;
        loop {
            let from = usize::try_from(self.pos.saturating_sub(self.start)).unwrap_or(usize::MAX);
            let data = self.window.get(from..).unwrap_or_default();
            let mut lexer = Lexer::new(data, 0, limits.policy)
                .with_max_lens(limits.max_name_len, limits.max_string_len);
            let result = read(&mut lexer);
            let (used, len) = (lexer.pos, data.len());
            if used < len || self.pos + len as u64 >= self.len {
                let at = self.pos;
                self.pos += used as u64;
                return result.map_err(|error| error.after(at));
            }
            if len >= max_window {
                return Err(Fault::limit(Limit::StringLen));
            }
            self.fill(if from == 0 {
                (len * 4).min(max_window)
            } else {
                WINDOW
            })?;
        }
    }

    pub(crate) fn advance(&mut self) {
        self.pos = self.pos.saturating_add(1);
    }

    fn buffered(&self) -> Option<u8> {
        self.window_byte(self.pos)
    }

    pub(crate) fn last_token_byte(&self) -> Option<u8> {
        self.window_byte(self.pos.checked_sub(1)?)
    }

    fn window_byte(&self, at: u64) -> Option<u8> {
        let index = usize::try_from(at.checked_sub(self.start)?).ok()?;
        self.window.get(index).copied()
    }
}

pub(crate) fn read_range(src: &dyn ByteSource, offset: u64, len: usize) -> Result<Vec<u8>> {
    let rest = src.len().saturating_sub(offset);
    let want = usize::try_from(rest).map_or(len, |rest| rest.min(len));
    let mut buf = vec![0; want];
    src.read_exact_at(offset, &mut buf)?;
    Ok(buf)
}

pub(crate) fn find_forward(
    src: &dyn ByteSource,
    from: u64,
    needle: &[u8],
    limits: &CosLimits,
    mut accept: impl FnMut(u64) -> Result<bool>,
) -> Result<Option<u64>> {
    let mut base = from;
    loop {
        limits.check()?;
        let chunk = read_range(src, base, SEARCH_CHUNK)?;
        for (at, window) in chunk.windows(needle.len()).enumerate() {
            let at = base + at as u64;
            if window == needle && accept(at)? {
                return Ok(Some(at));
            }
        }
        if chunk.len() < SEARCH_CHUNK {
            return Ok(None);
        }
        base += (chunk.len() - needle.len() + 1) as u64;
    }
}

pub(crate) struct RangeReader<'a> {
    src: &'a dyn ByteSource,
    pos: u64,
    end: u64,
}

impl<'a> RangeReader<'a> {
    pub(crate) fn new(src: &'a dyn ByteSource, offset: u64, len: u64) -> Self {
        RangeReader {
            src,
            pos: offset,
            end: offset.saturating_add(len),
        }
    }
}

impl io::Read for RangeReader<'_> {
    #[inline(never)]
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let rest = self.end.saturating_sub(self.pos);
        let want = usize::try_from(rest).map_or(buf.len(), |rest| rest.min(buf.len()));
        if want == 0 {
            return Ok(0);
        }
        let count = self.src.read_at(self.pos, &mut buf[..want])?;
        if count == 0 {
            return Err(io::Error::new(
                io::ErrorKind::UnexpectedEof,
                cold!("the source ends inside a stream"),
            ));
        }
        self.pos += count as u64;
        Ok(count)
    }
}

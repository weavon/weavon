use weavon_plugin_sdk::Failure;

use crate::MAX_TOKENS;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Kind {
    Word,
    QuotedName,
    QuotedText,
    Mark(u8),
}

pub(crate) struct Quoted {
    pub(crate) kind: Kind,
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) len: usize,
}

pub(crate) struct Syntax {
    pub(crate) line_comments: &'static [&'static str],
    pub(crate) block_comments: bool,
    pub(crate) is_word: fn(u8) -> bool,
    pub(crate) quoted: fn(text: &str, follows_word: bool) -> Result<Option<Quoted>, Failure>,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct Token<'t> {
    pub(crate) kind: Kind,
    pub(crate) text: &'t str,
    pub(crate) at: usize,
    pub(crate) end: usize,
    comments: usize,
}

impl Token<'_> {
    pub(crate) fn is_word(&self, word: &str) -> bool {
        self.kind == Kind::Word && self.text.eq_ignore_ascii_case(word)
    }

    pub(crate) fn is_mark(&self, mark: u8) -> bool {
        self.kind == Kind::Mark(mark)
    }
}

struct Comment<'t> {
    text: &'t str,
    is_block: bool,
    at: usize,
    end: usize,
}

pub(crate) struct Tokens<'t> {
    pub(crate) source: &'t str,
    pub(crate) list: Vec<Token<'t>>,
    comments: Vec<Comment<'t>>,
}

pub(crate) fn closing_quote(
    text: &str,
    start: usize,
    quote: u8,
    backslash: bool,
    doubled: bool,
) -> Result<usize, Failure> {
    let bytes = text.as_bytes();
    let mut at = start;
    while let Some(&byte) = bytes.get(at) {
        if byte == b'\\' && backslash {
            at += 2;
        } else if byte != quote {
            at += 1;
        } else if doubled && bytes.get(at + 1) == Some(&quote) {
            at += 2;
        } else {
            return Ok(at);
        }
    }
    Err(Failure::Malformed)
}

impl<'t> Tokens<'t> {
    pub(crate) fn read(source: &'t str, syntax: &Syntax) -> Result<Self, Failure> {
        let bytes = source.as_bytes();
        let mut tokens = Tokens {
            source,
            list: Vec::new(),
            comments: Vec::new(),
        };
        let mut at = 0;
        while let Some(&byte) = bytes.get(at) {
            if byte.is_ascii_whitespace() {
                at += 1;
                continue;
            }
            if tokens.list.len() + tokens.comments.len() == MAX_TOKENS {
                return Err(Failure::Limit);
            }
            let is_word = |byte: u8| (syntax.is_word)(byte) || byte >= 0x80;
            if is_word(byte) {
                let rest = bytes.get(at..).unwrap_or_default();
                // A name of SQL can have a dollar sign after the first letter.
                let end = rest.iter().position(|&b| !is_word(b) && b != b'$');
                let len = end.unwrap_or(rest.len());
                tokens.push(Kind::Word, at..at + len, at..at + len);
                at += len;
                continue;
            }
            if !byte.is_ascii_punctuation() {
                return Err(Failure::Malformed);
            }
            let rest = source.get(at..).unwrap_or_default();
            if let Some(end) = tokens.comment(rest, at, syntax)? {
                at = end;
                continue;
            }
            let last = tokens.list.last();
            let follows_word =
                last.is_some_and(|last| last.end == at && !matches!(last.kind, Kind::Mark(_)));
            if let Some(quoted) = (syntax.quoted)(rest, follows_word)? {
                let text = at + quoted.start..at + quoted.end;
                tokens.push(quoted.kind, text, at..at + quoted.len);
                at += quoted.len;
            } else {
                tokens.push(Kind::Mark(byte), at..at + 1, at..at + 1);
                at += 1;
            }
        }
        Ok(tokens)
    }

    fn push(&mut self, kind: Kind, text: std::ops::Range<usize>, place: std::ops::Range<usize>) {
        self.list.push(Token {
            kind,
            text: self.source.get(text).unwrap_or_default(),
            at: place.start,
            end: place.end,
            comments: self.comments.len(),
        });
    }

    fn comment(
        &mut self,
        rest: &'t str,
        at: usize,
        syntax: &Syntax,
    ) -> Result<Option<usize>, Failure> {
        let (is_block, text, len) = if syntax.block_comments
            && let Some(body) = rest.strip_prefix("/*")
        {
            let end = body.find("*/").ok_or(Failure::Malformed)?;
            (true, body.get(..end).unwrap_or_default(), end + 4)
        } else if let Some(body) = syntax
            .line_comments
            .iter()
            .find_map(|start| rest.strip_prefix(start))
        {
            let end = body.find('\n').unwrap_or(body.len());
            let text = body.get(..end).unwrap_or_default();
            (false, text, rest.len() - body.len() + end)
        } else {
            return Ok(None);
        };
        self.comments.push(Comment {
            text,
            is_block,
            at,
            end: at + len,
        });
        Ok(Some(at + len))
    }

    fn line_breaks(&self, start: usize, end: usize) -> usize {
        let gap = self.source.as_bytes().get(start..end).unwrap_or_default();
        gap.iter().filter(|&&byte| byte == b'\n').count()
    }

    fn leading_comment(&self, index: usize) -> String {
        let Some(token) = self.list.get(index) else {
            return String::new();
        };
        let before = index.checked_sub(1).and_then(|index| self.list.get(index));
        let first = before.map_or(0, |before| before.comments);
        let comments = self.comments.get(first..token.comments).unwrap_or_default();
        let mut start = comments.len();
        let mut next = token.at;
        for (at, comment) in comments.iter().enumerate().rev() {
            let is_trailing = at == 0
                && before.is_some_and(|before| self.line_breaks(before.end, comment.at) == 0);
            if self.line_breaks(comment.end, next) > 1 || is_trailing {
                break;
            }
            next = comment.at;
            start = at;
        }
        comment_text(comments.get(start..).unwrap_or_default())
    }

    fn trailing_comment(&self, index: usize) -> String {
        let Some(token) = self.list.get(index) else {
            return String::new();
        };
        let end = match self.list.get(index + 1) {
            Some(next) => next.comments,
            None => self.comments.len(),
        };
        let comments = self.comments.get(token.comments..end).unwrap_or_default();
        match comments {
            [first, ..] if self.line_breaks(token.end, first.at) == 0 => {
                comment_text(std::slice::from_ref(first))
            }
            _ => String::new(),
        }
    }
}

const RULE_MARKS: [char; 6] = ['-', '=', '*', '#', '/', '_'];

fn comment_text(comments: &[Comment<'_>]) -> String {
    let mut text = String::new();
    for comment in comments {
        for line in comment.text.lines() {
            let line = if comment.is_block {
                let line = line.trim_start();
                line.trim_start_matches('*')
            } else {
                line.trim_start_matches(['/', '!', '-', '<', '#'])
            };
            let line = line.strip_prefix(' ').unwrap_or(line).trim_end();
            let marks = line.trim_matches(RULE_MARKS);
            if marks.is_empty() && !line.is_empty() {
                continue;
            }
            text.push_str(line);
            text.push('\n');
        }
    }
    text.truncate(text.trim_end().len());
    let blank = text.len() - text.trim_start_matches('\n').len();
    text.split_off(blank)
}

#[derive(Clone, Copy)]
pub(crate) struct Cursor<'s, 't> {
    pub(crate) tokens: &'s Tokens<'t>,
    pub(crate) at: usize,
    pub(crate) end: usize,
}

impl<'s, 't> Cursor<'s, 't> {
    pub(crate) fn new(tokens: &'s Tokens<'t>) -> Self {
        Cursor {
            tokens,
            at: 0,
            end: tokens.list.len(),
        }
    }

    pub(crate) fn peek_at(&self, ahead: usize) -> Option<Token<'t>> {
        let at = self.at + ahead;
        (at < self.end).then(|| self.tokens.list.get(at).copied())?
    }

    pub(crate) fn peek(&self) -> Option<Token<'t>> {
        self.peek_at(0)
    }

    pub(crate) fn next(&mut self) -> Result<Token<'t>, Failure> {
        let token = self.peek().ok_or(Failure::Malformed)?;
        self.at += 1;
        Ok(token)
    }

    pub(crate) fn is_at_word(&self, word: &str) -> bool {
        self.peek().is_some_and(|token| token.is_word(word))
    }

    pub(crate) fn is_at_mark(&self, mark: u8) -> bool {
        self.peek().is_some_and(|token| token.is_mark(mark))
    }

    pub(crate) fn eat_word(&mut self, word: &str) -> bool {
        let is_word = self.is_at_word(word);
        self.at += usize::from(is_word);
        is_word
    }

    pub(crate) fn eat_words(&mut self, words: &[&str]) -> bool {
        let is_match = words
            .iter()
            .enumerate()
            .all(|(ahead, word)| self.peek_at(ahead).is_some_and(|token| token.is_word(word)));
        if is_match {
            self.at += words.len();
        }
        is_match
    }

    pub(crate) fn eat_mark(&mut self, mark: u8) -> bool {
        let is_mark = self.is_at_mark(mark);
        self.at += usize::from(is_mark);
        is_mark
    }

    pub(crate) fn expect_mark(&mut self, mark: u8) -> Result<(), Failure> {
        if self.eat_mark(mark) {
            Ok(())
        } else {
            Err(Failure::Malformed)
        }
    }

    pub(crate) fn word(&mut self) -> Result<&'t str, Failure> {
        let token = self.next()?;
        if token.kind == Kind::Word {
            Ok(token.text)
        } else {
            Err(Failure::Malformed)
        }
    }

    pub(crate) fn skip_group(&mut self) -> Result<(), Failure> {
        let mut depth = 0usize;
        loop {
            match self.next()?.kind {
                Kind::Mark(b'(' | b'[' | b'{') => depth += 1,
                Kind::Mark(b')' | b']' | b'}') => {
                    depth = depth.checked_sub(1).ok_or(Failure::Malformed)?;
                }
                _ => {}
            }
            if depth == 0 {
                return Ok(());
            }
        }
    }

    pub(crate) fn skip_until(&mut self, stop: impl Fn(Token<'t>) -> bool) -> Result<(), Failure> {
        while self.peek().is_some_and(|token| !stop(token)) {
            self.skip_group()?;
        }
        Ok(())
    }

    pub(crate) fn text_from(&self, start: usize) -> String {
        let source = self.source_from(start);
        let mut text = String::with_capacity(source.len());
        for word in source.split_whitespace() {
            if !text.is_empty() {
                text.push(' ');
            }
            text.push_str(word);
        }
        text
    }

    pub(crate) fn source_from(&self, start: usize) -> &'t str {
        let tokens = self.tokens.list.get(start..self.at).unwrap_or_default();
        match (tokens.first(), tokens.last()) {
            (Some(first), Some(last)) => self
                .tokens
                .source
                .get(first.at..last.end)
                .unwrap_or_default(),
            _ => "",
        }
    }

    pub(crate) fn leading_comment(&self) -> String {
        self.tokens.leading_comment(self.at)
    }

    pub(crate) fn trailing_comment(&self) -> String {
        match self.at.checked_sub(1) {
            Some(last) => self.tokens.trailing_comment(last),
            None => String::new(),
        }
    }
}

pub(crate) fn join_comments(leading: String, trailing: String) -> String {
    match (leading.is_empty(), trailing.is_empty()) {
        (_, true) => leading,
        (true, false) => trailing,
        (false, false) => leading + "\n" + &trailing,
    }
}

//! Splits the text of a formula, as XLSX stores it, into tokens.

use crate::functions::plain_name;
use crate::position::{Axis, CellPos, Reference};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Kind {
    Number { zero: bool },
    Text(String),
    Bool(bool),
    Error,
    RefError,
    Area(CellPos, CellPos),
    Scope(Scope),
    Structured,
    Name,
    Function(String),
    Plus,
    Minus,
    Arithmetic,
    Concat,
    Compare,
    Percent,
    Colon,
    Comma,
    Semicolon,
    Open,
    Close,
    OpenBrace,
    CloseBrace,
    At,
    Spill,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Scope {
    Sheet(String),
    SheetSpan,
    OtherWorkbook,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Token {
    pub(crate) kind: Kind,
    pub(crate) start: usize,
    pub(crate) end: usize,
    pub(crate) after_space: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Malformed {
    pub(crate) at_byte: usize,
}

const ERRORS: [&str; 16] = [
    "#NULL!",
    "#DIV/0!",
    "#VALUE!",
    "#NAME?",
    "#NUM!",
    "#N/A",
    "#GETTING_DATA",
    "#SPILL!",
    "#CALC!",
    "#FIELD!",
    "#BLOCKED!",
    "#UNKNOWN!",
    "#CONNECT!",
    "#BUSY!",
    "#EXTERNAL!",
    "#PYTHON!",
];

pub(crate) fn tokens(source: &str) -> Result<Vec<Token>, Malformed> {
    let mut lexer = Lexer { source, at: 0 };
    let mut tokens = Vec::new();
    loop {
        let after_space = lexer.skip(char::is_whitespace);
        let start = lexer.at;
        let Some(kind) = lexer.token()? else {
            return Ok(tokens);
        };
        tokens.push(Token {
            kind,
            start,
            end: lexer.at,
            after_space,
        });
    }
}

struct Lexer<'a> {
    source: &'a str,
    at: usize,
}

impl<'a> Lexer<'a> {
    fn rest(&self) -> &'a str {
        self.source.get(self.at..).unwrap_or_default()
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn eat(&mut self, text: &str) -> bool {
        let found = self.rest().starts_with(text);
        if found {
            self.at += text.len();
        }
        found
    }

    fn skip(&mut self, matches: impl Fn(char) -> bool) -> bool {
        !self.take(matches).is_empty()
    }

    fn take(&mut self, matches: impl Fn(char) -> bool) -> &'a str {
        let rest = self.rest();
        let end = rest.find(|c| !matches(c)).unwrap_or(rest.len());
        self.at += end;
        rest.get(..end).unwrap_or_default()
    }

    fn token(&mut self) -> Result<Option<Kind>, Malformed> {
        let start = self.at;
        let Some(first) = self.peek() else {
            return Ok(None);
        };
        let kind = match first {
            '"' => self.quoted('"').map(Kind::Text)?,
            '\'' => self.quoted_scope()?,
            '[' => self.bracket()?,
            '#' => self.error(),
            '0'..='9' | '.' => self.number()?,
            c if is_word(c) => self.word(),
            _ => {
                self.at += first.len_utf8();
                match first {
                    '+' => Kind::Plus,
                    '-' => Kind::Minus,
                    '*' | '/' | '^' => Kind::Arithmetic,
                    '&' => Kind::Concat,
                    '=' => Kind::Compare,
                    '<' => {
                        let _ = self.eat("=") || self.eat(">");
                        Kind::Compare
                    }
                    '>' => {
                        self.eat("=");
                        Kind::Compare
                    }
                    '%' => Kind::Percent,
                    ':' => Kind::Colon,
                    ',' => Kind::Comma,
                    ';' => Kind::Semicolon,
                    '(' => Kind::Open,
                    ')' => Kind::Close,
                    '{' => Kind::OpenBrace,
                    '}' => Kind::CloseBrace,
                    '@' => Kind::At,
                    _ => return Err(Malformed { at_byte: start }),
                }
            }
        };
        Ok(Some(kind))
    }

    /// Two quotes in a quoted part are one quote character.
    fn quoted(&mut self, quote: char) -> Result<String, Malformed> {
        let start = self.at;
        let mut text = String::new();
        self.at += quote.len_utf8();
        loop {
            text.push_str(self.take(|c| c != quote));
            if self.peek().is_none() {
                return Err(Malformed { at_byte: start });
            }
            self.at += quote.len_utf8();
            if self.peek() != Some(quote) {
                return Ok(text);
            }
            self.at += quote.len_utf8();
            text.push(quote);
        }
    }

    fn quoted_scope(&mut self) -> Result<Kind, Malformed> {
        let start = self.at;
        let name = self.quoted('\'')?;
        let span = self.eat(":") && self.sheet_name()?;
        if !self.eat("!") {
            return Err(Malformed { at_byte: start });
        }
        Ok(Kind::Scope(if name.contains('[') {
            Scope::OtherWorkbook
        } else if span || name.contains(':') {
            Scope::SheetSpan
        } else {
            Scope::Sheet(name)
        }))
    }

    fn sheet_name(&mut self) -> Result<bool, Malformed> {
        if self.peek() == Some('\'') {
            return self.quoted('\'').map(|_| true);
        }
        Ok(self.skip(is_word))
    }

    fn bracket(&mut self) -> Result<Kind, Malformed> {
        self.brackets()?;
        let end = self.at;
        self.sheet_name()?;
        if self.eat(":") {
            self.sheet_name()?;
        }
        if self.eat("!") {
            return Ok(Kind::Scope(Scope::OtherWorkbook));
        }
        self.at = end;
        Ok(Kind::Structured)
    }

    /// In a structured reference, `'` takes the special meaning from the next
    /// character.
    fn brackets(&mut self) -> Result<(), Malformed> {
        let start = self.at;
        let mut depth = 0_usize;
        let mut chars = self.rest().char_indices();
        while let Some((offset, c)) = chars.next() {
            match c {
                '[' => depth += 1,
                ']' => depth -= 1,
                '\'' => {
                    chars.next();
                }
                _ => {}
            }
            if depth == 0 {
                self.at = start + offset + c.len_utf8();
                return Ok(());
            }
        }
        Err(Malformed { at_byte: start })
    }

    fn error(&mut self) -> Kind {
        if self.eat("#REF!") {
            Kind::RefError
        } else if ERRORS.iter().any(|error| self.eat(error)) {
            Kind::Error
        } else {
            self.at += 1;
            Kind::Spill
        }
    }

    fn number(&mut self) -> Result<Kind, Malformed> {
        let start = self.at;
        let whole = self.take(|c| c.is_ascii_digit());
        if let Some(area) = self.rest_of_area(whole) {
            return Ok(area);
        }
        if self.eat(".") {
            self.skip(|c| c.is_ascii_digit());
        }
        if self.eat("E") || self.eat("e") {
            let _ = self.eat("+") || self.eat("-");
            if !self.skip(|c| c.is_ascii_digit()) {
                return Err(Malformed { at_byte: start });
            }
        }
        let text = self.source.get(start..self.at).unwrap_or_default();
        match text.parse::<f64>() {
            Ok(value)
                if value.is_finite() && !self.peek().is_some_and(|c| is_word(c) || c == '!') =>
            {
                Ok(Kind::Number { zero: value == 0.0 })
            }
            _ => Err(Malformed { at_byte: start }),
        }
    }

    fn word(&mut self) -> Kind {
        let word = self.take(is_word);
        if self.eat("!") {
            return Kind::Scope(Scope::Sheet(word.to_owned()));
        }
        if self.peek() == Some('[') {
            let end = self.at;
            if self.brackets().is_ok() {
                return Kind::Structured;
            }
            self.at = end;
        }
        if self.rest_of_sheet_span() {
            return Kind::Scope(Scope::SheetSpan);
        }
        let axis = Axis::parse(word);
        let after_space = self.rest().trim_start();
        let is_cell = matches!(axis, Some(Axis::Cell(_)));
        if self.peek() == Some('(') || (after_space.starts_with('(') && !is_cell) {
            return Kind::Function(plain_name(word));
        }
        if let Some(area) = self.rest_of_area(word) {
            return area;
        }
        match axis {
            Some(Axis::Cell(pos)) => Kind::Area(pos, pos),
            _ if word.eq_ignore_ascii_case("TRUE") => Kind::Bool(true),
            _ if word.eq_ignore_ascii_case("FALSE") => Kind::Bool(false),
            _ => Kind::Name,
        }
    }

    fn rest_of_sheet_span(&mut self) -> bool {
        let end = self.at;
        let found =
            self.eat(":") && self.sheet_name().is_ok_and(|has_name| has_name) && self.eat("!");
        if !found {
            self.at = end;
        }
        found
    }

    fn rest_of_area(&mut self, first: &str) -> Option<Kind> {
        let end = self.at;
        let area = self
            .eat(":")
            .then(|| self.take(is_word))
            .filter(|_| self.peek() != Some('('))
            .and_then(|second| Reference::between(Axis::parse(first)?, Axis::parse(second)?));
        if area.is_none() {
            self.at = end;
        }
        area.map(|(first, last)| Kind::Area(first, last))
    }
}

fn is_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | '\\' | '?' | '$')
}

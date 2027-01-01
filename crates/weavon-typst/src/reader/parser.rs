use weavon_core::shared::{is_haskell_alpha, is_haskell_alphanum};
mod keywords;

use crate::CrateResult as Result;
use weavon_core::Error;

#[derive(Debug)]
pub(super) enum Mark<'a> {
    Text(&'a str),
    Space,
    Break(usize),
    Paragraph(usize),
    Expression(Expr<'a>),
    Styled(&'static str, Vec<Mark<'a>>),
    Heading(i64, Vec<Mark<'a>>, &'a str),
    Label(&'a str, bool),
    Reference(&'a str, Vec<Mark<'a>>),
    Raw(&'a str, &'a str, bool),
    Math(&'a str, usize),
    Link(&'a str),
    List(&'a str, usize, Vec<Mark<'a>>),
    Term(usize, Vec<Mark<'a>>, Vec<Mark<'a>>),
    Escape(char),
}

#[derive(Debug)]
pub(super) struct Expr<'a> {
    pub pos: usize,
    pub end: usize,
    pub kind: Kind<'a>,
}

#[derive(Debug)]
pub(super) enum Kind<'a> {
    Name(&'a str),
    Literal(&'a str),
    Field(Box<Expr<'a>>, Vec<&'a str>),
    Args(Vec<Arg<'a>>),
    Call(Box<Expr<'a>>, Vec<Arg<'a>>),
    Unary(&'a str, Box<Expr<'a>>),
    Binary(Box<Expr<'a>>, Vec<(&'a str, Expr<'a>)>),
    Let(Box<Expr<'a>>, Option<Box<Expr<'a>>>),
    Closure(Box<Expr<'a>>, Box<Expr<'a>>),
    If(Box<Expr<'a>>, Box<Expr<'a>>, Option<Box<Expr<'a>>>),
    For(Box<Expr<'a>>, Box<Expr<'a>>, Box<Expr<'a>>),
    While(Box<Expr<'a>>, Box<Expr<'a>>),
    Set(Box<Expr<'a>>, Option<Box<Expr<'a>>>),
    Show(Option<Box<Expr<'a>>>, Box<Expr<'a>>),
    Include(Box<Expr<'a>>),
    /// The source, the name of the module, and the path and the name of each item.
    Import(Box<Expr<'a>>, Option<&'a str>, Vec<(Vec<&'a str>, &'a str)>),
    Break,
    Continue,
    Return(Option<Box<Expr<'a>>>),
    Block(Vec<Expr<'a>>),
    Content(Vec<Mark<'a>>),
    Raw(&'a str, &'a str, bool),
    Math(&'a str),
}

#[derive(Debug)]
pub(super) struct Arg<'a> {
    pub name: Option<&'a str>,
    pub spread: bool,
    pub expr: Expr<'a>,
}

/// Gives the marks of a source and their weight. The weight of plain markup is
/// about the `Flow::weight` of its content. A comment outside an equation has no
/// weight.
pub(super) fn parse<'a>(
    source: &'a str,
    name: &str,
    depth: usize,
) -> Result<(Vec<Mark<'a>>, usize)> {
    let mut parser = Parser {
        source,
        pos: 0,
        last_item: 0,
        last_item_line: 0,
        max_depth: depth,
        weight: 0,
    };
    let marks = parser
        .markup(None, depth)
        .map_err(|error| with_source_name(weavon_core::Error::from(error), name))?;
    Ok((marks, parser.weight))
}

pub(super) fn with_source_name(error: Error, name: &str) -> Error {
    match error {
        Error::Parse(message) if !name.is_empty() => {
            crate::parse_err_fmt(format_args!("{name:?} {message}"))
        }
        error => error,
    }
}

pub(super) fn error(source: &str, pos: usize, message: &str) -> Error {
    let before = weavon_core::shared::str_to(source, pos.min(source.len()));
    let line = before.bytes().filter(|b| *b == b'\n').count() + 1;
    let column = before
        .rsplit('\n')
        .next()
        .map_or(1, |tail| tail.chars().count() + 1);
    crate::parse_err_fmt(format_args!("(line {line}, column {column}):\n{message}"))
}

struct Parser<'a> {
    source: &'a str,
    pos: usize,
    last_item: usize,
    last_item_line: usize,
    max_depth: usize,
    weight: usize,
}

impl<'a> Parser<'a> {
    fn tail(&self) -> &'a str {
        weavon_core::shared::str_from(self.source, self.pos)
    }
    fn byte(&self) -> Option<u8> {
        self.source.as_bytes().get(self.pos).copied()
    }
    fn peek(&self) -> Option<char> {
        match self.byte()? {
            byte if byte.is_ascii() => Some(char::from(byte)),
            _ => self.tail().chars().next(),
        }
    }
    fn step(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }
    fn take(&mut self, token: &str) -> bool {
        let found = (self.source.as_bytes().get(self.pos..))
            .is_some_and(|tail| tail.starts_with(token.as_bytes()));
        if found {
            self.pos += token.len();
        }
        found
    }
    #[inline(never)]
    fn scan(&mut self, predicate: fn(char) -> bool) -> &'a str {
        let tail = self.tail();
        let len = tail.find(|c| !predicate(c)).unwrap_or(tail.len());
        self.pos += len;
        weavon_core::shared::str_to(tail, len)
    }
    /// Adds `nodes` marks or expressions and `bytes` of text. A node weighs as
    /// much as a text item without its text in `Flow::weight`.
    fn weigh(&mut self, nodes: usize, bytes: usize) {
        self.weight = self.weight.saturating_add(nodes * 64 + bytes);
    }
    fn blanks(&mut self) {
        let bytes = self.source.as_bytes();
        while matches!(bytes.get(self.pos), Some(b' ' | b'\t')) {
            self.pos += 1;
        }
    }
    fn fail(&self, message: &str) -> Error {
        if self.pos == self.source.len() {
            let line = self.source.lines().count() + 2;
            crate::parse_err_fmt(format_args!("(line {line}, column 1):\n{message}"))
        } else {
            error(self.source, self.pos, message)
        }
    }
    fn expect(&mut self, token: &str) -> Result<()> {
        if self.take(token) {
            Ok(())
        } else {
            Err(crate::BoxError::from(
                self.fail(&format!("Expected {token:?}.")),
            ))
        }
    }
    fn comment(&mut self) -> Result<bool> {
        if self.take("//") {
            self.scan(|c| c != '\n');
            return Ok(true);
        }
        if !self.take("/*") {
            return Ok(false);
        }
        let mut nesting = 1;
        while nesting != 0 {
            if self.take("*/") {
                nesting -= 1;
            } else if self.take("/*") {
                nesting += 1;
                if nesting > self.max_depth {
                    return Err(crate::BoxError::from(
                        self.fail(cold!("The Typst comment is nested too deeply.")),
                    ));
                }
            } else if self.step().is_none() {
                return Err(crate::BoxError::from(self.fail("Unclosed Typst comment.")));
            }
        }
        Ok(true)
    }
    fn whitespace(&mut self, lines: bool) -> Result<()> {
        loop {
            if matches!(self.byte(), Some(b'!'..=b'.' | b'0'..=b'~')) {
                return Ok(());
            }
            if lines {
                self.scan(char::is_whitespace);
            } else {
                self.scan(|c| c.is_whitespace() && c != '\n');
            }
            if !self.comment()? {
                return Ok(());
            }
        }
    }
    fn word(&mut self) -> &'a str {
        if self.peek().is_some_and(|c| is_haskell_alpha(c) || c == '_') {
            self.scan(is_name)
        } else {
            ""
        }
    }
    fn keyword(&mut self, name: &str) -> bool {
        if self
            .tail()
            .strip_prefix(name)
            .is_some_and(|tail| !tail.starts_with(is_name))
        {
            self.pos += name.len();
            true
        } else {
            false
        }
    }
    fn label(&mut self) -> Option<&'a str> {
        let start = self.pos;
        if self.take("<") {
            let id = self.scan(is_label);
            if !id.is_empty() && self.take(">") {
                return Some(id);
            }
        }
        self.pos = start;
        None
    }
    fn raw(&mut self) -> Result<(&'a str, &'a str, bool)> {
        let ticks = self.scan(|c| c == '`');
        if ticks.len() == 2 {
            return Ok(("", "", false));
        }
        let start = self.pos;
        let Some(end) = self.tail().find(ticks) else {
            self.pos = self.source.len();
            return Err(crate::BoxError::from(self.fail("Unclosed raw text.")));
        };
        self.pos += end + ticks.len();
        self.weigh(0, end);
        let value = weavon_core::shared::str_range(self.source, start, start + end);
        if ticks.len() >= 3
            && let Some((lang, code)) = value.split_once('\n')
        {
            return Ok((
                lang.trim(),
                code.trim_end_matches(['\r', ' ', '\t'])
                    .strip_suffix('\n')
                    .unwrap_or(code)
                    .trim_end_matches('\r'),
                true,
            ));
        }
        Ok(("", value, false))
    }
    fn string(&mut self) -> Result<&'a str> {
        let start = self.pos;
        self.expect("\"")?;
        loop {
            match self.step() {
                Some('"') => {
                    self.weigh(0, self.pos - start);
                    return Ok(weavon_core::shared::str_range(self.source, start, self.pos));
                }
                Some('\\') => {
                    self.step();
                }
                None => return Err(crate::BoxError::from(self.fail("Unclosed string."))),
                _ => {}
            }
        }
    }
    fn math(&mut self) -> Result<&'a str> {
        self.expect("$")?;
        let start = self.pos;
        loop {
            match self.peek() {
                Some('$') => {
                    self.weigh(0, self.pos - start);
                    let math = weavon_core::shared::str_range(self.source, start, self.pos);
                    self.step();
                    return Ok(math);
                }
                Some('"') => {
                    self.string()?;
                }
                Some('\\') => {
                    self.step();
                    self.step();
                }
                Some(_) => {
                    self.step();
                }
                None => return Err(crate::BoxError::from(self.fail("Unclosed equation."))),
            }
        }
    }
    fn markup(&mut self, end: Option<char>, depth: usize) -> Result<Vec<Mark<'a>>> {
        if depth == 0 {
            return Err(crate::BoxError::from(
                self.fail(cold!("The Typst document is nested too deeply.")),
            ));
        }
        let mut marks = Vec::new();
        let mut line_start = end.is_none() || end == Some(']');
        let mut had_leading_space = false;
        // A line that holds only a comment is not a blank line.
        let mut comment = false;
        while let Some(c) = self.peek() {
            if Some(c) == end || c == '\n' && end == Some('\r') || c == ']' && end == Some('\r') {
                if end != Some('\r') {
                    self.step();
                }
                if c == ']' && end == Some('\r') && matches!(marks.last(), Some(Mark::Space)) {
                    marks.pop();
                }
                if c == ']'
                    && end == Some(']')
                    && had_leading_space
                    && matches!(marks.as_slice(), [Mark::Break(_)])
                {
                    marks[0] = Mark::Space;
                }
                self.weigh(marks.len(), 0);
                return Ok(marks);
            }
            if c == '/' && self.comment()? {
                comment = true;
                continue;
            }
            if c == '\n' || c == '\r' {
                self.step();
                if c == '\r' {
                    self.take("\n");
                }
                let line = self.pos;
                self.blanks();
                let indent = self.pos - line;
                if matches!(marks.last(), Some(Mark::Space)) {
                    marks.pop();
                }
                let blank = match marks.last() {
                    Some(Mark::Break(_)) => !comment,
                    last => matches!(last, Some(Mark::Paragraph(_))),
                };
                if matches!(marks.last(), Some(Mark::Break(_) | Mark::Paragraph(_))) {
                    marks.pop();
                }
                marks.push(if blank {
                    Mark::Paragraph(indent)
                } else {
                    Mark::Break(indent)
                });
                comment = false;
                line_start = true;
                continue;
            }
            if c == ' ' || c == '\t' {
                self.blanks();
                if line_start {
                    if end == Some(']') && marks.is_empty() {
                        had_leading_space = true;
                        marks.push(Mark::Space);
                    }
                } else {
                    marks.push(Mark::Space);
                }
                continue;
            }
            if line_start && c == '=' && self.heading_mark(&mut marks, depth)? {
                line_start = false;
                continue;
            }
            if line_start
                && matches!(c, '-' | '+' | '/' | '0'..='9')
                && self.list_mark(c, &mut marks, depth)?
            {
                line_start = false;
                continue;
            }
            line_start = false;
            let start = self.pos;
            let mark = match c {
                '#' => self.hash_mark(&mut line_start, depth)?,
                '`' => {
                    let (lang, source, block) = self.raw()?;
                    Mark::Raw(lang, source, block)
                }
                '$' => Mark::Math(self.math()?, start),
                '*' | '_'
                    if !weavon_core::shared::str_to(self.source, start)
                        .ends_with(is_haskell_alphanum) =>
                {
                    self.step();
                    if self.tail().contains(c) {
                        Mark::Styled(
                            if c == '*' { "strong" } else { "emph" },
                            self.markup(Some(c), depth - 1)?,
                        )
                    } else {
                        Mark::Text(weavon_core::shared::str_range(self.source, start, self.pos))
                    }
                }
                '<' => {
                    if let Some(id) = self.label() {
                        Mark::Label(
                            id,
                            !weavon_core::shared::str_to(self.source, start)
                                .ends_with(char::is_whitespace),
                        )
                    } else {
                        self.step();
                        Mark::Text(weavon_core::shared::str_range(self.source, start, self.pos))
                    }
                }
                '@' => {
                    self.step();
                    let value = self.scan(is_label).trim_end_matches(['.', ':']);
                    self.pos = start + 1 + value.len();
                    if value.is_empty() {
                        Mark::Text("@")
                    } else {
                        let body = if self.take("[") {
                            self.markup(Some(']'), depth - 1)?
                        } else {
                            Vec::new()
                        };
                        Mark::Reference(value, body)
                    }
                }
                '\\' => self.escape_mark(&mut line_start)?,
                '(' if self.tail().starts_with("(http") => {
                    self.step();
                    Mark::Text("(")
                }
                'h' if self.tail().starts_with("http://")
                    || self.tail().starts_with("https://") =>
                {
                    let url = self
                        .scan(|c| !c.is_whitespace() && !matches!(c, '[' | ']' | '<' | '>' | '"'))
                        .trim_end_matches(['.', ',', ';', ')']);
                    self.pos = start + url.len();
                    self.weigh(0, url.len());
                    Mark::Link(url)
                }
                _ => self.text_mark(start),
            };
            marks.push(mark);
        }
        if end.is_some_and(|c| c != '\r') {
            return Err(crate::BoxError::from(
                self.fail(&format!("Unclosed Typst markup. Expected {end:?}.")),
            ));
        }
        self.weigh(marks.len(), 0);
        Ok(marks)
    }

    fn heading_mark(&mut self, marks: &mut Vec<Mark<'a>>, depth: usize) -> Result<bool> {
        let start = self.pos;
        let level = self.scan(|c| c == '=').len();
        if self.take(" ") {
            self.blanks();
            let mut title = self.markup(Some('\r'), depth - 1)?;
            let mut id = "";
            let mut separate = None;
            if let Some(Mark::Label(label, tight)) = title.last() {
                if *tight {
                    id = label;
                } else {
                    separate = Some(*label);
                }
                title.pop();
            } else {
                let before = self.pos;
                if self.take("\r\n") || self.take("\n") || self.take("\r") {
                    self.blanks();
                    if let Some(label) = self.label() {
                        id = label;
                    } else {
                        self.pos = before;
                    }
                }
            }
            if matches!(marks.as_slice(), [Mark::Space]) {
                marks.pop();
            }
            marks.push(Mark::Heading(level as i64, title, id));
            if let Some(label) = separate {
                marks.push(Mark::Label(label, false));
            }
            return Ok(true);
        }
        self.pos = start;
        Ok(false)
    }

    fn list_mark(&mut self, c: char, marks: &mut Vec<Mark<'a>>, depth: usize) -> Result<bool> {
        let start = self.pos;
        let since = weavon_core::shared::str_range(self.source, self.last_item, start);
        if let Some(at) = since.rfind('\n') {
            self.last_item_line = self.last_item + at + 1;
        }
        self.last_item = start;
        // The next lines of the item start after this column.
        let indent = start - self.last_item_line;
        let marker = if c.is_ascii_digit() {
            self.scan(|c| c.is_ascii_digit());
            if self.take(".") {
                weavon_core::shared::str_range(self.source, start, self.pos)
            } else {
                ""
            }
        } else {
            self.step();
            weavon_core::shared::str_range(self.source, start, self.pos)
        };
        if !marker.is_empty() && self.take(" ") {
            if matches!(marks.as_slice(), [Mark::Space]) {
                marks.pop();
            }
            if marker == "/" {
                let term = self.markup(Some(':'), depth - 1)?;
                self.blanks();
                let desc = self.markup(Some('\r'), depth - 1)?;
                marks.push(Mark::Term(indent, term, desc));
            } else {
                marks.push(Mark::List(
                    marker,
                    indent,
                    self.markup(Some('\r'), depth - 1)?,
                ));
            }
            return Ok(true);
        }
        self.pos = start;
        Ok(false)
    }

    fn hash_mark(&mut self, line_start: &mut bool, depth: usize) -> Result<Mark<'a>> {
        self.step();
        let expression = self.expr(depth, 0, false)?;
        let statement = matches!(
            expression.kind,
            Kind::Let(..) | Kind::Set(..) | Kind::Show(..) | Kind::Import(..)
        );
        let consumes = self.take(";");
        if statement && !consumes {
            self.scan(|c| c == ' ' || c == '\t' || c == '\r');
            self.comment()?;
            if self.take("\n") {
                *line_start = true;
            }
        }
        Ok(Mark::Expression(expression))
    }

    fn escape_mark(&mut self, line_start: &mut bool) -> Result<Mark<'a>> {
        self.step();
        Ok(if self.take("u{") {
            let digits = self.scan(|c| c.is_ascii_hexdigit());
            self.expect("}")?;
            let value = u32::from_str_radix(digits, 16)
                .ok()
                .and_then(char::from_u32)
                .ok_or_else(|| self.fail("Invalid Unicode escape."))?;
            Mark::Escape(value)
        } else if self.peek().is_none_or(char::is_whitespace) {
            self.scan(|c| c.is_whitespace() && c != '\n');
            if self.take("\n") {
                *line_start = true;
            }
            Mark::Styled("linebreak", Vec::new())
        } else {
            Mark::Escape(self.step().unwrap_or('\\'))
        })
    }

    fn text_mark(&mut self, start: usize) -> Mark<'a> {
        self.step();
        let tail = self.tail();
        self.pos += tail
            .find(|c: char| {
                matches!(
                    c,
                    '#' | '`' | '$' | '*' | '_' | '<' | '@' | '\\' | '/' | ']' | ':' | '('
                ) || c.is_whitespace()
            })
            .unwrap_or(tail.len());
        self.weigh(0, self.pos - start);
        Mark::Text(weavon_core::shared::str_range(self.source, start, self.pos))
    }

    fn expr(&mut self, depth: usize, precedence: u8, code: bool) -> Result<Expr<'a>> {
        if depth == 0 {
            return Err(crate::BoxError::from(
                self.fail(cold!("The Typst expression is nested too deeply.")),
            ));
        }
        self.weigh(1, 0);
        let start = self.pos;
        let kind = self.atom(depth - 1)?;
        let mut left = Expr {
            pos: start,
            end: self.pos,
            kind,
        };
        let mut calls = 0;
        let mut operators: Vec<(&'a str, Expr<'a>)> = Vec::new();
        loop {
            let end = self.pos;
            if code {
                self.whitespace(false)?;
                if self.peek() == Some('\n') {
                    self.whitespace(true)?;
                    if !self.tail().starts_with('.')
                        && !self.tail().starts_with("and ")
                        && !self.tail().starts_with("or ")
                    {
                        self.pos = end;
                        break;
                    }
                }
            }
            if operators.is_empty() && self.take(".") {
                let field = self.word();
                if !field.is_empty() {
                    if let Kind::Field(_, fields) = &mut left.kind {
                        fields.push(field);
                        left.end = self.pos;
                    } else {
                        left = Expr {
                            pos: start,
                            end: self.pos,
                            kind: Kind::Field(Box::new(left), vec![field]),
                        };
                    }
                    continue;
                }
                self.pos = end;
            }
            if self.take("(") {
                calls += 1;
                if calls >= depth {
                    return Err(crate::BoxError::from(
                        self.fail(cold!("The Typst expression is nested too deeply.")),
                    ));
                }
                let args = self.args(depth - 1)?;
                left = Expr {
                    pos: start,
                    end: self.pos,
                    kind: Kind::Call(Box::new(left), args),
                };
                continue;
            }
            if self.pos == end && self.take("[") {
                let pos = self.pos;
                let content = self.markup(Some(']'), depth - 1)?;
                let arg_end = self.pos;
                let arg = Arg {
                    name: None,
                    spread: false,
                    expr: Expr {
                        pos,
                        end: arg_end,
                        kind: Kind::Content(content),
                    },
                };
                match &mut left.kind {
                    Kind::Call(_, args) => {
                        args.push(arg);
                        left.end = arg_end;
                    }
                    _ => {
                        left = Expr {
                            pos: start,
                            end: arg_end,
                            kind: Kind::Call(Box::new(left), vec![arg]),
                        }
                    }
                }
                continue;
            }
            if !code {
                self.pos = end;
                break;
            }
            if precedence == 0 && self.take("=>") {
                self.whitespace(true)?;
                let body = self.expr(depth - 1, 0, true)?;
                let close = body.end;
                if !operators.is_empty() {
                    let bin_end = operators.last().map_or(left.end, |(_, rhs)| rhs.end);
                    left = Expr {
                        pos: start,
                        end: bin_end,
                        kind: Kind::Binary(Box::new(left), std::mem::take(&mut operators)),
                    };
                }
                left = Expr {
                    pos: start,
                    end: close,
                    kind: Kind::Closure(Box::new(left), Box::new(body)),
                };
                break;
            }
            let Some((op, binding)) = self.operator() else {
                self.pos = end;
                break;
            };
            if binding < precedence {
                self.pos = end;
                break;
            }
            self.whitespace(true)?;
            let right = self.expr(depth - 1, binding + u8::from(binding != 1), true)?;
            operators.push((op, right));
        }
        Ok(if operators.is_empty() {
            left
        } else {
            let close = operators.last().map_or(left.end, |(_, rhs)| rhs.end);
            Expr {
                pos: start,
                end: close,
                kind: Kind::Binary(Box::new(left), operators),
            }
        })
    }

    fn operator(&mut self) -> Option<(&'a str, u8)> {
        let start = self.pos;
        let assigns = self.source.as_bytes().get(start + 1) == Some(&b'=');
        let (len, precedence) = match (self.byte(), assigns) {
            (Some(b',' | b')' | b']' | b'}' | b'\n'), _) => return None,
            (Some(b'=' | b'!' | b'<' | b'>'), true) => (2, 4),
            (Some(b'+' | b'-' | b'*' | b'/'), true) => (2, 1),
            (Some(b'='), _) => (1, 1),
            (Some(b'<' | b'>'), _) => (1, 4),
            (Some(b'+' | b'-'), _) => (1, 5),
            (Some(b'*' | b'/'), _) => (1, 6),
            _ => (0, 0),
        };
        if len > 0 {
            self.pos += len;
            let op = weavon_core::shared::str_range(self.source, start, self.pos);
            return Some((op, precedence));
        }
        for (word, binding) in [("or", 2), ("and", 3), ("in", 4), ("not", 4)] {
            if self.keyword(word) {
                if word == "not" {
                    self.blanks();
                    if !self.keyword("in") {
                        self.pos = start;
                        return None;
                    }
                }
                return Some((
                    weavon_core::shared::str_range(self.source, start, self.pos),
                    binding,
                ));
            }
        }
        None
    }

    fn args(&mut self, depth: usize) -> Result<Vec<Arg<'a>>> {
        let mut args = Vec::new();
        self.whitespace(true)?;
        if self.take(":") {
            self.whitespace(true)?;
        }
        while !self.take(")") {
            let spread = self.take("..");
            let start = self.pos;
            let name = if self.peek() == Some('"') {
                self.string()?
            } else {
                self.word()
            };
            self.whitespace(false)?;
            let name = if !name.is_empty() && self.take(":") {
                Some(name)
            } else {
                self.pos = start;
                None
            };
            self.whitespace(true)?;
            let expr = self.expr(depth, 0, true)?;
            args.push(Arg { name, spread, expr });
            self.whitespace(true)?;
            if !self.take(",") {
                self.expect(")")?;
                break;
            }
            self.whitespace(true)?;
        }
        Ok(args)
    }

    fn branch(&mut self, depth: usize) -> Result<Expr<'a>> {
        let pos = self.pos;
        if self.take("[") {
            let content = self.markup(Some(']'), depth)?;
            Ok(Expr {
                pos,
                end: self.pos,
                kind: Kind::Content(content),
            })
        } else {
            self.block(depth)
        }
    }

    fn block(&mut self, depth: usize) -> Result<Expr<'a>> {
        let pos = self.pos;
        self.expect("{")?;
        let mut expressions = Vec::new();
        self.whitespace(true)?;
        while !self.take("}") {
            expressions.push(self.expr(depth, 0, true)?);
            self.whitespace(true)?;
            self.take(";");
            self.whitespace(true)?;
        }
        Ok(Expr {
            pos,
            end: self.pos,
            kind: Kind::Block(expressions),
        })
    }

    fn atom(&mut self, depth: usize) -> Result<Kind<'a>> {
        let c = self
            .peek()
            .ok_or_else(|| self.fail(cold!("Expected a Typst expression.")))?;
        let pos = self.pos;
        Ok(match c {
            '(' => {
                self.step();
                let args = self.args(depth)?;
                // A single value without a comma is a grouped expression.
                if let [arg] = args.as_slice()
                    && arg.name.is_none()
                    && !arg.spread
                    && !weavon_core::shared::str_range(self.source, pos, self.pos - 1)
                        .trim_end()
                        .ends_with(',')
                {
                    let Some(Arg { expr, .. }) = args.into_iter().next() else {
                        return Err(crate::BoxError::from(self.fail("Expected an expression.")));
                    };
                    expr.kind
                } else {
                    Kind::Args(args)
                }
            }
            '[' => {
                self.step();
                Kind::Content(self.markup(Some(']'), depth)?)
            }
            '{' => self.block(depth)?.kind,
            '"' => Kind::Literal(self.string()?),
            '$' => Kind::Math(self.math()?),
            '`' => {
                let (lang, source, block) = self.raw()?;
                Kind::Raw(lang, source, block)
            }
            '<' if self.label().is_some() => {
                Kind::Literal(weavon_core::shared::str_range(self.source, pos, self.pos))
            }
            '+' | '-' => {
                self.step();
                Kind::Unary(
                    weavon_core::shared::str_range(self.source, pos, self.pos),
                    Box::new(self.expr(depth, 7, true)?),
                )
            }
            '0' if matches!(self.tail().as_bytes().get(1), Some(b'x' | b'o' | b'b')) => {
                let pred: fn(char) -> bool = match self.tail().as_bytes().get(1) {
                    Some(b'x') => |c| c.is_ascii_hexdigit(),
                    Some(b'o') => |c| c.is_digit(8),
                    _ => |c| c.is_digit(2),
                };
                self.pos += 2;
                let digits = self.scan(pred);
                if digits.is_empty() {
                    return Err(crate::BoxError::from(self.fail("Invalid Typst integer.")));
                }
                self.scan(|c| c.is_ascii_alphabetic() || c == '%');
                Kind::Literal(weavon_core::shared::str_range(self.source, pos, self.pos))
            }
            c if c.is_ascii_digit()
                || c == '.'
                    && self
                        .tail()
                        .as_bytes()
                        .get(1)
                        .is_some_and(u8::is_ascii_digit) =>
            {
                self.scan(|c| c.is_ascii_digit());
                if self
                    .tail()
                    .strip_prefix('.')
                    .is_some_and(|s| s.starts_with(|c: char| c.is_ascii_digit()))
                {
                    self.step();
                    self.scan(|c| c.is_ascii_digit());
                }
                self.scan(|c| c.is_ascii_alphanumeric() || c == '%');
                let number = weavon_core::shared::str_range(self.source, pos, self.pos);
                if number.ends_with('e') && self.tail().starts_with(['+', '-']) {
                    self.step();
                    self.scan(|c| c.is_ascii_digit());
                }
                Kind::Literal(weavon_core::shared::str_range(self.source, pos, self.pos))
            }
            _ => return self.keyword_expr(depth),
        })
    }
}

fn is_name(c: char) -> bool {
    is_haskell_alphanum(c) || matches!(c, '_' | '-')
}
fn is_label(c: char) -> bool {
    is_haskell_alphanum(c) || matches!(c, '_' | '-' | ':' | '.')
}

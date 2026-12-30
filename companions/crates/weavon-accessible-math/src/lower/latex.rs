use crate::alphabet::Alphabet;
use crate::error::{MAX_DEPTH, Problem, SourceError, fail};
use crate::mathml::{MathNode, starts_argument};
use crate::symbols::{self, Class};

mod command;
mod environment;
mod text;

pub(super) fn formula(source: &str) -> Result<Vec<MathNode>, SourceError> {
    let mut parser = Parser {
        source,
        offset: 0,
        depth: 0,
        font: Font::default(),
    };
    let rows = parser.rows()?;
    match parser.peek() {
        Token::End => Ok(environment::lines(rows)),
        _ => fail(parser.offset, Problem::Expected("the end of the formula")),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Token<'a> {
    End,
    Open,
    Close,
    Superscript,
    Subscript,
    Align,
    Prime,
    Dollar,
    Command(&'a str),
    Char(char),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop {
    Token,
    Bracket,
}

#[derive(Clone, Copy, Debug, Default)]
struct Font {
    alphabet: Option<Alphabet>,
    upright: bool,
    joins_letters: bool,
}

struct Atom {
    node: MathNode,
    is_function: bool,
    is_stacked: bool,
}

impl From<MathNode> for Atom {
    fn from(node: MathNode) -> Self {
        Self {
            node,
            is_function: false,
            is_stacked: false,
        }
    }
}

impl Atom {
    fn with_scripts(
        self,
        subscript: Option<Box<MathNode>>,
        superscript: Option<Box<MathNode>>,
    ) -> Self {
        let base = Box::new(self.node);
        let node = match (subscript, superscript) {
            (None, None) => *base,
            (Some(under), None) if self.is_stacked => MathNode::Munder { base, under },
            (None, Some(over)) if self.is_stacked => MathNode::Mover { base, over },
            (Some(under), Some(over)) if self.is_stacked => {
                MathNode::Munderover { base, under, over }
            }
            (Some(subscript), None) => MathNode::Msub { base, subscript },
            (None, Some(superscript)) => MathNode::Msup { base, superscript },
            (Some(subscript), Some(superscript)) => MathNode::Msubsup {
                base,
                subscript,
                superscript,
            },
        };
        Self { node, ..self }
    }
}

struct Parser<'a> {
    source: &'a str,
    offset: usize,
    depth: usize,
    font: Font,
}

impl<'a> Parser<'a> {
    fn rest(&self) -> &'a str {
        self.source.get(self.offset..).unwrap_or_default()
    }

    fn skip_space(&mut self) {
        loop {
            let rest = self.rest();
            let text = rest.trim_start();
            self.offset += rest.len() - text.len();
            if !text.starts_with('%') {
                return;
            }
            self.offset += text.find('\n').unwrap_or(text.len());
        }
    }

    fn peek(&mut self) -> Token<'a> {
        self.token().0
    }

    fn token(&mut self) -> (Token<'a>, usize) {
        self.skip_space();
        let rest = self.rest();
        let Some(ch) = rest.chars().next() else {
            return (Token::End, 0);
        };
        let token = match ch {
            '{' => Token::Open,
            '}' => Token::Close,
            '^' => Token::Superscript,
            '_' => Token::Subscript,
            '&' => Token::Align,
            '\'' | '’' => Token::Prime,
            '$' => Token::Dollar,
            '\\' => {
                let name = rest.get(1..).unwrap_or_default();
                let letters = name.bytes().take_while(u8::is_ascii_alphabetic).count();
                let length = match letters {
                    0 => name.chars().next().map_or(0, char::len_utf8),
                    _ => letters,
                };
                return (
                    Token::Command(name.get(..length).unwrap_or_default()),
                    length + 1,
                );
            }
            _ => Token::Char(ch),
        };
        (token, ch.len_utf8())
    }

    fn next(&mut self) -> Token<'a> {
        let (token, length) = self.token();
        self.offset += length;
        token
    }

    fn take(&mut self, token: Token<'_>) -> bool {
        let (next, length) = self.token();
        let found = next == token;
        if found {
            self.offset += length;
        }
        found
    }

    fn require(&mut self, token: Token<'_>, item: &'static str) -> Result<(), SourceError> {
        if self.take(token) {
            Ok(())
        } else {
            self.unexpected(item)
        }
    }

    fn unexpected<T>(&mut self, item: &'static str) -> Result<T, SourceError> {
        match self.peek() {
            Token::End => fail(self.offset, Problem::UnexpectedEnd),
            _ => fail(self.offset, Problem::Expected(item)),
        }
    }

    /// Reads nodes up to the end of the group, cell or fence. A font command
    /// has an effect up to that point.
    fn row(&mut self, stop: Stop) -> Result<Vec<MathNode>, SourceError> {
        if self.depth >= MAX_DEPTH {
            return fail(self.offset, Problem::TooDeep);
        }
        self.depth += 1;
        let font = self.font;
        let row = self.row_nodes(stop);
        self.font = font;
        self.depth -= 1;
        row
    }

    fn row_nodes(&mut self, stop: Stop) -> Result<Vec<MathNode>, SourceError> {
        let mut nodes = Vec::new();
        let mut after_function = false;
        loop {
            match self.peek() {
                Token::End | Token::Close | Token::Align | Token::Dollar => return Ok(nodes),
                Token::Command("\\" | "cr" | "tabularnewline" | "right" | "end") => {
                    return Ok(nodes);
                }
                Token::Char(']') if stop == Stop::Bracket => return Ok(nodes),
                Token::Command(name @ ("over" | "atop" | "choose")) => {
                    self.next();
                    let numerator = Box::new(MathNode::Mrow(nodes));
                    let denominator = Box::new(MathNode::Mrow(self.row(stop)?));
                    return Ok(match name {
                        "choose" => binomial(numerator, denominator),
                        _ => vec![MathNode::Mfrac {
                            numerator,
                            denominator,
                            bar: name == "over",
                        }],
                    });
                }
                Token::Command(name) if self.take_switch(name) => {}
                _ => {
                    let atom = self.atom()?;
                    if after_function && starts_argument(&atom.node) {
                        nodes.push(MathNode::mo('\u{2061}'));
                    }
                    if !matches!(atom.node, MathNode::Mspace { .. }) {
                        after_function = atom.is_function;
                    }
                    nodes.push(atom.node);
                }
            }
        }
    }

    fn atom(&mut self) -> Result<Atom, SourceError> {
        let atom = match self.peek() {
            Token::Superscript | Token::Subscript | Token::Prime => MathNode::default().into(),
            _ => self.nucleus()?,
        };
        self.scripts(atom)
    }

    fn scripts(&mut self, mut atom: Atom) -> Result<Atom, SourceError> {
        let mut subscript = None;
        let mut superscript: Option<Box<MathNode>> = None;
        let mut primes = 0;
        loop {
            let token = self.peek();
            let start = self.offset;
            match token {
                Token::Subscript => {
                    self.next();
                    if subscript.is_some() {
                        return fail(start, Problem::DoubleScript);
                    }
                    subscript = Some(Box::new(self.argument()?));
                }
                Token::Superscript | Token::Prime if superscript.is_some() => {
                    return fail(start, Problem::DoubleScript);
                }
                Token::Superscript => {
                    self.next();
                    superscript = Some(Box::new(self.argument()?));
                }
                Token::Prime => {
                    self.next();
                    primes += 1;
                }
                Token::Command("limits") => {
                    self.next();
                    atom.is_stacked = true;
                }
                Token::Command("nolimits" | "displaylimits") => {
                    self.next();
                }
                _ => break,
            }
        }
        if primes > 0 {
            let mut row = vec![MathNode::Mo("′".repeat(primes))];
            row.extend(superscript.map(|node| *node));
            superscript = Some(Box::new(MathNode::Mrow(row)));
        }
        Ok(atom.with_scripts(subscript, superscript))
    }

    fn nucleus(&mut self) -> Result<Atom, SourceError> {
        let (token, length) = self.token();
        let start = self.offset;
        let atom = match token {
            Token::Open => MathNode::Mrow(self.group()?).into(),
            Token::Command(name) => {
                self.offset += length;
                return self.command(name, start);
            }
            Token::Char(ch) if ch.is_ascii_digit() => self.number().into(),
            Token::Char('.')
                if self
                    .rest()
                    .as_bytes()
                    .get(1)
                    .is_some_and(u8::is_ascii_digit) =>
            {
                self.number().into()
            }
            Token::Char(ch) if ch.is_ascii_alphabetic() && self.font.joins_letters => {
                let rest = self.rest();
                let end = rest.find(|ch: char| !ch.is_ascii_alphanumeric());
                let name = rest.get(..end.unwrap_or(rest.len())).unwrap_or_default();
                self.offset += name.len();
                self.name(name).into()
            }
            Token::Char(ch) => {
                self.offset += length;
                self.character(ch).into()
            }
            _ => return self.unexpected("a formula"),
        };
        Ok(atom)
    }

    fn argument(&mut self) -> Result<MathNode, SourceError> {
        let (token, length) = self.token();
        match token {
            Token::Open => self.group().map(MathNode::Mrow),
            Token::Char(ch) => {
                self.offset += length;
                Ok(match ch {
                    '0'..='9' => MathNode::Mn(self.styled(ch).into()),
                    _ => self.character(ch),
                })
            }
            Token::Command(name) => {
                let start = self.offset;
                if self.depth >= MAX_DEPTH {
                    return fail(start, Problem::TooDeep);
                }
                self.offset += length;
                self.depth += 1;
                let atom = self.command(name, start);
                self.depth -= 1;
                atom.map(|atom| atom.node)
            }
            _ => self.unexpected("an argument"),
        }
    }

    fn group(&mut self) -> Result<Vec<MathNode>, SourceError> {
        self.require(Token::Open, "`{`")?;
        let row = self.row(Stop::Token)?;
        self.require(Token::Close, "`}`")?;
        Ok(row)
    }

    fn optional(&mut self) -> Result<Option<Vec<MathNode>>, SourceError> {
        if !self.take(Token::Char('[')) {
            return Ok(None);
        }
        let row = self.row(Stop::Bracket)?;
        self.require(Token::Char(']'), "`]`")?;
        Ok(Some(row))
    }

    fn raw_group(&mut self) -> Result<&'a str, SourceError> {
        self.require(Token::Open, "`{`")?;
        let rest = self.rest();
        let mut depth = 0_usize;
        let mut is_escaped = false;
        for (index, ch) in rest.char_indices() {
            match ch {
                _ if is_escaped => {}
                '{' => depth += 1,
                '}' if depth == 0 => {
                    self.offset += index + 1;
                    return Ok(rest.get(..index).unwrap_or_default());
                }
                '}' => depth -= 1,
                _ => {}
            }
            is_escaped = ch == '\\' && !is_escaped;
        }
        fail(self.source.len(), Problem::UnexpectedEnd)
    }

    /// `{,}` between two digits is a comma of the number.
    fn number(&mut self) -> MathNode {
        let mut text = String::new();
        loop {
            let rest = self.rest();
            let (part, length) = match rest.as_bytes() {
                [digit @ b'0'..=b'9', ..] => (char::from(*digit), 1),
                [b'.', b'0'..=b'9', ..] if !text.contains('.') => ('.', 1),
                [b'{', b',', b'}', b'0'..=b'9', ..] if !text.is_empty() => (',', 3),
                _ => return MathNode::Mn(text),
            };
            text.push(self.styled(part));
            self.offset += length;
        }
    }

    fn styled(&self, ch: char) -> char {
        self.font.alphabet.map_or(ch, |alphabet| alphabet.apply(ch))
    }

    fn name(&self, name: &str) -> MathNode {
        MathNode::Mi {
            text: name.chars().map(|ch| self.styled(ch)).collect(),
            upright: self.font.upright && name.len() == 1,
        }
    }

    fn character(&self, ch: char) -> MathNode {
        if !ch.is_alphabetic() && symbols::class(ch) != Some(Class::Ordinary) {
            return MathNode::mo(self.styled(ch));
        }
        // TeX has upright capital Greek letters.
        let is_capital_greek = matches!(ch, 'Α'..='Ω') && self.font.alphabet.is_none();
        MathNode::Mi {
            text: self.styled(ch).into(),
            upright: self.font.upright || is_capital_greek,
        }
    }
}

fn binomial(numerator: Box<MathNode>, denominator: Box<MathNode>) -> Vec<MathNode> {
    vec![
        MathNode::mo('('),
        MathNode::Mfrac {
            numerator,
            denominator,
            bar: false,
        },
        MathNode::mo(')'),
    ]
}

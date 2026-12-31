use crate::cursor::{Cursor, Error, Parse};

const DECLARATIONS: [&str; 3] = [
    r#"<?xml version="1.0"?>"#,
    r#"<?xml version="1.0" encoding="UTF-8"?>"#,
    r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
];

#[derive(Clone, Copy)]
pub struct Tag<'a> {
    pub name: &'a str,
    fields: &'a str,
    pub empty: bool,
}

impl<'a> Tag<'a> {
    pub fn attributes(&self) -> impl Iterator<Item = (&'a str, &'a str)> + Clone + use<'a> {
        let mut pieces = self.fields.split('"');
        core::iter::from_fn(move || {
            let name = pieces.next()?.strip_prefix(' ')?.strip_suffix('=')?;
            Some((name, pieces.next()?))
        })
    }
    pub fn get(&self, name: &str) -> Option<&'a str> {
        self.attributes().find(|a| a.0 == name).map(|a| a.1)
    }
}

pub enum Token<'a> {
    Open(Tag<'a>),
    Close(&'a str),
    Text(&'a str),
}

pub struct Lexer<'a> {
    pub c: Cursor<'a>,
}

impl<'a> Lexer<'a> {
    pub fn new(data: &'a [u8]) -> Parse<Self> {
        if let Err(e) = core::str::from_utf8(data) {
            return Err(Error::Syntax(e.valid_up_to()));
        }
        let mut c = Cursor::new(data);
        if DECLARATIONS.iter().any(|d| c.eat(d.as_bytes())) && !c.eat(b"\r\n") {
            c.eat(b"\n");
        }
        Ok(Self { c })
    }

    fn slice(&self, start: usize) -> Parse<&'a str> {
        core::str::from_utf8(self.c.since(start)?).map_err(|_| self.c.err())
    }

    fn name(&mut self) -> Parse<&'a str> {
        let start = self.c.pos();
        self.c
            .run(|b| b.is_ascii_alphanumeric() || b":-_".contains(&b));
        let name = self.slice(start)?;
        self.c
            .require(name.starts_with(|c: char| c.is_ascii_alphabetic()))?;
        Ok(name)
    }

    fn value(&mut self, attribute: bool) -> Parse<&'a str> {
        let start = self.c.pos();
        loop {
            self.c.run(|b| match b {
                b'<' | b'>' | b'&' => false,
                b'"' | b'\t' | b'\n' => !attribute,
                _ => b >= 32,
            });
            if !self.c.rest().starts_with(b"&") {
                break;
            }
            let mut names = [&b"&amp;"[..], b"&lt;", b"&gt;", b"&#13;"].into_iter();
            let mut spaces = [&b"&quot;"[..], b"&#9;", b"&#10;"].into_iter();
            let known = names.any(|e| self.c.eat(e)) || attribute && spaces.any(|e| self.c.eat(e));
            self.c.require(known)?;
        }
        let value = self.slice(start)?;
        let odd = |c| matches!(c, '\u{7f}'..='\u{9f}' | '\u{fffe}' | '\u{ffff}');
        self.c.require(!value.contains(odd))?;
        Ok(value)
    }

    pub fn token(&mut self) -> Parse<Token<'a>> {
        if !self.c.rest().starts_with(b"<") {
            return Ok(Token::Text(self.value(false)?));
        }
        self.c.take(1)?;
        if self.c.eat(b"/") {
            let name = self.name()?;
            self.c.literal(b">")?;
            return Ok(Token::Close(name));
        }
        let name = self.name()?;
        let start = self.c.pos();
        while self.c.eat(b" ") {
            self.name()?;
            self.c.literal(b"=\"")?;
            self.value(true)?;
            self.c.literal(b"\"")?;
        }
        let fields = self.slice(start)?;
        let empty = self.c.eat(b"/");
        self.c.literal(b">")?;
        Ok(Token::Open(Tag {
            name,
            fields,
            empty,
        }))
    }
}

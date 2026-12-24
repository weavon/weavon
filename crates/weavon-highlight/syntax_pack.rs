//! Splits an encoded syntax into the streams of `syntaxes.bin`.
//!
//! The input is the encoding that `xml_encode.rs` and `clean_defs` make. The
//! output has one text for each kind of data, because a group of syntaxes
//! compresses better when similar data is together. `src/clean/mod.rs` reads
//! the streams. A number is one character with that code.

use std::collections::HashMap;
use std::io;

pub(crate) const STREAMS: usize = 5;

#[derive(Default)]
pub(crate) struct Packed {
    /// The items of the keyword lists. A control character comes before each
    /// item. 31 starts an included list. A smaller number starts a word, and is
    /// one more than the number of bytes that the word shares with the word
    /// before it. NUL ends a list.
    words: String,
    /// The metadata, the delimiters, the names of the lists and contexts, and
    /// the other strings of the contexts and rules. Each has a NUL at the end.
    text: String,
    /// The structure of the contexts and rules.
    code: String,
    /// The characters of the rules that match one or two characters.
    chars: String,
    /// The targets of switches and includes. A number is the position of the
    /// context name from 1, and 0 stands for a string in `text`.
    targets: String,
}

impl Packed {
    pub(crate) fn streams(&self) -> [&str; STREAMS] {
        [
            &self.words,
            &self.text,
            &self.code,
            &self.chars,
            &self.targets,
        ]
    }

    pub(crate) fn len(&self) -> usize {
        self.streams().iter().map(|stream| stream.len()).sum()
    }
}

const MAX_SHARED: usize = 29;

const INCLUDED_LIST: char = '\u{1f}';

pub(crate) fn put_number(out: &mut String, number: u64) -> io::Result<()> {
    let number = u32::try_from(number).ok().and_then(char::from_u32);
    out.push(number.ok_or_else(|| io::Error::other("a syntax number is not a character"))?);
    Ok(())
}

pub(crate) fn put_text(out: &mut String, text: &str) -> io::Result<()> {
    if text.contains('\0') {
        return Err(io::Error::other("a syntax string has a NUL"));
    }
    out.push_str(text);
    out.push('\0');
    Ok(())
}

pub(crate) fn pack_syntax(encoded: &[u8]) -> io::Result<Packed> {
    // A target can come before its context, so the first pass collects the names.
    let (names, _) = Packer::run(encoded, &[])?;
    Ok(Packer::run(encoded, &names)?.1)
}

struct Packer<'a> {
    rest: &'a [u8],
    contexts: HashMap<&'a str, u64>,
    lists: HashMap<&'a str, u64>,
    strings: String,
    out: Packed,
}

impl<'a> Packer<'a> {
    fn run(encoded: &'a [u8], names: &[&'a str]) -> io::Result<(Vec<&'a str>, Packed)> {
        let mut packer = Packer {
            rest: encoded,
            contexts: names.iter().copied().zip(1..).collect(),
            lists: HashMap::new(),
            strings: String::new(),
            out: Packed::default(),
        };
        let names = packer.syntax()?;
        if !packer.rest.is_empty() {
            return Err(io::Error::other("an encoded syntax has more data"));
        }
        packer.out.text.push_str(&packer.strings);
        Ok((names, packer.out))
    }

    fn syntax(&mut self) -> io::Result<Vec<&'a str>> {
        let flags = self.byte()?;
        self.code(u64::from(flags))?;
        let metadata = if flags & 1 == 0 { 0 } else { 3 };
        let delimiters = 2;
        for _ in 0..metadata + delimiters {
            let text = self.str()?;
            put_text(&mut self.out.text, text)?;
        }
        let count = self.copy_number()?;
        for position in 1..=count {
            let name = self.str()?;
            put_text(&mut self.out.text, name)?;
            self.lists.insert(name, position);
            self.list()?;
        }
        let count = self.copy_number()?;
        let mut names = Vec::new();
        for _ in 0..count {
            let name = self.str()?;
            put_text(&mut self.out.text, name)?;
            names.push(name);
            self.context()?;
        }
        Ok(names)
    }

    fn list(&mut self) -> io::Result<()> {
        match self.byte()? {
            0 => {
                let words = self.str()?;
                let mut last = "";
                for word in words.split('\0').filter(|_| !words.is_empty()) {
                    self.word(last, word)?;
                    last = word;
                }
            }
            _ => {
                let mut last = "";
                for _ in 0..self.number()? {
                    if self.byte()? == 0 {
                        let word = self.str()?;
                        self.word(last, word)?;
                        last = word;
                    } else {
                        let name = target(self.str()?, self.str()?);
                        check_word(&name)?;
                        self.out.words.push(INCLUDED_LIST);
                        self.out.words.push_str(&name);
                        last = "";
                    }
                }
            }
        }
        self.out.words.push('\0');
        Ok(())
    }

    fn word(&mut self, last: &str, word: &str) -> io::Result<()> {
        check_word(word)?;
        let shared = word
            .char_indices()
            .map(|(at, c)| at + c.len_utf8())
            .take_while(|&end| end <= MAX_SHARED && last.get(..end) == word.get(..end))
            .last()
            .unwrap_or(0);
        put_number(&mut self.out.words, shared as u64 + 1)?;
        self.out.words.push_str(&word[shared..]);
        Ok(())
    }

    fn context(&mut self) -> io::Result<()> {
        let attribute = self.byte()?;
        let flags = self.byte()?;
        self.code(u64::from(flags))?;
        self.code(u64::from(attribute))?;
        let switches = 1 + (flags >> 2 & 1) + (flags >> 3 & 1);
        for _ in 0..switches {
            self.switch()?;
        }
        self.rules()
    }

    fn rules(&mut self) -> io::Result<()> {
        for _ in 0..self.number()? {
            self.rule()?;
        }
        self.code(0)
    }

    fn rule(&mut self) -> io::Result<()> {
        let tag = self.byte()?;
        self.code(u64::from(tag) + 1)?;
        if tag == 13 {
            let name = self.str()?;
            return self.target(name);
        }
        // The encoding has the data of the matcher before the switch. The
        // streams have it after the switch.
        let mut chars = [None; 2];
        let mut string = None;
        let mut list = None;
        let mut included = None;
        match tag {
            0 | 8 => chars[0] = Some(self.number()?),
            1 | 14 => chars = [Some(self.number()?), Some(self.number()?)],
            2..=5 | 19 => string = Some(self.str()?),
            6 | 7 => list = Some(self.str()?),
            20 => {
                let (syntax, context) = (self.str()?, self.str()?);
                included = Some(target(syntax, context));
            }
            _ => {}
        }
        let attribute = self.byte()?;
        let flags = self.byte()?;
        let column = if flags & 16 == 0 {
            None
        } else {
            Some(self.number()?)
        };
        let delimiters = if flags & 128 == 0 {
            None
        } else {
            Some([self.str()?, self.str()?])
        };
        self.switch()?;
        self.code(u64::from(flags))?;
        self.code(u64::from(attribute))?;
        for text in delimiters.into_iter().flatten() {
            put_text(&mut self.strings, text)?;
        }
        for c in chars.into_iter().flatten() {
            put_number(&mut self.out.chars, c)?;
        }
        if let Some(text) = string {
            put_text(&mut self.strings, text)?;
        }
        if let Some(name) = list {
            let position = self.lists.get(name).copied().unwrap_or(0);
            self.code(position)?;
            if position == 0 {
                put_text(&mut self.strings, name)?;
            }
        }
        if let Some(name) = included {
            self.target(&name)?;
        }
        if let Some(column) = column {
            self.code(column)?;
        }
        if flags & 64 != 0 {
            self.rules()?;
        }
        Ok(())
    }

    fn switch(&mut self) -> io::Result<()> {
        let mut pops = 0;
        let mut targets = Vec::new();
        match self.byte()? {
            0 => {}
            1 => pops = u64::from(self.byte()?),
            2 => targets.push(self.str()?.to_owned()),
            3 => {
                pops = u64::from(self.byte()?);
                targets.push(self.str()?.to_owned());
            }
            _ => {
                for _ in 0..self.number()? {
                    match self.byte()? {
                        0 if targets.is_empty() => pops += 1,
                        0 => return Err(io::Error::other("a switch pops after a push")),
                        1 => targets.push(self.str()?.to_owned()),
                        _ => targets.push(target(self.str()?, self.str()?)),
                    }
                }
            }
        }
        if targets.len() > 7 {
            return Err(io::Error::other("a switch has more than 7 targets"));
        }
        self.code(pops * 8 + targets.len() as u64)?;
        targets.iter().try_for_each(|name| self.target(name))
    }

    fn target(&mut self, name: &str) -> io::Result<()> {
        let position = self.contexts.get(name).copied().unwrap_or(0);
        put_number(&mut self.out.targets, position)?;
        if position == 0 {
            put_text(&mut self.strings, name)?;
        }
        Ok(())
    }

    fn code(&mut self, number: u64) -> io::Result<()> {
        put_number(&mut self.out.code, number)
    }

    fn copy_number(&mut self) -> io::Result<u64> {
        let number = self.number()?;
        self.code(number)?;
        Ok(number)
    }

    fn byte(&mut self) -> io::Result<u8> {
        let (&first, rest) = self
            .rest
            .split_first()
            .ok_or_else(|| io::Error::other("an encoded syntax ends early"))?;
        self.rest = rest;
        Ok(first)
    }

    fn number(&mut self) -> io::Result<u64> {
        let mut value = 0;
        let mut shift = 0;
        loop {
            let byte = self.byte()?;
            if shift == 63 && byte > 1 {
                return Err(io::Error::other("an encoded number is too long"));
            }
            value |= u64::from(byte & 0x7f) << shift;
            if byte & 0x80 == 0 {
                return Ok(value);
            }
            shift += 7;
        }
    }

    fn str(&mut self) -> io::Result<&'a str> {
        let len = usize::try_from(self.number()?).map_err(io::Error::other)?;
        let (text, rest) = self
            .rest
            .split_at_checked(len)
            .ok_or_else(|| io::Error::other("an encoded string ends early"))?;
        self.rest = rest;
        std::str::from_utf8(text).map_err(io::Error::other)
    }
}

/// Control characters separate the items of a list.
fn check_word(word: &str) -> io::Result<()> {
    if word.contains(|c| c < ' ') {
        return Err(io::Error::other("a keyword list has a control character"));
    }
    Ok(())
}

fn target(syntax: &str, name: &str) -> String {
    if syntax.is_empty() {
        name.to_owned()
    } else {
        format!("{name}##{syntax}")
    }
}

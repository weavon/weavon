//! Splits an encoded syntax into the streams of `syntaxes.bin`.
//!
//! The input is the encoding that `xml_encode.rs` and `clean_defs` make. The
//! output has one text for each kind of data, because a group of syntaxes
//! compresses better when similar data is together. `src/clean/mod.rs` reads
//! the streams. A number is one character with that code.

use std::collections::HashMap;
use std::io;

pub(crate) const STREAMS: usize = 5;

const MAX_SHARED: usize = 29;
const INCLUDED_LIST: char = '\u{1f}';
const MAX_INDEXED_RULES: usize = 64;
const LIST_FLAG_SORTED: u64 = 1;
const LIST_FLAG_ASCII_LOWER: u64 = 2;
const RESTART_BYTES: usize = 128;
const RESTART_WORDS: usize = 16;

#[derive(Default)]
pub(crate) struct Packed {
    /// The items of the keyword lists. A control character comes before each
    /// item. 31 starts an included list. A smaller number starts a word, and is
    /// one more than the number of bytes that the word shares with the word
    /// before it. NUL ends a list.
    words: String,
    /// The metadata, the delimiters, the names of the lists and contexts, and
    /// the per-context strings of the rules. Each has a NUL at the end.
    text: String,
    /// The header (flags, list metadata, per-context stream lengths) and the
    /// per-context structure of the contexts and rules.
    code: String,
    /// The characters of the rules that match one or two characters, grouped by
    /// context.
    chars: String,
    /// The targets of switches and includes, grouped by context. A number is
    /// the position of the context name from 1, and 0 stands for a string in
    /// `text`.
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

#[derive(Clone)]
pub(crate) enum ParsedListItem {
    Word(String),
    Include { syntax: String, list: String },
}

#[derive(Clone)]
pub(crate) struct ParsedList {
    pub(crate) name: String,
    pub(crate) items: Vec<ParsedListItem>,
}

#[derive(Clone)]
pub(crate) struct ParsedSwitch {
    pub(crate) pops: u64,
    pub(crate) targets: Vec<String>,
}

#[derive(Clone)]
pub(crate) struct ParsedRule {
    pub(crate) tag: u8,
    pub(crate) chars: [Option<u64>; 2],
    pub(crate) string: Option<String>,
    pub(crate) list: Option<String>,
    /// `(syntax, context)` where an empty `syntax` means the enclosing syntax.
    pub(crate) included: Option<(String, String)>,
    pub(crate) attribute: u8,
    pub(crate) flags: u8,
    pub(crate) column: Option<u64>,
    pub(crate) delimiters: Option<[String; 2]>,
    pub(crate) switch: ParsedSwitch,
    pub(crate) children: Vec<ParsedRule>,
}

#[derive(Clone)]
pub(crate) struct ParsedContext {
    pub(crate) name: String,
    pub(crate) attribute: u8,
    pub(crate) flags: u8,
    pub(crate) switches: Vec<ParsedSwitch>,
    pub(crate) rules: Vec<ParsedRule>,
}

pub(crate) struct ParsedSyntax {
    pub(crate) flags: u8,
    pub(crate) header_texts: Vec<String>,
    pub(crate) lists: Vec<ParsedList>,
    /// Index 0 is `starting_context`; indices `1..` are sorted by `name`.
    pub(crate) contexts: Vec<ParsedContext>,
}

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

#[allow(dead_code, reason = "used by tests/syntax_pack.rs")]
pub(crate) fn pack_syntax(encoded: &[u8]) -> io::Result<Packed> {
    let mut parsed = parse_encoded("", encoded)?;
    inline_nested_includes(&mut parsed, "");
    pack_parsed(&parsed)
}

pub(crate) fn parse_and_pack_syntax(
    syntax_name: &str,
    encoded: &[u8],
) -> io::Result<(ParsedSyntax, Packed)> {
    let mut parsed = parse_encoded(syntax_name, encoded)?;
    inline_nested_includes(&mut parsed, syntax_name);
    let packed = pack_parsed(&parsed)?;
    Ok((parsed, packed))
}

fn parse_encoded(syntax_name: &str, encoded: &[u8]) -> io::Result<ParsedSyntax> {
    let mut dec = Decoder { rest: encoded };
    let flags = dec.byte()?;
    let metadata = if flags & 1 == 0 { 0 } else { 3 };
    let mut header_texts = Vec::with_capacity(metadata + 2);
    for _ in 0..metadata + 2 {
        header_texts.push(dec.str()?.to_owned());
    }
    let list_count = usize::try_from(dec.number()?).map_err(io::Error::other)?;
    let mut lists = Vec::with_capacity(list_count);
    for _ in 0..list_count {
        let name = dec.str()?.to_owned();
        let items = dec.list()?;
        lists.push(ParsedList { name, items });
    }
    lists.sort_by(|a, b| a.name.cmp(&b.name));

    let ctx_count = usize::try_from(dec.number()?).map_err(io::Error::other)?;
    let mut raw_contexts = Vec::with_capacity(ctx_count);
    for _ in 0..ctx_count {
        raw_contexts.push(dec.context(syntax_name)?);
    }
    if !dec.rest.is_empty() {
        return Err(io::Error::other("an encoded syntax has more data"));
    }
    // Preserve starting_context at index 0, deduplicate keeping last (like NameMap),
    // and sort contexts 1.. alphabetically for zero-alloc binary search at runtime.
    let mut contexts = Vec::with_capacity(raw_contexts.len());
    if !raw_contexts.is_empty() {
        let start_name = raw_contexts[0].name.clone();
        let mut by_name: HashMap<String, ParsedContext> = HashMap::new();
        for ctx in raw_contexts {
            by_name.insert(ctx.name.clone(), ctx);
        }
        if let Some(first) = by_name.remove(&start_name) {
            contexts.push(first);
        }
        let mut rest: Vec<ParsedContext> = by_name.into_values().collect();
        rest.sort_by(|a, b| a.name.cmp(&b.name));
        contexts.extend(rest);
    }
    Ok(ParsedSyntax {
        flags,
        header_texts,
        lists,
        contexts,
    })
}

fn is_same_syntax(other: &str, syntax_name: &str) -> bool {
    other.is_empty() || (!syntax_name.is_empty() && other == syntax_name)
}

fn is_include(rule: &ParsedRule) -> bool {
    rule.tag == 13 || rule.tag == 20
}

fn inline_nested_includes(parsed: &mut ParsedSyntax, syntax_name: &str) {
    let mut pending: Vec<String> = parsed
        .contexts
        .iter()
        .flat_map(|ctx| ctx.rules.iter())
        .filter_map(|rule| {
            let (other, target) = rule.included.as_ref()?;
            let include_attribute = rule.tag == 20 && (rule.flags & 32 != 0);
            if is_same_syntax(other, syntax_name) && !include_attribute {
                Some(target.clone())
            } else {
                None
            }
        })
        .collect();
    pending.sort();
    pending.dedup();
    loop {
        let before = pending.len();
        pending.retain(|name| {
            let Some(rules) = without_includes(parsed, syntax_name, name) else {
                return true;
            };
            if rules.len() <= MAX_INDEXED_RULES
                && let Some(ctx) = parsed.contexts.iter_mut().find(|c| c.name == *name)
            {
                ctx.rules = rules;
            }
            false
        });
        if pending.len() == before {
            return;
        }
    }
}

fn without_includes(
    parsed: &ParsedSyntax,
    syntax_name: &str,
    name: &str,
) -> Option<Vec<ParsedRule>> {
    let ctx = parsed.contexts.iter().find(|c| c.name == name)?;
    let mut rules = Vec::new();
    for rule in &ctx.rules {
        let Some((other, target)) = &rule.included else {
            rules.push(rule.clone());
            continue;
        };
        let included = &parsed.contexts.iter().find(|c| c.name == *target)?.rules;
        let include_attribute = rule.tag == 20 && (rule.flags & 32 != 0);
        if !is_same_syntax(other, syntax_name)
            || include_attribute
            || included.iter().any(is_include)
        {
            return None;
        }
        rules.extend(included.iter().cloned());
    }
    Some(rules)
}

fn pack_parsed(parsed: &ParsedSyntax) -> io::Result<Packed> {
    let mut out = Packed::default();
    put_number(&mut out.code, u64::from(parsed.flags))?;
    for text in &parsed.header_texts {
        put_text(&mut out.text, text)?;
    }

    put_number(&mut out.code, parsed.lists.len() as u64)?;
    let mut list_positions: HashMap<&str, u64> = HashMap::with_capacity(parsed.lists.len());
    for (idx, list) in parsed.lists.iter().enumerate() {
        put_text(&mut out.text, &list.name)?;
        list_positions.insert(list.name.as_str(), idx as u64 + 1);
        let list_flags = pack_list(&mut out.words, &list.items)?;
        put_number(&mut out.code, list_flags)?;
    }

    put_number(&mut out.code, parsed.contexts.len() as u64)?;
    let mut ctx_positions: HashMap<&str, u64> = HashMap::with_capacity(parsed.contexts.len());
    for (idx, ctx) in parsed.contexts.iter().enumerate() {
        put_text(&mut out.text, &ctx.name)?;
        ctx_positions.insert(ctx.name.as_str(), idx as u64 + 1);
    }

    let mut per_ctx: Vec<[String; 4]> = Vec::with_capacity(parsed.contexts.len());
    for ctx in &parsed.contexts {
        let mut streams = [String::new(), String::new(), String::new(), String::new()];
        pack_context(ctx, &list_positions, &ctx_positions, &mut streams)?;
        per_ctx.push(streams);
    }

    for streams in &per_ctx {
        for s in streams {
            put_number(&mut out.code, s.len() as u64)?;
        }
    }
    for [c_text, c_code, c_chars, c_targets] in per_ctx {
        out.text.push_str(&c_text);
        out.code.push_str(&c_code);
        out.chars.push_str(&c_chars);
        out.targets.push_str(&c_targets);
    }
    Ok(out)
}

fn pack_list(words_out: &mut String, items: &[ParsedListItem]) -> io::Result<u64> {
    let mut is_sorted = true;
    let mut is_ascii_lower = true;
    let mut prev: Option<&str> = None;
    for item in items {
        match item {
            ParsedListItem::Word(word) => {
                check_word(word)?;
                if let Some(p) = prev
                    && p >= word.as_str()
                {
                    is_sorted = false;
                }
                if !word.bytes().all(|b| b < 128 && !b.is_ascii_uppercase()) {
                    is_ascii_lower = false;
                }
                prev = Some(word.as_str());
            }
            ParsedListItem::Include { syntax, list } => {
                let name = target(syntax, list);
                check_word(&name)?;
                is_sorted = false;
                is_ascii_lower = false;
            }
        }
    }
    let mut flags = 0u64;
    if is_sorted {
        flags |= LIST_FLAG_SORTED;
        if is_ascii_lower {
            flags |= LIST_FLAG_ASCII_LOWER;
        }
    }
    let mut last = "";
    let mut words_since_restart = 0usize;
    let mut bytes_since_restart = 0usize;
    for item in items {
        match item {
            ParsedListItem::Word(word) => {
                if is_sorted
                    && (words_since_restart >= RESTART_WORDS
                        || bytes_since_restart >= RESTART_BYTES)
                {
                    last = "";
                    words_since_restart = 0;
                    bytes_since_restart = 0;
                }
                let before = words_out.len();
                put_word(words_out, last, word)?;
                if last.is_empty() {
                    words_since_restart = 1;
                    bytes_since_restart = words_out.len() - before;
                } else {
                    words_since_restart += 1;
                    bytes_since_restart += words_out.len() - before;
                }
                last = word.as_str();
            }
            ParsedListItem::Include { syntax, list } => {
                let name = target(syntax, list);
                words_out.push(INCLUDED_LIST);
                words_out.push_str(&name);
                last = "";
                words_since_restart = 0;
                bytes_since_restart = 0;
            }
        }
    }
    words_out.push('\0');
    Ok(flags)
}

fn put_word(out: &mut String, last: &str, word: &str) -> io::Result<()> {
    check_word(word)?;
    let shared = word
        .char_indices()
        .map(|(at, c)| at + c.len_utf8())
        .take_while(|&end| end <= MAX_SHARED && last.get(..end) == word.get(..end))
        .last()
        .unwrap_or(0);
    put_number(out, shared as u64 + 1)?;
    out.push_str(&word[shared..]);
    Ok(())
}

fn pack_context(
    ctx: &ParsedContext,
    lists: &HashMap<&str, u64>,
    contexts: &HashMap<&str, u64>,
    out: &mut [String; 4],
) -> io::Result<()> {
    put_number(&mut out[1], u64::from(ctx.flags))?;
    put_number(&mut out[1], u64::from(ctx.attribute))?;
    for sw in &ctx.switches {
        pack_switch(sw, contexts, out)?;
    }
    pack_rules(&ctx.rules, lists, contexts, out)
}

fn pack_rules(
    rules: &[ParsedRule],
    lists: &HashMap<&str, u64>,
    contexts: &HashMap<&str, u64>,
    out: &mut [String; 4],
) -> io::Result<()> {
    for rule in rules {
        pack_rule(rule, lists, contexts, out)?;
    }
    put_number(&mut out[1], 0)
}

fn pack_rule(
    rule: &ParsedRule,
    lists: &HashMap<&str, u64>,
    contexts: &HashMap<&str, u64>,
    out: &mut [String; 4],
) -> io::Result<()> {
    put_number(&mut out[1], u64::from(rule.tag) + 1)?;
    if rule.tag == 13 {
        let Some((syn, ctx)) = &rule.included else {
            return Err(io::Error::other("tag 13 without included target"));
        };
        let name = target(syn, ctx);
        return pack_target(&name, contexts, out);
    }
    pack_switch(&rule.switch, contexts, out)?;
    put_number(&mut out[1], u64::from(rule.flags))?;
    put_number(&mut out[1], u64::from(rule.attribute))?;
    if let Some([added, removed]) = &rule.delimiters {
        put_text(&mut out[0], added)?;
        put_text(&mut out[0], removed)?;
    }
    for c in rule.chars.into_iter().flatten() {
        put_number(&mut out[2], c)?;
    }
    if let Some(text) = &rule.string {
        put_text(&mut out[0], text)?;
    }
    if let Some(name) = &rule.list {
        let position = lists.get(name.as_str()).copied().unwrap_or(0);
        put_number(&mut out[1], position)?;
        if position == 0 {
            put_text(&mut out[0], name)?;
        }
    }
    if let Some((syn, ctx)) = &rule.included {
        let name = target(syn, ctx);
        pack_target(&name, contexts, out)?;
    }
    if let Some(column) = rule.column {
        put_number(&mut out[1], column)?;
    }
    if rule.flags & 64 != 0 {
        pack_rules(&rule.children, lists, contexts, out)?;
    }
    Ok(())
}

fn pack_switch(
    sw: &ParsedSwitch,
    contexts: &HashMap<&str, u64>,
    out: &mut [String; 4],
) -> io::Result<()> {
    if sw.targets.len() > 7 {
        return Err(io::Error::other("a switch has more than 7 targets"));
    }
    put_number(&mut out[1], sw.pops * 8 + sw.targets.len() as u64)?;
    for name in &sw.targets {
        pack_target(name, contexts, out)?;
    }
    Ok(())
}

fn pack_target(name: &str, contexts: &HashMap<&str, u64>, out: &mut [String; 4]) -> io::Result<()> {
    let position = contexts.get(name).copied().unwrap_or(0);
    put_number(&mut out[3], position)?;
    if position == 0 {
        put_text(&mut out[0], name)?;
    }
    Ok(())
}

struct Decoder<'a> {
    rest: &'a [u8],
}

impl<'a> Decoder<'a> {
    fn list(&mut self) -> io::Result<Vec<ParsedListItem>> {
        let mut items = Vec::new();
        match self.byte()? {
            0 => {
                let words = self.str()?;
                for word in words.split('\0').filter(|_| !words.is_empty()) {
                    items.push(ParsedListItem::Word(word.to_owned()));
                }
            }
            _ => {
                let count = usize::try_from(self.number()?).map_err(io::Error::other)?;
                items.reserve(count);
                for _ in 0..count {
                    if self.byte()? == 0 {
                        items.push(ParsedListItem::Word(self.str()?.to_owned()));
                    } else {
                        let syntax = self.str()?.to_owned();
                        let list = self.str()?.to_owned();
                        items.push(ParsedListItem::Include { syntax, list });
                    }
                }
            }
        }
        Ok(items)
    }

    fn context(&mut self, syntax_name: &str) -> io::Result<ParsedContext> {
        let name = self.str()?.to_owned();
        let attribute = self.byte()?;
        let flags = self.byte()?;
        let switch_count = 1 + usize::from((flags >> 2) & 1) + usize::from((flags >> 3) & 1);
        let mut switches = Vec::with_capacity(switch_count);
        for _ in 0..switch_count {
            switches.push(self.switch()?);
        }
        let rules = self.rules(syntax_name)?;
        Ok(ParsedContext {
            name,
            attribute,
            flags,
            switches,
            rules,
        })
    }

    fn rules(&mut self, syntax_name: &str) -> io::Result<Vec<ParsedRule>> {
        let count = usize::try_from(self.number()?).map_err(io::Error::other)?;
        let mut out = Vec::with_capacity(count);
        for _ in 0..count {
            out.push(self.rule(syntax_name)?);
        }
        Ok(out)
    }

    fn rule(&mut self, syntax_name: &str) -> io::Result<ParsedRule> {
        let tag = self.byte()?;
        if tag == 13 {
            let raw = self.str()?;
            let included = match raw.split_once("##") {
                Some((ctx, syn)) => (
                    if syn == syntax_name {
                        String::new()
                    } else {
                        syn.to_owned()
                    },
                    ctx.to_owned(),
                ),
                None => (String::new(), raw.to_owned()),
            };
            return Ok(ParsedRule {
                tag,
                chars: [None; 2],
                string: None,
                list: None,
                included: Some(included),
                attribute: 0,
                flags: 0,
                column: None,
                delimiters: None,
                switch: ParsedSwitch {
                    pops: 0,
                    targets: Vec::new(),
                },
                children: Vec::new(),
            });
        }
        let mut chars = [None; 2];
        let mut string = None;
        let mut list = None;
        let mut included = None;
        match tag {
            0 | 8 => chars[0] = Some(self.number()?),
            1 | 14 => chars = [Some(self.number()?), Some(self.number()?)],
            2..=5 | 19 => string = Some(self.str()?.to_owned()),
            6 | 7 => list = Some(self.str()?.to_owned()),
            20 => {
                let syn = self.str()?;
                let ctx = self.str()?;
                included = Some((
                    if syn == syntax_name {
                        String::new()
                    } else {
                        syn.to_owned()
                    },
                    ctx.to_owned(),
                ));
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
            Some([self.str()?.to_owned(), self.str()?.to_owned()])
        };
        let switch = self.switch()?;
        let children = if flags & 64 != 0 {
            self.rules(syntax_name)?
        } else {
            Vec::new()
        };
        Ok(ParsedRule {
            tag,
            chars,
            string,
            list,
            included,
            attribute,
            flags,
            column,
            delimiters,
            switch,
            children,
        })
    }

    fn switch(&mut self) -> io::Result<ParsedSwitch> {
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
        Ok(ParsedSwitch { pops, targets })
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

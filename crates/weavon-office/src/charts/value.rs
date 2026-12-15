//! The value tree of a chart block, read from JSON or from a YAML subset.
//!
//! The YAML subset has block mappings and sequences, flow collections that
//! can span lines, plain, double-quoted and single-quoted scalars, and
//! comments. It has no anchors, tags, block scalars or documents.

use std::collections::HashSet;

use weavon_ast::json::{JsonKind, JsonTape, JsonValue};

use super::model::ChartError;

/// The deepest nesting of collections that a chart block can have.
pub(crate) const MAX_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Val {
    Null,
    /// An unquoted scalar, such as a number, a boolean or a word.
    Plain(String),
    /// A quoted scalar.
    Text(String),
    Seq(Vec<Val>),
    Map(Vec<(String, Val)>),
}

impl Val {
    pub(crate) fn get(&self, key: &str) -> Option<&Val> {
        match self {
            Val::Map(entries) => entries
                .iter()
                .find(|(name, _)| name == key)
                .map(|(_, value)| value),
            _ => None,
        }
    }

    pub(crate) fn get_any(&self, keys: &[&str]) -> Option<&Val> {
        keys.iter().find_map(|key| self.get(key))
    }

    pub(crate) fn as_text(&self) -> Option<&str> {
        match self {
            Val::Plain(text) | Val::Text(text) => Some(text),
            _ => None,
        }
    }

    pub(crate) fn as_seq(&self) -> Option<&[Val]> {
        match self {
            Val::Seq(items) => Some(items),
            _ => None,
        }
    }

    pub(crate) fn as_map(&self) -> Option<&[(String, Val)]> {
        match self {
            Val::Map(entries) => Some(entries),
            _ => None,
        }
    }

    /// Returns the number of a plain scalar. A YAML `.nan` or `.inf` and a
    /// number too large for `f64` give a value that is not finite, which
    /// the check of the chart names with its series and point.
    pub(crate) fn as_f64(&self) -> Option<f64> {
        let Val::Plain(text) = self else {
            return None;
        };
        let text = text.trim();
        let unsigned = text.trim_start_matches(['+', '-']);
        if unsigned.eq_ignore_ascii_case(".nan") {
            return Some(f64::NAN);
        }
        if unsigned.eq_ignore_ascii_case(".inf") {
            return Some(if text.starts_with('-') {
                f64::NEG_INFINITY
            } else {
                f64::INFINITY
            });
        }
        text.parse().ok()
    }

    pub(crate) fn as_bool(&self) -> Option<bool> {
        match self.as_text()?.trim().to_ascii_lowercase().as_str() {
            "true" | "yes" | "on" => Some(true),
            "false" | "no" | "off" => Some(false),
            _ => None,
        }
    }
}

fn too_deep() -> ChartError {
    ChartError::limit(format!(
        "The chart block nests more than {MAX_DEPTH} levels"
    ))
}

/// The entries of one mapping while it is read. The set of keys finds a key
/// that occurs twice without a scan of the earlier entries.
#[derive(Default)]
struct Entries {
    list: Vec<(String, Val)>,
    keys: HashSet<String>,
}

impl Entries {
    fn push(&mut self, key: String, value: Val) -> Result<(), ChartError> {
        if !self.keys.insert(key.clone()) {
            return Err(ChartError::parse(format!(
                "The key {key:?} occurs twice in one mapping"
            )));
        }
        self.list.push((key, value));
        Ok(())
    }

    fn into_map(self) -> Val {
        Val::Map(self.list)
    }
}

/// Reads JSON text with at most `max_values` values.
pub(crate) fn from_json(text: &str, max_values: usize) -> Result<Val, ChartError> {
    let tape = JsonTape::parse_with_max_values(text.as_bytes(), max_values).map_err(|error| {
        if error.is_too_deep() || error.is_too_many_values() {
            ChartError::limit(format!("The JSON of the chart is too large: {error}"))
        } else {
            ChartError::parse(format!("The chart is not valid JSON: {error}"))
        }
    })?;
    json_value(tape.root(), 1)
}

fn json_value(value: JsonValue<'_>, depth: usize) -> Result<Val, ChartError> {
    Ok(match value.kind() {
        JsonKind::Null => Val::Null,
        JsonKind::Bool(flag) => Val::Plain(flag.to_string()),
        JsonKind::Number(raw) => Val::Plain(raw.to_owned()),
        JsonKind::String(text) => Val::Text(text.to_owned()),
        JsonKind::Array | JsonKind::Object if depth > MAX_DEPTH => return Err(too_deep()),
        JsonKind::Array => Val::Seq(
            value
                .items()
                .map(|item| json_value(item, depth + 1))
                .collect::<Result<_, _>>()?,
        ),
        JsonKind::Object => {
            let mut entries = Entries::default();
            for (key, item) in value.entries() {
                entries.push(key.to_owned(), json_value(item, depth + 1)?)?;
            }
            entries.into_map()
        }
    })
}

/// Reads the YAML subset.
pub(crate) fn from_yaml(text: &str) -> Result<Val, ChartError> {
    let mut parser = Parser {
        lines: lines(text)?,
        at: 0,
    };
    let Some(first) = parser.lines.first() else {
        return Err(ChartError::parse("The chart block is empty"));
    };
    let value = parser.block(first.indent, 1)?;
    match parser.lines.get(parser.at) {
        Some(line) => Err(ChartError::parse(format!(
            "Line {} of the chart block has an indentation that does not fit",
            line.number
        ))),
        None => Ok(value),
    }
}

struct Line {
    indent: usize,
    text: String,
    number: usize,
}

/// Returns the characters of `text` that are outside quoted scalars, with
/// their byte offsets. A quote opens a scalar only where a token starts.
fn plain_chars(text: &str) -> Vec<(usize, char)> {
    let mut out = Vec::new();
    let mut quote: Option<char> = None;
    let mut previous: Option<char> = None;
    let mut chars = text.char_indices().peekable();
    while let Some((at, ch)) = chars.next() {
        match quote {
            Some('"') if ch == '\\' => {
                chars.next();
            }
            Some('\'') if ch == '\'' && chars.peek().is_some_and(|(_, next)| *next == '\'') => {
                chars.next();
            }
            Some(open) if ch == open => quote = None,
            Some(_) => {}
            None if matches!(ch, '"' | '\'')
                && previous
                    .is_none_or(|before| before.is_whitespace() || "[{,:".contains(before)) =>
            {
                quote = Some(ch);
            }
            None => out.push((at, ch)),
        }
        previous = Some(ch);
    }
    out
}

fn strip_comment(text: &str) -> &str {
    let bytes = text.as_bytes();
    let comment = plain_chars(text).into_iter().find(|&(at, ch)| {
        ch == '#' && (at == 0 || bytes.get(at - 1).is_some_and(u8::is_ascii_whitespace))
    });
    match comment {
        Some((at, _)) => text.get(..at).unwrap_or(text),
        None => text,
    }
    .trim_end()
}

/// Returns the text after the sequence dashes and the key of a line.
fn value_part(text: &str) -> &str {
    let mut rest = text;
    while let Some(after) = rest
        .strip_prefix('-')
        .filter(|after| after.starts_with(' '))
    {
        rest = after.trim_start();
    }
    match split_key(rest) {
        Some((_, value)) => value,
        None => rest,
    }
}

fn bracket_depth(text: &str) -> isize {
    plain_chars(text)
        .into_iter()
        .map(|(_, ch)| match ch {
            '[' | '{' => 1,
            ']' | '}' => -1,
            _ => 0,
        })
        .sum()
}

fn lines(text: &str) -> Result<Vec<Line>, ChartError> {
    let mut out = Vec::new();
    let mut raw = text.split('\n').enumerate();
    while let Some((index, line)) = raw.next() {
        let line = line.strip_suffix('\r').unwrap_or(line);
        let body = line.trim_start_matches([' ', '\t']);
        let indent = line.get(..line.len() - body.len()).unwrap_or_default();
        let content = strip_comment(body);
        if content.is_empty() {
            continue;
        }
        if indent.contains('\t') {
            return Err(ChartError::parse(format!(
                "Line {} of the chart block has a tab in its indentation",
                index + 1
            )));
        }
        let mut content = content.to_owned();
        let value = value_part(&content).trim_start();
        if value.starts_with(['[', '{']) {
            let mut depth = bracket_depth(value);
            while depth > 0 {
                let Some((_, next)) = raw.next() else { break };
                let next = strip_comment(next.trim());
                depth += bracket_depth(next);
                content.push(' ');
                content.push_str(next);
            }
        }
        out.push(Line {
            indent: indent.len(),
            text: content,
            number: index + 1,
        });
    }
    Ok(out)
}

/// Splits `key: value` at the first colon outside quotes and brackets that
/// a space or the end follows. A flow collection is not a key.
fn split_key(text: &str) -> Option<(&str, &str)> {
    if text.starts_with(['[', '{']) {
        return None;
    }
    let mut depth = 0_isize;
    for (at, ch) in plain_chars(text) {
        match ch {
            '[' | '{' => depth += 1,
            ']' | '}' => depth -= 1,
            ':' if depth == 0 => {
                let after = text.get(at + 1..)?;
                if after.is_empty() || after.starts_with(' ') {
                    return Some((text.get(..at)?.trim_end(), after.trim_start()));
                }
            }
            _ => {}
        }
    }
    None
}

fn is_item(text: &str) -> bool {
    text == "-" || text.starts_with("- ")
}

fn key_text(raw: &str) -> Result<String, ChartError> {
    if raw.starts_with(['"', '\'']) {
        let mut cursor = Cursor::new(raw);
        let key = cursor.quoted()?;
        cursor.end()?;
        Ok(key)
    } else {
        Ok(raw.to_owned())
    }
}

struct Parser {
    lines: Vec<Line>,
    at: usize,
}

impl Parser {
    fn block(&mut self, indent: usize, depth: usize) -> Result<Val, ChartError> {
        if depth > MAX_DEPTH {
            return Err(too_deep());
        }
        match self.lines.get(self.at) {
            Some(line) if is_item(&line.text) => self.seq(indent, depth),
            Some(line) if split_key(&line.text).is_none() => {
                let value = scalar_or_flow(&line.text, depth)?;
                self.at += 1;
                Ok(value)
            }
            _ => self.map(indent, depth),
        }
    }

    fn map(&mut self, indent: usize, depth: usize) -> Result<Val, ChartError> {
        let mut entries = Entries::default();
        while let Some(line) = self.lines.get(self.at).filter(|line| line.indent == indent) {
            let number = line.number;
            let pair = (!is_item(&line.text))
                .then(|| split_key(&line.text))
                .flatten();
            let Some((key, rest)) = pair else {
                return Err(ChartError::parse(format!(
                    "Line {number} of the chart block is not a key and a value"
                )));
            };
            let key = key_text(key)?;
            let rest = rest.to_owned();
            self.at += 1;
            let value = if rest.is_empty() {
                self.nested(indent, depth)?
            } else {
                scalar_or_flow(&rest, depth)?
            };
            entries.push(key, value)?;
        }
        Ok(entries.into_map())
    }

    /// The value of a key with no text after its colon. The value is the
    /// deeper lines, a sequence at the column of the key, or null.
    fn nested(&mut self, indent: usize, depth: usize) -> Result<Val, ChartError> {
        match self.lines.get(self.at) {
            Some(next) if next.indent > indent => self.block(next.indent, depth + 1),
            Some(next) if next.indent == indent && is_item(&next.text) => {
                self.seq(indent, depth + 1)
            }
            _ => Ok(Val::Null),
        }
    }

    fn seq(&mut self, indent: usize, depth: usize) -> Result<Val, ChartError> {
        if depth > MAX_DEPTH {
            return Err(too_deep());
        }
        let mut items = Vec::new();
        while let Some(line) = self
            .lines
            .get(self.at)
            .filter(|line| line.indent == indent && is_item(&line.text))
        {
            let after = line.text.get(1..).unwrap_or_default();
            let rest = after.trim_start().to_owned();
            let column = indent + 1 + after.len() - rest.len();
            let value = if rest.is_empty() {
                self.at += 1;
                match self.lines.get(self.at) {
                    Some(next) if next.indent > indent => self.block(next.indent, depth + 1)?,
                    _ => Val::Null,
                }
            } else if is_item(&rest) || split_key(&rest).is_some() {
                if let Some(line) = self.lines.get_mut(self.at) {
                    line.text = rest;
                    line.indent = column;
                }
                self.block(column, depth + 1)?
            } else {
                self.at += 1;
                scalar_or_flow(&rest, depth + 1)?
            };
            items.push(value);
        }
        Ok(Val::Seq(items))
    }
}

fn scalar_or_flow(text: &str, depth: usize) -> Result<Val, ChartError> {
    let mut cursor = Cursor::new(text);
    let value = cursor.flow(depth, Stop::Value)?;
    cursor.end()?;
    Ok(value)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Stop {
    /// The whole rest of the line.
    Value,
    /// A value in a flow collection.
    Item,
    /// A key in a flow mapping.
    Key,
}

struct Cursor<'t> {
    text: &'t str,
    at: usize,
}

impl<'t> Cursor<'t> {
    fn new(text: &'t str) -> Self {
        Cursor { text, at: 0 }
    }

    fn rest(&self) -> &'t str {
        self.text.get(self.at..).unwrap_or_default()
    }

    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }

    fn skip_space(&mut self) {
        let rest = self.rest();
        self.at += rest.len() - rest.trim_start().len();
    }

    fn bump(&mut self, ch: char) {
        self.at += ch.len_utf8();
    }

    fn end(&mut self) -> Result<(), ChartError> {
        self.skip_space();
        match self.rest() {
            "" => Ok(()),
            rest => Err(ChartError::parse(format!(
                "The chart block has unexpected text {rest:?}"
            ))),
        }
    }

    fn expect(&mut self, wanted: char) -> Result<(), ChartError> {
        self.skip_space();
        match self.peek() {
            Some(ch) if ch == wanted => {
                self.bump(ch);
                Ok(())
            }
            _ => Err(ChartError::parse(format!(
                "The chart block has no {wanted:?} before {:?}",
                self.rest()
            ))),
        }
    }

    fn flow(&mut self, depth: usize, stop: Stop) -> Result<Val, ChartError> {
        self.skip_space();
        match self.peek() {
            Some('[' | '{') if depth > MAX_DEPTH => Err(too_deep()),
            Some('[') => {
                self.bump('[');
                let mut items = Vec::new();
                if !self.empty(']') {
                    loop {
                        items.push(self.flow(depth + 1, Stop::Item)?);
                        if self.after_item(']')? {
                            break;
                        }
                    }
                }
                Ok(Val::Seq(items))
            }
            Some('{') => {
                self.bump('{');
                let mut entries = Entries::default();
                if !self.empty('}') {
                    loop {
                        let key = match self.flow(depth + 1, Stop::Key)? {
                            Val::Plain(key) | Val::Text(key) => key,
                            _ => return Err(ChartError::parse("A flow mapping has an empty key")),
                        };
                        self.expect(':')?;
                        let value = self.flow(depth + 1, Stop::Item)?;
                        entries.push(key, value)?;
                        if self.after_item('}')? {
                            break;
                        }
                    }
                }
                Ok(entries.into_map())
            }
            Some('"' | '\'') => Ok(Val::Text(self.quoted()?)),
            _ => Ok(self.plain(stop)),
        }
    }

    /// Returns true and reads `closing` when it comes next.
    fn empty(&mut self, closing: char) -> bool {
        self.skip_space();
        let found = self.peek() == Some(closing);
        if found {
            self.bump(closing);
        }
        found
    }

    /// Reads the separator after an item of a flow collection. Returns
    /// true at the closing bracket.
    fn after_item(&mut self, closing: char) -> Result<bool, ChartError> {
        if self.empty(closing) {
            return Ok(true);
        }
        if self.peek() == Some(',') {
            self.bump(',');
            return Ok(self.empty(closing));
        }
        Err(ChartError::parse(format!(
            "A flow collection of the chart block does not end with {closing:?}"
        )))
    }

    fn plain(&mut self, stop: Stop) -> Val {
        let rest = self.rest();
        let end = match stop {
            Stop::Value => rest.len(),
            Stop::Item => rest.find([',', ']', '}']).unwrap_or(rest.len()),
            Stop::Key => rest.find([':', ',', ']', '}']).unwrap_or(rest.len()),
        };
        let text = rest.get(..end).unwrap_or_default().trim();
        self.at += end;
        if text.is_empty() || matches!(text, "~" | "null" | "Null" | "NULL") {
            Val::Null
        } else {
            Val::Plain(text.to_owned())
        }
    }

    fn quoted(&mut self) -> Result<String, ChartError> {
        let unclosed = || ChartError::parse("A quoted text of the chart block does not end");
        let quote = self.peek().ok_or_else(unclosed)?;
        self.bump(quote);
        let mut out = String::new();
        let mut chars = self.rest().char_indices();
        while let Some((at, ch)) = chars.next() {
            match ch {
                '\'' if quote == '\'' => {
                    if self
                        .rest()
                        .get(at + 1..)
                        .is_some_and(|after| after.starts_with('\''))
                    {
                        chars.next();
                        out.push('\'');
                    } else {
                        self.at += at + 1;
                        return Ok(out);
                    }
                }
                '"' if quote == '"' => {
                    self.at += at + 1;
                    return Ok(out);
                }
                '\\' if quote == '"' => {
                    let (_, code) = chars.next().ok_or_else(unclosed)?;
                    match code {
                        '"' | '\\' | '/' => out.push(code),
                        'n' => out.push('\n'),
                        't' => out.push('\t'),
                        'r' => out.push('\r'),
                        'u' => out.push(unicode_escape(&mut chars)?),
                        other => {
                            return Err(ChartError::parse(format!(
                                "A quoted text of the chart block has the unknown escape \\{other}"
                            )));
                        }
                    }
                }
                _ => out.push(ch),
            }
        }
        Err(unclosed())
    }
}

fn hex4(chars: &mut std::str::CharIndices<'_>) -> Result<u32, ChartError> {
    let digits: String = chars.by_ref().take(4).map(|(_, ch)| ch).collect();
    if digits.len() != 4 {
        return Err(ChartError::parse(
            "A \\u escape of the chart block has no four hex digits",
        ));
    }
    u32::from_str_radix(&digits, 16)
        .map_err(|_| ChartError::parse("A \\u escape of the chart block has no four hex digits"))
}

fn unicode_escape(chars: &mut std::str::CharIndices<'_>) -> Result<char, ChartError> {
    let bad = || ChartError::parse("A \\u escape of the chart block is not a character");
    let first = hex4(chars)?;
    let code = if (0xD800..0xDC00).contains(&first) {
        if !matches!(
            (chars.next(), chars.next()),
            (Some((_, '\\')), Some((_, 'u')))
        ) {
            return Err(bad());
        }
        let second = hex4(chars)?;
        if !(0xDC00..0xE000).contains(&second) {
            return Err(bad());
        }
        0x10000 + ((first - 0xD800) << 10) + (second - 0xDC00)
    } else {
        first
    };
    char::from_u32(code).ok_or_else(bad)
}

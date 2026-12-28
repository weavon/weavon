use std::borrow::Cow;
use std::cell::Cell;
use std::ops::Range;

use weavon_ast::json::write_escaped_str;
use weavon_plugin_kit::doc::copy;
use weavon_plugin_kit::work::{can_hold, check_fuel, push, push_text};
use weavon_plugin_sdk::{Failure, fueled, has_room, proceed};

pub(crate) const MAX_DEPTH: usize = 48;

/// An alias copies the text of its anchor, so the JSON text can be longer
/// than the YAML text.
pub(crate) const MAX_JSON_BYTES: usize = 4 << 20;

/// The room for the marks and the `null` that one node writes around its text.
const MARK_BYTES: usize = 16;

type Result<T> = std::result::Result<T, Failure>;

pub(crate) fn to_json(text: &str) -> Result<String> {
    let mut reader = Reader {
        text,
        at: 0,
        steps: Cell::new(0),
        line_start: 0,
        column: None,
        out: String::new(),
        anchors: Vec::new(),
        depth: 0,
    };
    reader.keep_room(text.len())?;
    reader.document()?;
    Ok(reader.out)
}

#[derive(Default)]
struct Properties<'t> {
    anchor: Option<&'t str>,
    is_text: bool,
}

struct Anchor<'t> {
    name: &'t str,
    start: usize,
    end: Option<usize>,
}

struct Reader<'t> {
    text: &'t str,
    at: usize,
    /// The small steps of the reader after the last question to the host.
    steps: Cell<usize>,
    line_start: usize,
    column: Option<usize>,
    out: String,
    anchors: Vec<Anchor<'t>>,
    depth: usize,
}

fn is_blank(byte: Option<u8>) -> bool {
    matches!(byte, None | Some(b' ' | b'\t' | b'\n'))
}

fn is_flow_mark(byte: u8) -> bool {
    matches!(byte, b',' | b'[' | b']' | b'{' | b'}')
}

/// A plain scalar cannot start with one of these bytes.
fn is_reserved(byte: u8) -> bool {
    is_flow_mark(byte) || matches!(byte, b'%' | b'@' | b'`' | b'#')
}

fn is_json_number(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text);
    let (mantissa, exponent) = match digits.split_once(['e', 'E']) {
        Some((mantissa, exponent)) => (mantissa, Some(exponent)),
        None => (digits, None),
    };
    let (whole, fraction) = match mantissa.split_once('.') {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (mantissa, None),
    };
    let all_digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    all_digits(whole)
        && (whole == "0" || !whole.starts_with('0'))
        && fraction.is_none_or(all_digits)
        && exponent.is_none_or(|text| all_digits(text.strip_prefix(['+', '-']).unwrap_or(text)))
}

/// The number of bytes that a search reads between two questions to the host. The
/// fuel that is always left is sufficient for them.
const ASKED_STEPS: usize = 4 << 10;

/// The largest text that does not ask for its own fuel. The room for its JSON has this
/// fuel in its steps.
const SHORT_BYTES: usize = 128;

impl<'t> Reader<'t> {
    /// Adds small steps, and asks the host after some of them.
    fn has_fuel_for(&self, steps: usize) -> bool {
        let steps = self.steps.get() + steps;
        if steps < ASKED_STEPS {
            self.steps.set(steps);
            return true;
        }
        let has_fuel = proceed(0);
        // Without fuel, the subsequent steps ask again and get the same answer.
        self.steps.set(if has_fuel { 0 } else { ASKED_STEPS });
        has_fuel
    }

    fn byte(&self, at: usize) -> Option<u8> {
        self.text.as_bytes().get(at).copied()
    }

    fn peek(&self) -> Option<u8> {
        self.byte(self.at)
    }

    fn slice(&self, range: Range<usize>) -> &'t str {
        self.text.get(range).unwrap_or_default()
    }

    /// The first place from `at` with a byte that `stop` names. Without this byte, and
    /// without fuel, this is the end of the text.
    fn find(&self, at: usize, stop: impl Fn(u8) -> bool) -> usize {
        const STEPS_PER_SEARCH: usize = 32;
        const STEPS_PER_BYTE: usize = 16;
        let rest = self.text.as_bytes().get(at..).unwrap_or_default();
        if rest.first().is_none_or(|&b| stop(b)) {
            let has_fuel = self.has_fuel_for(STEPS_PER_BYTE);
            return if has_fuel { at } else { at + rest.len() };
        }
        let mut start = at;
        for part in rest.chunks(ASKED_STEPS) {
            let found = part.iter().position(|&b| stop(b));
            if !self.has_fuel_for(found.unwrap_or(part.len()) + STEPS_PER_SEARCH) {
                break;
            }
            if let Some(found) = found {
                return start + found;
            }
            start += part.len();
        }
        at + rest.len()
    }

    /// Makes room for `len` more bytes of JSON text.
    fn keep_room(&mut self, len: usize) -> Result<()> {
        const STEPS: usize = 32;
        const STEPS_PER_BYTE: usize = 2;
        let steps = STEPS + len * STEPS_PER_BYTE;
        if self.out.capacity() - self.out.len() >= len && self.has_fuel_for(steps) {
            return Ok(());
        }
        check_fuel(0)?;
        let has_room = has_room(self.out.try_reserve(len));
        has_room.then_some(()).ok_or(Failure::Limit)
    }

    fn write_text(&mut self, text: &str) -> Result<()> {
        const UNITS_PER_BYTE: u64 = 60;
        const UNITS_PER_ESCAPE: u64 = 180;
        const ESCAPE: &str = "\\u0000";
        if text.len() <= SHORT_BYTES {
            self.keep_room(text.len() * ESCAPE.len() + 2)?;
            write_escaped_str(&mut self.out, text);
            return Ok(());
        }
        check_fuel(text.len() as u64 * UNITS_PER_BYTE)?;
        let is_escaped = |byte: &u8| *byte < b' ' || matches!(byte, b'"' | b'\\' | 0x7F);
        let escapes = text.bytes().filter(is_escaped).count();
        check_fuel(text.len() as u64 * UNITS_PER_BYTE + escapes as u64 * UNITS_PER_ESCAPE)?;
        let room = text.len() + escapes * ESCAPE.len() + 2;
        self.keep_room(room)?;
        // A text with an escape has a copy, which grows.
        if escapes > 0 && !can_hold(2 * room) {
            return Err(Failure::Limit);
        }
        write_escaped_str(&mut self.out, text);
        Ok(())
    }

    fn line_end(&self, at: usize) -> usize {
        self.find(at, |b| b == b'\n')
    }

    fn skip_blanks(&mut self) {
        self.at = self.find(self.at, |b| b != b' ' && b != b'\t');
    }

    fn is_at_line_end(&self) -> bool {
        matches!(self.peek(), None | Some(b'\n' | b'#'))
    }

    fn is_at_item(&self) -> bool {
        self.peek() == Some(b'-') && is_blank(self.byte(self.at + 1))
    }

    fn is_marker(&self, at: usize) -> bool {
        matches!(self.slice(at..at + 3), "---" | "...") && is_blank(self.byte(at + 3))
    }

    fn next_line(&mut self) -> Result<()> {
        loop {
            let start = self.at;
            let at = self.find(start, |b| b != b' ');
            self.line_start = start;
            self.column = None;
            match self.byte(at) {
                None => return Ok(()),
                Some(b'\n') => self.at = at + 1,
                Some(b'#') => self.at = (self.line_end(at) + 1).min(self.text.len()),
                Some(b'\t') => {
                    self.skip_blanks();
                    if !self.is_at_line_end() {
                        return Err(Failure::Malformed);
                    }
                    self.at = (self.line_end(self.at) + 1).min(self.text.len());
                }
                Some(_) => {
                    if at > start || !self.is_marker(at) {
                        self.at = at;
                        self.column = Some(at - start);
                    }
                    return Ok(());
                }
            }
        }
    }

    fn end_line(&mut self) -> Result<()> {
        self.skip_blanks();
        if !self.is_at_line_end() {
            return Err(Failure::Malformed);
        }
        self.at = (self.line_end(self.at) + 1).min(self.text.len());
        self.next_line()
    }

    fn document(&mut self) -> Result<()> {
        self.next_line()?;
        while self.column == Some(0) && self.peek() == Some(b'%') {
            self.at = (self.line_end(self.at) + 1).min(self.text.len());
            self.next_line()?;
        }
        if self.column.is_none() && self.is_marker(self.at) {
            self.at += 3;
            self.end_line()?;
        }
        let column = self.column.ok_or(Failure::Malformed)?;
        self.block_node(None, column)?;
        if self.column.is_some() {
            return Err(Failure::Malformed);
        }
        if self.out.len() > MAX_JSON_BYTES {
            return Err(Failure::Limit);
        }
        Ok(())
    }

    fn enter(&mut self) -> Result<()> {
        self.depth += 1;
        if self.depth > MAX_DEPTH {
            return Err(Failure::Limit);
        }
        Ok(())
    }

    fn block_node(&mut self, parent: Option<usize>, column: usize) -> Result<()> {
        self.keep_room(MARK_BYTES)?;
        let first = self.at;
        let properties = self.properties()?;
        let has_properties = self.at != first;
        let anchor = self.open_anchor(&properties)?;
        if self.is_at_line_end() {
            self.end_line()?;
            match self.column {
                Some(column) if parent.is_none_or(|parent| column > parent) => {
                    self.enter()?;
                    self.block_node(parent, column)?;
                    self.depth -= 1;
                }
                _ => self.write_plain("", properties.is_text)?,
            }
        } else if self.is_at_item() {
            self.sequence(column)?;
        } else if let Some(key) = self.key()? {
            // The properties in the line of a key belong to the key.
            if has_properties {
                return Err(Failure::Malformed);
            }
            self.mapping(column, key)?;
        } else {
            self.inline_node(parent, properties.is_text)?;
        }
        self.close_anchor(anchor);
        Ok(())
    }

    fn mapping(&mut self, column: usize, first: Cow<'t, str>) -> Result<()> {
        self.enter()?;
        let mut key = first;
        let mut open = '{';
        loop {
            self.out.push(open);
            open = ',';
            self.write_text(&key)?;
            self.keep_room(MARK_BYTES)?;
            self.out.push(':');
            self.mapping_value(column)?;
            match self.column {
                Some(next) if next > column => return Err(Failure::Malformed),
                Some(next) if next == column && !self.is_at_item() => {
                    key = self.key()?.ok_or(Failure::Malformed)?;
                }
                _ => break,
            }
        }
        self.out.push('}');
        self.depth -= 1;
        Ok(())
    }

    fn mapping_value(&mut self, column: usize) -> Result<()> {
        self.skip_blanks();
        let properties = self.properties()?;
        let anchor = self.open_anchor(&properties)?;
        if self.is_at_line_end() {
            self.end_line()?;
            match self.column {
                Some(next) if next > column || (next == column && self.is_at_item()) => {
                    self.block_node(Some(column), next)?;
                }
                _ => self.write_plain("", properties.is_text)?,
            }
        } else {
            self.inline_node(Some(column), properties.is_text)?;
        }
        self.close_anchor(anchor);
        Ok(())
    }

    fn sequence(&mut self, column: usize) -> Result<()> {
        self.enter()?;
        let mut open = '[';
        loop {
            self.out.push(open);
            open = ',';
            self.at += 1;
            self.skip_blanks();
            self.block_node(Some(column), self.at - self.line_start)?;
            match self.column {
                Some(next) if next > column => return Err(Failure::Malformed),
                Some(next) if next == column && self.is_at_item() => {}
                _ => break,
            }
        }
        self.out.push(']');
        self.depth -= 1;
        Ok(())
    }

    fn properties(&mut self) -> Result<Properties<'t>> {
        let mut properties = Properties::default();
        while let Some(mark @ (b'&' | b'!')) = self.peek() {
            let start = self.at;
            self.at = self.find(start, |b| {
                matches!(b, b' ' | b'\t' | b'\n') || is_flow_mark(b)
            });
            if mark == b'&' {
                properties.anchor = Some(self.slice(start + 1..self.at));
            } else {
                let tag = self.slice(start..self.at);
                properties.is_text |= !matches!(
                    tag,
                    "!!null" | "!!bool" | "!!int" | "!!float" | "!!seq" | "!!map"
                );
            }
            if !is_blank(self.peek()) {
                return Err(Failure::Malformed);
            }
            self.skip_blanks();
        }
        Ok(properties)
    }

    /// Starts the anchor of a node. An inner node can use the same name, and
    /// then an alias refers to the inner node.
    fn open_anchor(&mut self, properties: &Properties<'t>) -> Result<Option<usize>> {
        let Some(name) = properties.anchor else {
            return Ok(None);
        };
        let anchor = Anchor {
            name,
            start: self.out.len(),
            end: None,
        };
        push(&mut self.anchors, anchor)?;
        Ok(Some(self.anchors.len() - 1))
    }

    fn close_anchor(&mut self, anchor: Option<usize>) {
        if let Some(anchor) = anchor.and_then(|anchor| self.anchors.get_mut(anchor)) {
            anchor.end = Some(self.out.len());
        }
    }

    fn alias(&mut self) -> Result<()> {
        let start = self.at + 1;
        self.at = self.find(start, |b| {
            matches!(b, b' ' | b'\t' | b'\n') || is_flow_mark(b)
        });
        let name = self.slice(start..self.at);
        let is_named = |anchor: &&Anchor<'t>| {
            const UNITS_PER_BYTE: u64 = 10;
            anchor.name.len() == name.len()
                && proceed(name.len() as u64 * UNITS_PER_BYTE)
                && anchor.name == name
        };
        let anchor = fueled(self.anchors.iter().rev()).find(is_named);
        let anchor = anchor.ok_or(Failure::Malformed)?;
        let range = anchor.start..anchor.end.ok_or(Failure::Malformed)?;
        if self.out.len() + range.len() > MAX_JSON_BYTES {
            return Err(Failure::Limit);
        }
        self.keep_room(range.len())?;
        self.out.extend_from_within(range);
        Ok(())
    }

    fn key(&mut self) -> Result<Option<Cow<'t, str>>> {
        let start = self.at;
        let key = match self.peek() {
            Some(b'"' | b'\'') => {
                let end = self.line_end(start);
                let key = self.quoted()?;
                self.skip_blanks();
                if self.at > end || self.peek() != Some(b':') {
                    self.at = start;
                    return Ok(None);
                }
                key
            }
            Some(b'&' | b'!') => return Err(Failure::Malformed),
            Some(b'?') if is_blank(self.byte(start + 1)) => return Err(Failure::Malformed),
            Some(b'|' | b'>' | b'*') | None => return Ok(None),
            Some(first) if is_reserved(first) => return Ok(None),
            Some(_) => {
                let Some(colon) = self.plain_colon(start) else {
                    return Ok(None);
                };
                self.at = colon;
                Cow::Borrowed(self.trimmed(start..colon)?)
            }
        };
        if !is_blank(self.byte(self.at + 1)) {
            self.at = start;
            return Ok(None);
        }
        self.at += 1;
        Ok(Some(key))
    }

    fn plain_colon(&self, start: usize) -> Option<usize> {
        let mut at = start;
        loop {
            at = self.find(at, |b| matches!(b, b':' | b'#' | b'\n'));
            match self.byte(at)? {
                b':' if is_blank(self.byte(at + 1)) => return Some(at),
                b'#' if is_blank(self.byte(at.wrapping_sub(1))) => return None,
                b'\n' => return None,
                _ => at += 1,
            }
        }
    }

    fn inline_node(&mut self, parent: Option<usize>, is_text: bool) -> Result<()> {
        match self.peek() {
            Some(b'"' | b'\'') => {
                let text = self.quoted()?;
                self.write_text(&text)?;
            }
            Some(b'[' | b'{') => self.flow_node()?,
            Some(b'*') => self.alias()?,
            Some(b'|' | b'>') => return self.block_scalar(parent),
            Some(first) if is_reserved(first) || self.is_at_item() => {
                return Err(Failure::Malformed);
            }
            _ => {
                let text = self.plain(parent)?;
                self.write_plain(&text, is_text)?;
            }
        }
        self.end_line()
    }

    fn write_plain(&mut self, text: &str, is_text: bool) -> Result<()> {
        const UNITS_PER_BYTE: u64 = 60;
        if text.len() > SHORT_BYTES {
            check_fuel(text.len() as u64 * UNITS_PER_BYTE)?;
        }
        match text {
            _ if is_text => self.write_text(text)?,
            "" | "~" | "null" | "Null" | "NULL" => self.out.push_str("null"),
            "true" | "True" | "TRUE" => self.out.push_str("true"),
            "false" | "False" | "FALSE" => self.out.push_str("false"),
            _ if is_json_number(text) => {
                self.keep_room(text.len())?;
                self.out.push_str(text);
            }
            _ => self.write_text(text)?,
        }
        Ok(())
    }

    fn plain_line(&mut self) -> Result<&'t str> {
        let start = self.at;
        let mut at = start;
        loop {
            at = self.find(at, |b| matches!(b, b':' | b'#' | b'\n'));
            match self.byte(at) {
                Some(b':') if is_blank(self.byte(at + 1)) => return Err(Failure::Malformed),
                Some(b'#') if at > start && is_blank(self.byte(at - 1)) => break,
                None | Some(b'\n') => break,
                _ => at += 1,
            }
        }
        self.at = at;
        self.trimmed(start..at)
    }

    /// The text in `range` with no blanks at its end.
    fn trimmed(&self, range: Range<usize>) -> Result<&'t str> {
        const UNITS_PER_BYTE: u64 = 35;
        if range.len() > SHORT_BYTES {
            check_fuel(range.len() as u64 * UNITS_PER_BYTE)?;
        }
        Ok(self.slice(range).trim_end())
    }

    fn plain(&mut self, parent: Option<usize>) -> Result<Cow<'t, str>> {
        let mut text = Cow::Borrowed(self.plain_line()?);
        while let Some((breaks, next)) = self.continuation(parent) {
            self.at = next;
            let line = self.plain_line()?;
            fold(&mut text, breaks, line)?;
        }
        Ok(text)
    }

    fn continuation(&self, parent: Option<usize>) -> Option<(usize, usize)> {
        let mut line = self.at;
        let mut breaks = 0;
        while self.byte(line) == Some(b'\n') {
            line += 1;
            breaks += 1;
            let at = self.find(line, |b| b != b' ' && b != b'\t');
            match self.byte(at)? {
                b'\n' => line = at,
                b'#' => return None,
                _ if parent.is_some_and(|parent| at - line <= parent) => return None,
                _ if at == line && self.is_marker(at) => return None,
                _ => return Some((breaks, at)),
            }
        }
        None
    }

    fn block_scalar(&mut self, parent: Option<usize>) -> Result<()> {
        let is_folded = self.peek() == Some(b'>');
        let mut indent = None;
        let mut chomp = None;
        loop {
            self.at += 1;
            match self.peek() {
                Some(mark @ (b'+' | b'-')) if chomp.is_none() => chomp = Some(mark),
                Some(digit @ b'1'..=b'9') if indent.is_none() => {
                    indent = Some(parent.unwrap_or(0) + usize::from(digit - b'0'));
                }
                _ => break,
            }
        }
        self.skip_blanks();
        if !self.is_at_line_end() {
            return Err(Failure::Malformed);
        }
        self.at = (self.line_end(self.at) + 1).min(self.text.len());
        let mut text = String::new();
        let mut breaks = 0;
        let mut was_deeper = false;
        while self.at < self.text.len() && !self.is_marker(self.at) {
            let end = self.line_end(self.at);
            let content = self.find(self.at, |b| b != b' ');
            let spaces = content - self.at;
            let is_empty = content == end;
            if !is_empty && indent.is_none() {
                if parent.is_some_and(|parent| spaces <= parent) {
                    break;
                }
                indent = Some(spaces);
            }
            if !is_empty && indent.is_some_and(|indent| spaces < indent) {
                break;
            }
            let line = self.slice(self.at + spaces.min(indent.unwrap_or(spaces))..end);
            if line.is_empty() {
                breaks += 1;
            } else {
                let is_deeper = line.starts_with([' ', '\t']);
                if text.is_empty() {
                    push_breaks(&mut text, breaks)?;
                } else if is_folded && !is_deeper && !was_deeper {
                    push_fold(&mut text, breaks + 1)?;
                } else {
                    push_breaks(&mut text, breaks + 1)?;
                }
                push_text(&mut text, line)?;
                was_deeper = is_deeper;
                breaks = 0;
            }
            self.at = (end + 1).min(self.text.len());
        }
        let has_text = usize::from(!text.is_empty());
        let end_breaks = match chomp {
            Some(b'-') => 0,
            Some(_) => breaks + has_text,
            None => has_text,
        };
        push_breaks(&mut text, end_breaks)?;
        self.write_text(&text)?;
        self.next_line()
    }

    fn quoted(&mut self) -> Result<Cow<'t, str>> {
        let quote = self.peek().ok_or(Failure::Malformed)?;
        let start = self.at + 1;
        let end = self.find(start, |b| b == quote || b == b'\\' || b == b'\n');
        let is_double = quote == b'"';
        if self.byte(end) == Some(quote) && (is_double || self.byte(end + 1) != Some(quote)) {
            self.at = end + 1;
            return Ok(Cow::Borrowed(self.slice(start..end)));
        }
        let mut text = String::new();
        // The end of the last escape. A line break removes the blanks after it.
        let mut kept = 0;
        self.at = start;
        loop {
            let next = self.find(self.at, |b| b == quote || b == b'\\' || b == b'\n');
            push_text(&mut text, self.slice(self.at..next))?;
            self.at = next + 1;
            match self.byte(next).ok_or(Failure::Malformed)? {
                b'\n' => {
                    let line = text.get(kept..).unwrap_or_default();
                    let length = line.trim_end_matches([' ', '\t']).len();
                    text.truncate(kept + length);
                    let mut breaks = 1;
                    loop {
                        self.skip_blanks();
                        if self.peek() != Some(b'\n') {
                            break;
                        }
                        self.at += 1;
                        breaks += 1;
                    }
                    push_fold(&mut text, breaks)?;
                }
                b'\\' if is_double => {
                    self.escape(&mut text)?;
                    kept = text.len();
                }
                b'\\' => text.push('\\'),
                _ if !is_double && self.peek() == Some(quote) => {
                    self.at += 1;
                    text.push('\'');
                }
                _ => return Ok(Cow::Owned(text)),
            }
        }
    }

    fn escape(&mut self, text: &mut String) -> Result<()> {
        let byte = self.peek().ok_or(Failure::Malformed)?;
        self.at += 1;
        text.push(match byte {
            b'0' => '\0',
            b'a' => '\x07',
            b'b' => '\x08',
            b't' | b'\t' => '\t',
            b'n' => '\n',
            b'v' => '\x0B',
            b'f' => '\x0C',
            b'r' => '\r',
            b'e' => '\x1B',
            b' ' | b'"' | b'/' | b'\\' => char::from(byte),
            b'N' => '\u{85}',
            b'_' => '\u{A0}',
            b'L' => '\u{2028}',
            b'P' => '\u{2029}',
            b'x' => self.hex_char(2)?,
            b'u' => self.hex_char(4)?,
            b'U' => self.hex_char(8)?,
            b'\n' => {
                self.skip_blanks();
                while self.peek() == Some(b'\n') {
                    text.push('\n');
                    self.at += 1;
                    self.skip_blanks();
                }
                return Ok(());
            }
            _ => return Err(Failure::Malformed),
        });
        Ok(())
    }

    fn hex(&mut self, digits: usize) -> Result<u32> {
        let hex = self.slice(self.at..self.at + digits);
        if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
            return Err(Failure::Malformed);
        }
        self.at += digits;
        u32::from_str_radix(hex, 16).map_err(|_| Failure::Malformed)
    }

    fn hex_char(&mut self, digits: usize) -> Result<char> {
        let mut code = self.hex(digits)?;
        if (0xD800..0xDC00).contains(&code) && self.slice(self.at..self.at + 2) == "\\u" {
            self.at += 2;
            let low = self.hex(4)?;
            if !(0xDC00..0xE000).contains(&low) {
                return Err(Failure::Malformed);
            }
            code = 0x1_0000 + ((code - 0xD800) << 10) + (low - 0xDC00);
        }
        char::from_u32(code).ok_or(Failure::Malformed)
    }

    fn skip_flow_space(&mut self) {
        loop {
            self.at = self.find(self.at, |b| !matches!(b, b' ' | b'\t' | b'\n'));
            if self.peek() != Some(b'#') || !is_blank(self.byte(self.at.wrapping_sub(1))) {
                return;
            }
            self.at = self.line_end(self.at);
        }
    }

    fn flow_node(&mut self) -> Result<()> {
        self.keep_room(MARK_BYTES)?;
        let properties = self.properties()?;
        self.skip_flow_space();
        let anchor = self.open_anchor(&properties)?;
        match self.peek().ok_or(Failure::Malformed)? {
            b'[' => self.flow_collection(b']')?,
            b'{' => self.flow_collection(b'}')?,
            b'"' | b'\'' => {
                let text = self.quoted()?;
                self.write_text(&text)?;
            }
            b'*' => self.alias()?,
            _ => {
                let text = self.flow_plain()?;
                self.write_plain(&text, properties.is_text)?;
            }
        }
        self.close_anchor(anchor);
        Ok(())
    }

    fn flow_collection(&mut self, close: u8) -> Result<()> {
        self.enter()?;
        self.out.push(if close == b']' { '[' } else { '{' });
        self.at += 1;
        let mut is_first = true;
        loop {
            self.keep_room(MARK_BYTES)?;
            self.skip_flow_space();
            if self.peek() == Some(close) {
                break;
            }
            if !is_first {
                self.out.push(',');
            }
            is_first = false;
            if close == b'}' {
                self.flow_key()?;
            } else if self.peek() == Some(b',') {
                return Err(Failure::Malformed);
            } else {
                self.flow_node()?;
            }
            self.skip_flow_space();
            match self.peek() {
                Some(b',') => self.at += 1,
                Some(byte) if byte == close => {}
                _ => return Err(Failure::Malformed),
            }
        }
        self.at += 1;
        self.out.push(char::from(close));
        self.depth -= 1;
        Ok(())
    }

    fn flow_key(&mut self) -> Result<()> {
        let is_quoted = matches!(self.peek(), Some(b'"' | b'\''));
        let key = if is_quoted {
            self.quoted()?
        } else {
            self.flow_plain()?
        };
        if key.is_empty() && !is_quoted {
            return Err(Failure::Malformed);
        }
        self.write_text(&key)?;
        self.keep_room(MARK_BYTES)?;
        self.out.push(':');
        self.skip_flow_space();
        if self.peek() != Some(b':') {
            self.out.push_str("null");
            return Ok(());
        }
        self.at += 1;
        self.skip_flow_space();
        if matches!(self.peek(), Some(b',' | b'}')) {
            self.out.push_str("null");
            return Ok(());
        }
        self.flow_node()
    }

    fn flow_plain(&mut self) -> Result<Cow<'t, str>> {
        let mut text = Cow::Borrowed("");
        let mut breaks = 0;
        let is_plain = self.peek().is_none_or(|b| {
            is_flow_mark(b) || !(is_reserved(b) || matches!(b, b'&' | b'!' | b'|' | b'>'))
        });
        if !is_plain || self.is_at_item() {
            return Err(Failure::Malformed);
        }
        loop {
            let start = self.at;
            let mut at = start;
            loop {
                at = self.find(at, |b| is_flow_mark(b) || matches!(b, b':' | b'#' | b'\n'));
                let next = self.byte(at + 1);
                match self.byte(at) {
                    Some(b':') if !is_blank(next) && !next.is_some_and(is_flow_mark) => at += 1,
                    Some(b'#') if !is_blank(self.byte(at.wrapping_sub(1))) => at += 1,
                    _ => break,
                }
            }
            self.at = at;
            let line = self.trimmed(start..at)?;
            if text.is_empty() {
                text = Cow::Borrowed(line);
            } else if !line.is_empty() {
                fold(&mut text, breaks, line)?;
            }
            if self.peek() != Some(b'\n') {
                return Ok(text);
            }
            let end = self.at;
            self.skip_flow_space();
            const UNITS_PER_SPACE: u64 = 30;
            let space = self.slice(end..self.at);
            check_fuel(space.len() as u64 * UNITS_PER_SPACE)?;
            if space.contains('#') {
                return Ok(text);
            }
            breaks = space.bytes().filter(|&byte| byte == b'\n').count();
        }
    }
}

/// Adds a line to a scalar of more lines.
fn fold(text: &mut Cow<'_, str>, breaks: usize, line: &str) -> Result<()> {
    if let Cow::Borrowed(first) = text {
        *text = Cow::Owned(copy(first));
    }
    let text = text.to_mut();
    push_fold(text, breaks)?;
    push_text(text, line)
}

fn push_fold(text: &mut String, breaks: usize) -> Result<()> {
    if breaks == 1 {
        push_text(text, " ")
    } else {
        push_breaks(text, breaks - 1)
    }
}

fn push_breaks(text: &mut String, breaks: usize) -> Result<()> {
    const UNITS_PER_BREAK: u64 = 30;
    check_fuel(breaks as u64 * UNITS_PER_BREAK)?;
    if !has_room(text.try_reserve(breaks)) {
        return Err(Failure::Limit);
    }
    text.extend(std::iter::repeat_n('\n', breaks));
    Ok(())
}

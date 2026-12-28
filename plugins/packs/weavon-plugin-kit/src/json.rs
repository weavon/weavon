//! JSON input. Each large step asks the host for its fuel and its memory first.

pub use weavon_ast::json::JsonKind;
use weavon_ast::json::{self, JsonTape, JsonWriter};
use weavon_plugin_sdk::{Failure, fueled, proceed};

use crate::text::wide_bytes;
use crate::work::{Kept, Work, can_hold, check_fuel, release};

/// The longest string with escapes, in bytes, that the parser decodes. The first read of a
/// longer string decodes it.
const LAZY_STRING_BYTES: usize = 64 << 10;

/// The parts of a JSON text that take fuel and memory in the parse.
#[derive(Debug, Default)]
struct Marks {
    units: u64,
    /// The bytes that start or end a value.
    values: u64,
    escapes: u64,
}

impl Marks {
    /// Adds the parts of `text`, which has at most [`COUNTED_BYTES`].
    fn add(&mut self, text: &[u8]) {
        /// The measured fuel to decode one escape, to decode a string that has an escape,
        /// and for each other byte of such a string.
        const UNITS_PER_ESCAPE: u64 = 730;
        const UNITS_PER_DECODED_STRING: u64 = 2_000;
        const UNITS_PER_DECODED_BYTE: u64 = 6;
        /// The measured fuel to check each byte near a group of bytes that are not ASCII,
        /// above the usual units.
        const UNITS_PER_WIDE_GROUP: u64 = 230;
        /// One number holds the four sums of a text, because four numbers use more fuel.
        const VALUE: u64 = 1 << 22;
        const QUOTE: u64 = 1 << 36;
        const ESCAPE: u64 = 1 << 50;
        /// The measured fuel of each byte.
        const UNITS: [u64; 256] = {
            let mut units = [8; 256];
            let mut byte = 0;
            while byte < units.len() {
                units[byte] = match byte as u8 {
                    b',' => VALUE | 270,
                    b':' | b'[' | b'{' => VALUE | 240,
                    b'"' => QUOTE | 8,
                    b'\\' => ESCAPE,
                    b' ' | b'\t' | b'\r' | b'\n' => 31,
                    b'0'..=b'9' | b'.' | b'-' | b'+' | 0x80.. => 28,
                    _ => 8,
                };
                byte += 1;
            }
            units
        };
        let sum: u64 = text.iter().map(|&byte| UNITS[usize::from(byte)]).sum();
        let quotes = sum % ESCAPE / QUOTE;
        let escapes = sum / ESCAPE;
        self.values += sum % QUOTE / VALUE + quotes;
        self.escapes += escapes;
        self.units += sum % VALUE;
        self.units += escapes * UNITS_PER_ESCAPE;
        self.units += escapes.min(quotes.div_ceil(2)) * UNITS_PER_DECODED_STRING;
        if self.escapes > 0 {
            self.units += text.len() as u64 * UNITS_PER_DECODED_BYTE;
        }
        if !text.is_ascii() {
            self.units += wide_bytes(text).1 * UNITS_PER_WIDE_GROUP;
        }
    }

    /// The largest part of the memory of the values. A list of values doubles its memory
    /// when it is full.
    fn memory(&self) -> usize {
        const BYTES_PER_VALUE: u64 = 32;
        const BYTES_PER_ESCAPE: u64 = 80;
        let bytes = self.values * BYTES_PER_VALUE + self.escapes * BYTES_PER_ESCAPE;
        usize::try_from(bytes).unwrap_or(usize::MAX)
    }
}

/// The largest text whose sums fit in one number.
const COUNTED_BYTES: usize = 8 << 10;

/// Counts the fuel for the parse of `text`, and asks the host for it.
fn check(text: &[u8]) -> Result<Marks, Failure> {
    /// The measured fuel to search a long name, for each byte.
    const UNITS_PER_SEARCHED_BYTE: u64 = 30;
    let mut marks = Marks::default();
    if text.len() > LAZY_STRING_BYTES / 2 {
        marks.units = text.len() as u64 * UNITS_PER_SEARCHED_BYTE;
    }
    for part in text.chunks(COUNTED_BYTES) {
        check_fuel(marks.units)?;
        marks.add(part);
    }
    let is_ready = proceed(marks.units) && can_hold(marks.memory());
    is_ready.then_some(marks).ok_or(Failure::Limit)
}

/// The position after the next quote that no backslash escapes. `is_escaped` tells that a
/// backslash is before `text`.
fn string_end(text: &[u8], mut is_escaped: bool) -> Option<usize> {
    let quote = text.iter().position(|&byte| {
        let is_quote = byte == b'"' && !is_escaped;
        is_escaped = byte == b'\\' && !is_escaped;
        is_quote
    })?;
    Some(quote + 1)
}

/// Tells whether a name of an object is so long that its first read decodes it, which
/// needs much fuel. This reads a few places of the text, because such a name has at least
/// one of the places.
fn has_long_name(text: &[u8]) -> bool {
    const STEP: usize = LAZY_STRING_BYTES / 2;
    let mut at = STEP;
    while at < text.len() {
        let (before, after) = text.split_at(at);
        let mut backslashes = before.iter().rev().take(STEP);
        let count = backslashes.position(|&byte| byte != b'\\');
        let Some(count) = count else {
            return true;
        };
        let Some(end) = string_end(after, count % 2 == 1) else {
            return false;
        };
        let mut next = after.iter().skip(end);
        let next = next.find(|byte| !byte.is_ascii_whitespace());
        if end > STEP && next == Some(&b':') {
            return true;
        }
        at += end.max(STEP);
    }
    false
}

/// Parses `text`, which has at most `max_values` values, and gives the first value to
/// `read`.
///
/// # Errors
///
/// [`Failure::Limit`] for a text that passes a cap or that needs more fuel or memory than
/// the host has, [`Failure::Malformed`] for a text that is not JSON, and the errors of
/// `read`.
pub fn read<T>(
    text: &[u8],
    max_values: usize,
    read: impl FnOnce(JsonValue<'_>) -> Result<T, Failure>,
) -> Result<T, Failure> {
    let marks = check(text)?;
    parse(text, marks, max_values, read)
}

/// Parses `text` as [`read()`] does, and takes the fuel of the parse from `work`.
///
/// # Errors
///
/// The errors of [`read()`], and [`Failure::Limit`] when `work` does not have the fuel.
pub fn read_with<T>(
    work: &Work,
    text: &[u8],
    max_values: usize,
    read: impl FnOnce(JsonValue<'_>) -> Result<T, Failure>,
) -> Result<T, Failure> {
    let marks = check(text)?;
    work.spend(1, marks.units)?;
    parse(text, marks, max_values, read)
}

fn parse<T>(
    text: &[u8],
    marks: Marks,
    max_values: usize,
    read: impl FnOnce(JsonValue<'_>) -> Result<T, Failure>,
) -> Result<T, Failure> {
    if has_long_name(text) {
        return Err(Failure::Limit);
    }
    let tape = JsonTape::parse_with_max_values(text, max_values).map_err(|error| {
        if error.is_too_deep() || error.is_too_many_values() {
            Failure::Limit
        } else {
            Failure::Malformed
        }
    })?;
    let tape = Kept::new(tape);
    let result = read(JsonValue {
        value: tape.root(),
        escapes: marks.escapes,
    });
    release(tape, marks.units);
    result
}

/// A value of a JSON text. A read of a large object or of a long text asks the host for
/// fuel, and without it the value has no entry and no text.
#[derive(Debug, Clone, Copy)]
pub struct JsonValue<'t> {
    value: json::JsonValue<'t>,
    /// The number of the escapes in the JSON text.
    escapes: u64,
}

impl<'t> JsonValue<'t> {
    #[inline]
    fn with(self, value: json::JsonValue<'t>) -> Self {
        JsonValue { value, ..self }
    }

    /// The kind and the data of the value.
    pub fn kind(&self) -> JsonKind<'t> {
        match self.value.str_len() {
            Some(_) => JsonKind::String(self.as_str().unwrap_or_default()),
            None => self.value.kind(),
        }
    }

    /// The number of items of an array or of entries of an object.
    pub fn len(&self) -> usize {
        self.value.len()
    }

    /// Tells whether the value has no item and no entry.
    pub fn is_empty(&self) -> bool {
        self.value.is_empty()
    }

    /// Tells whether the value is a string. This does not decode the text.
    pub fn is_string(&self) -> bool {
        self.value.str_len().is_some()
    }

    /// The text of a string.
    pub fn as_str(&self) -> Option<&'t str> {
        const UNITS_PER_BYTE: u64 = 8;
        const UNITS_PER_ESCAPE: u64 = 560;
        /// A decoded text gets a new block of memory when it is full, and copies the old
        /// block.
        const MEMORY_PER_BYTE: usize = 3;
        let len = self.value.str_len()?;
        let escapes = self.escapes.min(len as u64);
        let units = len as u64 * UNITS_PER_BYTE + escapes * UNITS_PER_ESCAPE;
        let memory = if escapes > 0 {
            len * MEMORY_PER_BYTE
        } else {
            0
        };
        let is_ready = len < LAZY_STRING_BYTES / 8 || proceed(units) && can_hold(memory);
        is_ready.then(|| self.value.as_str()).flatten()
    }

    /// The items of an array.
    pub fn items(&self) -> impl Iterator<Item = JsonValue<'t>> + use<'t> {
        let parent = *self;
        fueled(self.value.items()).map(move |item| parent.with(item))
    }

    /// The entries of an object, in the order of the text.
    pub fn entries(&self) -> impl Iterator<Item = (&'t str, JsonValue<'t>)> + use<'t> {
        let parent = *self;
        let entries = fueled(self.value.entries());
        entries.map(move |(name, value)| (name, parent.with(value)))
    }

    /// The value of the first entry with the name `key`.
    #[inline]
    pub fn lookup(&self, key: &str) -> Option<JsonValue<'t>> {
        const USUAL_ENTRIES: usize = 256;
        const UNITS_PER_ENTRY: u64 = 60;
        let count = self.len();
        let has_fuel = count < USUAL_ENTRIES || proceed(count as u64 * UNITS_PER_ENTRY);
        let found = has_fuel.then(|| self.value.lookup(key)).flatten()?;
        Some(self.with(found))
    }

    /// Writes the value as JSON, with a line for each item when `indent` is not 0. Without
    /// the fuel or the memory for it, the text is empty.
    pub fn to_json(&self, indent: usize) -> String {
        const UNITS_PER_VALUE: u64 = 700;
        const UNITS_PER_BYTE: u64 = 25;
        /// A text doubles its memory when it is full, and it copies the old part.
        const MEMORY_PER_BYTE: usize = 3;
        let mut size = Size::default();
        size.add(self, indent, 0);
        let units = size.values * UNITS_PER_VALUE + size.bytes as u64 * UNITS_PER_BYTE;
        if !proceed(units) || !can_hold(size.bytes.saturating_mul(MEMORY_PER_BYTE)) {
            return String::new();
        }
        let mut writer = match indent {
            0 => JsonWriter::new(),
            _ => JsonWriter::pretty(indent),
        };
        writer.value(self.value);
        writer.into_string()
    }
}

/// The largest size of a value as JSON.
#[derive(Debug, Default)]
struct Size {
    values: u64,
    bytes: usize,
}

impl Size {
    fn add(&mut self, value: &JsonValue<'_>, indent: usize, depth: usize) {
        /// The marks around a value, and the longest value with no text.
        const MARKS: usize = 8;
        /// The longest escape of a character, for example `\u0001`.
        const BYTES_PER_CHAR: usize = 6;
        self.values += 1;
        self.bytes += MARKS + indent * depth;
        match value.value.str_len() {
            Some(len) => self.bytes += len * BYTES_PER_CHAR,
            None => {
                if let JsonKind::Number(text) = value.value.kind() {
                    self.bytes += text.len();
                }
            }
        }
        for item in value.items() {
            self.add(&item, indent, depth + 1);
        }
        for (name, item) in value.entries() {
            self.bytes += name.len() * BYTES_PER_CHAR;
            self.add(&item, indent, depth + 1);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(text: &str) -> Result<String, Failure> {
        read(text.as_bytes(), 100, |root| Ok(root.to_json(0)))
    }

    #[test]
    fn a_value_is_the_same_json_again() {
        let text = r#"{"a":[1,-2.5e3,true,null],"b":{"c":"\u0001\"x"},"d":[],"e":{}}"#;
        assert_eq!(parse(text), Ok(text.to_owned()));
        let lines = read(text.as_bytes(), 100, |root| Ok(root.to_json(2)));
        assert!(lines.is_ok_and(|lines| lines.lines().count() > 8));
    }

    #[test]
    fn a_text_that_is_not_json_is_malformed_and_a_long_one_passes_the_limit() {
        assert_eq!(parse(r#"{"a":}"#), Err(Failure::Malformed));
        assert_eq!(parse(&"[1,".repeat(200)), Err(Failure::Limit));
        assert_eq!(
            parse(&format!("[{}1]", "1,".repeat(200))),
            Err(Failure::Limit)
        );
    }

    #[test]
    fn only_a_name_with_a_long_escaped_text_passes_the_limit() {
        for len in [LAZY_STRING_BYTES / 4, 2 * LAZY_STRING_BYTES] {
            let long = "a\\\\\\n".repeat(len / 5);
            let name = format!(r#"{{"{long}": 1}}"#);
            let value = format!(r#"{{"a": "{long}"}}"#);
            assert!(parse(&value).is_ok());
            assert_eq!(parse(&name).is_ok(), len < LAZY_STRING_BYTES);
        }
    }

    #[test]
    fn a_lookup_gives_the_first_entry() {
        let text = format!("{{{}\"b\":2,\"b\":3}}", "\"a\":1,".repeat(300));
        let found = read(text.as_bytes(), 1_000, |root| {
            Ok(root.lookup("b").map(|value| value.to_json(0)))
        });
        assert_eq!(found, Ok(Some("2".to_owned())));
    }
}

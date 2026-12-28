//! The fuel and the memory of the messages about the keys of a quiz.
//!
//! The YAML reader makes a message for each key that is a list or a map, and two messages
//! for two keys with the same text, for example `1` and `"1"`. Each message has the full
//! line of its key and the names of the keys around it. A quiz with such a key is not
//! correct, but the reader makes all its messages before it ends. A text in JSON has no such
//! key.

use weavon_plugin_kit::json;
use weavon_plugin_kit::work::{Work, check_fuel, has_memory};
use weavon_plugin_sdk::Failure;

use super::brackets::Brackets;
use super::fuel::Marks;
use super::names::units_of_letter;

/// The measured fuel of a message, of each byte of its line, and of each byte before its key.
const UNITS_PER_MESSAGE: u64 = 4_000;
const UNITS_PER_LINE_BYTE: u64 = 6;
const UNITS_PER_BYTE_BEFORE: u64 = 28;
/// The measured fuel for the memory of long names, which is not more for longer names.
const MAX_UNITS_OF_NAMES: u64 = 17_000;
/// The measured fuel to write each byte of the text as a name one time.
const UNITS_PER_TEXT_BYTE: u64 = 150;
/// The measured fuel of a key such as `1` or `true`, and of a value such as `1e5`, in
/// addition to that of another value.
const UNITS_PER_SPECIAL: u64 = 2_500;
const UNITS_PER_NUMBER_WITH_LETTER: u64 = 5_000;
/// The memory of a message without its texts, and of each byte of the names.
const MEMORY_PER_MESSAGE: u64 = 400;
const MEMORY_PER_NAME_BYTE: u64 = 2;
/// The memory of one value that an alias adds.
const MEMORY_PER_ADDED: u64 = 40;
/// The reader makes no more messages when their texts have this number of bytes.
const MAX_BYTES: u64 = 16 << 20;
/// The largest number of keys around a key.
const MAX_NAMES: u64 = super::parse::MAX_DEPTH as u64;

/// The number of keys of a type, the number of bytes in the lines of these keys, and the
/// number of bytes before the keys in these lines.
#[derive(Clone, Copy, Default)]
struct Lines {
    in_line: u64,
    keys: u64,
    bytes: u64,
    before: u64,
}

impl Lines {
    /// Adds a key after `before` bytes of its line.
    fn add(&mut self, before: usize) {
        self.in_line += 1;
        self.before += before as u64;
    }

    fn end_line(&mut self, len: u64) {
        self.keys += self.in_line;
        self.bytes += self.in_line * len;
        self.in_line = 0;
    }

    fn and(self, other: Lines) -> Lines {
        Lines {
            in_line: 0,
            keys: self.keys + other.keys,
            bytes: self.bytes + other.bytes,
            before: self.before + other.before,
        }
    }
}

/// The messages that the reader can make for a text.
#[derive(Clone, Copy, Default)]
pub(super) struct Messages {
    count: u64,
    line_bytes: u64,
    before: u64,
    longest_line: u64,
    longest_name: u64,
    text_bytes: u64,
    /// The fuel to read the longest number of the text, which can be the key.
    number: u64,
    /// The fuel for the names in the messages, and for each letter that an alias adds.
    names: u64,
    letter: u64,
    /// The memory of the values of the text and of the aliases.
    values: u64,
}

impl Messages {
    pub(super) fn units(self) -> u64 {
        if self.count == 0 {
            return 0;
        }
        self.count * (UNITS_PER_MESSAGE + self.longest_name.min(MAX_UNITS_OF_NAMES) + self.number)
            + self.line_bytes * UNITS_PER_LINE_BYTE
            + self.before * UNITS_PER_BYTE_BEFORE
            + self.text_bytes * UNITS_PER_TEXT_BYTE
            + self.names
    }

    /// The memory of the messages and of the values.
    pub(super) fn memory(self) -> usize {
        let names = MAX_BYTES.min(self.count * self.longest_name);
        let memory = self.values
            + self.count * MEMORY_PER_MESSAGE
            + MAX_BYTES.min(self.line_bytes)
            + names * MEMORY_PER_NAME_BYTE;
        usize::try_from(memory).unwrap_or(usize::MAX)
    }

    /// The messages when aliases add `added` values. Two values, a key and its value, can
    /// give one message, and its line is that of the alias.
    pub(super) fn with_aliases(self, added: u64) -> Messages {
        let count = if self.count == 0 {
            0
        } else {
            added.div_ceil(2)
        };
        Messages {
            count: self.count + count,
            line_bytes: self.line_bytes + count * self.longest_line,
            before: self.before + count * self.longest_line,
            names: self.names + added * self.letter,
            values: self.values + added * MEMORY_PER_ADDED,
            ..self
        }
    }
}

/// The places of a text that can have a key with a message.
#[derive(Default)]
pub(super) struct Keys {
    /// A key that is a list or a map.
    lists: Lines,
    /// A key with a tag that is not in the core schema. Each text can have many such tags.
    tagged: Lines,
    aliases: Lines,
    /// A number, a boolean, or a null as a text, or with a tag of the core schema.
    quoted: Lines,
    /// A plain number, boolean, or null.
    plain: Lines,
    has_core_tag: bool,
    /// The text can have a map in braces. Its keys can have more than one line, and they can
    /// be without a colon.
    has_brace: bool,
    /// The text can have a key after a question mark, which can be as long.
    has_question: bool,
    pub(super) brackets: Brackets,
    longest_line: u64,
    text_bytes: u64,
    /// The fuel to find the values of numbers, booleans, and nulls.
    special_units: u64,
    /// The length of the text after the line of the last comment after a list or a map, and
    /// whether this text can start with a colon.
    after_comment: Option<(usize, bool)>,
}

impl Keys {
    pub(super) fn new(brackets: Brackets) -> Keys {
        Keys {
            brackets,
            ..Keys::default()
        }
    }

    /// Ends a line of `len` bytes.
    pub(super) fn end_line(&mut self, len: usize) {
        let len = len as u64;
        self.longest_line = self.longest_line.max(len);
        self.text_bytes += len + 1;
        let types = [
            &mut self.lists,
            &mut self.tagged,
            &mut self.aliases,
            &mut self.quoted,
            &mut self.plain,
        ];
        for lines in types.into_iter().filter(|lines| lines.in_line > 0) {
            lines.end_line(len);
        }
    }

    /// Adds the bracket at `at`, which starts a list or a map after `before` bytes of its
    /// line.
    pub(super) fn open(&mut self, text: &[u8], at: usize, before: usize) {
        let is_value = || {
            let mut start = text.get(..at).unwrap_or_default().iter().rev();
            start.find(|byte| !byte.is_ascii_whitespace()) == Some(&b':')
        };
        if self.brackets.are_certain() && self.brackets.has_brace() && !is_value() {
            self.lists.add(before);
        }
        self.brackets.open(text.get(at) == Some(&b'{'));
    }

    /// Adds the end of a list or of a map, which is after `before` bytes of its line. `rest`
    /// is the text after it.
    pub(super) fn close(&mut self, rest: &[u8], before: usize) {
        let starts_in_line = self.brackets.close();
        if !self.brackets.are_certain() || !self.is_before_colon(rest) {
            return;
        }
        if starts_in_line {
            self.lists.add(before);
        } else {
            self.lists.keys += 1;
            self.lists.bytes += self.longest_line;
            self.lists.before += self.longest_line;
        }
    }

    /// Tells whether a colon can be the next mark of `text` after spaces, lines, and one
    /// comment. Each bracket in a comment has the same text after the comment.
    fn is_before_colon(&mut self, text: &[u8]) -> bool {
        let rest = text.trim_ascii_start();
        if !rest.starts_with(b"#") {
            return rest.starts_with(b":");
        }
        if let Some((len, has_colon)) = self.after_comment
            && len < rest.len()
        {
            return has_colon;
        }
        let end = rest.iter().position(|byte| matches!(byte, b'\n' | b'\r'));
        let after = rest.get(end.unwrap_or(rest.len())..).unwrap_or_default();
        let has_colon = matches!(after.trim_ascii_start(), [b':' | b'#', ..]);
        self.after_comment = Some((after.len(), has_colon));
        has_colon
    }

    /// Adds the start of a map in braces.
    pub(super) fn add_brace(&mut self) {
        self.has_brace = true;
    }

    /// Tells whether the place after the last mark can be in a map in braces.
    pub(super) fn is_in_braces(&self) -> bool {
        if self.brackets.are_certain() {
            self.brackets.has_brace()
        } else {
            self.has_brace
        }
    }

    /// Adds a question mark, which starts a key. This key can be a map. The question mark is
    /// after `before` bytes of its line.
    pub(super) fn add_question(&mut self, before: usize) {
        self.has_question = true;
        self.lists.add(before);
    }

    /// Adds the key that can start at `rest`, which is after a mark or a line end, and after
    /// `before` bytes of its line.
    pub(super) fn add(&mut self, mut rest: &[u8], before: usize) {
        /// A tag, an anchor, and the key after them.
        const MOST_PARTS: usize = 3;
        let line_bytes = before + rest.len();
        for _ in 0..MOST_PARTS {
            rest = skip_spaces(rest);
            let has_property = matches!(rest, [b'!' | b'&', ..]);
            if let Some(lines) = self.lines_of(rest) {
                lines.add(line_bytes - rest.len());
            }
            if !has_property {
                return;
            }
            let is_end = |byte: &u8| byte.is_ascii_whitespace() || b"[{,".contains(byte);
            let end = rest.iter().position(is_end).unwrap_or(rest.len());
            rest = rest.get(end..).unwrap_or_default();
        }
    }

    /// The type of the key at the start of `text`.
    fn lines_of(&mut self, text: &[u8]) -> Option<&mut Lines> {
        let is_open = self.is_in_braces() || self.has_question;
        match text {
            [b'!', b'!', ..] => {
                self.has_core_tag = true;
                Some(&mut self.quoted)
            }
            [b'!', ..] => Some(&mut self.tagged),
            [b'[' | b'{', ..] => (!self.brackets.are_certain()).then_some(&mut self.lists),
            [b'*', ..] => Some(&mut self.aliases),
            [b'|' | b'>', ..] if is_open => Some(&mut self.quoted),
            [quote @ (b'"' | b'\''), after @ ..] => {
                is_special(after, Some(*quote), is_open).then_some(&mut self.quoted)
            }
            _ => {
                let is_special = is_special(text, None, is_open);
                let units = u64::from(is_special) * UNITS_PER_SPECIAL;
                self.special_units += units.max(units_of_number(text));
                is_special.then_some(&mut self.plain)
            }
        }
    }

    /// The messages that the reader can make for `text`, when the run has the fuel and the
    /// memory for them and `units` more. `number` is the fuel to read the longest number of
    /// the text.
    ///
    /// # Errors
    ///
    /// [`Failure::Limit`] without this fuel or this memory.
    pub(super) fn check(
        &self,
        text: &str,
        marks: &Marks,
        has_alias: bool,
        number: u64,
        units: u64,
        work: &Work,
    ) -> Result<Messages, Failure> {
        let messages = Messages {
            number,
            names: marks.names.all,
            values: marks.memory,
            letter: if has_alias { longest_letter(text)? } else { 0 },
            ..self.messages(has_alias)
        };
        let units = units + self.special_units;
        let has_fuel = messages.units() <= work.left();
        let has_fuel = has_fuel && check_fuel(units + messages.units()).is_ok();
        if has_fuel && has_memory(messages.memory()) {
            return Ok(messages);
        }
        json::read(text.as_bytes(), text.len(), |_| Ok(())).map_err(|_| Failure::Limit)?;
        check_fuel(units).map(|()| Messages {
            values: marks.memory,
            ..Messages::default()
        })
    }

    fn messages(&self, has_alias: bool) -> Messages {
        let mut all = self.lists;
        let mut same = self.tagged;
        if has_alias {
            same = same.and(self.aliases);
        }
        // The other key of the two can be in the longest line.
        let other = Lines {
            in_line: 0,
            keys: same.keys,
            bytes: same.keys * self.longest_line,
            before: same.keys * self.longest_line,
        };
        all = all.and(same).and(other);
        if self.has_core_tag || self.quoted.keys > 0 && self.plain.keys > 0 {
            all = all.and(self.quoted).and(self.plain);
        }
        Messages {
            count: all.keys,
            line_bytes: all.bytes,
            before: all.before,
            longest_line: self.longest_line,
            longest_name: match self.has_brace || self.has_question {
                true => self.text_bytes,
                false => self.text_bytes.min(MAX_NAMES * self.longest_line),
            },
            text_bytes: self.text_bytes,
            ..Messages::default()
        }
    }
}

/// The fuel for the most expensive letter of `text` in a message.
fn longest_letter(text: &str) -> Result<u64, Failure> {
    const UNITS_PER_BYTE: u64 = 20;
    check_fuel(text.len() as u64 * UNITS_PER_BYTE)?;
    Ok(text.bytes().map(units_of_letter).max().unwrap_or_default())
}

/// The measured fuel to find the value of a number, in addition to that of an integer that
/// is not a key.
fn units_of_number(text: &[u8]) -> u64 {
    let is_digit = |byte: &u8| byte.is_ascii_digit() || b"+-".contains(byte);
    let end = text.iter().position(|byte| !is_digit(byte));
    match text.split_at(end.unwrap_or(text.len())) {
        (_, [b'.', ..]) => UNITS_PER_SPECIAL,
        ([_, ..], [b'e' | b'E' | b'x' | b'o', ..]) => UNITS_PER_NUMBER_WITH_LETTER,
        _ => 0,
    }
}

pub(super) fn skip_spaces(text: &[u8]) -> &[u8] {
    let start = text.iter().position(|byte| !matches!(byte, b' ' | b'\t'));
    text.get(start.unwrap_or(text.len())..).unwrap_or_default()
}

/// Tells whether `text`, which is after `quote` or has no quote, starts with a key that can
/// be a number, a boolean, or a null. An escape can give each character of such a key.
fn is_special(text: &[u8], quote: Option<u8>, has_open_key: bool) -> bool {
    let is_other_word = |byte: &u8| byte.is_ascii_alphabetic() && !b"tfnTFN".contains(byte);
    if text.first().is_some_and(is_other_word) {
        return false;
    }
    let is_in_word = |byte: &u8| byte.is_ascii_alphanumeric() || b"._+-~".contains(byte);
    let end = text.iter().position(|byte| !is_in_word(byte));
    let (word, mut rest) = text.split_at(end.unwrap_or(text.len()));
    if let Some(quote) = quote {
        rest = match rest {
            [b'\\', ..] => return true,
            [end, after @ ..] if *end == quote => after,
            _ => return false,
        };
    }
    let is_name = |name: &[u8]| word.eq_ignore_ascii_case(name);
    let is_special = match word.first() {
        None => true,
        Some(first) if first.is_ascii_alphabetic() => {
            is_name(b"true") || is_name(b"false") || is_name(b"null")
        }
        Some(_) => true,
    };
    is_special
        && match skip_spaces(rest) {
            [b':', ..] => true,
            [] | [b',' | b'}' | b'\n' | b'\r' | b'#', ..] => has_open_key,
            _ => false,
        }
}

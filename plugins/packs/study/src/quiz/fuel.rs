//! The fuel to read and to write a quiz.
//!
//! The fuel here is that of the largest text of each type. Another quiz uses less. So the
//! writer of the output asks the host for the fuel of each text, and only a host that does not
//! tell its fuel needs the total.

use std::collections::BTreeSet;

use weavon_plugin_kit::markdown::{self, Tables};
use weavon_plugin_kit::text::{find, split};
use weavon_plugin_kit::work::{Work, check_fuel, has_memory};
use weavon_plugin_sdk::{Failure, Input, fueled, proceed};
use weavon_yaml::{Kind, Node};

use super::brackets::Brackets;
use super::keys::{Keys, Messages, skip_spaces};
use super::markdown::is_plain;
use super::names::Names;
use super::{Question, Quiz};

/// The units of a quiz that a host with the restricted limit can read. The number scales with
/// the fuel of the host.
const MAX_UNITS: u64 = 50_000_000;

/// The price of one byte in the budget to read. The prices of this budget are not
/// the measured fuel, which [`Marks`] gives also.
pub(super) const UNITS_PER_READ_BYTE: u64 = 150;
/// The price of each byte above `USUAL_TEXT_BYTES`, in addition to
/// `UNITS_PER_READ_BYTE`, and its measured fuel above that of a letter.
const UNITS_PER_LONG_TEXT_BYTE: u64 = 215;
const UNITS_PER_LETTER_OF_LONG_TEXT: u64 = 54;
/// The usual length of a text between two colons, commas, or line ends.
const USUAL_TEXT_BYTES: usize = 2_048;
/// The price of one value or character that an alias adds, in the budget to read.
/// A value with no text has the price of one character.
const UNITS_PER_ADDED: u64 = 420;
/// The start of the full name of a tag such as `!!str`.
const CORE_TAGS: &str = "tag:yaml.org,2002:";
/// The measured fuel to compare a tag with a `%TAG` line, and with each byte of it.
const UNITS_PER_TAG_AND_LINE: u64 = 150;
const UNITS_PER_TAG_AND_LINE_BYTE: u64 = 55;
/// The measured fuel to compare the text after a `*` with the names of anchors.
const UNITS_PER_STAR: u64 = 900;
/// The measured fuel of one value of a quiz with aliases, and of one byte of its
/// text.
const UNITS_PER_VALUE: u64 = 1_300;
const UNITS_PER_VALUE_BYTE: u64 = 12;
/// The measured fuel to parse a letter and a space, and to read a byte of a key again.
const UNITS_PER_READ_LETTER: u64 = 170;
const UNITS_PER_READ_SPACE: u64 = 240;
const UNITS_PER_KEY_BYTE: u64 = 85;
/// The measured fuel to end a list in the line of another list, for each byte before it. The
/// reader then looks at the spaces of the next line again.
const UNITS_PER_BYTE_BEFORE_LIST: u64 = 45;
/// The measured fuel above that of a letter for a digit or a dot, and for a byte of a tag.
const UNITS_PER_DIGIT: u64 = 80;
const UNITS_PER_TAG_BYTE: u64 = 330;
/// The measured fuel of the parts of the output with no text.
const UNITS_PER_ROW: u64 = 5_000;
const UNITS_PER_BUBBLE: u64 = 2_300;
const UNITS_PER_KEY_ROW: u64 = 8_000;
const UNITS_PER_ITEM: u64 = 3_600;
const UNITS_PER_FIELD: u64 = 3_700;
const UNITS_PER_EXPLANATION: u64 = 11_000;
const UNITS_PER_SECTION: u64 = 6_000;

/// The measured fuel of a text with no marks.
const UNITS_PER_BYTE: u64 = 65;
const UNITS_PER_WORD: u64 = 520;
/// The measured memory of the values of a quiz. A list or a map doubles its memory when it is
/// full, and it has the old memory at the same time.
const MEMORY_PER_BYTE: u64 = 10;
const MEMORY_PER_ITEM: u64 = 215;
const MEMORY_PER_ENTRY: u64 = 520;
const MEMORY_PER_LIST: u64 = 150;
const MEMORY_PER_MAP: u64 = 330;
const MEMORY_PER_PROPERTY: u64 = 70;
const MEMORY_PER_DOCUMENT: u64 = 420;

/// The bytes that `Marks` counts.
const IS_MARK: [bool; 256] = {
    let mut is_mark = [false; 256];
    let marks = b"\n\r:,&!-[]{}\\'\"#?";
    let mut at = 0;
    while at < marks.len() {
        is_mark[marks[at] as usize] = true;
        at += 1;
    }
    is_mark
};

/// The fuel to parse a quiz.
pub(super) struct Marks {
    /// The price of the marks and of the long texts in the budget to read.
    pub(super) price: u64,
    /// The measured fuel to parse all the text.
    pub(super) units: u64,
    /// The measured memory of all the values.
    pub(super) memory: u64,
    pub(super) keys: Keys,
    pub(super) names: Names,
}

impl Marks {
    /// Counts the marks of `text`.
    ///
    /// # Errors
    ///
    /// [`Failure::Limit`] when their price is above the budget.
    pub(super) fn count(text: &str, work: &Work) -> Result<Marks, Failure> {
        Marks::count_with(text, work, Brackets::default())
    }

    fn count_with(text: &str, work: &Work, brackets: Brackets) -> Result<Marks, Failure> {
        const ASKED_BYTES: usize = 1 << 9;
        /// The measured fuel to look for spaces and digits, and to look for the next mark.
        const UNITS_PER_BYTE: u64 = 28;
        const UNITS_PER_BYTE_TO_MARK: u64 = 40;
        let bytes = text.as_bytes();
        check_fuel(bytes.len() as u64 * UNITS_PER_BYTE)?;
        // A text in brackets starts after the last comma. Another text can have commas.
        let (mut price, mut start, mut text_start) = (0, 0, 0);
        let mut units = bytes.iter().copied().map(units_of_byte).sum::<u64>();
        let mut memory = bytes.len() as u64 * MEMORY_PER_BYTE;
        let (mut has_list, mut has_key, mut has_property) = (false, false, false);
        let mut tag_end = 0;
        let (mut keys, mut line_start) = (Keys::new(brackets), 0);
        let (mut long_text, mut long_letters) = (0, 0);
        // The end of the marks at the start of the line that each start a list or a map.
        let mut marks_end = Some(0);
        let mut names = Names::default();
        names.add_in_line(bytes, 0)?;
        keys.add(bytes, 0);
        let mut ask_at = 0;
        let marks = bytes.iter().enumerate();
        for (at, &byte) in marks.filter(|(_, byte)| IS_MARK[usize::from(**byte)]) {
            if at >= ask_at {
                ask_at = at + ASKED_BYTES;
                check_fuel((bytes.len() - at) as u64 * UNITS_PER_BYTE_TO_MARK)?;
                if price + long_text > work.left() {
                    return Err(Failure::Limit);
                }
            }
            keys.brackets.add_mark(bytes, at, byte);
            if keys.brackets.are_unknown() {
                return Marks::count_with(text, work, Brackets::in_texts(text));
            }
            let next = bytes.get(at + 1);
            let is_apart = matches!(next, None | Some(b' ' | b'\t' | b'\n' | b'\r'));
            let ends_key = is_apart || matches!(next, Some(b',' | b'[' | b']' | b'{' | b'}'));
            let ends_text = matches!(byte, b'\n' | b'\r') || byte == b':' && ends_key;
            let is_indicator = matches!(byte, b'?' | b'-') && is_apart && starts_node(bytes, at);
            let is_question = byte == b'?' && is_indicator;
            if is_apart && matches!(byte, b'-' | b'?' | b':') {
                let before = marks_end.and_then(|end| bytes.get(end..at));
                if !before.is_some_and(|before| before.iter().all(u8::is_ascii_whitespace)) {
                    marks_end = None;
                } else if marks_end.replace(at + 1) > Some(line_start) {
                    units += (at - line_start) as u64 * UNITS_PER_BYTE_BEFORE_LIST;
                }
            }
            price += match byte {
                b'?' if bytes
                    .get(at.wrapping_sub(1))
                    .is_some_and(u8::is_ascii_whitespace) =>
                {
                    4_000
                }
                b':' => 3_600,
                b',' => 3_000,
                b'&' | b'!' => 2_500,
                b'-' if is_indicator => 2_400,
                b'[' | b'{' => 2_000,
                b'\n' | b'\r' => 1_050,
                b'\\' => 300,
                b'\'' if next == Some(&b'\'') => 100,
                _ => 0,
            };
            units += match byte {
                b':' if ends_key => 9_400 + (at - text_start) as u64 * UNITS_PER_KEY_BYTE,
                // Such a comma can end a key with no value.
                b',' if keys.is_in_braces() && !has_key => {
                    9_900 + (at - start) as u64 * UNITS_PER_KEY_BYTE
                }
                b',' if has_list => 4_600,
                b'}' if keys.is_in_braces() && !has_key => 3_000,
                b'\n' | b'\r' => 3_500,
                b'-' if is_indicator => 2_500,
                b'?' if is_question => 6_500,
                b'!' if !is_apart => 2_800,
                // A number can come after the name.
                b'&' if !is_apart => 5_500,
                b'[' | b'{' => 3_200,
                _ => 0,
            };
            let rest = bytes.get(at + 1..).unwrap_or_default();
            memory += match byte {
                b':' if ends_key => MEMORY_PER_ENTRY,
                b',' if keys.is_in_braces() && !has_key => MEMORY_PER_ENTRY,
                b',' if has_list => MEMORY_PER_ITEM,
                b'?' if is_question => MEMORY_PER_ENTRY,
                b'-' if is_indicator => MEMORY_PER_ITEM,
                b'[' => MEMORY_PER_LIST,
                b'{' => MEMORY_PER_MAP,
                b'&' | b'!' if !is_apart => MEMORY_PER_PROPERTY,
                b'\n' | b'\r' if starts_document(rest) => MEMORY_PER_DOCUMENT,
                _ => 0,
            };
            units += units_of_number(match byte {
                b'"' | b'\'' | b'\\' => rest,
                _ => skip_spaces(rest),
            });
            if byte == b'!' && at >= tag_end && !is_in_word(bytes, at) {
                let len = rest.iter().position(u8::is_ascii_whitespace);
                tag_end = at + 1 + len.unwrap_or(rest.len());
                units += (tag_end - at) as u64 * UNITS_PER_TAG_BYTE;
            }
            match byte {
                b'&' | b'!' => has_property |= !is_apart,
                b'[' | b'{' => {
                    has_list = true;
                    keys.open(bytes, at, at - line_start);
                    if byte == b'{' && (has_property || !is_in_word(bytes, at)) {
                        keys.add_brace();
                    }
                }
                b']' | b'}' => {
                    keys.close(rest, at - line_start);
                }
                _ => {}
            }
            if ends_text {
                has_key |= byte == b':';
                long_letters += letters_of_long_text(at - text_start);
                text_start = at;
            }
            if ends_text || byte == b',' {
                has_key &= byte != b',';
                long_text += letters_of_long_text(at - start) * UNITS_PER_LONG_TEXT_BYTE;
                start = at;
            }
            if matches!(byte, b'\n' | b'\r') {
                keys.end_line(at - line_start);
                line_start = at + 1;
                marks_end = Some(line_start);
            }
            if is_question {
                keys.add_question(at - line_start);
            }
            if is_indicator || matches!(byte, b'\n' | b'\r' | b',' | b'[' | b'{') {
                match byte {
                    b'\n' | b'\r' => names.add_in_line(bytes, at + 1)?,
                    b',' | b'[' | b'{' if has_list => {
                        names.add_in_brackets(bytes, at + 1, keys.is_in_braces())?;
                    }
                    _ => {}
                }
                keys.add(rest, (at + 1).saturating_sub(line_start));
            }
        }
        long_text += letters_of_long_text(bytes.len() - start) * UNITS_PER_LONG_TEXT_BYTE;
        long_letters += letters_of_long_text(bytes.len() - text_start);
        price += long_text;
        units += long_letters * UNITS_PER_LETTER_OF_LONG_TEXT;
        units += names.units();
        keys.end_line(bytes.len() - line_start);
        Ok(Marks {
            price,
            units,
            memory,
            keys,
            names,
        })
    }
}

/// Tells whether `line` ends a YAML document, and another one can follow.
fn starts_document(line: &[u8]) -> bool {
    line.starts_with(b"---") || line.starts_with(b"...")
}

/// Tells whether the mark at `at` is in a word or after one, and not at the start of a value
/// of YAML.
fn is_in_word(bytes: &[u8], at: usize) -> bool {
    let before = at.checked_sub(1).and_then(|before| bytes.get(before));
    before.is_some_and(|byte| !byte.is_ascii_whitespace() && !b":,[{?".contains(byte))
}

/// Tells whether a value of YAML can start at `at`, which is after spaces or a mark. In
/// French, a question mark after a word has a space before it.
fn starts_node(bytes: &[u8], at: usize) -> bool {
    let before = bytes.get(..at).unwrap_or_default().iter().rev();
    let mut before = before.skip_while(|byte| matches!(byte, b' ' | b'\t'));
    before
        .next()
        .is_none_or(|byte| b"\n\r-?:,[{".contains(byte))
}

/// The fuel to read `byte` as a part of a text.
fn units_of_byte(byte: u8) -> u64 {
    match byte {
        b' ' => UNITS_PER_READ_SPACE,
        b'.'..=b'9' => UNITS_PER_READ_LETTER + UNITS_PER_DIGIT,
        _ => UNITS_PER_READ_LETTER,
    }
}

/// The fuel above that of a word for the number at the start of `text`, if it has one.
fn units_of_number(text: &[u8]) -> u64 {
    const UNITS: u64 = 1_000;
    const UNITS_WITH_PART: u64 = 3_300;
    let is_digit = |byte: &&u8| byte.is_ascii_digit() || matches!(byte, b'+' | b'_');
    match text.iter().find(|byte| !is_digit(byte)) {
        _ if !matches!(text, [b'0'..=b'9' | b'.' | b'+', ..]) => 0,
        Some(b'.' | b'e' | b'E') => UNITS_WITH_PART,
        _ => UNITS,
    }
}

/// The start of the name of an anchor or of an alias. `rest` is the text after the
/// `&` or the `*`.
fn name_start(rest: &str) -> Option<&str> {
    const LEN: usize = 8;
    let is_end = |c: char| c.is_whitespace() || matches!(c, '[' | ']' | '{' | '}' | ',');
    let mut letters = rest.char_indices().enumerate();
    let end = letters.find(|(count, (_, letter))| *count == LEN || is_end(*letter));
    let (name, _) = rest.split_at(end.map_or(rest.len(), |(_, (at, _))| at));
    (!name.is_empty()).then_some(name)
}

/// Tells whether `text` can have an alias. The `&` in `caf&eacute;` is not an anchor,
/// and `*word*` is not an alias when no anchor has that name.
pub(super) fn has_alias(text: &str, work: &Work) -> Result<bool, Failure> {
    let names = |mark: char| {
        let marks = fueled(text.match_indices(mark));
        marks.filter_map(|(at, _)| {
            let (before, after) = text.split_at(at);
            let is_in_word = before.ends_with(char::is_alphanumeric);
            name_start(after.get(1..)?).filter(|_| !is_in_word)
        })
    };
    let mut anchors = BTreeSet::new();
    // `collect` sorts all the names after the last question to the host.
    anchors.extend(names('&'));
    if anchors.is_empty() {
        return Ok(false);
    }
    work.spend(text.matches('*').count(), UNITS_PER_STAR)?;
    Ok(names('*').any(|name| anchors.contains(name)))
}

fn lines(text: &str) -> impl Iterator<Item = &str> {
    split(text, "\n").flat_map(|line| split(line, "\r"))
}

fn tag_lines(text: &str) -> impl Iterator<Item = &str> {
    const START: &str = "%TAG";
    let text = find(text, START).map_or("", |_| text);
    lines(text).filter(|line| line.trim_start_matches('\u{FEFF}').starts_with(START))
}

fn count_tags(text: &str) -> usize {
    let tags = split(text, "!").skip(1);
    let is_tag = |rest: &&str| rest.starts_with(|c: char| !c.is_whitespace() && c != '"');
    tags.filter(is_tag).count()
}

pub(super) fn units_to_compare_tags(text: &str) -> u64 {
    let units =
        |line: &str| UNITS_PER_TAG_AND_LINE + line.len() as u64 * UNITS_PER_TAG_AND_LINE_BYTE;
    count_tags(text) as u64 * tag_lines(text).map(units).sum::<u64>()
}

/// The number of values and characters that the aliases of each YAML document of
/// `text` can add, when the run also has the fuel and the memory for the `messages`
/// about its keys. The parser also permits as many as the document has, so a longer
/// `text` gives [`Failure::Limit`].
pub(super) fn alias_budget(text: &str, messages: Messages, work: &Work) -> Result<usize, Failure> {
    /// The measured fuel to count the marks of one byte.
    const UNITS_PER_BYTE: u64 = 15;
    check_fuel(text.len() as u64 * UNITS_PER_BYTE)?;
    let has_next = find(text, "\n---").is_some() || find(text, "\n...").is_some();
    let has_next = has_next || find(text, "\r").is_some();
    let lines = lines(if has_next { text } else { "" }).skip(1);
    let next_documents = lines.filter(|line| line.starts_with("---") || line.starts_with("..."));
    let documents = 1 + next_documents.count() as u64;
    let mut units = work.left();
    let fits = |units: u64| {
        let messages = messages.with_aliases(units / UNITS_PER_ADDED);
        check_fuel(units + messages.units()).is_ok() && has_memory(messages.memory())
    };
    while !fits(units) {
        units -= units / 4;
        if units < UNITS_PER_ADDED {
            return Err(Failure::Limit);
        }
    }
    let budget = units / UNITS_PER_ADDED / documents;
    // A `%TAG` line lets a short tag have a name that is as long as the text.
    let name = if tag_lines(text).next().is_some() {
        text.len()
    } else {
        CORE_TAGS.len()
    };
    let names = name.saturating_mul(count_tags(text));
    // A colon and a question mark can each add a value with no text.
    let marks = text.bytes().filter(|byte| matches!(byte, b':' | b'?'));
    let size = (text.len() + marks.count()).saturating_add(names);
    let budget = usize::try_from(budget).map_err(|_| Failure::Limit)?;
    (size <= budget).then_some(budget).ok_or(Failure::Limit)
}

pub(super) fn units_of_tree(node: &Node) -> u64 {
    let inside: u64 = match &node.kind {
        Kind::Scalar { text, .. } => text.len() as u64 * UNITS_PER_VALUE_BYTE,
        Kind::Sequence(nodes) => nodes.iter().map(units_of_tree).sum(),
        Kind::Mapping(entries) => entries
            .iter()
            .map(|(key, value)| units_of_tree(key) + units_of_tree(value))
            .sum(),
    };
    UNITS_PER_VALUE + inside
}

/// The number of letters above the usual length of a text.
fn letters_of_long_text(len: usize) -> u64 {
    len.saturating_sub(USUAL_TEXT_BYTES) as u64
}

fn units_of_text(text: &str, tables: &Tables) -> u64 {
    /// The measured fuel to look for marks.
    const UNITS_PER_SEARCHED_BYTE: u64 = 65;
    if !proceed(text.len() as u64 * UNITS_PER_SEARCHED_BYTE) {
        return 0;
    }
    if !is_plain(text) {
        return markdown::units(text, tables);
    }
    let words = 1 + text.bytes().filter(u8::is_ascii_whitespace).count();
    text.len() as u64 * UNITS_PER_BYTE + words as u64 * UNITS_PER_WORD
}

/// Asks the host for the fuel to read and to write `text`.
pub(super) fn check_text(text: &str) -> Result<(), Failure> {
    check_fuel(units_of_text(text, &Tables::default()))
}

/// The units of the parts of `question` with its texts. `text` gives those of a text.
fn units_of_question(question: &Question, shows_key: bool, text: impl Fn(&String) -> u64) -> u64 {
    let texts = question.text.iter().chain(&question.explanation);
    let texts = texts.chain(question.choices.iter().filter(|choice| !choice.is_empty()));
    let texts: u64 = texts.map(|of| UNITS_PER_ITEM + text(of)).sum();
    let bubbles = question.choices.len() as u64 * UNITS_PER_BUBBLE;
    let key = u64::from(shows_key) * UNITS_PER_KEY_ROW;
    let explanation = u64::from(question.explanation.is_some()) * UNITS_PER_EXPLANATION;
    UNITS_PER_ROW + key + explanation + texts + bubbles
}

/// Gives [`Failure::Limit`] for a quiz that needs too much fuel in a host that does not tell
/// its fuel. `read` is the measured fuel to read it.
pub(super) fn check(quiz: &Quiz, read: u64, input: &Input) -> Result<(), Failure> {
    // This is more than all the fuel of a host, so a host that tells its fuel always refuses.
    if check_fuel(input.scale(MAX_UNITS)).is_err() {
        return Ok(());
    }
    let tables = Tables::default();
    let text = |text: &String| units_of_text(text, &tables);
    let titles = quiz
        .sections
        .iter()
        .filter_map(|section| section.title.as_ref());
    let titles = titles.map(|title| UNITS_PER_SECTION + text(title));
    let fields = quiz.student.iter();
    let fields = fields.map(|field| UNITS_PER_FIELD + text(field));
    let texts = quiz.title.iter().chain(&quiz.instructions).map(text);
    let shows_key = quiz.shows_key && quiz.questions().any(|question| question.answer.is_some());
    let questions = quiz.questions();
    let questions = questions.map(|question| units_of_question(question, shows_key, text));
    let units: u64 = titles.chain(fields).chain(texts).chain(questions).sum();
    let fits = read + units + tables.units() <= input.scale(MAX_UNITS);
    fits.then_some(()).ok_or(Failure::Limit)
}

//! The fuel to read and to write a quiz. The plugin checks the total before it
//! writes.
//!
//! The fuel here is that of the largest text of each type. A quiz with many usual
//! questions uses less, so it can have more units than the limit of the host. The
//! writer of the output also asks the host for the fuel that is left.

use std::cell::Cell;
use std::collections::BTreeSet;

use weavon_plugin_kit::work::Work;
use weavon_plugin_sdk::{Failure, Input};
use weavon_yaml::{Kind, Node};

use crate::entity;

use super::markdown::is_plain;
use super::{Question, Quiz};

/// The units of a quiz, and of a quiz with usual questions, that a host with the
/// restricted limit can read. The numbers scale with the fuel of the host.
const MAX_UNITS: u64 = 23_500_000;
const MAX_UNITS_OF_USUAL_QUIZ: u64 = 50_000_000;
/// The fuel that a usual quiz has for its titles, fields, and instructions
/// together, and for each question with a text.
const USUAL_START: u64 = 300_000;
const USUAL_QUESTION: u64 = 250_000;
const USUAL_CHOICES: usize = 8;
/// The fuel above the fuel of the usual parts that a usual quiz can have.
const MAX_UNUSUAL: u64 = 1_000_000;

/// The price of one byte in the budget to read. The prices of this budget are not
/// the measured fuel, which [`Marks`] gives also.
pub(super) const UNITS_PER_READ_BYTE: u64 = 150;
/// The price of each byte above `USUAL_TEXT_BYTES`, in addition to
/// `UNITS_PER_READ_BYTE`.
const UNITS_PER_LONG_TEXT_BYTE: u64 = 215;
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
/// The measured fuel to read a letter and a space.
const UNITS_PER_READ_LETTER: u64 = 230;
const UNITS_PER_READ_SPACE: u64 = 300;
/// The part of these units that a byte takes before the parse, to decode and to count it.
pub(super) const UNITS_PER_COUNTED_BYTE: u64 = 65;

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
/// The measured fuel of a text in Markdown.
const UNITS_PER_MARKDOWN: u64 = 16_000;
const UNITS_PER_MARKDOWN_BYTE: u64 = 85;
/// The measured fuel of a line that starts with a mark, for example a list item.
const UNITS_PER_MARKED_LINE: u64 = 3_500;
/// The measured fuel of a cell that a row of a table does not have.
const UNITS_PER_MISSING_CELL: u64 = 800;
/// The measured fuel to write a byte of the address of a link again.
const UNITS_PER_LINK_BYTE: u64 = 5;

/// The bytes that `Marks` counts.
const IS_MARK: [bool; 256] = {
    let mut is_mark = [false; 256];
    let marks = b" \n\r:,&!-[{\\'";
    let mut at = 0;
    while at < marks.len() {
        is_mark[marks[at] as usize] = true;
        at += 1;
    }
    is_mark
};

/// The fuel to read a quiz.
pub(super) struct Marks {
    /// The price of the marks and of the long texts in the budget to read.
    pub(super) price: u64,
    /// The measured fuel to read all the text.
    pub(super) units: u64,
}

impl Marks {
    pub(super) fn count(text: &str) -> Marks {
        let bytes = text.as_bytes();
        let (mut price, mut start) = (0, 0);
        let mut units = bytes.len() as u64 * UNITS_PER_READ_LETTER;
        let mut has_list = false;
        for (at, &byte) in bytes.iter().enumerate() {
            if !IS_MARK[usize::from(byte)] {
                continue;
            }
            let next = bytes.get(at + 1);
            let is_apart = matches!(next, None | Some(b' ' | b'\n' | b'\r'));
            price += match byte {
                b' ' | b'\n' | b'\r' if next == Some(&b'?') => 4_000,
                b':' => 3_600,
                b',' => 3_000,
                b'&' | b'!' => 2_500,
                b'-' if is_apart => 2_400,
                b'[' | b'{' => 2_000,
                b'\n' | b'\r' => 1_050,
                b'\\' => 300,
                b'\'' if next == Some(&b'\'') => 100,
                _ => 0,
            };
            units += match byte {
                b':' if is_apart => 8_500,
                b',' if has_list => 4_000,
                b'\n' | b'\r' => 3_500,
                b'-' if is_apart => 2_500,
                _ => 0,
            };
            match byte {
                b' ' => units += UNITS_PER_READ_SPACE - UNITS_PER_READ_LETTER,
                b'[' | b'{' => has_list = true,
                b':' | b',' | b'\n' | b'\r' => {
                    price += units_of_long_text(at - start);
                    start = at;
                }
                _ => {}
            }
        }
        price += units_of_long_text(bytes.len() - start);
        Marks { price, units }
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
        let marks = text.match_indices(mark);
        marks.filter_map(|(at, _)| {
            let (before, after) = text.split_at(at);
            let is_in_word = before.ends_with(char::is_alphanumeric);
            name_start(after.get(1..)?).filter(|_| !is_in_word)
        })
    };
    let anchors: BTreeSet<&str> = names('&').collect();
    if anchors.is_empty() {
        return Ok(false);
    }
    work.spend(text.matches('*').count(), UNITS_PER_STAR)?;
    Ok(names('*').any(|name| anchors.contains(name)))
}

fn tag_lines(text: &str) -> impl Iterator<Item = &str> {
    let lines = text.split(['\n', '\r']);
    lines.filter(|line| line.trim_start_matches('\u{FEFF}').starts_with("%TAG"))
}

fn count_tags(text: &str) -> usize {
    let tags = text.split('!').skip(1);
    let is_tag = |rest: &&str| rest.starts_with(|c: char| !c.is_whitespace() && c != '"');
    tags.filter(is_tag).count()
}

pub(super) fn units_to_compare_tags(text: &str) -> u64 {
    let units =
        |line: &str| UNITS_PER_TAG_AND_LINE + line.len() as u64 * UNITS_PER_TAG_AND_LINE_BYTE;
    count_tags(text) as u64 * tag_lines(text).map(units).sum::<u64>()
}

/// The number of values and characters that the aliases of each YAML document of
/// `text` can add. The parser also permits as many as the document has, so a longer
/// `text` gives [`Failure::Limit`].
pub(super) fn alias_budget(text: &str, work: &Work) -> Result<usize, Failure> {
    let lines = text.split(['\n', '\r']).skip(1);
    let next_documents = lines.filter(|line| line.starts_with("---") || line.starts_with("..."));
    let budget = work.left() / UNITS_PER_ADDED / (1 + next_documents.count() as u64);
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

fn units_of_long_text(len: usize) -> u64 {
    len.saturating_sub(USUAL_TEXT_BYTES) as u64 * UNITS_PER_LONG_TEXT_BYTE
}

fn units_of_text(text: &str, needs_table: &Cell<bool>) -> u64 {
    if !is_plain(text) {
        return units_of_markdown(text, needs_table);
    }
    let words = 1 + text.bytes().filter(u8::is_ascii_whitespace).count();
    text.len() as u64 * UNITS_PER_BYTE + words as u64 * UNITS_PER_WORD
}

/// The fuel to read and to write `text`, with the fuel of the table of names when the
/// text can be the first one to need it.
pub(super) fn units_to_read(text: &str) -> u64 {
    let needs_table = Cell::new(false);
    let units = units_of_text(text, &needs_table);
    units + u64::from(needs_table.get()) * entity::UNITS_PER_TABLE
}

fn units_of_markdown(text: &str, needs_table: &Cell<bool>) -> u64 {
    let len = text.len() as u64;
    let mut units = UNITS_PER_MARKDOWN + len * UNITS_PER_MARKDOWN_BYTE;
    let (mut lines, mut bars, mut most_bars, mut links) = (0, 0, 0, 0);
    let mut is_line_start = true;
    for (at, byte) in text.bytes().enumerate() {
        units += match byte {
            b'*' | b'_' | b'~' | b'^' => 1_900,
            b'`' | b'$' => 950,
            b'<' => 2_200,
            b'[' => 5_500,
            b'&' | b'|' => 3_100,
            b'\\' => 1_100,
            b'!' | b'"' => 250,
            b' ' | b'\t' | b'\r' => 500,
            b'\n' => 2_500,
            _ => 0,
        };
        match byte {
            b'\n' => {
                lines += 1;
                bars = 0;
            }
            b'|' => {
                bars += 1;
                most_bars = bars.max(most_bars);
            }
            b'[' => links += 1,
            b'&' if entity::needs_table(&text.as_bytes()[at + 1..]) => needs_table.set(true),
            _ => {}
        }
        if is_line_start && !byte.is_ascii_alphabetic() && byte < 0x80 {
            units += UNITS_PER_MARKED_LINE;
        }
        is_line_start = byte == b'\n';
    }
    units += lines * most_bars * UNITS_PER_MISSING_CELL;
    if text.contains("]:") {
        units += links * len * UNITS_PER_LINK_BYTE;
    }
    units
}

#[derive(Default)]
struct Units {
    usual: u64,
    unusual: u64,
    /// A name needs the table of [`entity::needs_table`].
    needs_table: Cell<bool>,
}

impl Units {
    /// Adds the fuel of a part. The fuel above `usual` is not usual.
    fn add(&mut self, units: u64, usual: u64) {
        self.usual += units.min(usual);
        self.unusual += units.saturating_sub(usual);
    }

    fn text(&self, text: &str) -> u64 {
        units_of_text(text, &self.needs_table)
    }

    fn question(&mut self, question: &Question, shows_key: bool) {
        let texts = question.text.iter().chain(&question.explanation);
        let texts = texts.chain(question.choices.iter().filter(|choice| !choice.is_empty()));
        let texts: u64 = texts.map(|text| UNITS_PER_ITEM + self.text(text)).sum();
        let bubbles = |count: usize| count as u64 * UNITS_PER_BUBBLE;
        let count = question.choices.len();
        let key = u64::from(shows_key) * UNITS_PER_KEY_ROW;
        let explanation = u64::from(question.explanation.is_some()) * UNITS_PER_EXPLANATION;
        let parts = UNITS_PER_ROW + key + explanation;
        let units = parts + texts + bubbles(count.min(USUAL_CHOICES));
        let usual = match question.text {
            Some(_) => USUAL_QUESTION,
            None => 0,
        };
        self.add(units, usual);
        self.add(bubbles(count.saturating_sub(USUAL_CHOICES)), 0);
    }
}

/// Gives [`Failure::Limit`] for a quiz that needs too much fuel. `read` is the
/// measured fuel to read it.
pub(super) fn check(quiz: &Quiz, read: u64, input: &Input) -> Result<(), Failure> {
    let mut units = Units {
        usual: read,
        ..Units::default()
    };
    let titles = quiz
        .sections
        .iter()
        .filter_map(|section| section.title.as_ref());
    let titles = titles.map(|title| UNITS_PER_SECTION + units.text(title));
    let fields = quiz.student.iter();
    let fields = fields.map(|field| UNITS_PER_FIELD + units.text(field));
    let texts = quiz.title.iter().chain(&quiz.instructions);
    let start =
        titles.sum::<u64>() + fields.sum::<u64>() + texts.map(|text| units.text(text)).sum::<u64>();
    units.add(start, USUAL_START);
    let shows_key = quiz.shows_key && quiz.questions().any(|question| question.answer.is_some());
    for question in quiz.questions() {
        units.question(question, shows_key);
    }
    if units.needs_table.get() {
        units.usual += entity::UNITS_PER_TABLE;
    }
    let cap = if units.unusual <= MAX_UNUSUAL {
        MAX_UNITS_OF_USUAL_QUIZ
    } else {
        MAX_UNITS
    };
    let fits = units.usual + units.unusual <= input.scale(cap);
    fits.then_some(()).ok_or(Failure::Limit)
}

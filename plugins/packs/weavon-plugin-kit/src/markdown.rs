//! The fuel and the memory of a text in Markdown.

use std::cell::Cell;
use std::sync::atomic::{AtomicBool, Ordering::Relaxed};

use weavon_core::shared::{is_nfc_quick, nfc};
use weavon_plugin_sdk::{Failure, proceed};

use crate::doc::parts;
use crate::entity;
use crate::text::{find, wide_bytes};
use crate::work::{can_hold, check_fuel};

/// The measured fuel of a text in Markdown.
const UNITS_PER_MARKDOWN: u64 = 16_000;
const UNITS_PER_MARKDOWN_BYTE: u64 = 85;
/// The measured fuel of a line that starts with a mark, for example a list item.
const UNITS_PER_MARKED_LINE: u64 = 3_500;
/// The measured fuel of a cell that a row of a table does not have.
const UNITS_PER_MISSING_CELL: u64 = 800;
/// The measured fuel to write a byte of the address of a link again.
const UNITS_PER_LINK_BYTE: u64 = 5;
/// The measured fuel of an address with no marks around it.
const UNITS_PER_ADDRESS: u64 = 7_800;
/// The measured fuel to look for the end of a tag in each byte after a `<`.
const UNITS_PER_TAG_BYTE: u64 = 45;
/// The measured fuel to look for the end of a formula in each byte. The reader does this
/// one time, and the count can do it two times.
const UNITS_PER_FORMULA_BYTE: u64 = 58;
/// The count ends at this number of units, which is more than each host has.
const MAX_UNITS: u64 = 1 << 32;
/// The number of bytes that the count reads between two questions to the host.
const COUNTED_BYTES: usize = 1 << 10;

/// The measured fuel to make the table of the normal forms.
const UNITS_PER_FORMS: u64 = 6_000_000;

/// The run made the table of the normal forms.
static HAS_FORMS: AtomicBool = AtomicBool::new(false);

/// The tables that the reader makes at the first text that needs them. The count of the units
/// makes them before the reader.
#[derive(Debug, Default)]
pub struct Tables {
    has_names: Cell<bool>,
    has_forms: Cell<bool>,
}

impl Tables {
    /// The measured fuel to make the tables.
    pub fn units(&self) -> u64 {
        let names = u64::from(self.has_names.get()) * entity::UNITS_PER_TABLE;
        names + u64::from(self.has_forms.get()) * UNITS_PER_FORMS
    }
}

/// Makes the table of the normal forms of Unicode, while the run has the fuel for it. The
/// reader changes each text to the normal form NFC.
fn make_forms() {
    if !HAS_FORMS.load(Relaxed) && proceed(UNITS_PER_FORMS) {
        nfc("e\u{301}");
        HAS_FORMS.store(true, Relaxed);
    }
}

/// The measured fuel of the reader to find whether `c` is a letter, a digit or a combining
/// mark. The search in the tables of Unicode is short only for usual letters.
fn units_of_class(c: char) -> u64 {
    match c {
        '\0'..='\x7F' => 0,
        '\u{D7}' | '\u{F7}' => 6_600,
        '\u{C0}'..='\u{24F}' => 450,
        '\u{400}'..='\u{47F}' => 800,
        '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{A3FF}' => 300,
        '\u{AC00}'..='\u{D7A3}' => 1_700,
        '\u{480}'..='\u{147F}' | '\u{10700}'..='\u{11FFF}' => 13_500,
        _ => 8_200,
    }
}

/// The measured fuel of the letter with the first byte `byte` in an address with no marks
/// around it. The reader looks up its class, and changes each letter that is not in ASCII into
/// escapes with a percent sign.
fn units_in_address(byte: u8) -> u64 {
    match byte {
        0..0x80 => 250,
        0x80..0xC0 => 0,
        0xC0..0xE0 => 2_300,
        // The letters of South and Southeast Asia have the longest search.
        0xE0 | 0xE1 => 9_500,
        0xE2..0xF0 => 2_500,
        0xF0.. => 7_000,
    }
}

/// The measured fuel to find an address without marks around it, which can start at each
/// character of a text that has an at sign.
fn units_of_address_search(text: &str) -> u64 {
    const SEARCHES_PER_CHAR: u64 = 8;
    let units = |c: char| match c {
        'a'..='z' | 'A'..='Z' | '0'..='9' => 350,
        // An address can start with each of these marks.
        '-' | '.' | '+' | '_' => 950,
        '\0'..='\x7F' => 850,
        c => units_of_class(c) * SEARCHES_PER_CHAR,
    };
    parts(text).flat_map(str::chars).map(units).sum()
}

/// The measured fuel to look for characters that are not in a normal form, for each byte that
/// is not ASCII.
const UNITS_PER_WIDE_BYTE: u64 = 140;

/// Tells whether `text`, which has `wide` bytes that are not ASCII, can have a character that
/// is not in a normal form.
fn has_other_forms(text: &str, wide: u64) -> bool {
    const UNITS_PER_BYTE: u64 = 35;
    let units = wide * UNITS_PER_WIDE_BYTE + text.len() as u64 * UNITS_PER_BYTE;
    wide > 0 && proceed(units) && !is_nfc_quick(text)
}

/// The measured fuel to find the characters that are not in a normal form, and to change
/// them.
fn units_of_forms(text: &str, tables: &Tables) -> u64 {
    const UNITS_PER_CHANGED_BYTE: u64 = 1_700;
    /// A group of characters changes with the letter before it.
    const UNITS_PER_GROUP: u64 = 2_500;
    let (wide, groups) = wide_bytes(text.as_bytes());
    let units = wide * UNITS_PER_WIDE_BYTE;
    if !has_other_forms(text, wide) {
        return units;
    }
    make_forms();
    tables.has_forms.set(true);
    units + wide * UNITS_PER_CHANGED_BYTE + groups * UNITS_PER_GROUP
}

/// The measured fuel to read `text` as Markdown and to write its blocks, without the fuel
/// of the `tables` that it needs.
pub fn units(text: &str, tables: &Tables) -> u64 {
    let len = text.len() as u64;
    let mut units = UNITS_PER_MARKDOWN + len * UNITS_PER_MARKDOWN_BYTE;
    units += units_of_forms(text, tables);
    if find(text, "@").is_some() {
        units += units_of_address_search(text);
    }
    let (mut lines, mut bars, mut most_bars, mut links) = (0, 0, 0, 0);
    let (mut is_line_start, mut is_in_address, mut is_in_tag) = (true, false, false);
    let bytes = text.as_bytes();
    for (at, &byte) in bytes.iter().enumerate() {
        if at % COUNTED_BYTES == 0 && !proceed(0) {
            break;
        }
        let after = || bytes.get(at + 1..).unwrap_or_default();
        units += match byte {
            b'*' | b'_' | b'~' | b'^' => {
                let before = text.get(..at).and_then(|text| text.chars().next_back());
                let after = text.get(at + 1..).and_then(|text| text.chars().next());
                let sides = before.into_iter().chain(after);
                1_900 + sides.map(units_of_class).sum::<u64>()
            }
            b'`' | b'$' => 950,
            b'<' => 4_600,
            b'[' => 6_100,
            b']' if matches!(after().first(), Some(b'(' | b'[')) => 3_600,
            b']' => 800,
            b'|' => 3_100,
            b'&' => 5_600,
            b'@' => 7_700,
            b':' | b'w' if is_address(byte, after()) => UNITS_PER_ADDRESS,
            b'\\' => 1_400,
            b'!' | b'"' => 250,
            b' ' | b'\r' => 500,
            b'\t' => 1_000,
            b'\n' => 2_500,
            _ => 0,
        };
        if is_in_address {
            units += units_in_address(byte);
        }
        if is_in_tag {
            units += UNITS_PER_TAG_BYTE;
        }
        is_in_tag = byte == b'<' || is_in_tag && byte != b'>' && !byte.is_ascii_whitespace();
        is_in_address = match byte {
            b':' | b'w' => is_in_address || is_address(byte, after()),
            _ => is_in_address && !byte.is_ascii_whitespace(),
        };
        match byte {
            b'$' => {
                let after = after();
                if units > MAX_UNITS || !proceed(after.len() as u64 * UNITS_PER_FORMULA_BYTE) {
                    break;
                }
                units += len_of_formula(after) as u64 * UNITS_PER_FORMULA_BYTE;
            }
            b'\n' => {
                lines += 1;
                bars = 0;
            }
            b'|' => {
                bars += 1;
                most_bars = bars.max(most_bars);
            }
            b'[' => links += 1,
            b'&' if !tables.has_names.get() => {
                tables.has_names.set(entity::make_table(after()));
            }
            _ => {}
        }
        if is_line_start && !byte.is_ascii_alphabetic() && byte < 0x80 {
            units += UNITS_PER_MARKED_LINE;
        }
        is_line_start = byte == b'\n';
    }
    units += lines * most_bars * UNITS_PER_MISSING_CELL;
    if find(text, "]:").is_some() {
        units += links * len * UNITS_PER_LINK_BYTE;
    }
    units
}

/// Tells whether an address with no marks around it can have the mark `byte` before `after`.
fn is_address(byte: u8, after: &[u8]) -> bool {
    let mark: &[u8] = if byte == b':' { b"//" } else { b"ww." };
    after.starts_with(mark)
}

/// The number of bytes that the reader looks at for the end of the formula that starts with a
/// dollar sign before `text`. A formula with no end can have all the text of its paragraph.
fn len_of_formula(text: &[u8]) -> usize {
    /// The reader permits no more open braces.
    const MAX_DEPTH: usize = 1_000;
    let is_display = text.first() == Some(&b'$');
    if !is_display && text.first().is_none_or(u8::is_ascii_whitespace) {
        return 0;
    }
    let (mut at, mut depth) = (usize::from(is_display), 0);
    while let Some(byte) = text.get(at) {
        let next = text.get(at + 1);
        match byte {
            b'$' if depth == 0 && (!is_display || next == Some(&b'$')) => break,
            b'}' if depth == 0 => break,
            b'{' if depth == MAX_DEPTH => break,
            b'\n' if next == Some(&b'\n') => break,
            b'{' => depth += 1,
            b'}' => depth -= 1,
            b'\\' => at += 1,
            b'%' => {
                let comment = text.get(at..).unwrap_or_default();
                let end = comment.iter().position(|byte| *byte == b'\n');
                at += end.map_or(comment.len(), |end| end.saturating_sub(1));
            }
            _ => {}
        }
        at += 1;
    }
    at.min(text.len())
}

/// Tells whether the run has the memory for the blocks of `text`, and stops the run as
/// [`proceed`] does when it does not. Each number is a little above the measured memory.
pub fn has_memory(text: &str) -> bool {
    /// The run always has the memory for a text of this length with no table.
    const SHORT_BYTES: usize = 8 << 10;
    const UNITS_PER_BYTE: u64 = 70;
    const MEMORY_PER_BYTE: u64 = 30;
    /// The memory to change a byte to a normal form.
    const MEMORY_PER_CHANGED_BYTE: u64 = 75;
    const MEMORY_PER_MISSING_CELL: u64 = 75;
    const MEMORY_PER_ITEM: u64 = 650;
    if text.len() <= SHORT_BYTES && find(text, "|").is_none() {
        return true;
    }
    let len = text.len() as u64;
    if !proceed(len * UNITS_PER_BYTE) {
        return false;
    }
    let mut memory = len * MEMORY_PER_BYTE;
    let (wide, _) = wide_bytes(text.as_bytes());
    if has_other_forms(text, wide) {
        memory += wide * MEMORY_PER_CHANGED_BYTE;
    }
    // The search for other forms used a part of the fuel for the loop.
    if !proceed(len * UNITS_PER_BYTE) {
        return false;
    }
    let (mut lines, mut bars, mut most_bars) = (0, 0, 0_u64);
    let mut before = 0;
    for &byte in text.as_bytes() {
        memory += match byte {
            b':' | b'@' => 250,
            // An address with no marks around it can start with `www.`.
            b'.' if before == b'w' => 250,
            b'\\' => 200,
            b'[' => 160,
            b'*' | b'_' | b'~' | b'^' => 110,
            b'"' => 105,
            b'|' => 100,
            b'<' => 95,
            b' ' | b'\t' | b'\r' => 55,
            b'`' => 20,
            b'>' => 300,
            b'\n' => 110,
            _ => 0,
        };
        if byte.is_ascii_whitespace() && matches!(before, b'-' | b'+' | b'*' | b'.' | b')') {
            memory += MEMORY_PER_ITEM;
        }
        match byte {
            b'\n' => (lines, bars) = (lines + 1, 0),
            b'|' => {
                bars += 1;
                most_bars = bars.max(most_bars);
            }
            _ => {}
        }
        before = byte;
    }
    memory += lines * most_bars * MEMORY_PER_MISSING_CELL;
    can_hold(usize::try_from(memory).unwrap_or(usize::MAX))
}

/// Asks the host for the fuel and the memory to read `text` as Markdown.
///
/// # Errors
///
/// [`Failure::Limit`] when the host does not have them.
pub fn check(text: &str) -> Result<(), Failure> {
    /// The measured fuel to count the parts of one byte.
    const UNITS_PER_COUNTED_BYTE: u64 = 30;
    check_fuel(text.len() as u64 * UNITS_PER_COUNTED_BYTE)?;
    if !has_memory(text) {
        return Err(Failure::Limit);
    }
    check_fuel(units(text, &Tables::default()))
}

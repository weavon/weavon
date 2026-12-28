//! The names in the maps of a quiz, and the fuel of a message with such a name.
//!
//! The YAML reader makes a message for two equal names in one map. It writes the name, and
//! the names of the maps around it. For each letter it looks up whether it can print it, and
//! this uses much more fuel for a letter that is not in ASCII.

use weavon_plugin_kit::work::check_fuel;
use weavon_plugin_sdk::Failure;

use super::keys::skip_spaces;

/// The largest number of maps around a name.
const MAX_OUTER: u64 = super::parse::MAX_DEPTH as u64;
/// The measured fuel of a message with the two equal names, for each letter of one of them.
/// The first byte of a letter tells its number of bytes and its script.
const UNITS_PER_ASCII: u64 = 400;
const UNITS_OF_TWO_BYTES: u64 = 5_300;
const UNITS_OF_THREE_BYTES: u64 = 6_800;
const UNITS_OF_SOUTH_ASIAN: u64 = 15_100;
const UNITS_OF_FOUR_BYTES: u64 = 17_400;

/// The fuel to write the names of a text.
#[derive(Default)]
pub(super) struct Names {
    longest: u64,
    /// The longest name with a value that can be a map or a list.
    longest_outer: u64,
    /// The fuel to write each name into a message.
    pub(super) all: u64,
    /// The end of the last name after a question mark.
    end_of_open: usize,
    /// The start of the last name in brackets.
    start_in_brackets: usize,
    /// The end of the last comment in brackets, and the start of the text after it.
    after_comment: (usize, usize),
}

impl Names {
    /// The fuel of the message about two equal names. The reader ends after this message.
    pub(super) fn units(&self) -> u64 {
        self.longest + self.all.min(self.longest_outer * MAX_OUTER)
    }

    /// Adds the name that starts in the line at `start`.
    ///
    /// # Errors
    ///
    /// [`Failure::Limit`] without the fuel to look for the end of the name.
    pub(super) fn add_in_line(&mut self, text: &[u8], start: usize) -> Result<(), Failure> {
        let rest = rest_of(text, start)?;
        let mut line = skip_spaces(rest);
        line = line.strip_prefix(b"---").map_or(line, skip_spaces);
        while let [mark @ (b'-' | b'?' | b':'), after @ ..] = line
            && starts_blank(after)
        {
            if *mark == b'?' {
                self.add_open(text, text.len() - after.len());
                return Ok(());
            }
            line = skip_spaces(after);
        }
        line = skip_properties(line);
        match line {
            [b'#' | b'[' | b'{' | b'|' | b'>', ..] => {}
            [quote @ (b'"' | b'\''), after @ ..] => {
                let end = end_of_quoted(after, *quote, Some(b'\n'));
                let (name, rest) = after.split_at(end);
                if let [b':', value @ ..] = skip_spaces(rest.get(1..).unwrap_or_default()) {
                    self.add(name, *quote == b'"', can_be_map(skip_spaces(value)));
                }
            }
            _ => {
                let mut ends = line.iter().enumerate();
                let end = ends.find_map(|(at, byte)| match byte {
                    b'\n' => Some(None),
                    b':' if line.get(at + 1..).is_none_or(starts_blank) => Some(Some(at)),
                    _ => None,
                });
                if let Some((name, [_, value @ ..])) = end.flatten().map(|end| line.split_at(end)) {
                    self.add(name, false, can_be_map(skip_spaces(value)));
                }
            }
        }
        Ok(())
    }

    /// Adds the name after the question mark before `start`. It can have more than one line,
    /// and it ends before the line of its colon.
    fn add_open(&mut self, text: &[u8], start: usize) {
        if start < self.end_of_open {
            return;
        }
        let rest = text.get(start..).unwrap_or_default();
        let is_block = matches!(rest.trim_ascii_start(), [b'|' | b'>', ..]);
        let mut len = 0;
        for line in rest.split_inclusive(|byte| *byte == b'\n') {
            if len > 0 && !is_block && skip_spaces(line).starts_with(b":") {
                break;
            }
            len += line.len();
        }
        self.end_of_open = start + len;
        self.add(rest.get(..len).unwrap_or_default(), true, true);
    }

    /// Adds the name that can start in brackets at `start`. `is_in_braces` tells that it does
    /// not need a value.
    ///
    /// # Errors
    ///
    /// [`Failure::Limit`] without the fuel to look for the end of the name.
    pub(super) fn add_in_brackets(
        &mut self,
        text: &[u8],
        start: usize,
        is_in_braces: bool,
    ) -> Result<(), Failure> {
        let mut rest = rest_of(text, start)?.trim_ascii_start();
        if rest.starts_with(b"#") {
            // Another comment can follow. Its text then counts as a part of the name.
            rest = self.skip_comment(text, text.len() - rest.len());
        }
        if let [b'?', after @ ..] = rest
            && starts_blank(after)
        {
            rest = after.trim_ascii_start();
        }
        rest = skip_properties(rest).trim_ascii_start();
        let start = text.len() - rest.len();
        if start <= self.start_in_brackets {
            return Ok(());
        }
        self.start_in_brackets = start;
        let (name, after, is_escaped) = match rest {
            [quote @ (b'"' | b'\''), rest @ ..] => {
                let (name, after) = rest.split_at(end_of_quoted(rest, *quote, None));
                (name, after.get(1..).unwrap_or_default(), *quote == b'"')
            }
            _ => {
                let mut bytes = rest.iter().enumerate();
                let end = bytes.position(|(at, byte)| match byte {
                    b',' | b'[' | b']' | b'{' | b'}' => true,
                    b':' => rest.get(at + 1..).is_none_or(ends_plain),
                    _ => false,
                });
                let (name, after) = rest.split_at(end.unwrap_or(rest.len()));
                (name, after, false)
            }
        };
        let value = match after.trim_ascii_start() {
            [b':', value @ ..] => Some(value.trim_ascii_start()),
            // The colon can come after a comment.
            after => (after.starts_with(b"#") || name.contains(&b'#')).then_some(&b""[..]),
        };
        if value.is_some() || is_in_braces {
            self.add(name, is_escaped, value.is_some_and(can_be_map));
        }
        Ok(())
    }

    /// The text after the comment at `start`. Each comma of a comment has the same text after
    /// the comment.
    fn skip_comment<'t>(&mut self, text: &'t [u8], start: usize) -> &'t [u8] {
        if start >= self.after_comment.0 {
            let rest = text.get(start..).unwrap_or_default();
            let end = rest.iter().position(|byte| *byte == b'\n');
            let after = rest.get(end.unwrap_or(rest.len())..).unwrap_or_default();
            let next = after.trim_ascii_start();
            self.after_comment = (text.len() - after.len(), text.len() - next.len());
        }
        text.get(self.after_comment.1..).unwrap_or_default()
    }

    fn add(&mut self, name: &[u8], is_escaped: bool, is_outer: bool) {
        let units = name.iter().map(|byte| match byte {
            b'\\' if is_escaped => UNITS_OF_FOUR_BYTES,
            _ => units_of_letter(*byte),
        });
        let units = units.sum();
        self.all += units;
        self.longest = self.longest.max(units);
        if is_outer {
            self.longest_outer = self.longest_outer.max(units);
        }
    }
}

/// The part of `text` after `start`, when the run has the fuel to look at each byte of it
/// for all the counts of a quiz. The reader needs more fuel for the same bytes.
fn rest_of(text: &[u8], start: usize) -> Result<&[u8], Failure> {
    const UNITS_PER_BYTE: u64 = 170;
    let rest = text.get(start..).unwrap_or_default();
    check_fuel(rest.len() as u64 * UNITS_PER_BYTE).map(|()| rest)
}

/// The fuel of the letter with the first byte `byte`.
pub(super) fn units_of_letter(byte: u8) -> u64 {
    match byte {
        0..0x80 => UNITS_PER_ASCII,
        0x80..0xC0 => 0,
        0xC0..0xE0 => UNITS_OF_TWO_BYTES,
        0xE0 | 0xE1 => UNITS_OF_SOUTH_ASIAN,
        0xE2..0xF0 => UNITS_OF_THREE_BYTES,
        0xF0.. => UNITS_OF_FOUR_BYTES,
    }
}

/// The place of the quote that ends the text after a quote, or the place of `stop`.
fn end_of_quoted(text: &[u8], quote: u8, stop: Option<u8>) -> usize {
    let mut is_escaped = false;
    let end = text.iter().enumerate().position(|(at, byte)| {
        if is_escaped {
            is_escaped = false;
            return false;
        }
        is_escaped = match byte {
            b'\\' => quote == b'"',
            b'\'' => quote == b'\'' && text.get(at + 1) == Some(&b'\''),
            _ => false,
        };
        !is_escaped && *byte == quote || Some(*byte) == stop
    });
    end.unwrap_or(text.len())
}

/// Tells whether the value at the start of `text` can be a map or a list, which is also the
/// case for an alias. Another value is a text.
fn can_be_map(text: &[u8]) -> bool {
    matches!(
        text,
        [] | [
            b'\n' | b'\r' | b'#' | b'[' | b'{' | b'!' | b'&' | b'*' | b'?' | b'-',
            ..
        ]
    )
}

/// Tells whether a plain text in brackets ends at a colon before `text`.
fn ends_plain(text: &[u8]) -> bool {
    starts_blank(text) || matches!(text, [b',' | b'[' | b']' | b'{' | b'}', ..])
}

fn starts_blank(text: &[u8]) -> bool {
    text.first().is_none_or(u8::is_ascii_whitespace)
}

/// Skips a tag and an anchor.
fn skip_properties(mut text: &[u8]) -> &[u8] {
    while matches!(text, [b'!' | b'&', ..]) {
        let is_end = |byte: &u8| byte.is_ascii_whitespace() || b",[]{}".contains(byte);
        let end = text.iter().position(is_end).unwrap_or(text.len());
        text = skip_spaces(text.get(end..).unwrap_or_default());
    }
    text
}

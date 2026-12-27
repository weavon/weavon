//! The inlines of a table cell, as Pandoc JSON.

use weavon_ast::json::write_escaped_str;
use weavon_plugin_sdk::{Failure, proceed};

use super::{PART_BYTES, copy, units};
use crate::text::next_word;
use crate::work::{push, push_text};

/// The largest number of quotes and other bytes with an escape in the JSON that a cell
/// makes without a question to the host.
const UNASKED_ESCAPES: u64 = 64;
/// The memory of a new cell above the length of its text. A usual cell fits, so it
/// does not copy its bytes to a larger memory.
pub(super) const CELL_BYTES: usize = 96;

/// The inline between two other inlines, with the commas around it.
pub(super) const SPACE: &str = r#",{"t":"Space"},"#;
const LINE_BREAK: &str = r#",{"t":"LineBreak"},"#;
pub(super) const STR: &str = r#"{"t":"Str","c":"#;

/// The inlines of a table cell or of a definition, as Pandoc JSON. It uses less
/// fuel than a list of blocks.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Cell {
    pub(super) json: String,
    /// The text after `json`. The writer makes its JSON in parts, because the JSON of
    /// a long text can need more memory and more fuel than the host has.
    pub(super) rest: Option<Rest>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Rest {
    /// The words of texts.
    Words(Box<Texts>),
    /// The text of a code inline that `json` starts.
    Code(String),
}

/// Texts in one memory, because the release of one memory for each text uses much fuel.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(super) struct Texts {
    all: String,
    /// The inline before the first word of each text, and the end of the text in `all`.
    ends: Vec<(&'static str, usize)>,
}

impl Texts {
    fn push(&mut self, mark: &'static str, text: &str) -> Result<(), Failure> {
        push_text(&mut self.all, text)?;
        push(&mut self.ends, (mark, self.all.len()))
    }

    pub(super) fn iter(&self) -> impl Iterator<Item = (&'static str, &str)> {
        let mut start = 0;
        self.ends.iter().map(move |&(mark, end)| {
            let text = self.all.get(start..end).unwrap_or_default();
            start = end;
            (mark, text)
        })
    }
}

/// Adds the words of `text` to `json`, with a space between two words and `mark` before
/// the first word when `has_inline` is set. It stops at a long `json` or a long word, and
/// gives the text that is left.
pub(super) fn add_words<'t>(
    json: &mut String,
    mark: &mut &'static str,
    has_inline: &mut bool,
    mut text: &'t str,
) -> &'t str {
    while let Some((word, after)) = next_word(text) {
        if json.len().max(word.len()) > PART_BYTES {
            break;
        }
        if std::mem::replace(has_inline, true) {
            json.push_str(mark);
        }
        *mark = SPACE;
        json.push_str(STR);
        write_escaped_str(json, word);
        json.push('}');
        text = after;
    }
    text
}

/// Tells whether the JSON of `text` can need more fuel than the run keeps between two
/// questions to the host.
fn is_long(text: &str) -> bool {
    text.len() > PART_BYTES || units::escapes(text) > UNASKED_ESCAPES
}

/// Tells whether the start of `text` can be in a cell with no question to the host.
fn has_short_start(text: &str) -> bool {
    /// The measured fuel to count the escapes.
    const UNITS_PER_BYTE: u64 = 5;
    let can_count = text.len() <= PART_BYTES || proceed(text.len() as u64 * UNITS_PER_BYTE);
    can_count && units::escapes(text) <= UNASKED_ESCAPES
}

impl Cell {
    /// The words of `text`.
    pub fn text(text: &str) -> Cell {
        Cell::lines([text])
    }

    /// The words of each line, with a line break between two lines. A line with
    /// no word is not in the cell. Without the fuel or the memory for a long line, this
    /// ends the run as [`proceed`] does.
    pub fn lines<'t>(lines: impl IntoIterator<Item = &'t str>) -> Cell {
        let mut cell = Cell::default();
        let json = &mut cell.json;
        let mut has_inline = false;
        for line in lines {
            if line.is_empty() {
                continue;
            }
            if let Some(Rest::Words(rest)) = &mut cell.rest {
                if rest.push(LINE_BREAK, line).is_err() {
                    break;
                }
                continue;
            }
            if json.is_empty() {
                json.reserve(line.len().min(PART_BYTES) + CELL_BYTES);
            }
            let mut mark = LINE_BREAK;
            let rest = if has_short_start(line) {
                add_words(json, &mut mark, &mut has_inline, line)
            } else {
                line
            };
            if next_word(rest).is_some() {
                let mut texts = Texts::default();
                if texts.push(mark, rest).is_err() {
                    break;
                }
                cell.rest = Some(Rest::Words(Box::new(texts)));
            }
        }
        cell
    }

    /// `text` as code.
    pub fn code(text: &str) -> Cell {
        let mut cell = Cell::default();
        if text.is_empty() {
            return cell;
        }
        let start = r#"{"t":"Code","c":[["",[],[]],"#;
        if is_long(text) {
            cell.json.push_str(start);
            cell.rest = Some(Rest::Code(copy(text)));
        } else {
            cell.json.reserve(text.len() + CELL_BYTES);
            cell.json.push_str(start);
            write_escaped_str(&mut cell.json, text);
            cell.json.push_str("]}");
        }
        cell
    }

    /// Tells whether the cell has no inline.
    pub fn is_empty(&self) -> bool {
        self.json.is_empty() && self.rest.is_none()
    }
}

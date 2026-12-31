use weavon_ast::slicing::SliceExt as _;

use crate::document::{BlockKind, DocumentText, address};
use crate::error::{IndexError, Result};
use crate::limits::Interrupt;

const ABBREVIATIONS: &str = "al apr art aug co corp dec dr e.g eq etc feb fig i.e inc jan jul jun ltd mar mr mrs ms no nov oct prof sec sep sept vs";

/// Counts the tokens of a text for [`read_within`].
///
/// A closure `Fn(&str) -> usize` is a counter. A counter that gives a
/// count for each piece of a text and a lower count for the whole text is
/// also correct, because [`read_within`] counts the text that it returns.
pub trait TokenCounter {
    /// Returns the number of tokens of `text`.
    fn count(&self, text: &str) -> usize;
}

impl<F: Fn(&str) -> usize> TokenCounter for F {
    fn count(&self, text: &str) -> usize {
        self(text)
    }
}

/// The counter that gives one token for each UTF-8 byte.
///
/// No tokenizer that has a token for each byte, such as the byte-level BPE
/// of GPT models, gives more tokens than bytes. So this count is an upper
/// bound when the exact tokenizer is not known.
#[derive(Debug, Clone, Copy, Default)]
pub struct ByteCounter;

impl TokenCounter for ByteCounter {
    fn count(&self, text: &str) -> usize {
        text.len()
    }
}

/// What part of a document a [`read_within`] result leaves out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OmissionKind {
    /// The title.
    Title,
    /// One block or more, from the block of the retry locator.
    Blocks,
    /// The text of a block after its first sentence.
    Rest,
    /// The middle rows of a table.
    Rows,
}

/// A part of a document that a [`read_within`] result leaves out.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Omission {
    /// The kind of the part.
    pub kind: OmissionKind,
    /// The number of blocks or rows, or 1 for the title and for the end of a block.
    pub count: usize,
    /// The `PATH#PART` locator that reads the first omitted block again, or
    /// the path alone for the title.
    pub retry: String,
}

/// Why a budgeted read did or did not include every part of its source document.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ReadCompleteness {
    /// The reader extracted the whole document and the token budget kept all of it.
    Complete,
    /// The source document is genuinely empty or contains only comments.
    Empty,
    /// Optional content (for example presentation speaker notes or hidden slides)
    /// was excluded by option while all requested content was extracted and kept.
    IntentionallyOmitted,
    /// All requested content was extracted, but the token budget omitted parts
    /// listed in [`BudgetedRead::omissions`].
    BudgetTruncated,
    /// One or more pages or sections could not be read or were skipped by the
    /// reader (for example scanned image-only PDF pages or skipped document sections).
    MissingContent,
}

impl ReadCompleteness {
    /// Returns the stable machine-readable name of this state.
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Complete => "complete",
            Self::Empty => "empty",
            Self::IntentionallyOmitted => "intentionally_omitted",
            Self::BudgetTruncated => "budget_truncated",
            Self::MissingContent => "missing_content",
        }
    }

    /// Returns `true` when no requested content was lost or truncated by budget.
    pub const fn is_complete(self) -> bool {
        matches!(
            self,
            Self::Complete | Self::Empty | Self::IntentionallyOmitted
        )
    }
}

/// A document that fits a token budget.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BudgetedRead {
    /// The text. Each omitted part has a marker such as
    /// `[3 blocks omitted -> read report.md#b7]`.
    pub text: String,
    /// The token count of `text`. It is never above the budget.
    pub tokens: usize,
    /// The omitted parts, in reading order.
    pub omissions: Vec<Omission>,
}

impl BudgetedRead {
    /// Returns `true` when the budget kept all the text supplied by the reader.
    pub fn is_complete(&self) -> bool {
        self.omissions.is_empty()
    }

    /// Returns `true` when the token budget did not drop any blocks or rows.
    pub fn is_budget_complete(&self) -> bool {
        self.omissions.is_empty()
    }

    /// Classifies the read by separating unreadable/missing source content,
    /// token-budget truncation, intentional omissions, and genuinely empty inputs.
    pub fn completeness(
        &self,
        empty_source: bool,
        has_missing: bool,
        has_intentional_omission: bool,
    ) -> ReadCompleteness {
        if has_missing {
            ReadCompleteness::MissingContent
        } else if !self.omissions.is_empty() {
            ReadCompleteness::BudgetTruncated
        } else if has_intentional_omission {
            ReadCompleteness::IntentionallyOmitted
        } else if empty_source {
            ReadCompleteness::Empty
        } else {
            ReadCompleteness::Complete
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Level {
    Omitted,
    Short,
    Full,
}

struct Unit {
    heading: bool,
    locator: Option<String>,
    full: String,
    short: Option<(String, Omission)>,
    level: Level,
}

/// Returns the text of `document` in at most `max_tokens` tokens of `counter`.
///
/// The whole document comes back when it fits. Otherwise the result keeps
/// the title and each heading, the first sentence of each paragraph, and
/// the header, the first row and the last row of each table. It then gives
/// the full text back to blocks in reading order while the budget permits.
/// When the budget is too small for that, it omits blocks from the end,
/// headings last, and gives no full text back. Each omitted part has a
/// marker with a locator that reads the part again, such as
/// `[2 rows omitted -> read invoice.md#b4]`. When the budget is too small
/// for the markers, the text is empty and [`BudgetedRead::omissions`]
/// still holds each locator.
///
/// A table is a block whose lines each start with `|`, or whose lines
/// each have the same number of tabs.
///
/// # Errors
///
/// [`IndexError::Cancelled`] or [`IndexError::Timeout`] from `interrupt`.
pub fn read_within(
    path: &str,
    document: &DocumentText,
    max_tokens: usize,
    counter: &dyn TokenCounter,
    interrupt: &Interrupt,
) -> Result<BudgetedRead, IndexError> {
    let mut units = Vec::with_capacity(document.blocks.len() + 1);
    if !document.title.is_empty() {
        units.push(Unit {
            heading: true,
            locator: None,
            full: weavon_data::concat2("# ", &document.title),
            short: None,
            level: Level::Full,
        });
    }
    for block in &document.blocks {
        interrupt.poll()?;
        let retry = address(path, block.locator.as_str());
        let (full, short) = match block.kind {
            BlockKind::Title | BlockKind::Heading => {
                (weavon_data::concat2("## ", &block.text), None)
            }
            BlockKind::Body => (block.text.clone(), shorten(&block.text, &retry)),
        };
        units.push(Unit {
            heading: block.kind != BlockKind::Body,
            locator: Some(retry),
            full,
            short,
            level: Level::Full,
        });
    }
    let tokens_of = |units: &[Unit]| counter.count(&render(path, units).0);
    if tokens_of(&units) > max_tokens {
        let mut order = Vec::with_capacity(units.len());
        for heading in [false, true] {
            for (at, unit) in units.iter().enumerate().rev() {
                if unit.heading == heading {
                    order.push(at);
                }
            }
        }
        let omit = |units: &mut [Unit], count: usize| {
            for unit in units.iter_mut() {
                unit.level = if unit.short.is_some() {
                    Level::Short
                } else {
                    Level::Full
                };
            }
            for &at in &order[..count] {
                units[at].level = Level::Omitted;
            }
        };
        let (mut low, mut high) = (0, order.len());
        while low < high {
            interrupt.poll()?;
            let middle = low + (high - low) / 2;
            omit(&mut units, middle);
            if tokens_of(&units) <= max_tokens {
                high = middle;
            } else {
                low = middle + 1;
            }
        }
        omit(&mut units, low);
        if low == 0 {
            let given = give_back(&mut units, max_tokens, path, counter, interrupt)?;
            take_back_until_fits(&mut units, given, max_tokens, path, counter, interrupt)?;
        }
    }
    let (mut text, omissions) = render(path, &units);
    let mut tokens = counter.count(&text);
    if tokens > max_tokens {
        text.clear();
        tokens = counter.count(&text);
    }
    Ok(BudgetedRead {
        text,
        tokens,
        omissions,
    })
}

fn give_back(
    units: &mut [Unit],
    max_tokens: usize,
    path: &str,
    counter: &dyn TokenCounter,
    interrupt: &Interrupt,
) -> Result<Vec<usize>> {
    let mut spare = max_tokens.saturating_sub(counter.count(&render(path, units).0));
    let mut given = Vec::new();
    for (at, unit) in units.iter_mut().enumerate() {
        let Some((short, _)) = &unit.short else {
            continue;
        };
        interrupt.poll()?;
        let extra = counter
            .count(&unit.full)
            .saturating_sub(counter.count(short));
        if extra <= spare {
            spare -= extra;
            unit.level = Level::Full;
            given.push(at);
        }
    }
    Ok(given)
}

fn take_back_until_fits(
    units: &mut [Unit],
    mut given: Vec<usize>,
    max_tokens: usize,
    path: &str,
    counter: &dyn TokenCounter,
    interrupt: &Interrupt,
) -> Result<()> {
    while counter.count(&render(path, units).0) > max_tokens {
        interrupt.poll()?;
        let Some(at) = given.pop() else {
            break;
        };
        units[at].level = Level::Short;
    }
    Ok(())
}

fn render(path: &str, units: &[Unit]) -> (String, Vec<Omission>) {
    let mut text = String::new();
    let mut omissions = Vec::new();
    let mut at = 0;
    while at < units.len() {
        let unit = &units[at];
        match (unit.level, &unit.short) {
            (Level::Full, _) | (Level::Short, None) => piece(&mut text, &unit.full),
            (Level::Short, Some((short, omission))) => {
                piece(&mut text, short);
                omissions.push(omission.clone());
            }
            (Level::Omitted, _) => {
                let Some(retry) = &unit.locator else {
                    omissions.push(Omission {
                        kind: OmissionKind::Title,
                        count: 1,
                        retry: path.to_owned(),
                    });
                    at += 1;
                    continue;
                };
                let count = units[at..]
                    .iter()
                    .take_while(|unit| unit.level == Level::Omitted)
                    .count();
                let noun = if count == 1 { "block" } else { "blocks" };
                let mut marker = String::from("[");
                push_omitted(&mut marker, count, noun, retry);
                piece(&mut text, &marker);
                omissions.push(Omission {
                    kind: OmissionKind::Blocks,
                    count,
                    retry: retry.clone(),
                });
                at += count;
                continue;
            }
        }
        at += 1;
    }
    (text, omissions)
}

fn piece(text: &mut String, part: &str) {
    if !text.is_empty() {
        text.push_str("\n\n");
    }
    text.push_str(part);
}

fn push_omitted(out: &mut String, count: usize, noun: &str, retry: &str) {
    weavon_data::push_usize(out, count);
    weavon_data::push_slices(out, &[" ", noun, " omitted -> read ", retry, "]"]);
}

fn shorten(text: &str, retry: &str) -> Option<(String, Omission)> {
    if let Some(table) = table_frame(text, retry) {
        return Some(table);
    }
    let end = first_sentence_end(text)?;
    let short = weavon_data::concat4(text.at(..end), " [rest omitted -> read ", retry, "]");
    let omission = Omission {
        kind: OmissionKind::Rest,
        count: 1,
        retry: retry.to_owned(),
    };
    Some((short, omission))
}

fn table_frame(text: &str, retry: &str) -> Option<(String, Omission)> {
    let lines: Vec<&str> = text.lines().collect();
    let tabs = lines.first()?.matches('\t').count();
    let piped = lines.iter().all(|line| line.trim_start().starts_with('|'));
    let tabbed = tabs > 0 && lines.iter().all(|line| line.matches('\t').count() == tabs);
    if !piped && !tabbed {
        return None;
    }
    let rule =
        |line: &str| line.contains('-') && line.chars().all(|c| matches!(c, '|' | '-' | ':' | ' '));
    let header = if piped && lines.get(1).is_some_and(|line| rule(line)) {
        2
    } else {
        1
    };
    let rows = lines.len().checked_sub(header + 2).filter(|&n| n > 0)?;
    let mut short = lines[..=header].join("\n");
    let noun = if rows == 1 { "row" } else { "rows" };
    short.push_str("\n[");
    push_omitted(&mut short, rows, noun, retry);
    short.push('\n');
    short.push_str(lines[lines.len() - 1]);
    let omission = Omission {
        kind: OmissionKind::Rows,
        count: rows,
        retry: retry.to_owned(),
    };
    Some((short, omission))
}

fn first_sentence_end(text: &str) -> Option<usize> {
    for (at, c) in text.char_indices() {
        let end = at + c.len_utf8();
        let ends = match c {
            '。' | '！' | '？' => true,
            '.' | '!' | '?' => {
                let after = text
                    .at(end..)
                    .trim_start_matches(['"', '\'', ')', '\u{201D}']);
                let gap = after.len() - after.trim_start().len();
                let next = after.trim_start().chars().next();
                gap > 0
                    && next.is_some_and(|n| {
                        n.is_uppercase()
                            || n.is_numeric()
                            || matches!(n, '"' | '\'' | '(' | '[' | '\u{201C}')
                    })
                    && !(c == '.' && is_abbreviation(text.at(..at)))
            }
            _ => false,
        };
        if ends {
            let close = text.at(end..).len()
                - text
                    .at(end..)
                    .trim_start_matches(['"', '\'', ')', '\u{201D}'])
                    .len();
            let end = end + close;
            return (!text.at(end..).trim().is_empty()).then_some(end);
        }
    }
    None
}

fn is_abbreviation(head: &str) -> bool {
    let before = head.trim_end_matches(|c: char| c.is_alphanumeric() || c == '.');
    let word = head.at(before.len()..);
    let mut letters = word.chars();
    letters.next().is_some_and(char::is_alphabetic) && letters.next().is_none()
        || ABBREVIATIONS
            .split(' ')
            .any(|abbreviation| word.eq_ignore_ascii_case(abbreviation))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_first_sentence_skips_abbreviations_and_decimals() {
        fn end(text: &str) -> Option<&str> {
            first_sentence_end(text).map(|end| &text[..end])
        }
        assert_eq!(
            end("Mr. Smith paid $4.50 to Acme Inc. on Monday. Then he left."),
            Some("Mr. Smith paid $4.50 to Acme Inc. on Monday.")
        );
        assert_eq!(end("One sentence only."), None);
        assert_eq!(
            end("See A. Jones, e.g. Section 4. The rest."),
            Some("See A. Jones, e.g. Section 4.")
        );
        assert_eq!(end("他来了。我走了。"), Some("他来了。"));
        assert_eq!(end("\"Quoted.\" Next."), Some("\"Quoted.\""));
        assert_eq!(
            end("It is the “Buyer. Then pay — cash."),
            Some("It is the “Buyer.")
        );
        assert_eq!(
            end("Pay “Mr. Smith” now. Then go."),
            Some("Pay “Mr. Smith” now.")
        );
    }
}

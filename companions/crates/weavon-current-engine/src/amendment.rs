//! Amendments, and the instructions that they give.

use std::fmt;
use std::num::NonZeroU32;

use crate::address::Reference;
use crate::doc_tree::{Document, SourceId};
use crate::label::InvalidName;

/// A calendar date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date {
    year: u16,
    month: u8,
    day: u8,
}

impl Date {
    /// Reads a date in the form `2026-02-01`.
    ///
    /// # Errors
    ///
    /// The text has a different form, or the calendar has no such day.
    pub fn new(text: &str) -> Result<Self, InvalidName> {
        const INVALID: InvalidName = InvalidName::expected("a date such as `2026-02-01`");
        let digits = |range: std::ops::Range<usize>| {
            text.get(range)
                .filter(|part| part.bytes().all(|b| b.is_ascii_digit()))
                .ok_or(INVALID)
        };
        let year: u16 = digits(0..4)?.parse().map_err(|_| INVALID)?;
        let month: u8 = digits(5..7)?.parse().map_err(|_| INVALID)?;
        let day: u8 = digits(8..10)?.parse().map_err(|_| INVALID)?;
        let leap =
            year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400));
        let days = match month {
            2 if leap => 29,
            2 => 28,
            4 | 6 | 9 | 11 => 30,
            1..=12 => 31,
            _ => 0,
        };
        let dashes = text.get(4..5) == Some("-") && text.get(7..8) == Some("-");
        if text.len() != 10 || !dashes || !(1..=days).contains(&day) {
            return Err(INVALID);
        }
        Ok(Date { year, month, day })
    }
}

impl fmt::Display for Date {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

/// The day from which a change is in force.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Effective {
    /// The change is in force from this day.
    On(Date),
    /// The change waits for a notice that gives the day.
    DelayedIndefinitely,
}

/// The place of an amendment in its series, as in `Amendment No. 2`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct AmendmentNumber(NonZeroU32);

impl AmendmentNumber {
    /// Returns the number, or `None` for zero.
    pub fn new(number: u32) -> Option<Self> {
        NonZeroU32::new(number).map(AmendmentNumber)
    }

    pub(crate) const fn get(self) -> u32 {
        self.0.get()
    }
}

impl fmt::Display for AmendmentNumber {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Amendment No. {}", self.0)
    }
}

/// An earlier amendment that an amendment builds on.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Citation {
    /// The amendment with this number.
    Number(AmendmentNumber),
    /// The amendment, or the base text, with this source name.
    Source(SourceId),
}

impl fmt::Display for Citation {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Citation::Number(number) => number.fmt(f),
            Citation::Source(source) => source.fmt(f),
        }
    }
}

/// The part of a paragraph or a section that a clause changes.
///
/// `Revise paragraph (a)` replaces the paragraph with its subparagraphs, and
/// `revise paragraph (a) introductory text` keeps them. The caller states
/// which one the clause says.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Extent {
    /// The text with everything inside it.
    Whole,
    /// The text before the first subparagraph.
    IntroductoryText,
    /// The heading of a section or an attachment, on a line of its own.
    Heading,
}

/// What stays after a part is removed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Removal {
    /// Nothing stays.
    Delete,
    /// The label stays with the word `[Reserved]`.
    Reserve,
}

/// How many times a quoted text can occur.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Occurrences {
    /// Exactly one time. A second occurrence is a refusal.
    One,
    /// One or more times, for a clause that says `each place it appears`.
    Each,
}

/// The change that one clause asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Operation {
    /// Replaces a section or a paragraph.
    ReviseParagraph {
        /// The section or the paragraph.
        target: Reference,
        /// The part of it that changes.
        extent: Extent,
        /// The new text, which starts with the same label.
        content: String,
    },
    /// Adds a section, a paragraph or an attachment that is not there.
    AddParagraph {
        /// The address of the new text.
        target: Reference,
        /// The new text, which starts with its label.
        content: String,
    },
    /// Removes a section, a paragraph or an attachment.
    RemoveParagraph {
        /// The part to remove.
        target: Reference,
        /// What stays in its place.
        removal: Removal,
    },
    /// Gives a new label to a part, and moves it when its place changes.
    RedesignateParagraph {
        /// The part as the text has it now.
        from: Reference,
        /// The new address.
        to: Reference,
    },
    /// Replaces an exhibit, a schedule, an annex, an appendix or an
    /// attachment. The new text can have a new label, as when `Exhibit D-1`
    /// takes the place of `Exhibit D`.
    ReplaceExhibitOrSchedule {
        /// The attachment.
        target: Reference,
        /// The new text with its heading.
        content: String,
    },
    /// Replaces a quoted text, letter for letter. Enclose each nonempty
    /// string in straight or curly double quotes in the source clause.
    ReplaceQuotedSpan {
        /// The place that the clause names.
        within: Reference,
        /// The part of that place.
        extent: Extent,
        /// The quoted text that is there.
        find: String,
        /// The quoted text that takes its place. It can be empty.
        replace: String,
        /// How many times the quoted text can occur.
        occurrences: Occurrences,
    },
}

/// One clause of an amendment, with the change that it asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Instruction {
    /// The name of the request, which the result repeats.
    pub request_id: String,
    /// The clause, word for word as the amendment has it.
    pub clause: String,
    /// The day of this clause, when it is not the day of the amendment.
    pub effective: Option<Effective>,
    /// The change.
    pub operation: Operation,
    /// The candidate that the caller selected after a question.
    pub choice: Option<String>,
}

impl Instruction {
    /// Returns an instruction with the date of its amendment and no choice.
    pub fn new(request_id: &str, clause: &str, operation: Operation) -> Self {
        Instruction {
            request_id: request_id.to_owned(),
            clause: clause.to_owned(),
            effective: None,
            operation,
            choice: None,
        }
    }
}

/// One amendment.
#[derive(Debug, Clone)]
pub struct Amendment {
    /// The complete text of the amendment.
    pub document: Document,
    /// Its place in the series, when it has a number.
    pub number: Option<AmendmentNumber>,
    /// The day from which it is in force.
    pub effective: Effective,
    /// The earlier amendments that it builds on. The engine also reads each
    /// `Amendment No. 1`, `Amendment #1` or `First Amendment` in the text.
    pub cites: Vec<Citation>,
    /// The clauses in their order. An empty list states that the amendment
    /// changes no text, so give each clause that does.
    pub instructions: Vec<Instruction>,
}

/// The text to change, and what it has already.
#[derive(Debug, Clone)]
pub struct Baseline {
    /// The text.
    pub document: Document,
    /// The day for which the text is right, when it is known.
    pub text_date: Option<Date>,
    /// The last numbered amendment that the text has already.
    pub applied_through: Option<AmendmentNumber>,
}

#[cfg(test)]
mod tests {
    use super::Date;

    #[test]
    fn a_date_is_a_day_of_the_calendar() -> Result<(), crate::InvalidName> {
        assert_eq!(Date::new("2024-02-29")?.to_string(), "2024-02-29");
        assert!(Date::new("2026-02-01")? < Date::new("2026-06-01")?);
        for text in [
            "2026-02-29",
            "2100-02-29",
            "2026-13-01",
            "2026-00-10",
            "2026-04-31",
            "2026-4-1",
            "2026/04/01",
            "+026-04-01",
            "2026-04-01 ",
            "",
        ] {
            assert!(Date::new(text).is_err(), "{text}");
        }
        Ok(())
    }
}

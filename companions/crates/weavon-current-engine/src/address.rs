//! Canonical addresses, and the references that amendments use for them.

use std::fmt;

use crate::label::{InvalidName, ParagraphLabel, PartLabel, SectionNumber};

/// One step of an [`Address`].
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Step {
    /// A named part, for example `Exhibit A` or `Article V`.
    Part(PartLabel),
    /// A numbered section.
    Section(SectionNumber),
    /// A labelled paragraph.
    Paragraph(ParagraphLabel),
    /// A heading with no number inside an attachment.
    Heading(String),
    /// The signature block after the last section.
    Closing,
}

impl fmt::Display for Step {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Step::Part(label) => label.fmt(f),
            Step::Section(number) => number.fmt(f),
            Step::Paragraph(label) => label.fmt(f),
            Step::Heading(title) => write!(f, "\"{title}\""),
            Step::Closing => f.write_str("closing"),
        }
    }
}

/// The canonical address of one part of a document, for example `2.3(c)(1)`
/// or `exhibit-a/2.1(b)`.
///
/// An address is unique in its document. When a document prints the same
/// label two times in one place, the second address ends in `~2`.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Address {
    steps: Vec<Step>,
    copies: Vec<u32>,
}

impl Address {
    pub(crate) const fn document() -> Self {
        Address {
            steps: Vec::new(),
            copies: Vec::new(),
        }
    }

    pub(crate) fn child(&self, step: Step, copy: u32) -> Self {
        let mut address = self.clone();
        address.steps.push(step);
        address.copies.push(copy);
        address
    }

    pub(crate) fn with_last_step(&self, step: Step) -> Self {
        let mut address = self.clone();
        address.steps.pop();
        address.copies.pop();
        address.child(step, 1)
    }

    /// Returns the steps from the outside to the inside.
    pub fn steps(&self) -> &[Step] {
        &self.steps
    }

    pub(crate) fn is_paragraph(&self) -> bool {
        matches!(self.steps.last(), Some(Step::Paragraph(_)))
    }

    fn split_attachment(&self) -> (Option<&PartLabel>, &[Step]) {
        match self.steps.split_first() {
            Some((Step::Part(label), rest)) if label.kind().is_attachment() => (Some(label), rest),
            _ => (None, &self.steps),
        }
    }
}

impl fmt::Display for Address {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.steps.is_empty() {
            return f.write_str("document");
        }
        for (i, (step, copy)) in self.steps.iter().zip(&self.copies).enumerate() {
            let follows_number = i > 0
                && matches!(step, Step::Paragraph(_))
                && matches!(self.steps[i - 1], Step::Section(_) | Step::Paragraph(_));
            if i > 0 && !follows_number {
                f.write_str("/")?;
            }
            step.fmt(f)?;
            if *copy > 1 {
                write!(f, "~{copy}")?;
            }
        }
        Ok(())
    }
}

/// The half of a document where a reference looks for its target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Scope {
    /// The body and each attachment. More than one match is a question.
    Anywhere,
    /// The body only.
    Body,
    /// One attachment.
    Attachment(PartLabel),
}

impl Scope {
    pub(crate) fn admits(&self, address: &Address) -> bool {
        let (attachment, _) = address.split_attachment();
        match self {
            Scope::Anywhere => true,
            Scope::Body => attachment.is_none(),
            Scope::Attachment(label) => attachment == Some(label),
        }
    }
}

/// The place that an amendment names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reference {
    /// The complete document.
    Document,
    /// A named part, for example `Exhibit A` or `Article V`.
    Part(PartLabel),
    /// A section, a paragraph, or both.
    Numbered {
        /// Where to look.
        scope: Scope,
        /// The section. A reference with no section matches in each section.
        section: Option<SectionNumber>,
        /// The path of labels, from the outside to the inside.
        paragraphs: Vec<ParagraphLabel>,
    },
    /// A part or a section with this heading.
    Titled {
        /// Where to look.
        scope: Scope,
        /// The words of the heading. The case does not matter.
        title: String,
    },
}

impl Reference {
    /// Reads a reference as an amendment prints it.
    ///
    /// These forms are known, where `NAME` is a part name.
    ///
    /// - `Section 2.3(c)(1)`, `§ 159.6(a)` and `2.3`
    /// - `paragraph (a)(1)` and `paragraph (1) of Section 2.3(c)`
    /// - `NAME`, for example `Exhibit D-1`
    /// - `NAME, Section 2.1(b)` and `Section 2.1(b) of NAME`
    /// - `Section 2.3 of the Agreement`, which looks in the body only
    ///
    /// # Errors
    ///
    /// The text has a different form. A list or a range of targets is an
    /// error, because each instruction has one target.
    pub fn parse(text: &str) -> Result<Self, InvalidName> {
        let text = text.trim();
        if let Some((label, end)) = PartLabel::at_start(text) {
            let rest = text[end..].trim_start_matches(',').trim();
            if rest.is_empty() {
                return Ok(Reference::Part(label));
            }
            if label.kind().is_attachment() {
                return numbered(rest, Scope::Attachment(label));
            }
            return Err(UNKNOWN_REFERENCE);
        }
        let Some((inner, outer)) = text.rsplit_once(" of ") else {
            return numbered(text, Scope::Anywhere);
        };
        match outer.trim().to_ascii_lowercase().as_str() {
            "the agreement" | "this agreement" => return numbered(inner, Scope::Body),
            _ => {}
        }
        if let Ok(label) = PartLabel::new(outer)
            && label.kind().is_attachment()
        {
            return numbered(inner, Scope::Attachment(label));
        }
        let inner = numbered(inner, Scope::Anywhere)?;
        let outer = numbered(outer, Scope::Anywhere)?;
        match (inner, outer) {
            (
                Reference::Numbered {
                    section: None,
                    paragraphs: last,
                    ..
                },
                Reference::Numbered {
                    scope,
                    section: Some(section),
                    mut paragraphs,
                },
            ) => {
                paragraphs.extend(last);
                Ok(Reference::Numbered {
                    scope,
                    section: Some(section),
                    paragraphs,
                })
            }
            _ => Err(UNKNOWN_REFERENCE),
        }
    }

    /// Returns a reference to a heading, for example the section of an
    /// exhibit that is entitled `Risk Management`.
    pub fn titled(title: &str, scope: Scope) -> Self {
        Reference::Titled {
            scope,
            title: title.to_owned(),
        }
    }

    /// Limits a section, a paragraph or a heading to `scope`.
    #[must_use]
    pub fn within(self, scope: Scope) -> Self {
        match self {
            Reference::Numbered {
                section,
                paragraphs,
                ..
            } => Reference::Numbered {
                scope,
                section,
                paragraphs,
            },
            Reference::Titled { title, .. } => Reference::Titled { scope, title },
            other => other,
        }
    }

    pub(crate) fn split_last_label(&self) -> Option<(Self, ParagraphLabel)> {
        let mut outer = self.clone();
        let Reference::Numbered { paragraphs, .. } = &mut outer else {
            return None;
        };
        let label = paragraphs.pop()?;
        Some((outer, label))
    }

    pub(crate) fn with_last_label(&self, last: Option<&Step>) -> Option<Self> {
        let mut reference = self.clone();
        let (Reference::Numbered { paragraphs, .. }, Some(Step::Paragraph(label))) =
            (&mut reference, last)
        else {
            return None;
        };
        *paragraphs.last_mut()? = label.clone();
        Some(reference)
    }

    pub(crate) fn matches(&self, address: &Address, title: Option<&str>) -> bool {
        match self {
            Reference::Document => address.steps.is_empty(),
            Reference::Part(label) => address.steps.last() == Some(&Step::Part(label.clone())),
            Reference::Numbered {
                scope,
                section,
                paragraphs,
            } => {
                let (_, steps) = address.split_attachment();
                let (found_section, labels) = match steps.split_first() {
                    Some((Step::Section(number), rest)) => (Some(number), rest),
                    Some((Step::Heading(_), rest)) => (None, rest),
                    _ => (None, steps),
                };
                let same_labels = labels.len() == paragraphs.len()
                    && labels
                        .iter()
                        .zip(paragraphs)
                        .all(|(step, label)| matches!(step, Step::Paragraph(l) if l == label));
                let same_section = match section {
                    Some(number) => found_section == Some(number),
                    None => !paragraphs.is_empty(),
                };
                scope.admits(address) && same_section && same_labels
            }
            Reference::Titled { scope, title: want } => {
                scope.admits(address)
                    && !address.is_paragraph()
                    && title.is_some_and(|title| same_title(title, want))
            }
        }
    }
}

impl fmt::Display for Reference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let within = |f: &mut fmt::Formatter<'_>, scope: &Scope| match scope {
            Scope::Anywhere => Ok(()),
            Scope::Body => f.write_str(" of the body"),
            Scope::Attachment(label) => write!(f, " of {label}"),
        };
        match self {
            Reference::Document => f.write_str("the document"),
            Reference::Part(label) => label.fmt(f),
            Reference::Numbered {
                scope,
                section,
                paragraphs,
            } => {
                match section {
                    Some(number) => write!(f, "section {number}")?,
                    None => f.write_str("paragraph ")?,
                }
                paragraphs.iter().try_for_each(|label| label.fmt(f))?;
                within(f, scope)
            }
            Reference::Titled { scope, title } => {
                write!(f, "the heading \"{title}\"")?;
                within(f, scope)
            }
        }
    }
}

const UNKNOWN_REFERENCE: InvalidName =
    InvalidName::expected("one reference such as `Section 2.3(c)` or `Exhibit A, Section 2.1`");

fn numbered(text: &str, scope: Scope) -> Result<Reference, InvalidName> {
    const WORDS: [&str; 7] = [
        "section ",
        "sec. ",
        "\u{a7}",
        "paragraph ",
        "subsection ",
        "subparagraph ",
        "clause ",
    ];
    let mut rest = text.trim();
    for word in WORDS {
        if let Some(head) = rest.get(..word.len())
            && head.eq_ignore_ascii_case(word)
        {
            rest = rest[word.len()..].trim_start();
            break;
        }
    }
    let section = SectionNumber::at_start(rest).map(|(number, after)| {
        rest = after.trim_start();
        number
    });
    let mut paragraphs = Vec::new();
    while let Some(after) = rest.strip_prefix('(') {
        let (label, after) = after.split_once(')').ok_or(UNKNOWN_REFERENCE)?;
        paragraphs.push(ParagraphLabel::new(label)?);
        rest = after.trim_start();
    }
    let has_target = section.is_some() || !paragraphs.is_empty();
    if !rest.is_empty() || !has_target {
        return Err(UNKNOWN_REFERENCE);
    }
    Ok(Reference::Numbered {
        scope,
        section,
        paragraphs,
    })
}

fn same_title(a: &str, b: &str) -> bool {
    let words = |text: &str| -> Vec<String> {
        text.trim_end_matches(['.', ':', ',', ' '])
            .split_whitespace()
            .map(str::to_lowercase)
            .collect()
    };
    words(a) == words(b)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_reference_forms_read_to_one_target() -> Result<(), crate::InvalidName> {
        let cases = [
            ("Section 2.3(c)(1)", "section 2.3(c)(1)"),
            ("\u{a7} 159.6(a)", "section 159.6(a)"),
            ("paragraph (z)(99)", "paragraph (z)(99)"),
            ("paragraph (1) of Section 2.3(c)", "section 2.3(c)(1)"),
            ("Exhibit D-1", "exhibit-d-1"),
            ("Exhibit A, Section 2.1(b)", "section 2.1(b) of exhibit-a"),
            ("Section 2.1 of Schedule 2.1", "section 2.1 of schedule-2.1"),
            ("Section 2.3 of the Agreement", "section 2.3 of the body"),
            ("SECTION 14.2 (a) (2)", "section 14.2(a)(2)"),
        ];
        for (text, shown) in cases {
            assert_eq!(Reference::parse(text)?.to_string(), shown);
        }
        Ok(())
    }

    #[test]
    fn a_list_a_range_or_a_narrative_is_not_a_reference() {
        for text in [
            "Sections 3.1 and 3.2",
            "paragraphs (b) through (d)",
            "Section 2.1 as needed",
            "Section 1 of Amendment #2",
            "Article V, Section 5.1",
            "(a",
            "",
        ] {
            assert!(Reference::parse(text).is_err(), "{text}");
        }
    }
}

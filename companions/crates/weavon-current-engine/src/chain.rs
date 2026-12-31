//! Checks the order of a chain of amendments before any of them runs.

use crate::amendment::{Amendment, AmendmentNumber, Baseline, Citation, Date, Effective};
use crate::resolution::{Refusal, RefusalReason, Selection};

/// Amendments whose numbers, dates and citations are in order.
#[derive(Debug, Clone, Copy)]
pub struct Chain<'a> {
    amendments: &'a [Amendment],
}

/// The first fault of a chain.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChainError {
    /// The instruction with the fault, or the source name of the amendment.
    pub request_id: String,
    /// The fault.
    pub refusal: Refusal,
}

impl<'a> Chain<'a> {
    /// Checks that `amendments` can run in this order on `baseline`, and that
    /// each change is in force on `as_of`.
    ///
    /// The amendments are never put in a different order, because the order
    /// changes the result.
    ///
    /// # Errors
    ///
    /// An amendment is missing, comes too early or too late, cites an
    /// amendment that is not applied before it, or is not in force.
    pub fn verify(
        baseline: &Baseline,
        amendments: &'a [Amendment],
        as_of: Date,
    ) -> Result<Self, ChainError> {
        let base = &baseline.document;
        if base.text().trim().is_empty() {
            let message = format!("{} has no text.", base.source());
            return Err(ChainError {
                request_id: base.source().to_string(),
                refusal: Refusal::new(RefusalReason::MissingRequiredSource, message),
            });
        }
        if let Some(date) = baseline.text_date
            && date > as_of
        {
            return Err(ChainError {
                request_id: base.source().to_string(),
                refusal: out_of_order(format!(
                    "The base text is dated {date}, which is after {as_of}."
                )),
            });
        }
        let mut applied = baseline.applied_through;
        let mut last_date = baseline.text_date;
        for (index, amendment) in amendments.iter().enumerate() {
            let position = Position {
                baseline,
                amendments,
                index,
                amendment,
                applied,
            };
            let fault = |refusal: Refusal| ChainError {
                request_id: amendment.document.source().to_string(),
                refusal: refusal.at(whole(amendment)),
            };
            position.check_number().map_err(fault)?;
            position.check_citations().map_err(fault)?;
            last_date = position.check_dates(last_date, as_of)?;
            applied = amendment.number.or(applied);
        }
        Ok(Chain { amendments })
    }

    /// Returns the amendments in the order in which they run.
    pub const fn amendments(&self) -> &'a [Amendment] {
        self.amendments
    }
}

fn whole(amendment: &Amendment) -> Selection {
    Selection::new(&amendment.document, &amendment.document.nodes()[0])
}

fn out_of_order(message: String) -> Refusal {
    Refusal::new(RefusalReason::OutOfOrderAmendment, message)
}

fn missing(message: String, what: impl std::fmt::Display) -> Refusal {
    out_of_order(message).fix(format!(
        "Add {what} to the chain, in front of this amendment."
    ))
}

struct Position<'a> {
    baseline: &'a Baseline,
    amendments: &'a [Amendment],
    index: usize,
    amendment: &'a Amendment,
    applied: Option<AmendmentNumber>,
}

impl Position<'_> {
    fn earlier(&self) -> &[Amendment] {
        &self.amendments[..self.index]
    }

    fn later(&self) -> &[Amendment] {
        &self.amendments[self.index + 1..]
    }

    fn check_number(&self) -> Result<(), Refusal> {
        let document = &self.amendment.document;
        if self.baseline.document.source() == document.source() {
            return Err(out_of_order(format!(
                "{} names both the base text and an amendment.",
                document.source()
            )));
        }
        let same = |other: &&Amendment| {
            other.document.digest() == document.digest()
                || other.document.source() == document.source()
        };
        if let Some(other) = self.earlier().iter().find(same) {
            let message = format!("{} is in the chain two times.", document.source());
            return Err(out_of_order(message).related(vec![whole(other)]));
        }
        let Some(number) = self.amendment.number else {
            return Ok(());
        };
        let applied = self.applied.map_or(0, AmendmentNumber::get);
        if number.get() <= applied {
            return Err(out_of_order(format!(
                "{number} cannot run, because the text has the amendments through No. {applied}."
            )));
        }
        let Some(expected) = AmendmentNumber::new(applied + 1).filter(|next| *next != number)
        else {
            return Ok(());
        };
        let message = format!("{number} comes before {expected}.");
        match self.later().iter().find(|a| a.number == Some(expected)) {
            Some(later) => Err(out_of_order(message).related(vec![whole(later)])),
            None => Err(missing(
                format!("{number} needs {expected}, which is not in the chain."),
                expected,
            )),
        }
    }

    fn check_citations(&self) -> Result<(), Refusal> {
        let own = self.amendment.number;
        let in_text = cited_numbers(self.amendment.document.text(), own.is_some())
            .into_iter()
            .filter(|number| Some(*number) != own)
            .map(Citation::Number);
        for citation in self.amendment.cites.iter().cloned().chain(in_text) {
            if self.is_applied(&citation) {
                continue;
            }
            let source = self.amendment.document.source();
            if names(self.amendment, &citation) {
                return Err(out_of_order(format!("{source} cites itself.")));
            }
            let Some(later) = self.later().iter().find(|a| names(a, &citation)) else {
                let message = format!("{source} cites {citation}, which is not in the chain.");
                return Err(missing(message, citation));
            };
            let message = if self.leads_back(later) {
                format!("{source} and {citation} cite each other, so no order is right.")
            } else {
                format!("{source} cites {citation}, which comes after it.")
            };
            return Err(out_of_order(message).related(vec![whole(later)]));
        }
        Ok(())
    }

    fn is_applied(&self, citation: &Citation) -> bool {
        let in_base = match citation {
            Citation::Number(number) => self.baseline.applied_through >= Some(*number),
            Citation::Source(source) => self.baseline.document.source() == source,
        };
        in_base || self.earlier().iter().any(|a| names(a, citation))
    }

    fn leads_back(&self, start: &Amendment) -> bool {
        let mut open = vec![start];
        let mut seen = Vec::new();
        while let Some(amendment) = open.pop() {
            if std::ptr::eq(amendment, self.amendment) {
                return true;
            }
            let source = amendment.document.source();
            if seen.contains(&source) {
                continue;
            }
            seen.push(source);
            let cited = |other: &&Amendment| amendment.cites.iter().any(|c| names(other, c));
            open.extend(self.amendments.iter().filter(cited));
        }
        false
    }

    fn check_dates(
        &self,
        last_date: Option<Date>,
        as_of: Date,
    ) -> Result<Option<Date>, ChainError> {
        let source = self.amendment.document.source().as_str();
        let whole_amendment = (source, "", self.amendment.effective);
        let clauses = self.amendment.instructions.iter().map(|instruction| {
            let effective = instruction.effective.unwrap_or(self.amendment.effective);
            (
                instruction.request_id.as_str(),
                instruction.clause.as_str(),
                effective,
            )
        });
        let no_clause = self
            .amendment
            .instructions
            .is_empty()
            .then_some(whole_amendment);
        let mut last_date = last_date;
        let mut same_amendment = false;
        for (request_id, clause, effective) in clauses.chain(no_clause) {
            let fault = |message: String| {
                Err(ChainError {
                    request_id: request_id.to_owned(),
                    refusal: out_of_order(message).at(whole(self.amendment)),
                })
            };
            let date = match effective {
                Effective::On(date) if !says_delayed(clause) => date,
                _ => {
                    return fault(
                        "The clause is delayed indefinitely, so it is not in force.".to_owned(),
                    );
                }
            };
            if date > as_of {
                return fault(format!(
                    "The clause is in force from {date}, which is after {as_of}."
                ));
            }
            match last_date {
                Some(last) if date < last => {
                    return fault(format!(
                        "The clause is in force from {date}, but the text is already the one of {last}."
                    ));
                }
                Some(last) if date == last && !same_amendment && !self.order_is_known() => {
                    return fault(format!(
                        "Two changes are in force from {date}, and nothing shows which one is first."
                    ));
                }
                _ => {}
            }
            last_date = Some(date);
            same_amendment = true;
        }
        Ok(last_date)
    }

    fn order_is_known(&self) -> bool {
        match self.earlier().last() {
            None => self.amendment.number.is_some(),
            Some(last) => {
                (self.amendment.number.is_some() && last.number.is_some())
                    || self.amendment.cites.iter().any(|c| names(last, c))
            }
        }
    }
}

fn names(amendment: &Amendment, citation: &Citation) -> bool {
    match citation {
        Citation::Number(number) => amendment.number == Some(*number),
        Citation::Source(source) => amendment.document.source() == source,
    }
}

fn says_delayed(clause: &str) -> bool {
    let clause = crate::quote::normalized_words(clause);
    [
        "delayed indefinitely",
        "stayed indefinitely",
        "indefinite stay",
    ]
    .iter()
    .any(|words| clause.contains(words))
}

/// Returns each amendment number that `text` names, such as `Amendment #2` or
/// `Amendment No. 2`. In a numbered series, `Second Amendment` counts too. In
/// other texts those words can mean the Constitution.
fn cited_numbers(text: &str, in_series: bool) -> Vec<AmendmentNumber> {
    const ORDINALS: [&str; 12] = [
        "first", "second", "third", "fourth", "fifth", "sixth", "seventh", "eighth", "ninth",
        "tenth", "eleventh", "twelfth",
    ];
    let lower = text.to_lowercase();
    let mut numbers = Vec::new();
    for (at, word) in lower.match_indices("amendment") {
        let after = lower[at + word.len()..].trim_start();
        let after = ["no.", "no ", "number", "#"]
            .iter()
            .find_map(|sign| after.strip_prefix(sign))
            .map_or(after, str::trim_start);
        let digits = after.bytes().take_while(u8::is_ascii_digit).count();
        let ordinal = lower[..at]
            .split_whitespace()
            .next_back()
            .filter(|_| in_series)
            .map(|word| word.trim_start_matches(|c: char| !c.is_alphanumeric()))
            .and_then(|word| ORDINALS.iter().position(|ordinal| *ordinal == word))
            .and_then(|index| u32::try_from(index + 1).ok());
        let counted = (1..=3)
            .contains(&digits)
            .then(|| after[..digits].parse().ok());
        numbers.extend(counted.flatten().or(ordinal).and_then(AmendmentNumber::new));
    }
    numbers.sort_unstable();
    numbers.dedup();
    numbers
}

#[cfg(test)]
mod tests {
    use super::cited_numbers;

    #[test]
    fn citations_are_read_in_each_form_that_contracts_use() {
        let text = "Section 1 of Amendment #2 (the \"Prior Supply Terms\") and Section 3.2 (as \
                    amended in Amendment No. 1), by the Third  Amendment, and AMENDMENT NUMBER 4. \
                    An amendment 2026 days old and an Amendment do not count.";
        let read = |in_series| -> Vec<_> {
            cited_numbers(text, in_series)
                .iter()
                .map(|n| n.get())
                .collect()
        };
        assert_eq!(read(true), [1, 2, 3, 4]);
        assert_eq!(read(false), [1, 2, 4]);
    }
}

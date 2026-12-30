//! Runs the clauses of a chain of amendments, one after the other.

use crate::address::{Reference, Step};
use crate::amendment::{Amendment, Baseline, Date, Operation};
use crate::chain::Chain;
use crate::change::{Change, Request, TailRule, is_reserved};
use crate::doc_tree::{Document, Doubt, Node};
use crate::place::{Slot, slots};
use crate::quote::{find_words, has_hidden_value, quoted_texts, quotes};
use crate::resolution::{
    Candidate, Evidence, Outcome, Refusal, RefusalReason, Resolution, Rule, Selection,
};

pub(crate) const MOST_CANDIDATES: usize = 32;

/// The result of a chain of amendments.
#[derive(Debug, Clone)]
pub enum Consolidation {
    /// Each clause gave one edit, and all edits ran.
    Complete {
        /// The consolidated text.
        document: Document,
        /// One unique resolution for each clause, in the order in which they
        /// ran. Each one names the revision that the edits before it made.
        edits: Vec<Resolution>,
    },
    /// At least one clause needs an answer or was refused, so there is no
    /// consolidated text. The clauses after it are refused too, because their
    /// text depends on it.
    Blocked(Vec<Resolution>),
}

impl Consolidation {
    /// Returns the result of each clause that was read.
    pub fn resolutions(&self) -> &[Resolution] {
        match self {
            Consolidation::Complete { edits, .. } => edits,
            Consolidation::Blocked(resolutions) => resolutions,
        }
    }
}

/// Runs all clauses of `amendments` on `baseline`, or none of them.
///
/// `as_of` is the day for which the caller wants the text. A clause that is
/// not in force on that day is a refusal, so leave later amendments out.
pub fn consolidate(baseline: &Baseline, amendments: &[Amendment], as_of: Date) -> Consolidation {
    let chain = match Chain::verify(baseline, amendments, as_of) {
        Ok(chain) => chain,
        Err(error) => {
            return Consolidation::Blocked(vec![Resolution {
                request_id: error.request_id,
                outcome: Outcome::Refused(error.refusal),
            }]);
        }
    };
    let mut document = baseline.document.clone();
    let mut resolutions = Vec::new();
    let mut blocked_by: Option<&str> = None;
    for amendment in chain.amendments() {
        for instruction in &amendment.instructions {
            let outcome = if let Some(earlier) = blocked_by {
                Outcome::Refused(waits_for(earlier, amendment))
            } else {
                let request = Request {
                    document: &document,
                    amendment,
                    instruction,
                    tail: TailRule::Inside,
                };
                match request.resolve() {
                    Ok(Answer::One(change)) => {
                        document = change.after;
                        Outcome::Unique(Box::new(change.edit))
                    }
                    Ok(Answer::Several { prompt, candidates }) => {
                        blocked_by = Some(&instruction.request_id);
                        Outcome::Ask { prompt, candidates }
                    }
                    Err(refusal) => {
                        blocked_by = Some(&instruction.request_id);
                        Outcome::Refused(refusal)
                    }
                }
            };
            resolutions.push(Resolution {
                request_id: instruction.request_id.clone(),
                outcome,
            });
        }
    }
    match blocked_by {
        None => Consolidation::Complete {
            document,
            edits: resolutions,
        },
        Some(_) => Consolidation::Blocked(resolutions),
    }
}

fn waits_for(earlier: &str, amendment: &Amendment) -> Refusal {
    let message =
        format!("The clause did not run, because the clause `{earlier}` before it did not.");
    Refusal::new(RefusalReason::OutOfOrderAmendment, message).at(Selection::new(
        &amendment.document,
        &amendment.document.nodes()[0],
    ))
}

enum Answer {
    One(Box<Change>),
    Several {
        prompt: String,
        candidates: Vec<Candidate>,
    },
}

pub(crate) enum Place<'a> {
    Part(&'a Node),
    Slot(Slot<'a>),
}

impl Place<'_> {
    fn id(&self) -> String {
        match self {
            Place::Part(node) => node.address().to_string(),
            Place::Slot(slot) => slot.id(),
        }
    }

    const fn anchor(&self) -> &Node {
        match self {
            Place::Part(node) => node,
            Place::Slot(slot) => slot.anchor,
        }
    }

    fn is_unnumbered(&self) -> bool {
        let last = self.anchor().address().steps().last();
        matches!((self, last), (Place::Part(_), Some(Step::Heading(_))))
    }
}

struct Options {
    candidates: Vec<Candidate>,
    changes: Vec<Document>,
    faults: Vec<Refusal>,
}

impl<'a> Request<'a> {
    fn resolve(&self) -> Result<Answer, Refusal> {
        let clause = self.clause()?;
        let places = self.places()?;
        let target = self.target();
        if places.len() > MOST_CANDIDATES {
            let message = format!("{} places match {target}.", places.len());
            return Err(Refusal::new(RefusalReason::AmbiguousMatch, message)
                .fix("Name the section or the attachment."));
        }
        let mut options = Options {
            candidates: Vec::new(),
            changes: Vec::new(),
            faults: Vec::new(),
        };
        for place in &places {
            self.try_place(place, &clause, &mut options);
        }
        let Options {
            mut candidates,
            mut changes,
            mut faults,
        } = options;
        if let Some(index) = faults
            .iter()
            .position(|fault| fault.reason == RefusalReason::SignatureOrAttestationForbidden)
        {
            return Err(faults.swap_remove(index));
        }
        if matches!(
            self.instruction.operation,
            Operation::ReplaceQuotedSpan {
                occurrences: crate::Occurrences::One,
                ..
            }
        ) {
            let mut matches: Vec<_> = candidates
                .iter()
                .map(|c| c.edit.target.at.clone())
                .collect();
            for fault in &faults {
                if fault.reason == RefusalReason::AmbiguousMatch {
                    matches.extend_from_slice(&fault.related);
                }
            }
            if matches.len() > 1 && places.len() > 1 {
                return Err(Refusal::new(
                    RefusalReason::AmbiguousMatch,
                    "The quote matches more than one place.",
                )
                .related(matches)
                .fix("Name the section or the attachment."));
            }
        }
        if let Some(choice) = &self.instruction.choice {
            let Some(index) = candidates.iter().position(|c| c.id == *choice) else {
                let message =
                    format!("`{choice}` is not one of the places that the clause can mean.");
                return Err(Refusal::new(RefusalReason::NoMatch, message));
            };
            let mut edit = candidates.swap_remove(index).edit;
            edit.target.rule = Rule::CallerChoice;
            let after = changes.swap_remove(index);
            return Ok(Answer::One(Box::new(Change { edit, after })));
        }
        let is_certain = faults.is_empty() && !places.iter().any(Place::is_unnumbered);
        if is_certain
            && candidates.len() == 1
            && let (Some(candidate), Some(after)) = (candidates.pop(), changes.pop())
        {
            let edit = candidate.edit;
            return Ok(Answer::One(Box::new(Change { edit, after })));
        }
        if candidates.is_empty() {
            return Err(match (places.len(), faults.pop()) {
                (1, Some(fault)) => fault,
                (_, last) => self.none_works(&places, faults.into_iter().chain(last).collect()),
            });
        }
        let prompt = match (&places[..], candidates.len()) {
            ([place], _) if !place.is_unnumbered() => format!(
                "Does the uncertain text at the end of `{}` belong to it?",
                place.anchor().address()
            ),
            (_, 1) => format!("Is this the place that the clause means with {target}?"),
            _ => format!("Which place does the clause mean with {target}?"),
        };
        Ok(Answer::Several { prompt, candidates })
    }

    fn try_place(&self, place: &Place<'_>, clause: &Evidence, options: &mut Options) {
        let first = options.candidates.len();
        let readings = self.readings(place);
        for tail in readings {
            let request = Request {
                tail: *tail,
                ..*self
            };
            let id = place.id();
            match request.change(place, clause) {
                Ok((change, summary)) => {
                    let end = match tail {
                        TailRule::Inside => "with",
                        TailRule::Outside => "without",
                    };
                    let is_same = |other: &Candidate| other.edit.op == change.edit.op;
                    if options.candidates[first..].iter().any(is_same) {
                        options.candidates[first].id = id;
                        continue;
                    }
                    let (id, summary) = if readings.len() == 1 {
                        (id, summary)
                    } else {
                        let end = format!("{end} the uncertain text at its end");
                        (format!("{id}, {end}"), format!("{summary}, {end}"))
                    };
                    options.candidates.push(Candidate {
                        id,
                        summary,
                        edit: change.edit,
                    });
                    options.changes.push(change.after);
                }
                Err(fault) => options.faults.push(fault),
            }
        }
    }

    fn none_works(&self, places: &[Place<'_>], faults: Vec<Refusal>) -> Refusal {
        let related = places
            .iter()
            .map(|place| self.select(place.anchor()))
            .collect();
        let same_reason = faults
            .windows(2)
            .all(|pair| pair[0].reason == pair[1].reason);
        let (reason, first) = match faults.into_iter().next() {
            Some(first) if same_reason => (first.reason, first.message),
            Some(first) => (RefusalReason::AmbiguousMatch, first.message),
            None => (RefusalReason::NoMatch, String::new()),
        };
        let message = format!(
            "None of the {} places that match {} can take the change. {first}",
            places.len(),
            self.target(),
        );
        Refusal::new(reason, message).related(related)
    }

    pub(crate) fn select(&self, node: &Node) -> Selection {
        Selection::new(self.document, node)
    }

    fn clause(&self) -> Result<Evidence, Refusal> {
        let source = &self.amendment.document;
        let Some(range) = find_words(source.text(), &self.instruction.clause) else {
            let message = format!("The clause is not in the text of {}.", source.source());
            return Err(Refusal::new(RefusalReason::MissingRequiredSource, message)
                .at(Selection::new(source, &source.nodes()[0])));
        };
        let at = Selection::new(source, source.innermost(&range));
        let quote = &source.text()[range];
        let words = crate::quote::normalized_words(quote);
        if words.contains("could not be incorporated")
            || words.contains("inaccurate amendatory instruction")
        {
            return Err(Refusal::new(
                RefusalReason::NoMatch,
                "The notice says that the instruction cannot be applied.",
            )
            .at(at));
        }
        if let Operation::ReplaceQuotedSpan { find, replace, .. } = &self.instruction.operation {
            self.check_quote(quote, find, replace)?;
        }
        let note = self.amendment.number.map_or_else(
            || format!("The clause of {}.", source.source()),
            |number| format!("The clause of {number}."),
        );
        Ok(Evidence::new(at, Rule::AmendmentClause, quote, note))
    }

    fn target(&self) -> &'a Reference {
        match &self.instruction.operation {
            Operation::ReviseParagraph { target, .. }
            | Operation::AddParagraph { target, .. }
            | Operation::RemoveParagraph { target, .. }
            | Operation::RedesignateParagraph { from: target, .. }
            | Operation::ReplaceExhibitOrSchedule { target, .. }
            | Operation::ReplaceQuotedSpan { within: target, .. } => target,
        }
    }

    fn places(&self) -> Result<Vec<Place<'a>>, Refusal> {
        let target = self.target();
        self.check_unclear_sections(target)?;
        let found = self.document.find(target);
        match &self.instruction.operation {
            Operation::AddParagraph { .. } => {
                return match found[..] {
                    [] => {
                        let slots = slots(self.document, target)?;
                        Ok(slots.into_iter().map(Place::Slot).collect())
                    }
                    [node] if is_reserved(self.document, node) => Ok(vec![Place::Part(node)]),
                    _ => Err(self.already_there(target, &found)),
                };
            }
            Operation::ReplaceExhibitOrSchedule { .. } => {
                if !matches!(target, Reference::Part(label) if label.kind().is_attachment()) {
                    let message = format!("{target} is not an attachment.");
                    return Err(Refusal::new(RefusalReason::NoMatch, message));
                }
            }
            Operation::ReplaceQuotedSpan { .. } => {}
            _ => {
                if *target == Reference::Document {
                    let message = "The clause names no part of the document.";
                    return Err(Refusal::new(RefusalReason::NoMatch, message));
                }
            }
        }
        if found.is_empty() {
            return Err(self.not_there(target));
        }
        Ok(found.into_iter().map(Place::Part).collect())
    }

    fn check_unclear_sections(&self, target: &Reference) -> Result<(), Refusal> {
        let Reference::Numbered {
            scope,
            section: Some(number),
            ..
        } = target
        else {
            return Ok(());
        };
        let around: Vec<Selection> = self
            .document
            .unclear_sections(number)
            .filter(|node| scope.admits(node.address()))
            .take(MOST_CANDIDATES)
            .map(|node| self.select(node))
            .collect();
        if around.is_empty() {
            return Ok(());
        }
        let message = format!("A text that starts with {number} is perhaps section {number}.");
        Err(Refusal::new(RefusalReason::AmbiguousMatch, message)
            .related(around)
            .fix("Start each section on its own line, with its number and its heading."))
    }

    pub(crate) fn already_there(&self, target: &Reference, found: &[&Node]) -> Refusal {
        let related = found
            .iter()
            .take(MOST_CANDIDATES)
            .map(|node| self.select(node))
            .collect();
        let message = format!("The text already has {target}.");
        Refusal::new(RefusalReason::AmbiguousMatch, message).related(related)
    }

    fn not_there(&self, target: &Reference) -> Refusal {
        let mut outer = target.clone();
        while let Reference::Numbered { paragraphs, .. } = &mut outer {
            let Some(last) = paragraphs.pop() else { break };
            let unclear: Vec<&Node> = self
                .document
                .nodes()
                .iter()
                .filter(|node| node.address_doubt == Some(Doubt::Level))
                .filter(|node| {
                    self.document.text()[node.label_span.clone()]
                        .contains(&format!("({})", last.as_str()))
                })
                .take(MOST_CANDIDATES)
                .collect();
            if !unclear.is_empty() {
                let message = format!(
                    "No paragraph is {target} for certain, but the text has ({}) where {}.",
                    last.as_str(),
                    Doubt::Level
                );
                let related = unclear.iter().map(|node| self.select(node)).collect();
                return Refusal::new(RefusalReason::AmbiguousMatch, message).related(related);
            }
            if let [nearest] = self.document.find(&outer)[..] {
                if let Some(before) = self.document.holder_of(nearest, &last) {
                    let message = format!(
                        "{target} is perhaps inside a line of `{}`.",
                        before.address()
                    );
                    return Refusal::new(RefusalReason::AmbiguousMatch, message)
                        .at(self.select(before))
                        .fix("Start each paragraph on its own line.");
                }
                let message = format!("The text does not have {target}.");
                return Refusal::new(RefusalReason::NoMatch, message).at(self.select(nearest));
            }
        }
        let message = format!("The text does not have {target}.");
        Refusal::new(RefusalReason::NoMatch, message).at(self.select(&self.document.nodes()[0]))
    }

    fn check_quote(&self, clause: &str, find: &str, replace: &str) -> Result<(), Refusal> {
        let refuse = |reason, message: String| Err(Refusal::new(reason, message));
        if find.trim().is_empty() || find == replace {
            return refuse(
                RefusalReason::NoMatch,
                "The quoted text is empty, or is the same as its replacement.".to_owned(),
            );
        }
        for quote in [find, replace] {
            if !quote.is_empty() && !quotes(clause, quote) {
                return refuse(
                    RefusalReason::MissingRequiredSource,
                    format!(
                        "\"{quote}\" is not quoted in the clause of {}.",
                        self.amendment.document.source()
                    ),
                );
            }
        }
        if has_hidden_value(find) {
            return refuse(
                RefusalReason::AmbiguousMatch,
                format!("\"{find}\" hides a value, so it does not show which text it means."),
            );
        }
        self.check_pairs(find, replace)
    }

    /// In a clause with `respectively`, the first half of the quotes is there
    /// and the second half replaces it, in the same order.
    fn check_pairs(&self, find: &str, replace: &str) -> Result<(), Refusal> {
        let clause = &self.instruction.clause;
        if !clause.to_lowercase().contains("respectively") {
            return Ok(());
        }
        let quoted = quoted_texts(clause);
        let half = quoted.len() / 2;
        let mut pairs: Vec<(&str, &str)> = quoted[..half]
            .iter()
            .copied()
            .zip(quoted[half..].iter().copied())
            .collect();
        let mut asked: Vec<(&str, &str)> = self
            .amendment
            .instructions
            .iter()
            .filter(|other| other.clause == *clause)
            .filter_map(|other| match &other.operation {
                Operation::ReplaceQuotedSpan { find, replace, .. } => {
                    Some((find.as_str(), replace.as_str()))
                }
                _ => None,
            })
            .collect();
        pairs.sort_unstable();
        asked.sort_unstable();
        asked.dedup();
        pairs.dedup();
        if quoted.len().is_multiple_of(2) && pairs == asked && asked.contains(&(find, replace)) {
            return Ok(());
        }
        let message = "The clause pairs its quotes with \"respectively\", and the replacements of \
                       this amendment are not the same pairs.";
        Err(Refusal::new(RefusalReason::AmbiguousMatch, message)
            .fix("Give one replacement for each pair, with the same clause text."))
    }
}

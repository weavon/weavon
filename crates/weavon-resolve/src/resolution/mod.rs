//! The outcome of finding the target of an edit.
//!
//! A resolver returns one [`Resolution`]. Only [`Resolution::Unique`] carries
//! an edit that a writer may run. Each type here is checked when it is made,
//! so a resolution that exists always serialises to a valid
//! `weavon.resolution` document.

mod op;
mod receipt;
mod vocabulary;

use std::fmt;

use crate::attestation;
use crate::json::Writer;
use crate::names::{NonEmpty, NonEmptyText, Probability};
use crate::selection::{Evidence, Revision, Selection};

pub use op::{
    CellNumber, CellValue, CheckboxValue, EditOp, FillField, FillFieldValue, InsertPosition,
    TrackChanges,
};
pub use receipt::{AddressMove, EditChange, Receipt, WriteMode};
pub use vocabulary::{
    AmbiguityCode, BlockKind, CommandKind, DiagnosticFix, RefusalReason, SourceBlockFormat,
};

/// The outcome of finding the target of one edit.
#[derive(Debug, Clone, PartialEq)]
pub enum Resolution {
    /// One target matches, and evidence proves it.
    Unique(Box<UniqueResolution>),
    /// The caller must choose or confirm.
    Ask(Box<AskResolution>),
    /// No edit is safe.
    Refused(Box<RefusedResolution>),
}

/// The state that a file must have before an edit runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Precondition(pub Revision);

impl Precondition {
    /// Returns the precondition that the file of `selection` is unchanged.
    pub fn unchanged(selection: &Selection) -> Self {
        Precondition(selection.revision().clone())
    }
}

/// An edit with one proven target.
#[derive(Debug, Clone, PartialEq)]
pub struct UniqueResolution {
    op: EditOp,
    evidence: NonEmpty<Evidence>,
    preconditions: NonEmpty<Precondition>,
    receipt: Option<Receipt>,
}

impl UniqueResolution {
    /// Returns the edit `op`.
    ///
    /// # Errors
    ///
    /// - A field, replacement or evidence quote asks for a signature, consent or attestation.
    /// - The file of the edit has no precondition, or one for a different
    ///   revision.
    /// - A precondition names a file that is not the target or a source of
    ///   the evidence.
    pub fn new(
        op: EditOp,
        evidence: NonEmpty<Evidence>,
        preconditions: NonEmpty<Precondition>,
    ) -> Result<Self, ResolutionError> {
        check_attestation(&op, &evidence)?;
        let target = op.target().revision();
        let mut target_is_bound = false;
        for Precondition(revision) in preconditions.iter() {
            if revision.source_id == target.source_id {
                if revision != target {
                    return Err(ResolutionError::TargetRevisionConflict);
                }
                target_is_bound = true;
                continue;
            }
            let is_source = evidence.iter().any(|evidence| {
                let source = evidence.at.revision();
                source.source_id == revision.source_id && source.digest == revision.digest
            });
            if !is_source {
                return Err(ResolutionError::UnrelatedPrecondition);
            }
        }
        if !target_is_bound {
            return Err(ResolutionError::MissingTargetPrecondition);
        }
        Ok(UniqueResolution {
            op,
            evidence,
            preconditions,
            receipt: None,
        })
    }

    /// Adds the receipt of the finished edit.
    ///
    /// # Errors
    ///
    /// The receipt starts from a revision that is not the target.
    pub fn with_receipt(mut self, receipt: Receipt) -> Result<Self, ResolutionError> {
        if receipt.base != *self.op.target().revision() {
            return Err(ResolutionError::TargetRevisionConflict);
        }
        self.receipt = Some(receipt);
        Ok(self)
    }

    /// Returns the edit.
    pub const fn op(&self) -> &EditOp {
        &self.op
    }

    /// Returns the evidence.
    pub const fn evidence(&self) -> &NonEmpty<Evidence> {
        &self.evidence
    }

    /// Returns the states that the files must have.
    pub const fn preconditions(&self) -> &NonEmpty<Precondition> {
        &self.preconditions
    }

    /// Compares each precondition with the files as they are now.
    ///
    /// # Errors
    ///
    /// Refuses an edit that asks for a signature or attestation.
    /// Returns a refusal with the reason [`RefusalReason::StaleRevision`]
    /// when a file of a precondition is not in `live` with the same revision.
    pub fn verify<'a>(
        &'a self,
        live: &[Revision],
    ) -> Result<VerifiedUnique<'a>, Box<RefusedResolution>> {
        check_attestation(&self.op, &self.evidence).map_err(|error| {
            Box::new(RefusedResolution::new(
                error.refusal_reason(),
                NonEmptyText::built(error.to_string()),
                Some(self.op.target().clone()),
            ))
        })?;
        let stale = self
            .preconditions
            .iter()
            .find(|Precondition(revision)| !live.contains(revision));
        match stale {
            None => Ok(VerifiedUnique(self)),
            Some(Precondition(revision)) => Err(Box::new(RefusedResolution::new(
                RefusalReason::StaleRevision,
                NonEmptyText::built(format!("{} changed after it was read", revision.source_id)),
                Some(self.op.target().clone()),
            ))),
        }
    }
}

/// An edit whose files are unchanged. A writer takes only this type.
#[derive(Debug, Clone, Copy)]
pub struct VerifiedUnique<'a>(&'a UniqueResolution);

impl<'a> VerifiedUnique<'a> {
    /// Returns the edit to run.
    pub const fn op(self) -> &'a EditOp {
        &self.0.op
    }
}

/// One edit that the caller can choose.
#[derive(Debug, Clone, PartialEq)]
pub struct Candidate {
    id: NonEmptyText,
    op: EditOp,
    evidence: NonEmpty<Evidence>,
    summary: NonEmptyText,
    confidence: Option<Probability>,
    conflicts_with: Vec<NonEmptyText>,
}

impl Candidate {
    /// Returns the candidate `id` for the edit `op`.
    ///
    /// # Errors
    ///
    /// A field, replacement or evidence quote asks for a signature, consent or attestation.
    pub fn new(
        id: NonEmptyText,
        op: EditOp,
        evidence: NonEmpty<Evidence>,
        summary: NonEmptyText,
    ) -> Result<Self, ResolutionError> {
        check_attestation(&op, &evidence)?;
        Ok(Candidate {
            id,
            op,
            evidence,
            summary,
            confidence: None,
            conflicts_with: Vec::new(),
        })
    }

    /// Sets a score for display. No resolver acts on it.
    #[must_use]
    pub fn with_confidence(mut self, confidence: Probability) -> Self {
        self.confidence = Some(confidence);
        self
    }

    /// Sets the candidates that cannot be chosen together with this one.
    #[must_use]
    pub fn with_conflicts(mut self, ids: impl IntoIterator<Item = NonEmptyText>) -> Self {
        self.conflicts_with = ids.into_iter().collect();
        weavon_base::sort::sort_unstable(&mut self.conflicts_with);
        self.conflicts_with.dedup();
        self
    }

    /// Returns the identifier.
    pub const fn id(&self) -> &NonEmptyText {
        &self.id
    }

    /// Returns the edit.
    pub const fn op(&self) -> &EditOp {
        &self.op
    }

    fn write_json(&self, w: &mut Writer) {
        w.str("candidate_id", self.id.as_str());
        w.str("summary", self.summary.as_str());
        w.begin_obj("op");
        self.op.write_json(w);
        w.end_obj();
        w.begin_arr("evidence");
        for item in self.evidence.iter() {
            w.arr_obj();
            item.write_json(w);
            w.end_obj();
        }
        w.end_arr();
        if let Some(score) = self.confidence {
            w.f64("confidence", score.get());
        }
        if !self.conflicts_with.is_empty() {
            w.begin_arr("conflicts_with");
            for id in &self.conflicts_with {
                w.arr_display(id);
            }
            w.end_arr();
        }
    }
}

/// A question to the caller.
#[derive(Debug, Clone, PartialEq)]
pub struct AskResolution {
    prompt: NonEmptyText,
    code: Option<AmbiguityCode>,
    candidates: NonEmpty<Candidate>,
}

impl AskResolution {
    /// Returns the question `prompt` about `candidates`.
    ///
    /// # Errors
    ///
    /// Two candidates have the same identifier, or a candidate conflicts with
    /// itself or with a candidate that is not in the list.
    pub fn new(
        prompt: NonEmptyText,
        code: Option<AmbiguityCode>,
        candidates: NonEmpty<Candidate>,
    ) -> Result<Self, ResolutionError> {
        let mut ids: Vec<&NonEmptyText> = Vec::new();
        for candidate in candidates.iter() {
            match ids.binary_search(&&candidate.id) {
                Ok(_) => return Err(ResolutionError::DuplicateCandidate),
                Err(at) => ids.insert(at, &candidate.id),
            }
        }
        let known = candidates.iter().all(|candidate| {
            candidate
                .conflicts_with
                .iter()
                .all(|id| *id != candidate.id && ids.binary_search(&id).is_ok())
        });
        if !known {
            return Err(ResolutionError::UnknownConflict);
        }
        Ok(AskResolution {
            prompt,
            code,
            candidates,
        })
    }

    /// Returns the cause of the question.
    pub const fn code(&self) -> Option<AmbiguityCode> {
        self.code
    }

    /// Returns the candidates.
    pub const fn candidates(&self) -> &NonEmpty<Candidate> {
        &self.candidates
    }
}

/// A refusal to edit.
#[derive(Debug, Clone, PartialEq)]
pub struct RefusedResolution {
    /// The cause. It also gives the diagnostic code.
    pub reason: RefusalReason,
    /// The cause in one sentence.
    pub message: NonEmptyText,
    /// The part that the refusal is about.
    pub at: Option<Selection>,
    /// The other parts that take part in the cause.
    pub related_selections: Vec<Selection>,
    /// A correction that the caller can make.
    pub fix: Option<DiagnosticFix>,
}

impl RefusedResolution {
    /// Returns a refusal with no related parts and no correction.
    pub const fn new(reason: RefusalReason, message: NonEmptyText, at: Option<Selection>) -> Self {
        RefusedResolution {
            reason,
            message,
            at,
            related_selections: Vec::new(),
            fix: None,
        }
    }
}

/// The request that a resolution answers.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Envelope {
    /// The command.
    pub command: Option<CommandKind>,
    /// The identifier that the caller gave to the request.
    pub request_id: Option<NonEmptyText>,
}

impl Resolution {
    /// Writes the resolution as one `weavon.resolution` object on one line,
    /// with a final newline. The same resolution always gives the same bytes.
    pub fn to_json(&self, envelope: &Envelope) -> String {
        let outcome = match self {
            Resolution::Unique(_) => "unique",
            Resolution::Ask(_) => "ask",
            Resolution::Refused(_) => "refused",
        };
        let mut w = Writer::new_object();
        w.str("schema", "weavon.resolution");
        w.str("schema_version", "1.0");
        w.str("outcome", outcome);
        if let Some(command) = envelope.command {
            w.str("command", command.as_str());
        }
        if let Some(request_id) = &envelope.request_id {
            w.str("request_id", request_id.as_str());
        }
        match self {
            Resolution::Unique(unique) => {
                w.begin_obj("op");
                unique.op.write_json(&mut w);
                w.end_obj();
                w.begin_arr("evidence");
                for item in unique.evidence.iter() {
                    w.arr_obj();
                    item.write_json(&mut w);
                    w.end_obj();
                }
                w.end_arr();
                w.begin_arr("preconditions");
                for Precondition(revision) in unique.preconditions.iter() {
                    w.arr_obj();
                    revision.write_json(&mut w);
                    w.end_obj();
                }
                w.end_arr();
                if let Some(receipt) = &unique.receipt {
                    w.begin_obj("receipt");
                    receipt.write_json(&mut w);
                    w.end_obj();
                }
            }
            Resolution::Ask(ask) => {
                w.str("prompt", ask.prompt.as_str());
                if let Some(code) = ask.code {
                    w.str("ambiguity_code", code.as_str());
                }
                w.begin_arr("candidates");
                for candidate in ask.candidates.iter() {
                    w.arr_obj();
                    candidate.write_json(&mut w);
                    w.end_obj();
                }
                w.end_arr();
            }
            Resolution::Refused(refused) => {
                w.str("reason", refused.reason.as_str());
                w.str("error_code", refused.reason.error_code());
                w.str("message", refused.message.as_str());
                if let Some(at) = &refused.at {
                    w.begin_obj("at");
                    at.write_json(&mut w);
                    w.end_obj();
                }
                if !refused.related_selections.is_empty() {
                    w.begin_arr("related_selections");
                    for sel in &refused.related_selections {
                        w.arr_obj();
                        sel.write_json(&mut w);
                        w.end_obj();
                    }
                    w.end_arr();
                }
                if let Some(fix) = &refused.fix {
                    w.begin_obj("fix");
                    fix.write_json(&mut w);
                    w.end_obj();
                }
            }
        }
        w.finish_line()
    }
}

/// An edit or a question that breaks a rule of the specification.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum ResolutionError {
    /// The field is for a person to answer.
    AttestationTarget {
        /// The refusal that the caller must return.
        reason: RefusalReason,
        /// The words that name the signature, consent or attestation.
        words: String,
    },
    /// The value is an electronic signature.
    SignatureValue,
    /// The file of the edit has no precondition.
    MissingTargetPrecondition,
    /// A precondition or a receipt names a different revision of the target.
    TargetRevisionConflict,
    /// A precondition names a file that the edit does not use.
    UnrelatedPrecondition,
    /// Two candidates have the same identifier.
    DuplicateCandidate,
    /// A candidate conflicts with itself or with an unknown candidate.
    UnknownConflict,
}

impl ResolutionError {
    /// Returns the refusal that a resolver gives for the error.
    pub const fn refusal_reason(&self) -> RefusalReason {
        match self {
            ResolutionError::AttestationTarget { reason, .. } => *reason,
            ResolutionError::SignatureValue => RefusalReason::PolicyDenied,
            ResolutionError::MissingTargetPrecondition
            | ResolutionError::TargetRevisionConflict
            | ResolutionError::UnrelatedPrecondition => RefusalReason::StaleRevision,
            ResolutionError::DuplicateCandidate | ResolutionError::UnknownConflict => {
                RefusalReason::AmbiguousMatch
            }
        }
    }
}

impl fmt::Display for ResolutionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            ResolutionError::AttestationTarget { words, .. } => {
                return write!(f, "Only a person can answer this field. It says `{words}`");
            }
            ResolutionError::SignatureValue => "The value is an electronic signature",
            ResolutionError::MissingTargetPrecondition => {
                "The file of the edit has no precondition"
            }
            ResolutionError::TargetRevisionConflict => {
                "The edit names two revisions of the same file"
            }
            ResolutionError::UnrelatedPrecondition => {
                "A precondition names a file that the edit does not use"
            }
            ResolutionError::DuplicateCandidate => "Two candidates have the same identifier",
            ResolutionError::UnknownConflict => {
                "A candidate conflicts with itself or with an unknown candidate"
            }
        })
    }
}

impl std::error::Error for ResolutionError {}

fn check_attestation(op: &EditOp, evidence: &NonEmpty<Evidence>) -> Result<(), ResolutionError> {
    match op {
        EditOp::FillField(field) => field.check_attestation()?,
        EditOp::ReplaceText {
            at, find, replace, ..
        } => {
            check_text(&at.locator().to_string())?;
            check_text(find.as_str())?;
            check_text(replace)?;
        }
        _ => return Ok(()),
    }
    evidence
        .iter()
        .try_for_each(|item| check_text(item.quote_excerpt.as_str()))
}

fn check_text(text: &str) -> Result<(), ResolutionError> {
    if let Some(cue) = attestation::in_label(text) {
        return Err(ResolutionError::AttestationTarget {
            reason: cue.reason,
            words: cue.words,
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{AnalysisId, QuoteExcerpt, RuleId, Sha256Digest};

    #[test]
    fn verification_rechecks_the_edit_and_the_evidence() -> Result<(), Box<dyn std::error::Error>> {
        let digest = Sha256Digest::from_bytes([1; 32]);
        let revision = Revision {
            source_id: NonEmptyText::new("form.pdf")?,
            digest,
            analysis: AnalysisId {
                segmentation_version: NonEmptyText::new("1")?,
                fingerprint: None,
            },
        };
        let at = Selection::new("form.pdf#p1".parse()?, revision.clone())?;
        let live = [revision];
        let fill = FillField::new(at.clone(), FillFieldValue::Text("Ann".into()), None)?;
        let replacement = |value: &str| -> Result<EditOp, crate::InvalidText> {
            Ok(EditOp::ReplaceText {
                at: at.clone(),
                find: NonEmptyText::new("Name")?,
                replace: value.into(),
                track_changes: None,
            })
        };
        for (op, quote) in [
            (fill.into(), "Sign here"),
            (replacement("Ann")?, "Sign here"),
            (replacement("Jane /s/ Doe")?, "Name"),
        ] {
            let unchecked = UniqueResolution {
                op,
                evidence: NonEmpty::new(Evidence {
                    at: at.clone(),
                    rule: RuleId::new("test.quote")?,
                    quote_excerpt: QuoteExcerpt::new(quote)?,
                    source_digest: digest,
                    note: None,
                }),
                preconditions: NonEmpty::new(Precondition::unchanged(&at)),
                receipt: None,
            };
            assert!(
                matches!(unchecked.verify(&live),Err(reason) if reason.reason == RefusalReason::SignatureOrAttestationForbidden)
            );
        }
        Ok(())
    }
}

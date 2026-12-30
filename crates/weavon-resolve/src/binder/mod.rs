//! Fills form fields from an answer folder, or refuses.
//!
//! The binder returns [`Resolution::Unique`] only when it knows each word of
//! the label that has more than one letter, exactly one person matches, and
//! exactly one value is true on the day that the label asks about. A match with a doubt becomes a question.
//! A field that only a person may answer is always a refusal.

mod label;
mod temporal;
mod vault;

use crate::attestation;
use crate::date::CivilDate;
use crate::names::{NonEmpty, NonEmptyText, RuleId};
use crate::resolution::{
    AmbiguityCode, AskResolution, Candidate, FillField, FillFieldValue, Precondition,
    RefusalReason, RefusedResolution, Resolution, ResolutionError, UniqueResolution,
};
use crate::selection::{Evidence, Selection};
use label::Label;
use temporal::InTime;
use vault::Matches;

pub use temporal::filing_year;
pub use vault::{
    Attribute, Entity, EntityId, Fact, FamilyRole, Subject, Validity, Vault, VaultError,
};

const PROVENANCE: RuleId = RuleId::known("fill.answer_store_provenance");

/// The kind of a form field, as the form declares it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WidgetKind {
    /// A text field.
    Text,
    /// A date field.
    Date,
    /// A list.
    Choice,
    /// A checkbox.
    Checkbox,
    /// A radio button.
    Radio,
    /// A signature field.
    Signature,
}

/// One form field and the text that says what it is for.
#[derive(Debug, Clone, PartialEq)]
pub struct Widget {
    /// The place of the field.
    pub at: Selection,
    /// The kind of the field.
    pub kind: WidgetKind,
    /// The name of the field in the form, for example the `/T` of a PDF.
    pub field_name: String,
    /// The description of the field, for example the `/TU` of a PDF.
    pub tooltip: String,
    /// The printed text above the field.
    pub nearby_above: String,
    /// The printed text to the left of the field.
    pub nearby_left: String,
    /// The filing year of the form. See [`filing_year`].
    pub form_year: Option<u16>,
}

/// Whether a person can answer a question.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mode {
    /// The binder can ask.
    Interactive,
    /// The binder refuses where it would ask.
    NonInteractive,
}

/// Finds the value of each field of a form.
#[derive(Debug, Clone, Copy)]
pub struct Binder<'v> {
    vault: &'v Vault,
    today: CivilDate,
    mode: Mode,
}

impl<'v> Binder<'v> {
    /// Returns a binder for `vault`. A value is current when it is true on
    /// `today`.
    pub const fn new(vault: &'v Vault, today: CivilDate, mode: Mode) -> Self {
        Binder { vault, today, mode }
    }

    /// Finds the value of each field of a form about `subject`. The result
    /// has one resolution for each field, in the same order.
    ///
    /// `form` has all fields of the form in reading order. The binder needs
    /// them all, because a label such as `City` does not say whose city it
    /// asks for, and only the other fields show that.
    pub fn resolve(&self, form: &[Widget], subject: &Subject) -> Vec<Resolution> {
        let labels = label::read_form(form, self.today);
        let resolutions = form.iter().zip(labels).map(|(widget, label)| {
            self.bind(widget, label, subject)
                .unwrap_or_else(|(reason, message)| {
                    Resolution::Refused(Box::new(RefusedResolution::new(
                        reason,
                        NonEmptyText::built(message),
                        Some(widget.at.clone()),
                    )))
                })
        });
        resolutions.collect()
    }

    #[inline(never)]
    fn bind(
        &self,
        widget: &Widget,
        label: Result<Label, String>,
        subject: &Subject,
    ) -> Result<Resolution, Refusal> {
        refuse_attestation(widget)?;
        if self.vault.is_empty() {
            let message = "The answer folder has no facts".to_owned();
            return Err((RefusalReason::MissingRequiredSource, message));
        }
        let no_match = |message| (RefusalReason::NoMatch, message);
        let label = label.map_err(no_match)?;
        let Matches { people, doubt } = self.people(subject, &label).map_err(no_match)?;

        let mut facts = Vec::new();
        let mut outside = Vec::new();
        let mut absent = String::new();
        for person in &people {
            let known = self.vault.facts(&person.id, label.attribute);
            match temporal::select(known, label.attribute, label.when, self.today) {
                InTime::One(fact) => facts.push((*person, fact)),
                InTime::Several(several) => {
                    facts.extend(several.into_iter().map(|fact| (*person, fact)));
                }
                InTime::OutsideWindow(records) => {
                    outside.extend(records.into_iter().map(|fact| (*person, fact)))
                }
                InTime::None(cause) => absent = cause,
            }
        }
        if facts.is_empty() && !outside.is_empty() {
            let message = format!(
                "No {} is valid for the requested date",
                label.attribute.noun()
            );
            if self.mode == Mode::NonInteractive {
                return Err((RefusalReason::AmbiguousMatch, message));
            }
            return ask(
                widget,
                &label,
                &outside,
                AmbiguityCode::UnverifiedBinding,
                message,
            )
            .map_err(refusal);
        }
        let Some((_, fact)) = facts.first() else {
            return Err(no_match(absent));
        };
        let is_ambiguous = people.len() > 1 || facts.len() > 1;
        if !is_ambiguous && doubt.is_none() {
            return unique(widget, &label, fact).map_err(refusal);
        }

        let noun = label.attribute.noun();
        let (code, message) = match doubt {
            Some(doubt) if !is_ambiguous => (
                AmbiguityCode::UnverifiedBinding,
                format!("{doubt}. Confirm the {noun}"),
            ),
            _ => (
                AmbiguityCode::MultipleMatches,
                format!("More than one {noun} matches the label. Choose one"),
            ),
        };
        if self.mode == Mode::NonInteractive {
            return Err((RefusalReason::AmbiguousMatch, message));
        }
        ask(widget, &label, &facts, code, message).map_err(refusal)
    }

    #[inline(never)]
    fn people(&self, subject: &Subject, label: &Label) -> Result<Matches<'v>, String> {
        let Matches { mut people, doubt } = self.vault.matches(subject);
        let mut doubt = label.doubt.or(doubt);
        if let Some(role) = label.role {
            let is_one_person = people.len() == 1;
            people.retain(|person| person.has_role(role));
            if is_one_person {
                doubt = doubt.or(Some(
                    "The label asks for a relative of the subject of the form",
                ));
            }
        }
        if people.is_empty() {
            return Err("No person in the answer folder matches the subject of the field".into());
        }
        Ok(Matches { people, doubt })
    }
}

type Refusal = (RefusalReason, String);

fn refusal(error: ResolutionError) -> Refusal {
    (error.refusal_reason(), error.to_string())
}

/// Checks explicit answers against the same cues as inferred answers.
pub fn requires_person(label: &str) -> bool {
    attestation::in_label(label).is_some()
}

/// Returns `true` when `value` carries an electronic signature marker such as `/s/`.
pub fn is_signature_value(value: &str) -> bool {
    attestation::is_signature_value(value)
}

#[inline(never)]
fn refuse_attestation(widget: &Widget) -> Result<(), Refusal> {
    if widget.kind == WidgetKind::Signature {
        let message = "The field is a signature field".to_owned();
        return Err((RefusalReason::SignatureOrAttestationForbidden, message));
    }
    let texts = [
        ("description", &widget.tooltip),
        ("name", &widget.field_name),
        ("text above", &widget.nearby_above),
        ("text to the left", &widget.nearby_left),
    ];
    for (place, text) in texts {
        if let Some(cue) = attestation::in_label(text) {
            let message = format!(
                "Only a person can answer this field. Its {place} says `{}`",
                cue.words
            );
            return Err((cue.reason, message));
        }
    }
    Ok(())
}

fn fill(widget: &Widget, label: &Label, fact: &Fact) -> Result<FillField, ResolutionError> {
    let value = match widget.kind {
        WidgetKind::Date => FillFieldValue::Date(fact.value.clone()),
        WidgetKind::Choice => FillFieldValue::Select(fact.value.to_string()),
        _ => FillFieldValue::Text(fact.value.to_string()),
    };
    let field_name = NonEmptyText::quoted(&label.quote);
    FillField::new(widget.at.clone(), value, Some(field_name))
}

fn evidence(widget: &Widget, label: &Label, fact: &Fact) -> NonEmpty<Evidence> {
    NonEmpty::new(Evidence {
        at: widget.at.clone(),
        rule: label.rule.clone(),
        quote_excerpt: label.quote.clone(),
        source_digest: widget.at.revision().digest,
        note: None,
    })
    .and(Evidence {
        at: fact.source.clone(),
        rule: PROVENANCE,
        quote_excerpt: fact.quote.clone(),
        source_digest: fact.source.revision().digest,
        note: Some(NonEmptyText::built(format!(
            "entity={}; valid={}",
            fact.entity, fact.validity
        ))),
    })
}

#[inline(never)]
fn unique(widget: &Widget, label: &Label, fact: &Fact) -> Result<Resolution, ResolutionError> {
    let preconditions = NonEmpty::new(Precondition::unchanged(&widget.at))
        .and(Precondition::unchanged(&fact.source));
    UniqueResolution::new(
        fill(widget, label, fact)?.into(),
        evidence(widget, label, fact),
        preconditions,
    )
    .map(|unique| Resolution::Unique(Box::new(unique)))
}

#[inline(never)]
fn ask(
    widget: &Widget,
    label: &Label,
    facts: &[(&Entity, &Fact)],
    code: AmbiguityCode,
    message: String,
) -> Result<Resolution, ResolutionError> {
    let ids: Vec<NonEmptyText> = facts
        .iter()
        .enumerate()
        .map(|(index, (person, fact))| {
            NonEmptyText::built(format!("{}:{}:{index}", person.id, fact.validity.from()))
        })
        .collect();
    let candidates = facts.iter().zip(&ids).map(|((person, fact), id)| {
        let born = person
            .date_of_birth
            .map(|day| format!(", born {day}"))
            .unwrap_or_default();
        let summary = format!(
            "{}{born}, valid {}: {}",
            person.full_name, fact.validity, fact.value
        );
        let candidate = Candidate::new(
            id.clone(),
            fill(widget, label, fact)?.into(),
            evidence(widget, label, fact),
            NonEmptyText::built(summary),
        )?;
        Ok(candidate.with_conflicts(ids.iter().filter(|other| *other != id).cloned()))
    });
    let candidates: Vec<Candidate> = candidates.collect::<Result<_, ResolutionError>>()?;
    let candidates = NonEmpty::from_vec(candidates).ok_or(ResolutionError::UnknownConflict)?;
    AskResolution::new(NonEmptyText::built(message), Some(code), candidates)
        .map(|question| Resolution::Ask(Box::new(question)))
}

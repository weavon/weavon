//! What an inspector measured in a submission.

use std::fmt;

use crate::check::Check;
use crate::scope::{Element, FileKind};
use crate::unit::{Quantity, Unit};
use crate::upstream::{UpstreamBinding, UpstreamReport};
use crate::vocabulary::CheckType;

/// The place of a fact: a check, an element and a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FactKey {
    /// What was measured.
    pub check: Check,
    /// The part of the document.
    pub element: Element,
    /// The file.
    pub file_kind: FileKind,
}

impl FactKey {
    /// The key of a check with its default element and its default file.
    ///
    /// The defaults are body text for a text check, the whole document for a layout check, the
    /// main file for a file check and a figure for an image check.
    #[must_use]
    pub const fn new(check: Check) -> Self {
        let spec = check.spec();
        Self {
            check,
            element: spec.elements[0],
            file_kind: spec.file_kinds[0],
        }
    }

    /// The same key on a different element.
    #[must_use]
    pub const fn on(self, element: Element) -> Self {
        Self { element, ..self }
    }

    /// The same key in a different file.
    #[must_use]
    pub const fn in_file(self, file_kind: FileKind) -> Self {
        Self { file_kind, ..self }
    }
}

/// One measured value.
#[derive(Debug, Clone, PartialEq)]
pub enum FactValue {
    /// A number with a unit.
    Measure(Quantity),
    /// A name, for example a font family.
    Token(String),
    /// Whether a feature is present.
    Flag(bool),
}

impl fmt::Display for FactValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Measure(quantity) => quantity.fmt(f),
            Self::Token(token) => f.write_str(token),
            Self::Flag(true) => f.write_str("present"),
            Self::Flag(false) => f.write_str("absent"),
        }
    }
}

/// One measured value and its place.
#[derive(Debug, Clone, PartialEq)]
pub struct Observation {
    /// The value.
    pub value: FactValue,
    /// A locator that a command takes back as input, for example `book.pdf#p12`.
    pub loc: Option<String>,
}

/// A fact that does not fit its check.
#[derive(Debug, Clone, PartialEq)]
pub enum FactError {
    /// The number is negative or nonfinite, or the count has a fractional part.
    InvalidNumber(f64),
    /// The unit carries no number.
    NotNumeric(Unit),
    /// The check does not take a value of this type or unit.
    WrongValue(Check, FactValue),
    /// The check does not apply to this element in this file.
    WrongScope(FactKey),
    /// The text has no letter and no digit.
    EmptyToken(String),
}

impl fmt::Display for FactError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidNumber(value) => {
                write!(f, "{value} is not a number that a document can have")
            }
            Self::NotNumeric(unit) => write!(f, "the unit {unit} carries no number"),
            Self::WrongValue(check, value) => {
                write!(f, "the check {check} does not take the value {value}")
            }
            Self::WrongScope(key) => write!(
                f,
                "the check {} does not apply to {} in {}",
                key.check, key.element, key.file_kind
            ),
            Self::EmptyToken(text) => write!(f, "{text:?} has no letter and no digit"),
        }
    }
}

impl std::error::Error for FactError {}

/// What an inspector measured in one submission, and what the user declared about it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct DocumentFacts {
    input: String,
    document_types: Vec<String>,
    absent_elements: u64,
    absent_files: u16,
    observations: Vec<(FactKey, Vec<Observation>)>,
    upstream: Option<UpstreamReport>,
    expected_upstream_binding: Option<UpstreamBinding>,
}

impl DocumentFacts {
    /// Makes an empty record for the input path that the user gave.
    #[must_use]
    pub fn new(input: impl Into<String>) -> Self {
        Self {
            input: input.into(),
            ..Self::default()
        }
    }

    /// Declares a type of filing, for example `reply_brief`.
    ///
    /// # Errors
    ///
    /// Returns [`FactError::EmptyToken`] for a text with no letter and no digit.
    pub fn declare_type(&mut self, document_type: &str) -> Result<(), FactError> {
        let name = token(document_type)?;
        if let Err(pos) = self.document_types.binary_search(&name) {
            self.document_types.insert(pos, name);
        }
        Ok(())
    }

    /// Declares that the document has no such element, so rules on it do not apply.
    pub fn declare_absent(&mut self, element: Element) {
        self.absent_elements |= 1u64 << (element as u8);
    }

    /// Declares that the submission has no such file, so rules on it do not apply.
    pub fn declare_no_file(&mut self, file_kind: FileKind) {
        self.absent_files |= 1u16 << (file_kind as u8);
    }

    fn slot_mut(&mut self, key: FactKey) -> &mut Vec<Observation> {
        match self.observations.binary_search_by_key(&key, |(k, _)| *k) {
            Ok(idx) => &mut self.observations[idx].1,
            Err(idx) => {
                self.observations.insert(idx, (key, Vec::new()));
                &mut self.observations[idx].1
            }
        }
    }

    /// Attaches the result of the validator that the publisher of a format supplies.
    pub fn attach_upstream(&mut self, report: UpstreamReport) {
        self.upstream = Some(report);
    }

    /// Sets the host-derived binding that an attached upstream report must match.
    pub fn expect_upstream_binding(&mut self, binding: UpstreamBinding) {
        self.expected_upstream_binding = Some(binding);
    }

    /// Attaches an upstream report together with the host-derived expected binding.
    pub fn attach_upstream_with_binding(
        &mut self,
        report: UpstreamReport,
        expected: UpstreamBinding,
    ) {
        self.upstream = Some(report);
        self.expected_upstream_binding = Some(expected);
    }

    /// Records one value. Record a value for each page, font or image that has one.
    ///
    /// For typeface spacing, `mixed` records both `proportional` and `monospaced`.
    /// Each body rule needs a body measurement.
    ///
    /// Leave out the type sizes and the fonts of a cover. A rule on body text governs headings,
    /// captions and titles too, and a cover often has larger type.
    ///
    /// # Errors
    ///
    /// Returns [`FactError::WrongScope`] or [`FactError::WrongValue`] when the check does not
    /// take the key or the value.
    pub fn record(
        &mut self,
        key: FactKey,
        value: FactValue,
        loc: Option<String>,
    ) -> Result<(), FactError> {
        if !key.check.permits(key.element, key.file_kind) {
            return Err(FactError::WrongScope(key));
        }
        if key.check == Check::Vocabulary(CheckType::TypefaceSpacing)
            && let FactValue::Token(name) = &value
        {
            let classes = key.check.spec().values;
            if name == "mixed" {
                self.slot_mut(key)
                    .extend(classes.iter().map(|class| Observation {
                        value: FactValue::Token((*class).to_owned()),
                        loc: loc.clone(),
                    }));
                return Ok(());
            }
            if !classes.contains(&name.as_str()) {
                return Err(FactError::WrongValue(key.check, value));
            }
        }
        if !takes(key.check, &value) {
            return Err(FactError::WrongValue(key.check, value));
        }
        self.slot_mut(key).push(Observation { value, loc });
        Ok(())
    }

    /// Records a number.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`Quantity::new`] and of [`DocumentFacts::record`].
    pub fn measure(&mut self, key: FactKey, value: f64, unit: Unit) -> Result<(), FactError> {
        self.record(key, FactValue::Measure(Quantity::new(value, unit)?), None)
    }

    /// Records a name. `Times New Roman` and `times-new-roman` both become `times_new_roman`.
    ///
    /// # Errors
    ///
    /// Returns [`FactError::EmptyToken`] and the errors of [`DocumentFacts::record`].
    pub fn name(&mut self, key: FactKey, text: &str) -> Result<(), FactError> {
        self.record(key, FactValue::Token(token(text)?), None)
    }

    /// Records whether a feature is present.
    ///
    /// # Errors
    ///
    /// Returns the errors of [`DocumentFacts::record`].
    pub fn flag(&mut self, key: FactKey, present: bool) -> Result<(), FactError> {
        self.record(key, FactValue::Flag(present), None)
    }

    /// The input path that the user gave.
    #[must_use]
    pub fn input(&self) -> &str {
        &self.input
    }

    pub(crate) fn upstream(&self) -> Option<&UpstreamReport> {
        self.upstream.as_ref()
    }

    pub(crate) fn expected_upstream_binding(&self) -> Option<&UpstreamBinding> {
        self.expected_upstream_binding.as_ref()
    }

    pub(crate) fn has_type(&self, document_type: &str) -> bool {
        self.document_types.iter().any(|t| t == document_type)
    }

    pub(crate) fn lacks(&self, element: Element, file_kind: FileKind) -> bool {
        if (self.absent_elements & (1u64 << (element as u8))) != 0 {
            return true;
        }
        FileKind::ALL.iter().any(|&absent| {
            (self.absent_files & (1u16 << (absent as u8))) != 0 && absent.covers(file_kind)
        })
    }

    pub(crate) fn observed(&self, key: FactKey) -> impl Iterator<Item = &Observation> {
        self.observations
            .iter()
            .filter(move |(found, _)| {
                found.check == key.check
                    && found.element == key.element
                    && key.file_kind.covers(found.file_kind)
            })
            .flat_map(|(_, observations)| observations)
    }
}

fn takes(check: Check, value: &FactValue) -> bool {
    if check == Check::Vocabulary(CheckType::MarginContentPolicy) {
        return matches!(value, FactValue::Flag(_));
    }
    check.spec().units.iter().any(|unit| match value {
        FactValue::Measure(quantity) => quantity.to(*unit).is_some(),
        FactValue::Token(_) => matches!(unit, Unit::EnumStr | Unit::StringList),
        FactValue::Flag(_) => *unit == Unit::Bool,
    })
}

fn token(text: &str) -> Result<String, FactError> {
    let words: Vec<String> = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
        .map(str::to_lowercase)
        .collect();
    if words.is_empty() {
        return Err(FactError::EmptyToken(text.to_owned()));
    }
    Ok(words.join("_"))
}

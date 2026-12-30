//! One rule of a destination.

use crate::check::Check;
use crate::facts::FactKey;
use crate::scope::{ALL_DOCUMENTS, Element, FileKind, Scope};
use crate::unit::Unit;
use crate::wire::wire_enum;

wire_enum! {
    /// How a rule compares a measured value with its own value.
    Operator {
        /// Equal, within the tolerance of the check.
        Eq => "eq",
        /// At most.
        Lte => "lte",
        /// At least.
        Gte => "gte",
        /// In a closed interval.
        Between => "between",
        /// One of a set of tokens.
        InSet => "in_set",
        /// None of a set of tokens.
        NotInSet => "not_in_set",
        /// The feature must be present.
        Required => "required",
        /// The feature must be absent.
        Prohibited => "prohibited",
    }
}

wire_enum! {
    /// How serious a diagnostic is.
    ///
    /// A pack uses `Error` when the destination states a requirement or says that it can reject
    /// the file, `Warning` when the destination recommends or only warns, and `Info` for
    /// informational upstream messages.
    Severity {
        /// The destination can reject the submission.
        Error => "error",
        /// The destination accepts the submission.
        Warning => "warning",
        /// Informational message that does not fail or warn on the submission.
        Info => "info",
    }
}

/// The value of a rule.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum RuleValue<'a> {
    /// The feature itself, for `required` and `prohibited`.
    Present,
    /// A number.
    Number(f64),
    /// The lowest and the highest permitted number.
    Range(f64, f64),
    /// One token.
    Token(&'a str),
    /// Tokens in ascending order.
    Set(&'a [&'a str]),
    /// A number that depends on another measurement, for example a gutter by page count.
    ///
    /// The rule holds when one case that applies accepts the measured value. A document that
    /// matches no case breaks the rule, because the destination has no entry for it.
    Cases(&'a [Case<'a>]),
}

/// One entry of [`RuleValue::Cases`].
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Case<'a> {
    /// When the entry applies.
    pub when: Condition<'a>,
    /// The number of the entry, in the unit of the rule.
    pub value: f64,
}

/// An operator, a unit and a value that agree with each other.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Limit<'a> {
    /// The comparison.
    pub operator: Operator,
    /// The unit of the value.
    pub unit: Unit,
    /// The value.
    pub value: RuleValue<'a>,
}

impl<'a> Limit<'a> {
    /// The feature must be present.
    pub const REQUIRED: Self = Self::new(Operator::Required, Unit::Bool, RuleValue::Present);
    /// The feature must be absent.
    pub const PROHIBITED: Self = Self::new(Operator::Prohibited, Unit::Bool, RuleValue::Present);

    const fn new(operator: Operator, unit: Unit, value: RuleValue<'a>) -> Self {
        Self {
            operator,
            unit,
            value,
        }
    }

    /// Exactly this number.
    #[must_use]
    pub const fn exactly(value: f64, unit: Unit) -> Self {
        Self::new(Operator::Eq, unit, RuleValue::Number(value))
    }

    /// This number or more.
    #[must_use]
    pub const fn at_least(value: f64, unit: Unit) -> Self {
        Self::new(Operator::Gte, unit, RuleValue::Number(value))
    }

    /// This number or less.
    #[must_use]
    pub const fn at_most(value: f64, unit: Unit) -> Self {
        Self::new(Operator::Lte, unit, RuleValue::Number(value))
    }

    /// From the first number to the second number.
    #[must_use]
    pub const fn between(low: f64, high: f64, unit: Unit) -> Self {
        Self::new(Operator::Between, unit, RuleValue::Range(low, high))
    }

    /// Exactly the number of a case that applies.
    #[must_use]
    pub const fn exactly_by(cases: &'a [Case<'a>], unit: Unit) -> Self {
        Self::new(Operator::Eq, unit, RuleValue::Cases(cases))
    }

    /// The number of a case that applies, or more.
    #[must_use]
    pub const fn at_least_by(cases: &'a [Case<'a>], unit: Unit) -> Self {
        Self::new(Operator::Gte, unit, RuleValue::Cases(cases))
    }

    /// This token.
    #[must_use]
    pub const fn is(token: &'a str) -> Self {
        Self::new(Operator::Eq, Unit::EnumStr, RuleValue::Token(token))
    }

    /// One of these tokens, in ascending order.
    #[must_use]
    pub const fn one_of(tokens: &'a [&'a str]) -> Self {
        Self::new(Operator::InSet, Unit::StringList, RuleValue::Set(tokens))
    }

    /// None of these tokens, in ascending order.
    #[must_use]
    pub const fn none_of(tokens: &'a [&'a str]) -> Self {
        Self::new(Operator::NotInSet, Unit::StringList, RuleValue::Set(tokens))
    }
}

/// When a rule or a case applies.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Condition<'a> {
    /// A measurement meets a limit. For `prohibited` and `not_in_set`, every
    /// measurement must meet the limit.
    Measured(FactKey, Limit<'a>),
    /// The user did not declare this document type.
    NotType(&'a str),
}

/// One checkable statement of a destination.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Rule<'a> {
    /// The name of the rule in its pack, for example `KDP-02`.
    pub id: &'a str,
    /// What the rule measures.
    pub check_type: Check,
    /// What the rule governs.
    pub scope: Scope<'a>,
    /// The comparison.
    pub operator: Operator,
    /// The unit of the value.
    pub unit: Unit,
    /// The value.
    pub value: RuleValue<'a>,
    /// The words of the primary source.
    pub clause_quote: &'a str,
    /// The address of the primary source.
    pub source_url: &'a str,
    /// What the destination does when the rule is broken.
    pub severity: Severity,
    /// One sentence that tells the user what to do.
    pub remediation: &'a str,
    /// When the rule applies. `None` means always.
    pub applies_when: Option<Condition<'a>>,
    /// The name of a set of rules of which one must hold.
    pub any_of: Option<&'a str>,
}

impl<'a> Rule<'a> {
    /// Makes an error rule for each document, with the default element and file of the check.
    #[must_use]
    pub const fn new(
        id: &'a str,
        check_type: Check,
        limit: Limit<'a>,
        clause_quote: &'a str,
        source_url: &'a str,
        remediation: &'a str,
    ) -> Self {
        let key = FactKey::new(check_type);
        Self {
            id,
            check_type,
            scope: Scope {
                document_subclass: ALL_DOCUMENTS,
                element: key.element,
                file_kind: key.file_kind,
            },
            operator: limit.operator,
            unit: limit.unit,
            value: limit.value,
            clause_quote,
            source_url,
            severity: Severity::Error,
            remediation,
            applies_when: None,
            any_of: None,
        }
    }

    /// The same rule on a different element.
    #[must_use]
    pub const fn on(mut self, element: Element) -> Self {
        self.scope.element = element;
        self
    }

    /// The same rule in a different file.
    #[must_use]
    pub const fn in_file(mut self, file_kind: FileKind) -> Self {
        self.scope.file_kind = file_kind;
        self
    }

    /// The same rule for one document type.
    #[must_use]
    pub const fn for_type(mut self, document_type: &'a str) -> Self {
        self.scope.document_subclass = document_type;
        self
    }

    /// The same rule as a warning.
    #[must_use]
    pub const fn advisory(mut self) -> Self {
        self.severity = Severity::Warning;
        self
    }

    /// The same rule under a condition.
    #[must_use]
    pub const fn when(mut self, condition: Condition<'a>) -> Self {
        self.applies_when = Some(condition);
        self
    }

    /// The same rule as one member of a set of alternatives.
    #[must_use]
    pub const fn any_of(mut self, group: &'a str) -> Self {
        self.any_of = Some(group);
        self
    }

    /// The place of the facts that the rule reads.
    #[must_use]
    pub const fn key(&self) -> FactKey {
        FactKey {
            check: self.check_type,
            element: self.scope.element,
            file_kind: self.scope.file_kind,
        }
    }

    /// The operator, the unit and the value.
    #[must_use]
    pub const fn limit(&self) -> Limit<'a> {
        Limit::new(self.operator, self.unit, self.value)
    }
}

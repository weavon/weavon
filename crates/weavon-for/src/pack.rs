//! The rules of one destination, and the checks that a pack must pass before it runs.

use std::collections::BTreeSet;
use std::fmt;

use crate::check::Check;
use crate::facts::FactKey;
use crate::rule::{Condition, Limit, Operator, Rule, RuleValue};
use crate::scope::ALL_DOCUMENTS;
use crate::unit::{Quantity, Unit};

/// A primary source of a pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Source<'a> {
    /// The title and the edition.
    pub title: &'a str,
    /// The address.
    pub url: &'a str,
    /// The publication date of the edition, when separate from its applicability date.
    pub publication_date: Option<&'a str>,
    /// The date from which the edition applies. `None` means that the source gives no date.
    pub effective_date: Option<&'a str>,
}

/// Where the rules of a destination come from.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PackBacking<'a> {
    /// The destination publishes only text, so the pack holds the rules.
    SpecOnly {
        /// The rules.
        rules: &'a [Rule<'a>],
        /// Questions about the document type. The user must declare one type of each list.
        type_choices: &'a [&'a [&'a str]],
    },
    /// The publisher of the format supplies a validator, and only its output decides.
    ///
    /// This variant has no place for a rule, so a pack cannot restate a rule of the validator.
    UpstreamValidator {
        /// The validator.
        upstream_tool: &'a str,
        /// The address of the official schema or rule set.
        schema_uri: &'a str,
        /// The edition of the rule set that this pack was verified with.
        edition: &'a str,
    },
}

/// The description of one destination.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DestinationPack<'a> {
    /// The name that a user types, for example `kdp`.
    pub id: &'a str,
    /// The name for people.
    pub title: &'a str,
    /// The primary sources.
    pub sources: &'a [Source<'a>],
    /// The date of the last comparison with the primary sources.
    pub verified_date: &'a str,
    /// Where the rules come from.
    pub backing: PackBacking<'a>,
}

/// A pack that cannot run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackError {
    /// The rule at fault, or `None` when the pack itself is at fault.
    pub rule_id: Option<String>,
    /// What is wrong.
    pub reason: &'static str,
}

impl fmt::Display for PackError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.rule_id {
            Some(id) => write!(f, "rule {id}: {}", self.reason),
            None => f.write_str(self.reason),
        }
    }
}

impl std::error::Error for PackError {}

impl<'a> DestinationPack<'a> {
    /// The publication date of the first primary source that declares one.
    #[must_use]
    pub fn publication_date(&self) -> Option<&'a str> {
        self.sources.iter().find_map(|s| s.publication_date)
    }

    /// The applicability date of the first primary source that declares one.
    #[must_use]
    pub fn applicability_date(&self) -> Option<&'a str> {
        self.sources.iter().find_map(|s| s.effective_date)
    }

    /// The rules of the pack. A pack with an upstream validator has none.
    #[must_use]
    pub const fn rules(&self) -> &'a [Rule<'a>] {
        match self.backing {
            PackBacking::SpecOnly { rules, .. } => rules,
            PackBacking::UpstreamValidator { .. } => &[],
        }
    }

    /// Checks the pack against the vocabulary.
    ///
    /// # Errors
    ///
    /// Returns the first fault.
    pub fn validate(&self) -> Result<(), PackError> {
        let fault = |rule_id: Option<&str>, reason| {
            Err(PackError {
                rule_id: rule_id.map(str::to_owned),
                reason,
            })
        };
        if [self.id, self.title, self.verified_date]
            .iter()
            .any(|text| is_blank(text))
        {
            return fault(None, "the id, the title or the verified date is blank");
        }
        if self.sources.is_empty() {
            return fault(None, "the pack names no primary source");
        }
        match self.backing {
            PackBacking::UpstreamValidator {
                upstream_tool,
                schema_uri,
                edition,
            } => {
                if [upstream_tool, schema_uri, edition]
                    .iter()
                    .any(|text| is_blank(text))
                {
                    return fault(None, "the validator, its schema or its edition is blank");
                }
            }
            PackBacking::SpecOnly {
                rules,
                type_choices,
            } => {
                if rules.is_empty() {
                    return fault(None, "the pack has no rule");
                }
                if type_choices.iter().any(|choice| choice.is_empty()) {
                    return fault(None, "a question about the document type has no answer");
                }
                let mut ids = BTreeSet::new();
                for rule in rules {
                    if let Err(reason) = check_rule(rule) {
                        return fault(Some(rule.id), reason);
                    }
                    if !ids.insert(rule.id) {
                        return fault(Some(rule.id), "a different rule has the same id");
                    }
                    let members = rules.iter().filter(|other| other.any_of == rule.any_of);
                    if rule.any_of.is_some() && members.count() < 2 {
                        return fault(Some(rule.id), "the set of alternatives has one member");
                    }
                }
            }
        }
        Ok(())
    }
}

fn check_rule(rule: &Rule<'_>) -> Result<(), &'static str> {
    if [rule.id, rule.clause_quote, rule.remediation]
        .iter()
        .any(|text| is_blank(text))
    {
        return Err("the id, the clause quote or the remediation is blank");
    }
    if !rule.source_url.starts_with("https://") {
        return Err("the source address does not start with https");
    }
    if rule.scope.document_subclass != ALL_DOCUMENTS && !is_token(rule.scope.document_subclass) {
        return Err("the document subclass is not a lowercase token");
    }
    check_limit(rule.key(), rule.limit())?;
    if let RuleValue::Cases(cases) = rule.value {
        for case in cases {
            check_condition(case.when)?;
        }
    }
    rule.applies_when.map_or(Ok(()), check_condition)
}

fn check_condition(condition: Condition<'_>) -> Result<(), &'static str> {
    match condition {
        Condition::NotType(name) if is_token(name) => Ok(()),
        Condition::NotType(_) => Err("a condition names a type that is not a lowercase token"),
        Condition::Measured(_, limit) if matches!(limit.value, RuleValue::Cases(_)) => {
            Err("a condition has cases of its own")
        }
        Condition::Measured(key, limit) => check_limit(key, limit),
    }
}

fn check_limit(key: FactKey, limit: Limit<'_>) -> Result<(), &'static str> {
    let spec = key.check.spec();
    if !key.check.permits(key.element, key.file_kind) {
        return Err("the check does not permit this element in this file");
    }
    if !spec.operators.contains(&limit.operator) {
        return Err("the check does not permit this operator");
    }
    if !spec.units.contains(&limit.unit) {
        return Err("the check does not permit this unit");
    }
    let is_number = |value| Quantity::new(value, limit.unit).is_ok();
    let shape = match (limit.operator, limit.value) {
        (Operator::Required | Operator::Prohibited, RuleValue::Present) => limit.unit == Unit::Bool,
        (Operator::Eq | Operator::Lte | Operator::Gte, RuleValue::Number(value)) => {
            is_number(value)
        }
        (Operator::Eq | Operator::Lte | Operator::Gte, RuleValue::Cases(cases)) => {
            !cases.is_empty() && cases.iter().all(|case| is_number(case.value))
        }
        (Operator::Between, RuleValue::Range(low, high)) => {
            is_number(low) && is_number(high) && low < high
        }
        (Operator::Eq, RuleValue::Token(token)) => {
            limit.unit == Unit::EnumStr && is_known_token(key.check, token)
        }
        (Operator::InSet | Operator::NotInSet, RuleValue::Set(tokens)) => {
            limit.unit == Unit::StringList
                && !tokens.is_empty()
                && tokens.is_sorted_by(|a, b| a < b)
                && tokens.iter().all(|token| is_known_token(key.check, token))
        }
        _ => false,
    };
    if shape {
        Ok(())
    } else {
        Err("the value does not fit the operator, the unit or the check")
    }
}

fn is_blank(text: &str) -> bool {
    text.trim().is_empty()
}

fn is_known_token(check: Check, token: &str) -> bool {
    let values = check.spec().values;
    is_token(token) && (values.is_empty() || values.contains(&token))
}

fn is_token(text: &str) -> bool {
    text.split('_').all(|word| {
        !word.is_empty()
            && word
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    })
}

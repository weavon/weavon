//! Compares facts with the rules of a pack.

use crate::check::Check;
use crate::facts::{DocumentFacts, FactKey, FactValue, Observation};
use crate::pack::{DestinationPack, PackBacking, PackError};
use crate::report::{ForReport, Outcome, RuleResult};
use crate::rule::{Case, Condition, Limit, Operator, Rule, RuleValue};
use crate::scope::{ALL_DOCUMENTS, Element};
use crate::unit::{Quantity, Unit};
use crate::vocabulary::CheckType;

/// Checks a submission against a destination.
///
/// A rule with no measurement never passes. It is `not_measured`, and the report is
/// `incomplete`. A destination with an upstream validator is `incomplete` until the output of
/// that validator is in the facts.
///
/// # Errors
///
/// Returns [`PackError`] when the pack does not fit the vocabulary.
pub fn evaluate<'a>(
    pack: &'a DestinationPack<'a>,
    facts: &'a DocumentFacts,
) -> Result<ForReport<'a>, PackError> {
    pack.validate()?;
    Ok(match pack.backing {
        PackBacking::UpstreamValidator {
            upstream_tool,
            edition,
            ..
        } => ForReport::from_upstream(pack, facts, upstream_tool, edition),
        PackBacking::SpecOnly {
            rules,
            type_choices,
        } => {
            let open_choices: Vec<&[&str]> = type_choices
                .iter()
                .copied()
                .filter(|choice| !choice.iter().any(|name| facts.has_type(name)))
                .collect();
            let evaluator = Evaluator {
                rules,
                facts,
                open_choices: &open_choices,
            };
            let mut results: Vec<RuleResult<'a>> = rules
                .iter()
                .map(|rule| RuleResult {
                    rule,
                    outcome: evaluator.outcome(rule),
                })
                .collect();
            settle_alternatives(&mut results);
            ForReport::from_rules(pack, facts, results, &open_choices)
        }
    })
}

enum Truth {
    Holds,
    Fails,
    Unmeasured(Check),
}

struct Evaluator<'a, 'c> {
    rules: &'a [Rule<'a>],
    facts: &'a DocumentFacts,
    open_choices: &'c [&'a [&'a str]],
}

impl<'a> Evaluator<'a, '_> {
    #[inline(never)]
    fn outcome(&self, rule: &Rule<'a>) -> Outcome<'a> {
        let key = rule.key();
        let subclass = rule.scope.document_subclass;
        if !self.governs(rule) {
            if self
                .open_choices
                .iter()
                .any(|choice| choice.contains(&subclass))
            {
                return Outcome::NotMeasured("the document type is not declared".to_owned());
            }
            return Outcome::NotApplicable(format!("the rule governs {subclass}"));
        }
        if self.facts.lacks(key.element, key.file_kind) {
            return Outcome::NotApplicable(format!(
                "the submission has no {} in {}",
                key.element, key.file_kind
            ));
        }
        if let Some(condition) = rule.applies_when {
            match self.truth(condition, Quantifier::Any) {
                Truth::Holds => {}
                Truth::Fails => {
                    return Outcome::NotApplicable("its condition does not hold".to_owned());
                }
                Truth::Unmeasured(check) => return unmeasured_condition(check),
            }
        }
        if rule.check_type == Check::Vocabulary(CheckType::MarginContentPolicy)
            && rule.value == RuleValue::Token("permitted")
        {
            return Outcome::Passed;
        }
        let observations = self.observations(rule);
        if observations.is_empty() {
            return Outcome::NotMeasured(format!("{} has no measurement", rule.check_type));
        }
        let limits = match rule.value {
            RuleValue::Cases(cases) => match self.active_limits(rule, cases, &observations) {
                Ok(limits) => limits,
                Err(outcome) => return outcome,
            },
            _ => vec![rule.limit()],
        };
        let violations: Vec<&Observation> = observations
            .into_iter()
            .filter(|found| !limits.iter().any(|limit| accepts(key.check, *limit, found)))
            .collect();
        if violations.is_empty() {
            return Outcome::Passed;
        }
        let texts: Vec<String> = limits.iter().map(|limit| requirement(*limit)).collect();
        Outcome::Failed {
            measured: rule.check_type,
            violations,
            requirement: texts.join(" or "),
        }
    }

    fn governs(&self, rule: &Rule<'_>) -> bool {
        let subclass = rule.scope.document_subclass;
        subclass == ALL_DOCUMENTS || self.facts.has_type(subclass)
    }

    fn observations(&self, rule: &Rule<'_>) -> Vec<&'a Observation> {
        let key = rule.key();
        let comparable = |key| {
            self.facts
                .observed(key)
                .filter(|found| is_comparable(found, rule.unit))
        };
        let mut observations: Vec<_> = comparable(key).collect();
        if let Check::Vocabulary(check) = key.check
            && check.body_rule_is_default()
            && key.element == Element::Body
            && !observations.is_empty()
        {
            observations.extend(
                key.check
                    .spec()
                    .elements
                    .iter()
                    .map(|element| key.on(*element))
                    .filter(|other| other.element != Element::Body)
                    .filter(|other| !self.has_own_rule(*other))
                    .flat_map(comparable),
            );
        }
        observations
    }

    fn has_own_rule(&self, key: FactKey) -> bool {
        self.rules
            .iter()
            .any(|rule| rule.key() == key && self.governs(rule))
    }

    #[inline(never)]
    fn active_limits(
        &self,
        rule: &Rule<'a>,
        cases: &'a [Case<'a>],
        observations: &[&'a Observation],
    ) -> Result<Vec<Limit<'a>>, Outcome<'a>> {
        let mut limits = Vec::new();
        for case in cases {
            match self.truth(case.when, Quantifier::Every) {
                Truth::Holds => limits.push(Limit {
                    value: RuleValue::Number(case.value),
                    ..rule.limit()
                }),
                Truth::Unmeasured(check) => return Err(unmeasured_condition(check)),
                Truth::Fails => {}
            }
        }
        if !limits.is_empty() {
            return Ok(limits);
        }
        let selector = cases.iter().find_map(|case| match case.when {
            Condition::Measured(key, _) => Some(key),
            Condition::NotType(_) => None,
        });
        Err(Outcome::Failed {
            measured: selector.map_or(rule.check_type, |key| key.check),
            violations: selector.map_or_else(
                || observations.to_vec(),
                |key| self.facts.observed(key).collect(),
            ),
            requirement: "one value that its table lists".to_owned(),
        })
    }

    fn truth(&self, condition: Condition<'_>, quantifier: Quantifier) -> Truth {
        let (key, limit) = match condition {
            Condition::NotType(name) if self.facts.has_type(name) => return Truth::Fails,
            Condition::NotType(_) => return Truth::Holds,
            Condition::Measured(key, limit) => (key, limit),
        };
        let verdicts: Vec<bool> = self
            .facts
            .observed(key)
            .filter(|found| is_comparable(found, limit.unit))
            .map(|found| accepts(key.check, limit, found))
            .collect();
        if verdicts.is_empty() {
            return Truth::Unmeasured(key.check);
        }
        let quantifier = match limit.operator {
            Operator::Required => Quantifier::Any,
            Operator::Prohibited | Operator::NotInSet => Quantifier::Every,
            _ => quantifier,
        };
        let holds = match quantifier {
            Quantifier::Any => verdicts.contains(&true),
            Quantifier::Every => !verdicts.contains(&false),
        };
        if holds { Truth::Holds } else { Truth::Fails }
    }
}

/// How a condition reads more than one measurement.
///
/// `required` always asks if one measurement has the feature, and `prohibited` always asks if
/// none has it, so the two are opposites.
#[derive(Clone, Copy)]
enum Quantifier {
    Any,
    Every,
}

fn unmeasured_condition<'a>(check: Check) -> Outcome<'a> {
    Outcome::NotMeasured(format!("its condition {check} has no measurement"))
}

fn is_comparable(found: &Observation, unit: Unit) -> bool {
    match &found.value {
        FactValue::Measure(quantity) => quantity.unit().comparison_unit() == unit.comparison_unit(),
        FactValue::Token(_) | FactValue::Flag(_) => true,
    }
}

fn accepts(check: Check, limit: Limit<'_>, found: &Observation) -> bool {
    match (limit.operator, limit.value, &found.value) {
        (Operator::Required, _, FactValue::Flag(present)) => *present,
        (Operator::Prohibited, _, FactValue::Flag(present)) => !*present,
        (_, RuleValue::Token(policy), FactValue::Flag(present)) => {
            *present == (policy == "required")
        }
        (_, RuleValue::Token(token), FactValue::Token(name)) => token == name,
        (Operator::InSet, RuleValue::Set(tokens), FactValue::Token(name)) => {
            tokens.binary_search(&name.as_str()).is_ok()
        }
        (Operator::NotInSet, RuleValue::Set(tokens), FactValue::Token(name)) => {
            tokens.binary_search(&name.as_str()).is_err()
        }
        (operator, RuleValue::Number(value), FactValue::Measure(quantity)) => {
            compares(operator, *quantity, value, limit.unit, check.tolerance())
        }
        (_, RuleValue::Range(low, high), FactValue::Measure(quantity)) => {
            compares(Operator::Gte, *quantity, low, limit.unit, check.tolerance())
                && compares(
                    Operator::Lte,
                    *quantity,
                    high,
                    limit.unit,
                    check.tolerance(),
                )
        }
        _ => false,
    }
}

fn compares(operator: Operator, found: Quantity, value: f64, unit: Unit, tolerance: f64) -> bool {
    let base = unit.comparison_unit();
    let expected = Quantity::new(value, unit).ok().and_then(|q| q.to(base));
    let (Some(found), Some(expected)) = (found.to(base), expected) else {
        return false;
    };
    let excess = found.value() - expected.value();
    match operator {
        Operator::Eq => excess.abs() <= tolerance,
        Operator::Lte => excess <= tolerance,
        Operator::Gte => excess >= -tolerance,
        _ => false,
    }
}

#[inline(never)]
fn requirement(limit: Limit<'_>) -> String {
    let unit = limit.unit;
    match (limit.operator, limit.value) {
        (Operator::Required, _) | (_, RuleValue::Token("required")) => "present".to_owned(),
        (Operator::Prohibited, _) | (_, RuleValue::Token("prohibited")) => "absent".to_owned(),
        (Operator::Lte, RuleValue::Number(value)) => format!("at most {value} {unit}"),
        (Operator::Gte, RuleValue::Number(value)) => format!("at least {value} {unit}"),
        (_, RuleValue::Number(value)) => format!("{value} {unit}"),
        (_, RuleValue::Range(low, high)) => format!("from {low} to {high} {unit}"),
        (_, RuleValue::Token(token)) => token.to_owned(),
        (Operator::NotInSet, RuleValue::Set(tokens)) => {
            format!("something other than {}", tokens.join(", "))
        }
        (_, RuleValue::Set(tokens)) => format!("one of {}", tokens.join(", ")),
        (_, RuleValue::Present | RuleValue::Cases(_)) => "one value of its table".to_owned(),
    }
}

/// Settles each set of rules of which one must hold.
///
/// One rule that passes excuses the others. When no rule passes, the first failed rule reports
/// the failure for the set, unless a different member has no measurement.
#[inline(never)]
fn settle_alternatives(results: &mut [RuleResult<'_>]) {
    for first in 0..results.len() {
        let group = results[first].rule.any_of;
        if group.is_none() || results[..first].iter().any(|r| r.rule.any_of == group) {
            continue;
        }
        let ids_with = |wanted: fn(&Outcome<'_>) -> bool| -> Vec<String> {
            results
                .iter()
                .filter(|r| r.rule.any_of == group && wanted(&r.outcome))
                .map(|r| r.rule.id.to_owned())
                .collect()
        };
        let passed = ids_with(|outcome| matches!(outcome, Outcome::Passed));
        let unmeasured = ids_with(|outcome| matches!(outcome, Outcome::NotMeasured(_)));
        let failed = ids_with(|outcome| matches!(outcome, Outcome::Failed { .. }));
        for result in results.iter_mut().filter(|r| r.rule.any_of == group) {
            if let Some(holder) = passed.first() {
                if !matches!(result.outcome, Outcome::Passed) {
                    result.outcome =
                        Outcome::NotApplicable(format!("{holder} holds, and one is enough"));
                }
            } else if let Outcome::Failed { requirement, .. } = &mut result.outcome {
                if !unmeasured.is_empty() {
                    result.outcome = Outcome::NotMeasured(format!(
                        "it does not hold, and its alternative {} has no measurement",
                        unmeasured.join(" or ")
                    ));
                } else if failed.first().is_some_and(|lead| lead == result.rule.id) {
                    if failed.len() > 1 {
                        requirement
                            .push_str(&format!(", unless {} holds", failed[1..].join(" or ")));
                    }
                } else {
                    result.outcome =
                        Outcome::NotApplicable(format!("{} reports this failure", failed[0]));
                }
            }
        }
    }
}

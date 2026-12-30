//! The result of a check, for people and for programs.

use crate::check::Check;
use crate::facts::{DocumentFacts, FactValue, Observation};
use crate::json::Writer;
use crate::pack::{DestinationPack, PackBacking};
use crate::rule::{Condition, Limit, Rule, RuleValue, Severity};
use crate::upstream::{UpstreamBinding, UpstreamReport, UpstreamVerdict, ValidationStage};
use crate::wire::wire_enum;

/// The name of the report schema.
pub const REPORT_SCHEMA: &str = "weavon.for_report";
/// The version of the report schema.
pub const REPORT_SCHEMA_VERSION: &str = "1.0";

wire_enum! {
    /// The result for the whole submission, from best to worst.
    Status {
        /// Each rule that applies holds.
        Pass => "pass",
        /// Only recommendations are broken.
        PassWithWarnings => "pass_with_warnings",
        /// No requirement is known to be broken, but a rule has no measurement or the upstream
        /// validator did not run.
        Incomplete => "incomplete",
        /// A requirement is broken.
        Fail => "fail",
    }
}

/// The result of one rule.
#[derive(Debug, Clone, PartialEq)]
pub enum Outcome<'a> {
    /// Each measurement meets the rule.
    Passed,
    /// A measurement breaks the rule.
    Failed {
        /// What was measured.
        measured: Check,
        /// The measurements that break the rule.
        violations: Vec<&'a Observation>,
        /// What the destination requires.
        requirement: String,
    },
    /// The facts do not answer the rule. The text gives the cause.
    NotMeasured(String),
    /// The rule does not govern this submission. The text gives the cause.
    NotApplicable(String),
}

impl Outcome<'_> {
    /// The name in reports.
    #[must_use]
    pub const fn as_str(&self) -> &'static str {
        match self {
            Self::Passed => "passed",
            Self::Failed { .. } => "failed",
            Self::NotMeasured(_) => "not_measured",
            Self::NotApplicable(_) => "not_applicable",
        }
    }
}

/// One rule and its result.
#[derive(Debug, Clone, PartialEq)]
pub struct RuleResult<'a> {
    /// The rule.
    pub rule: &'a Rule<'a>,
    /// The result.
    pub outcome: Outcome<'a>,
}

/// One problem, with the fields of a Weavon diagnostic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    /// The stable code of the problem.
    pub code: String,
    /// How serious the problem is.
    pub severity: Severity,
    /// The rule of the pack or of the upstream validator.
    pub rule_id: Option<String>,
    /// The text for a person.
    pub message: String,
    /// The part of the input, or its path. A problem with an option has none.
    pub loc: Option<String>,
    /// The change that removes the problem.
    pub fix: Option<String>,
    /// More places with the same problem, each with a label.
    pub secondary: Vec<(String, Option<String>)>,
}

/// The result of a check against one destination.
#[derive(Debug, Clone, PartialEq)]
pub struct ForReport<'a> {
    /// The destination.
    pub pack: &'a DestinationPack<'a>,
    /// The input path that the user gave.
    pub input: &'a str,
    /// The result for the whole submission.
    pub status: Status,
    /// The result of each rule, in pack order.
    pub rules: Vec<RuleResult<'a>>,
    /// The upstream output that decided the result.
    pub upstream: Option<&'a UpstreamReport>,
    /// The problems.
    pub diagnostics: Vec<Diagnostic>,
}

impl<'a> ForReport<'a> {
    pub(crate) fn from_rules(
        pack: &'a DestinationPack<'a>,
        facts: &'a DocumentFacts,
        rules: Vec<RuleResult<'a>>,
        open_choices: &[&[&str]],
    ) -> Self {
        let mut found: Vec<(Status, Diagnostic)> = open_choices
            .iter()
            .map(|choice| (Status::Incomplete, type_not_declared(choice)))
            .collect();
        found.extend(
            rules
                .iter()
                .filter_map(|result| rule_diagnostic(pack, facts.input(), result)),
        );
        Self::from_diagnostics(pack, facts.input(), rules, None, found)
    }

    pub(crate) fn from_upstream(
        pack: &'a DestinationPack<'a>,
        facts: &'a DocumentFacts,
        upstream_tool: &str,
        edition: &str,
    ) -> Self {
        let input = facts.input();
        let whole_file = |code: &str, severity, message, fix| Diagnostic {
            code: code.to_owned(),
            severity,
            rule_id: None,
            message,
            loc: Some(input.to_owned()),
            fix,
            secondary: Vec::new(),
        };
        let unusable = |diagnostic| {
            let found = vec![(Status::Incomplete, diagnostic)];
            Self::from_diagnostics(pack, input, Vec::new(), None, found)
        };
        let run_tool = Some(format!(
            "Run {upstream_tool} on the file and give its report."
        ));
        let Some(report) = facts.upstream() else {
            let message = format!("{} needs the output of {upstream_tool}.", pack.title);
            let missing = whole_file("E_FOR_UPSTREAM_MISSING", Severity::Error, message, run_tool);
            return unusable(missing);
        };
        if report.tool != upstream_tool {
            let message = format!(
                "The report is from {}. {} needs the output of {upstream_tool}.",
                report.tool, pack.title
            );
            let mismatch = whole_file(
                "E_FOR_UPSTREAM_MISMATCH",
                Severity::Error,
                message,
                run_tool,
            );
            return unusable(mismatch);
        }
        if let Some(reason) = binding_mismatch(pack, report, facts.expected_upstream_binding()) {
            let mismatch = whole_file("E_FOR_UPSTREAM_MISMATCH", Severity::Error, reason, run_tool);
            return unusable(mismatch);
        }
        let mut found: Vec<(Status, Diagnostic)> = report
            .findings
            .iter()
            .map(|finding| {
                let diagnostic = Diagnostic {
                    code: format!("{}_FOR_UPSTREAM_FINDING", code_letter(finding.severity)),
                    severity: finding.severity,
                    rule_id: Some(finding.rule_id.clone()),
                    message: finding.message.clone(),
                    loc: finding.loc.clone().or_else(|| Some(input.to_owned())),
                    fix: None,
                    secondary: Vec::new(),
                };
                (failure_status(finding.severity), diagnostic)
            })
            .collect();
        let explained = found.iter().any(|(status, _)| *status == Status::Fail);
        if report.verdict == UpstreamVerdict::Rejected && !explained {
            let message = format!("{upstream_tool} rejected the file and gave no error message.");
            let rejected = whole_file("E_FOR_UPSTREAM_REJECTED", Severity::Error, message, None);
            found.push((Status::Fail, rejected));
        }
        if report.edition != edition {
            let message = format!(
                "{upstream_tool} used the edition {:?}. This pack was verified with {edition}.",
                report.edition
            );
            let other = whole_file("W_FOR_UPSTREAM_EDITION", Severity::Warning, message, None);
            found.push((Status::PassWithWarnings, other));
        }
        Self::from_diagnostics(pack, input, Vec::new(), Some(report), found)
    }

    fn from_diagnostics(
        pack: &'a DestinationPack<'a>,
        input: &'a str,
        rules: Vec<RuleResult<'a>>,
        upstream: Option<&'a UpstreamReport>,
        found: Vec<(Status, Diagnostic)>,
    ) -> Self {
        Self {
            pack,
            input,
            status: found
                .iter()
                .map(|(status, _)| *status)
                .max()
                .unwrap_or(Status::Pass),
            rules,
            upstream,
            diagnostics: found
                .into_iter()
                .map(|(_, diagnostic)| diagnostic)
                .collect(),
        }
    }

    /// The names of the rules that are broken, in pack order.
    #[must_use]
    pub fn failed_rule_ids(&self) -> Vec<&'a str> {
        self.rule_ids(|outcome| matches!(outcome, Outcome::Failed { .. }))
    }

    /// The names of the rules that the facts do not answer, in pack order.
    #[must_use]
    pub fn unmeasured_rule_ids(&self) -> Vec<&'a str> {
        self.rule_ids(|outcome| matches!(outcome, Outcome::NotMeasured(_)))
    }

    fn rule_ids(&self, wanted: impl Fn(&Outcome<'_>) -> bool) -> Vec<&'a str> {
        self.rules
            .iter()
            .filter(|result| wanted(&result.outcome))
            .map(|result| result.rule.id)
            .collect()
    }

    /// The report as one line of JSON, schema `weavon.for_report`.
    ///
    /// If a caller supplies a nonfinite rule value directly, the JSON contains
    /// `null` for that value. [`crate::evaluate`] rejects such rules.
    #[must_use]
    pub fn to_json(&self) -> String {
        let count = |name: &str| {
            self.rules
                .iter()
                .filter(|result| result.outcome.as_str() == name)
                .count()
        };
        let mut w = Writer::new();
        w.obj(|w| {
            w.str_field("schema", REPORT_SCHEMA);
            w.str_field("schema_version", REPORT_SCHEMA_VERSION);
            w.str_field("destination", self.pack.id);
            w.str_field("title", self.pack.title);
            w.str_field("verified_date", self.pack.verified_date);
            w.arr_field("sources", |w| {
                for source in self.pack.sources {
                    w.item(|w| {
                        w.obj(|w| {
                            w.str_field("title", source.title);
                            w.str_field("url", source.url);
                            w.opt_str_field("publication_date", source.publication_date);
                            w.opt_str_field("effective_date", source.effective_date);
                        });
                    });
                }
            });
            w.obj_field("backing", |w| write_backing(w, self.pack.backing));
            w.str_field("input", self.input);
            w.str_field("status", self.status.as_str());
            w.obj_field("counts", |w| {
                w.usize_field("passed", count("passed"));
                w.usize_field("failed", count("failed"));
                w.usize_field("not_measured", count("not_measured"));
                w.usize_field("not_applicable", count("not_applicable"));
            });
            w.arr_field("rules", |w| {
                for result in &self.rules {
                    w.item(|w| write_rule(w, result));
                }
            });
            if let Some(upstream) = self.upstream {
                let verdict = match upstream.verdict {
                    UpstreamVerdict::Accepted => "accepted",
                    UpstreamVerdict::Rejected => "rejected",
                };
                w.obj_field("upstream", |w| {
                    w.str_field("tool", &upstream.tool);
                    w.str_field("edition", &upstream.edition);
                    w.str_field("verdict", verdict);
                    if let Some(binding) = &upstream.binding {
                        w.obj_field("binding", |w| write_binding(w, binding));
                    }
                });
            }
            w.arr_field("diagnostics", |w| {
                for diagnostic in &self.diagnostics {
                    w.item(|w| write_diagnostic(w, diagnostic));
                }
            });
        });
        w.finish()
    }
}

const fn code_letter(severity: Severity) -> char {
    match severity {
        Severity::Error => 'E',
        Severity::Warning => 'W',
        Severity::Info => 'I',
    }
}

const fn failure_status(severity: Severity) -> Status {
    match severity {
        Severity::Error => Status::Fail,
        Severity::Warning => Status::PassWithWarnings,
        Severity::Info => Status::Pass,
    }
}

fn is_iso_date(date: &str) -> bool {
    let b = date.as_bytes();
    b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b[0..4].iter().all(u8::is_ascii_digit)
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[8..10].iter().all(u8::is_ascii_digit)
        && date[5..7]
            .parse::<u8>()
            .is_ok_and(|m| (1..=12).contains(&m))
        && date[8..10]
            .parse::<u8>()
            .is_ok_and(|d| (1..=31).contains(&d))
}

fn binding_mismatch(
    pack: &DestinationPack<'_>,
    report: &UpstreamReport,
    expected: Option<&UpstreamBinding>,
) -> Option<String> {
    if let Some(expected) = expected {
        let Some(actual) = report.binding.as_ref() else {
            return Some(format!(
                "{} expected a bound upstream validation report.",
                pack.title
            ));
        };
        if actual != expected {
            return Some(format!(
                "The upstream validation binding does not match the input or policy for {}.",
                pack.title
            ));
        }
    }
    if let Some(actual) = report.binding.as_ref() {
        if actual.edition != report.edition {
            return Some(format!(
                "The upstream binding edition {:?} disagrees with report edition {:?}.",
                actual.edition, report.edition
            ));
        }
        if !is_iso_date(&actual.policy_date) {
            return Some(format!(
                "The upstream policy date {:?} is not a valid YYYY-MM-DD date.",
                actual.policy_date
            ));
        }
        if let Some(applies_from) = pack.applicability_date()
            && actual.policy_date.as_str() < applies_from
        {
            return Some(format!(
                "{} applies from {applies_from}, after policy date {}.",
                pack.title, actual.policy_date
            ));
        }
        if actual.ordered_stages.is_empty() {
            return Some(format!(
                "The upstream binding for {} has no validation stage.",
                pack.title
            ));
        }
    }
    None
}

fn write_binding(w: &mut Writer, binding: &UpstreamBinding) {
    w.str_field("outer_file", &binding.outer_file);
    w.str_field("xml", &binding.xml);
    w.opt_str_field("xmp_profile", binding.xmp_profile.as_deref());
    w.str_field("policy_date", &binding.policy_date);
    w.str_field("edition", &binding.edition);
    w.str_field("closure_digest", &binding.closure_digest);
    w.str_field("engine_build", &binding.engine_build);
    w.arr_field("ordered_stages", |w| {
        for stage in &binding.ordered_stages {
            w.item(|w| {
                w.obj(|w| match stage {
                    ValidationStage::Xsd { member } => {
                        w.str_field("kind", "xsd");
                        w.str_field("member", member);
                    }
                    ValidationStage::Schematron { member, phase } => {
                        w.str_field("kind", "schematron");
                        w.str_field("member", member);
                        w.str_field("phase", phase);
                    }
                });
            });
        }
    });
}

fn type_not_declared(choice: &[&str]) -> Diagnostic {
    Diagnostic {
        code: "W_FOR_DOCUMENT_TYPE".to_owned(),
        severity: Severity::Warning,
        rule_id: None,
        message: "The document type is not declared, so its limits were not checked.".to_owned(),
        loc: None,
        fix: Some(format!(
            "Declare one document type of {}.",
            choice.join(", ")
        )),
        secondary: Vec::new(),
    }
}

fn rule_diagnostic(
    pack: &DestinationPack<'_>,
    input: &str,
    result: &RuleResult<'_>,
) -> Option<(Status, Diagnostic)> {
    let rule = result.rule;
    match &result.outcome {
        Outcome::Passed | Outcome::NotApplicable(_) => None,
        Outcome::NotMeasured(reason) => {
            let diagnostic = Diagnostic {
                code: "W_FOR_NOT_MEASURED".to_owned(),
                severity: Severity::Warning,
                rule_id: Some(rule.id.to_owned()),
                message: format!("The rule was not checked, because {reason}."),
                loc: Some(input.to_owned()),
                fix: None,
                secondary: Vec::new(),
            };
            Some((Status::Incomplete, diagnostic))
        }
        Outcome::Failed {
            measured,
            violations,
            requirement,
        } => {
            let first = violations.first();
            let others = violations.get(1..).unwrap_or_default();
            let found = first.map_or_else(String::new, |found| {
                format!("The measured `{measured}` is {}. ", found.value)
            });
            let more = match others.len() {
                0 => String::new(),
                1 => " 1 more measurement breaks the rule.".to_owned(),
                count => format!(" {count} more measurements break the rule."),
            };
            let diagnostic = Diagnostic {
                code: format!(
                    "{}_FOR_{}",
                    code_letter(rule.severity),
                    rule.check_type.as_str().to_uppercase()
                ),
                severity: rule.severity,
                rule_id: Some(rule.id.to_owned()),
                message: format!("{found}{} requires {requirement}.{more}", pack.title),
                loc: first
                    .and_then(|found| found.loc.clone())
                    .or_else(|| Some(input.to_owned())),
                fix: Some(rule.remediation.to_owned()),
                secondary: others
                    .iter()
                    .map(|other| {
                        let label = format!("The measured `{measured}` is {}.", other.value);
                        (label, other.loc.clone())
                    })
                    .collect(),
            };
            Some((failure_status(rule.severity), diagnostic))
        }
    }
}

fn write_backing(w: &mut Writer, backing: PackBacking<'_>) {
    match backing {
        PackBacking::SpecOnly { .. } => w.str_field("kind", "spec_only"),
        PackBacking::UpstreamValidator {
            upstream_tool,
            schema_uri,
            edition,
        } => {
            w.str_field("kind", "upstream_validator");
            w.str_field("upstream_tool", upstream_tool);
            w.str_field("schema_uri", schema_uri);
            w.str_field("edition", edition);
        }
    }
}

fn write_rule(w: &mut Writer, result: &RuleResult<'_>) {
    let rule = result.rule;
    w.obj(|w| {
        w.str_field("id", rule.id);
        w.str_field("check_type", rule.check_type.as_str());
        w.obj_field("scope", |w| {
            w.str_field("document_subclass", rule.scope.document_subclass);
            w.str_field("element", rule.scope.element.as_str());
            w.str_field("file_kind", rule.scope.file_kind.as_str());
        });
        write_limit_fields(w, rule.limit());
        if let Some(condition) = rule.applies_when {
            w.obj_field("applies_when", |w| write_condition(w, condition));
        }
        w.opt_str_field("any_of", rule.any_of);
        w.str_field("severity", rule.severity.as_str());
        w.str_field("clause_quote", rule.clause_quote);
        w.str_field("source_url", rule.source_url);
        w.str_field("remediation", rule.remediation);
        w.str_field("outcome", result.outcome.as_str());
        match &result.outcome {
            Outcome::Passed => {}
            Outcome::NotMeasured(reason) | Outcome::NotApplicable(reason) => {
                w.str_field("reason", reason);
            }
            Outcome::Failed { violations, .. } => {
                w.arr_field("violations", |w| {
                    for found in violations {
                        w.item(|w| write_observation(w, found));
                    }
                });
            }
        }
    });
}

fn write_limit_fields(w: &mut Writer, limit: Limit<'_>) {
    w.str_field("operator", limit.operator.as_str());
    w.str_field("unit", limit.unit.as_str());
    w.key("value");
    match limit.value {
        RuleValue::Present => w.bool_val(true),
        RuleValue::Number(value) => w.f64_val(value),
        RuleValue::Range(low, high) => w.arr(|w| {
            w.item(|w| w.f64_val(low));
            w.item(|w| w.f64_val(high));
        }),
        RuleValue::Token(token) => w.str_val(token),
        RuleValue::Set(tokens) => w.arr(|w| {
            for token in tokens {
                w.item(|w| w.str_val(token));
            }
        }),
        RuleValue::Cases(cases) => w.arr(|w| {
            for case in cases {
                w.item(|w| {
                    w.obj(|w| {
                        w.obj_field("when", |w| write_condition(w, case.when));
                        w.key("value");
                        w.f64_val(case.value);
                    });
                });
            }
        }),
    }
}

fn write_condition(w: &mut Writer, condition: Condition<'_>) {
    match condition {
        Condition::NotType(name) => w.str_field("not_document_subclass", name),
        Condition::Measured(key, limit) => {
            w.str_field("check_type", key.check.as_str());
            w.str_field("element", key.element.as_str());
            w.str_field("file_kind", key.file_kind.as_str());
            write_limit_fields(w, limit);
        }
    }
}

fn write_observation(w: &mut Writer, found: &Observation) {
    w.obj(|w| {
        match &found.value {
            FactValue::Measure(quantity) => {
                w.key("value");
                w.f64_val(quantity.value());
                w.str_field("unit", quantity.unit().as_str());
            }
            FactValue::Token(token) => w.str_field("value", token),
            FactValue::Flag(present) => {
                w.key("value");
                w.bool_val(*present);
            }
        }
        w.opt_str_field("loc", found.loc.as_deref());
    });
}

fn write_diagnostic(w: &mut Writer, diagnostic: &Diagnostic) {
    w.obj(|w| {
        w.str_field("code", &diagnostic.code);
        w.str_field("severity", diagnostic.severity.as_str());
        w.str_field("message", &diagnostic.message);
        w.opt_str_field("rule_id", diagnostic.rule_id.as_deref());
        w.opt_str_field("loc", diagnostic.loc.as_deref());
        if let Some(fix) = &diagnostic.fix {
            w.obj_field("fix", |w| w.str_field("text", fix));
        }
        w.null_field("location");
        w.arr_field("secondary", |w| {
            for (label, loc) in &diagnostic.secondary {
                w.item(|w| {
                    w.obj(|w| {
                        w.null_field("location");
                        w.str_field("label", label);
                        w.opt_str_field("loc", loc.as_deref());
                    });
                });
            }
        });
        match diagnostic.fix.as_deref() {
            Some(fix) => w.str_field("help", fix),
            None => w.null_field("help"),
        }
        w.null_field("suggestion");
    });
}

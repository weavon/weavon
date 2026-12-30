//! The result of a check, for people and for programs.

use crate::check::Check;
use crate::facts::{DocumentFacts, FactValue, Observation};
use crate::json::Json;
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
            let same = self
                .rules
                .iter()
                .filter(|result| result.outcome.as_str() == name);
            Json::Count(same.count())
        };
        let sources = self.pack.sources.iter().map(|source| {
            let mut fields = vec![
                ("title", Json::text(source.title)),
                ("url", Json::text(source.url)),
            ];
            push_text(&mut fields, "publication_date", source.publication_date);
            push_text(&mut fields, "effective_date", source.effective_date);
            Json::Object(fields)
        });
        let mut fields = vec![
            ("schema", Json::text(REPORT_SCHEMA)),
            ("schema_version", Json::text(REPORT_SCHEMA_VERSION)),
            ("destination", Json::text(self.pack.id)),
            ("title", Json::text(self.pack.title)),
            ("verified_date", Json::text(self.pack.verified_date)),
            ("sources", Json::List(sources.collect())),
            ("backing", backing_json(self.pack.backing)),
            ("input", Json::text(self.input)),
            ("status", Json::text(self.status.as_str())),
            (
                "counts",
                Json::Object(vec![
                    ("passed", count("passed")),
                    ("failed", count("failed")),
                    ("not_measured", count("not_measured")),
                    ("not_applicable", count("not_applicable")),
                ]),
            ),
            (
                "rules",
                Json::List(self.rules.iter().map(rule_json).collect()),
            ),
        ];
        if let Some(upstream) = self.upstream {
            let verdict = match upstream.verdict {
                UpstreamVerdict::Accepted => "accepted",
                UpstreamVerdict::Rejected => "rejected",
            };
            let mut report = vec![
                ("tool", Json::text(&upstream.tool)),
                ("edition", Json::text(&upstream.edition)),
                ("verdict", Json::text(verdict)),
            ];
            if let Some(binding) = &upstream.binding {
                report.push(("binding", binding_json(binding)));
            }
            fields.push(("upstream", Json::Object(report)));
        }
        let diagnostics = self.diagnostics.iter().map(diagnostic_json).collect();
        fields.push(("diagnostics", Json::List(diagnostics)));
        Json::Object(fields).to_string()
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

fn binding_json(binding: &UpstreamBinding) -> Json {
    let mut fields = vec![
        ("outer_file", Json::text(&binding.outer_file)),
        ("xml", Json::text(&binding.xml)),
    ];
    push_text(&mut fields, "xmp_profile", binding.xmp_profile.as_deref());
    fields.extend([
        ("policy_date", Json::text(&binding.policy_date)),
        ("edition", Json::text(&binding.edition)),
        ("closure_digest", Json::text(&binding.closure_digest)),
        ("engine_build", Json::text(&binding.engine_build)),
        (
            "ordered_stages",
            Json::List(
                binding
                    .ordered_stages
                    .iter()
                    .map(|stage| match stage {
                        ValidationStage::Xsd { member } => Json::Object(vec![
                            ("kind", Json::text("xsd")),
                            ("member", Json::text(member)),
                        ]),
                        ValidationStage::Schematron { member, phase } => Json::Object(vec![
                            ("kind", Json::text("schematron")),
                            ("member", Json::text(member)),
                            ("phase", Json::text(phase)),
                        ]),
                    })
                    .collect(),
            ),
        ),
    ]);
    Json::Object(fields)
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

fn push_text(fields: &mut Vec<(&'static str, Json)>, name: &'static str, text: Option<&str>) {
    if let Some(text) = text {
        fields.push((name, Json::text(text)));
    }
}

fn backing_json(backing: PackBacking<'_>) -> Json {
    Json::Object(match backing {
        PackBacking::SpecOnly { .. } => vec![("kind", Json::text("spec_only"))],
        PackBacking::UpstreamValidator {
            upstream_tool,
            schema_uri,
            edition,
        } => vec![
            ("kind", Json::text("upstream_validator")),
            ("upstream_tool", Json::text(upstream_tool)),
            ("schema_uri", Json::text(schema_uri)),
            ("edition", Json::text(edition)),
        ],
    })
}

fn rule_json(result: &RuleResult<'_>) -> Json {
    let rule = result.rule;
    let scope = Json::Object(vec![
        (
            "document_subclass",
            Json::text(rule.scope.document_subclass),
        ),
        ("element", Json::text(rule.scope.element.as_str())),
        ("file_kind", Json::text(rule.scope.file_kind.as_str())),
    ]);
    let mut fields = vec![
        ("id", Json::text(rule.id)),
        ("check_type", Json::text(rule.check_type.as_str())),
        ("scope", scope),
    ];
    fields.extend(limit_fields(rule.limit()));
    if let Some(condition) = rule.applies_when {
        fields.push(("applies_when", condition_json(condition)));
    }
    push_text(&mut fields, "any_of", rule.any_of);
    fields.extend([
        ("severity", Json::text(rule.severity.as_str())),
        ("clause_quote", Json::text(rule.clause_quote)),
        ("source_url", Json::text(rule.source_url)),
        ("remediation", Json::text(rule.remediation)),
        ("outcome", Json::text(result.outcome.as_str())),
    ]);
    match &result.outcome {
        Outcome::Passed => {}
        Outcome::NotMeasured(reason) | Outcome::NotApplicable(reason) => {
            fields.push(("reason", Json::text(reason)));
        }
        Outcome::Failed { violations, .. } => {
            let violations = violations.iter().map(|found| observation_json(found));
            fields.push(("violations", Json::List(violations.collect())));
        }
    }
    Json::Object(fields)
}

fn limit_fields(limit: Limit<'_>) -> [(&'static str, Json); 3] {
    let value = match limit.value {
        RuleValue::Present => Json::Bool(true),
        RuleValue::Number(value) => Json::Number(value),
        RuleValue::Range(low, high) => Json::List(vec![Json::Number(low), Json::Number(high)]),
        RuleValue::Token(token) => Json::text(token),
        RuleValue::Set(tokens) => {
            Json::List(tokens.iter().map(|token| Json::text(token)).collect())
        }
        RuleValue::Cases(cases) => Json::List(
            cases
                .iter()
                .map(|case| {
                    Json::Object(vec![
                        ("when", condition_json(case.when)),
                        ("value", Json::Number(case.value)),
                    ])
                })
                .collect(),
        ),
    };
    [
        ("operator", Json::text(limit.operator.as_str())),
        ("unit", Json::text(limit.unit.as_str())),
        ("value", value),
    ]
}

fn condition_json(condition: Condition<'_>) -> Json {
    match condition {
        Condition::NotType(name) => Json::Object(vec![("not_document_subclass", Json::text(name))]),
        Condition::Measured(key, limit) => {
            let mut fields = vec![
                ("check_type", Json::text(key.check.as_str())),
                ("element", Json::text(key.element.as_str())),
                ("file_kind", Json::text(key.file_kind.as_str())),
            ];
            fields.extend(limit_fields(limit));
            Json::Object(fields)
        }
    }
}

fn observation_json(found: &Observation) -> Json {
    let mut fields = match &found.value {
        FactValue::Measure(quantity) => vec![
            ("value", Json::Number(quantity.value())),
            ("unit", Json::text(quantity.unit().as_str())),
        ],
        FactValue::Token(token) => vec![("value", Json::text(token))],
        FactValue::Flag(present) => vec![("value", Json::Bool(*present))],
    };
    push_text(&mut fields, "loc", found.loc.as_deref());
    Json::Object(fields)
}

fn diagnostic_json(diagnostic: &Diagnostic) -> Json {
    let mut fields = vec![
        ("code", Json::text(&diagnostic.code)),
        ("severity", Json::text(diagnostic.severity.as_str())),
        ("message", Json::text(&diagnostic.message)),
    ];
    push_text(&mut fields, "rule_id", diagnostic.rule_id.as_deref());
    push_text(&mut fields, "loc", diagnostic.loc.as_deref());
    if let Some(fix) = &diagnostic.fix {
        fields.push(("fix", Json::Object(vec![("text", Json::text(fix))])));
    }
    let secondary = diagnostic.secondary.iter().map(|(label, loc)| {
        let mut related = vec![("location", Json::Null), ("label", Json::text(label))];
        push_text(&mut related, "loc", loc.as_deref());
        Json::Object(related)
    });
    fields.extend([
        ("location", Json::Null),
        ("secondary", Json::List(secondary.collect())),
        (
            "help",
            diagnostic.fix.as_deref().map_or(Json::Null, Json::text),
        ),
        ("suggestion", Json::Null),
    ]);
    Json::Object(fields)
}

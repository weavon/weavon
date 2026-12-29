//! Results of validators that the publisher of a format supplies.

use crate::rule::Severity;

/// The decision of an upstream validator.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UpstreamVerdict {
    /// The validator accepted the file.
    Accepted,
    /// The validator rejected the file.
    Rejected,
}

/// One message of an upstream validator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpstreamFinding {
    /// The rule name of the validator, for example `BR-DE-15`.
    pub rule_id: String,
    /// How the validator classed the message.
    pub severity: Severity,
    /// The text of the validator.
    pub message: String,
    /// A locator in the input, when the validator gives a place.
    pub loc: Option<String>,
}

/// The output of an upstream validator for one file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpstreamReport {
    /// The validator that ran. It must equal `upstream_tool` of the pack.
    pub tool: String,
    /// The edition of the rules that the validator used.
    pub edition: String,
    /// Identity returned by an invoice validator.
    pub binding: Option<crate::invoice::InvoiceBinding>,
    /// The decision.
    pub verdict: UpstreamVerdict,
    /// The messages.
    pub findings: Vec<UpstreamFinding>,
}

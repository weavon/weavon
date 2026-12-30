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

/// One ordered validation stage executed by an upstream validator.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValidationStage {
    /// XML Schema stage against a manifest member.
    Xsd {
        /// Member path inside the authenticated schema closure.
        member: String,
    },
    /// Schematron rule phase against a manifest member.
    Schematron {
        /// Member path inside the authenticated schema closure.
        member: String,
        /// Schematron phase identifier.
        phase: String,
    },
}

/// Cryptographic and policy binding of an upstream validation result.
///
/// The host computes the expected binding independently from the input bytes
/// and policy date, and attaches it alongside the validator's report. Any
/// disagreement yields `E_FOR_UPSTREAM_MISMATCH` and `Status::Incomplete`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpstreamBinding {
    /// Digest of the outer container file (or the XML itself when standalone).
    pub outer_file: String,
    /// Digest of the validated XML document.
    pub xml: String,
    /// Declared or XMP conformance profile, when profile-bound.
    pub xmp_profile: Option<String>,
    /// Policy evaluation date in `YYYY-MM-DD` form.
    pub policy_date: String,
    /// Edition identifier evaluated by the upstream engine.
    pub edition: String,
    /// Digest of the authenticated schema and rule closure.
    pub closure_digest: String,
    /// Build identifier or digest of the validator engine.
    pub engine_build: String,
    /// Ordered stages run by the validator.
    pub ordered_stages: Vec<ValidationStage>,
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
    /// The decision.
    pub verdict: UpstreamVerdict,
    /// The messages.
    pub findings: Vec<UpstreamFinding>,
    /// Optional cryptographic and policy binding for authenticated replay.
    pub binding: Option<UpstreamBinding>,
}

//! The host and the invoice validator exchange this record with each verdict.

use weavon_base::hash::Digest32;

/// Date the publisher released Factur-X 1.10 and ZUGFeRD 2.6.
pub const PUBLICATION: &str = "2026-12-08";
/// First policy date for Factur-X 1.10 and ZUGFeRD 2.6.
pub const APPLICABILITY: &str = "2027-01-04";

/// One step in the ordered validation scenario.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stage {
    /// The schema entry point.
    Xsd(String),
    /// A rules file and its active phase.
    Schematron {
        /// File name in the verified bundle.
        member: String,
        /// Name of the phase.
        phase: String,
    },
}

/// Identity of the input and the rules that produced a verdict.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvoiceBinding {
    /// Digest of the submitted file.
    pub outer_sha256: Digest32,
    /// Digest of the invoice XML.
    pub xml_sha256: Digest32,
    /// Digest of the XMP packet in a hybrid invoice.
    pub xmp_sha256: Option<Digest32>,
    /// The declared invoice profile.
    pub declared_profile: String,
    /// Host policy date in YYYY-MM-DD form.
    pub policy_date: String,
    /// Identifier of the publisher's edition.
    pub edition_id: String,
    /// Digest of the full rule closure.
    pub closure_sha256: Digest32,
    /// Digest of the validator build.
    pub engine_build: Digest32,
    /// The scenario chosen for the declared syntax.
    pub scenario: String,
    /// The XML syntax.
    pub syntax: String,
    /// Steps in execution order.
    pub stages: Vec<Stage>,
}

impl InvoiceBinding {
    pub(crate) fn applies(&self, destination: &str) -> bool {
        let date = self.policy_date.as_str();
        let [Stage::Xsd(schema), rules @ ..] = self.stages.as_slice() else {
            return false;
        };
        if schema.is_empty() || rules.is_empty() || !rules.iter().all(|stage| matches!(stage, Stage::Schematron{member,phase} if !member.is_empty() && !phase.is_empty()))
            || self.scenario.is_empty() || self.syntax.is_empty() || self.edition_id.is_empty() || !valid_date(date) {
            return false;
        }
        match destination {
            "factur-x" => {
                matches!(self.edition_id.as_str(), "Factur-X-1.10" | "ZUGFeRD-2.6")
                    && !self.declared_profile.is_empty()
                    && date >= APPLICABILITY
            }
            "xrechnung" => {
                self.edition_id == "XRechnung-3.0.2/KoSIT-2026-08-31" && date >= "2026-08-31"
            }
            "peppol-bis3" => self.edition_id == "3.1.0" && date >= "2026-12-02",
            _ => true,
        }
    }
}

fn valid_date(date: &str) -> bool {
    if date.len() != 10
        || !date.is_ascii()
        || date.as_bytes()[4] != b'-'
        || date.as_bytes()[7] != b'-'
    {
        return false;
    }
    let (Ok(year), Ok(month), Ok(day)) = (
        date[..4].parse::<u16>(),
        date[5..7].parse::<u8>(),
        date[8..].parse::<u8>(),
    ) else {
        return false;
    };
    let days = match month {
        2 if year.is_multiple_of(4) && (!year.is_multiple_of(100) || year.is_multiple_of(400)) => {
            29
        }
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        1..=12 => 31,
        _ => return false,
    };
    (1..=days).contains(&day) && !date.contains('+')
}

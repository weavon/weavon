mod claims;
mod color;
mod content;
mod document;
mod facturx;
mod font;
mod intent;
mod page;
mod report;
mod rules;
mod sweep;
mod xml;
mod xmp;

use std::fmt;

use weavon_core::byte_source::ByteSource;

use crate::doc::CosDoc;
use crate::error::{CosError, CosResult, Result, skip_damage};
use crate::limits::CosLimits;
use crate::object::{Dict, Indirect, ObjRef, Object};

pub(crate) use claims::shared_packet;
pub use claims::{PdfAClaim, StandardClaims, remove_claims, unshared_claims};
pub use facturx::{FacturXFinding, FacturXReport, FacturXRuleId, check_facturx};
pub(crate) use intent::{IccHeader, Process};
pub use report::{CheckFinding, CheckSeverity};
pub use rules::PdfXRuleId;
pub use xmp::Xmp;
pub(crate) use xmp::{Property, replaced};

use report::{Findings, Place};

/// A conformance level of ISO 15930.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum PdfXProfile {
    /// PDF/X-1a:2001 (ISO 15930-1), based on PDF 1.3.
    X1a2001,
    /// PDF/X-1a:2003 (ISO 15930-4), based on PDF 1.4.
    X1a2003,
    /// PDF/X-3:2002 (ISO 15930-3), based on PDF 1.3.
    X32002,
    /// PDF/X-3:2003 (ISO 15930-6), based on PDF 1.4.
    X32003,
    /// PDF/X-4 (ISO 15930-7), based on PDF 1.6.
    X4,
    /// PDF/X-6 (ISO 15930-9), based on PDF 2.0.
    X6,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Generation {
    Opaque,
    Live,
    Interactive,
}

impl PdfXProfile {
    /// Each profile that [`check_pdfx`] knows.
    pub const ALL: [PdfXProfile; 6] = [
        PdfXProfile::X1a2001,
        PdfXProfile::X1a2003,
        PdfXProfile::X32002,
        PdfXProfile::X32003,
        PdfXProfile::X4,
        PdfXProfile::X6,
    ];

    /// Returns the name of the profile, for example `PDF/X-1a:2001`.
    pub fn name(self) -> &'static str {
        match self {
            PdfXProfile::X1a2001 => "PDF/X-1a:2001",
            PdfXProfile::X1a2003 => "PDF/X-1a:2003",
            PdfXProfile::X32002 => "PDF/X-3:2002",
            PdfXProfile::X32003 => "PDF/X-3:2003",
            PdfXProfile::X4 => "PDF/X-4",
            PdfXProfile::X6 => "PDF/X-6",
        }
    }

    fn version_key(self) -> &'static str {
        match self {
            PdfXProfile::X1a2001 => "PDF/X-1:2001",
            other => other.name(),
        }
    }

    fn generation(self) -> Generation {
        match self {
            PdfXProfile::X1a2001
            | PdfXProfile::X1a2003
            | PdfXProfile::X32002
            | PdfXProfile::X32003 => Generation::Opaque,
            PdfXProfile::X4 => Generation::Live,
            PdfXProfile::X6 => Generation::Interactive,
        }
    }

    fn is_opaque(self) -> bool {
        self.generation() == Generation::Opaque
    }

    fn is_unmanaged(self) -> bool {
        matches!(self, PdfXProfile::X1a2001 | PdfXProfile::X1a2003)
    }
}

impl fmt::Display for PdfXProfile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// One broken rule of a [`PdfXReport`].
pub type PdfXFinding = CheckFinding<PdfXRuleId>;

/// The result of [`check_pdfx`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub struct PdfXReport {
    /// The profile of the check.
    pub profile: PdfXProfile,
    /// The broken rules. A form, a pattern or a glyph that several pages share
    /// can have a finding for its first page only.
    pub findings: Vec<PdfXFinding>,
}

impl PdfXReport {
    /// Returns `true` when no finding is an error.
    pub fn is_conforming(&self) -> bool {
        report::is_conforming(&self.findings)
    }
}

/// Checks `doc` against the rules of `profile`.
///
/// The rules come from public descriptions of ISO 15930 and from ISO 32000.
/// The check does not read embedded font programs, the colorants of a JPEG 2000 or a
/// JPEG image, the ICC characterization registry, or the tables of an ICC
/// profile after its header.
///
/// # Errors
///
/// [`CosError::Malformed`] when the document has no readable catalog or page
/// tree, [`CosError::Limit`] when the document passes a limit, and the errors
/// of the source. Other damage is a finding, for example of
/// [`PdfXRuleId::Unreadable`].
pub fn check_pdfx(doc: &CosDoc<'_>, profile: PdfXProfile) -> CosResult<PdfXReport> {
    let mut check = Check {
        doc,
        profile,
        findings: Findings::default(),
    };
    let catalog = doc.catalog()?;
    document::check(&mut check, &catalog)?;
    sweep::check(&mut check)?;
    page::check(&mut check, &catalog)?;
    Ok(PdfXReport {
        profile,
        findings: check.findings.into_vec(),
    })
}

/// Opens the PDF file in `source` and checks it as [`check_pdfx`] does. An
/// encrypted file gives a report with one [`PdfXRuleId::Encryption`] finding.
///
/// # Errors
///
/// The errors of [`CosDoc::open`] other than [`CosError::Encrypted`], and the
/// errors of [`check_pdfx`].
pub fn check_pdfx_source(
    source: &dyn ByteSource,
    limits: CosLimits,
    profile: PdfXProfile,
) -> CosResult<PdfXReport> {
    match CosDoc::open(source, limits) {
        Ok(doc) => check_pdfx(&doc, profile),
        Err(CosError::Encrypted) => {
            let mut findings = Findings::default();
            let rule = PdfXRuleId::Encryption;
            findings.add(
                rule,
                CheckSeverity::Error,
                Place::DOCUMENT,
                "the file is encrypted",
            );
            Ok(PdfXReport {
                profile,
                findings: findings.into_vec(),
            })
        }
        Err(error) => Err(error),
    }
}

struct Check<'a, 's> {
    doc: &'a CosDoc<'s>,
    profile: PdfXProfile,
    findings: Findings<PdfXRuleId>,
}

impl Check<'_, '_> {
    #[inline(never)]
    fn report(&mut self, rule: PdfXRuleId, place: Place, message: impl Into<String>) {
        self.report_inner(rule, place, message.into());
    }

    #[inline(never)]
    fn report_inner(&mut self, rule: PdfXRuleId, place: Place, message: String) {
        self.findings
            .add(rule, rule.severity(self.profile), place, message);
    }
}

#[inline(never)]
fn follow(doc: &CosDoc<'_>, value: Option<&Object>) -> Result<Option<(Option<ObjRef>, Indirect)>> {
    let Some(value) = value else {
        return Ok(None);
    };
    Ok(skip_damage(doc.resolve_with_holder(value))?
        .filter(|(_, found)| *found != Indirect::Object(Object::Null)))
}

#[inline(never)]
fn value_of(doc: &CosDoc<'_>, dict: &Dict, key: &[u8]) -> Result<Option<Object>> {
    Ok(match follow(doc, dict.get(key))? {
        Some((_, Indirect::Object(object))) => Some(object),
        _ => None,
    })
}

#[inline(never)]
fn dict_of(doc: &CosDoc<'_>, dict: &Dict, key: &[u8]) -> Result<Option<Dict>> {
    Ok(match value_of(doc, dict, key)? {
        Some(Object::Dict(found)) => Some(found),
        _ => None,
    })
}

#[inline(never)]
fn text_of(doc: &CosDoc<'_>, dict: &Dict, key: &[u8]) -> Result<Option<String>> {
    Ok(match value_of(doc, dict, key)? {
        Some(Object::String(text)) => Some(text.to_text()),
        _ => None,
    })
}

#[inline(never)]
fn list_of(doc: &CosDoc<'_>, dict: &Dict, key: &[u8]) -> Result<Vec<Object>> {
    Ok(match value_of(doc, dict, key)? {
        Some(Object::Array(items)) => items,
        _ => Vec::new(),
    })
}

#[inline(never)]
fn show(name: &[u8]) -> String {
    let mut out = String::with_capacity(name.len() + 1);
    out.push('/');
    out.push_str(&String::from_utf8_lossy(name));
    out
}

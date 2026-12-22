use weavon::Result;
use weavon::byte_source::SliceSource;
use weavon_cos::{CosDoc, claims_pdfua1, remove_pdfua_claim};
use weavon_pdf::{ComplianceStandard, check_pdf_compliance};

use super::edit::{Edit, failed, limits};

/// Removes the PDF/UA-1 claim from `bytes`, the output of `op`, when the
/// sources pass the PDF/UA-1 check and the output does not. A page selection
/// or a new page order can start with a heading below level 1 or cut a table.
/// Returns the failed checks as text, or `None` when the output stays.
pub(super) fn settle(
    op: &Edit<'_>,
    sources: &[SliceSource<Vec<u8>>],
    bytes: &mut Vec<u8>,
) -> Result<Option<String>> {
    if !matches!(op, Edit::Extract(_) | Edit::Reorder(_) | Edit::Merge) {
        return Ok(None);
    }
    let source = SliceSource(&bytes[..]);
    let output = CosDoc::open(&source, limits(false)).map_err(failed)?;
    if !claims_pdfua1(&output).map_err(failed)? {
        return Ok(None);
    }
    let check = |pdf: &[u8]| check_pdf_compliance(pdf, ComplianceStandard::PdfUa1);
    let report = check(bytes);
    if report.passed || !sources.iter().all(|source| check(&source.0).passed) {
        return Ok(None);
    }
    let mut settled = Vec::with_capacity(bytes.len());
    remove_pdfua_claim(&output, &mut settled).map_err(failed)?;
    *bytes = settled;
    let failed_checks = report.checks.iter().filter(|check| !check.passed);
    let messages: Vec<&str> = failed_checks.map(|check| check.message.as_str()).collect();
    Ok(Some(messages.join(" ")))
}

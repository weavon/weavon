use weavon::Result;
use weavon::byte_source::SliceSource;
use weavon_cos::{CosDoc, StandardClaims, remove_claims};
use weavon_pdf::{ComplianceStandard, check_pdf_compliance};

use super::edit::{failed, limits};

/// Removes a PDF/A-2 or PDF/UA-1 claim from `bytes` when each source passes
/// the check of the standard and `bytes` does not. An edit can break a
/// claim. For example, a selection of pages can start with a heading below
/// level 1. Returns a message with the failed checks, or `None` when the
/// claims stay.
pub(super) fn settle(
    sources: &[SliceSource<Vec<u8>>],
    bytes: &mut Vec<u8>,
) -> Result<Option<String>> {
    let source = SliceSource(&bytes[..]);
    let output = CosDoc::open(&source, limits(false)).map_err(failed)?;
    let mut claims = StandardClaims::of(&output).map_err(failed)?;
    let mut messages = String::new();
    let mut breaks = |standard, name| {
        let check = |pdf: &[u8]| check_pdf_compliance(pdf, standard);
        let report = check(bytes);
        if report.passed || !sources.iter().all(|source| check(&source.0).passed) {
            return false;
        }
        if !messages.is_empty() {
            messages.push('\n');
        }
        messages.push_str("The new PDF does not claim ");
        messages.push_str(name);
        messages.push('.');
        for check in report.checks.iter().filter(|check| !check.passed) {
            messages.push(' ');
            messages.push_str(&check.message);
        }
        true
    };
    claims.pdfa = claims.pdfa.filter(|claim| {
        let standard = match &*claim.conformance {
            "B" => ComplianceStandard::PdfA2b,
            _ => ComplianceStandard::PdfA2u,
        };
        claim.part == "2" && breaks(standard, "PDF/A-2")
    });
    let is_pdfua1 = claims.is_pdfua1();
    claims.pdfua = claims
        .pdfua
        .filter(|_| is_pdfua1 && breaks(ComplianceStandard::PdfUa1, "PDF/UA-1"));
    if messages.is_empty() {
        return Ok(None);
    }
    let mut settled = Vec::with_capacity(bytes.len());
    remove_claims(&output, &claims, &mut settled).map_err(failed)?;
    *bytes = settled;
    Ok(Some(messages))
}

#[cfg(test)]
mod tests {
    use weavon::Context;
    use weavon::ast::{Block, Inline, Pandoc};
    use weavon_cos::{IncrementalWriter, Object};
    use weavon_pdf::{EmbeddedPdfOptions, write_embedded_pdf};

    use super::*;

    #[test]
    fn an_edit_that_breaks_a_rule_of_pdfa2_removes_only_that_claim() {
        let doc = Pandoc {
            meta: Default::default(),
            blocks: vec![Block::Para(vec![Inline::Str("Text".into())])],
        };
        let options = EmbeddedPdfOptions::default();
        let pdf = write_embedded_pdf(&doc, &options, &mut Context::pure()).unwrap();
        let sources = [SliceSource(pdf)];
        let source = CosDoc::open(&sources[0], limits(false)).unwrap();
        let root = source.root().unwrap();
        let mut catalog = source
            .resolve(&Object::Ref(root))
            .unwrap()
            .dict()
            .unwrap()
            .clone();
        catalog.remove(b"OutputIntents");
        let mut edit = IncrementalWriter::new(&source).unwrap();
        edit.set_object(root, Object::Dict(catalog));
        let mut bytes = Vec::new();
        edit.write_to(&mut bytes).unwrap();

        let message = settle(&sources, &mut bytes).unwrap().unwrap();

        assert!(message.contains("does not claim PDF/A-2."), "{message}");
        let output = SliceSource(bytes);
        let output = CosDoc::open(&output, limits(false)).unwrap();
        let claims = StandardClaims::of(&output).unwrap();
        assert_eq!(claims.pdfa, None);
        assert!(claims.is_pdfua1());
    }
}

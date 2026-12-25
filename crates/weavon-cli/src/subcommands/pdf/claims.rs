use crate::Result;
use weavon::byte_source::SliceSource;
use weavon_cos::{CosDoc, StandardClaims, remove_claims};
use weavon_pdf::{ComplianceStandard, check_pdf_compliance};

use super::edit::{failed, limits};

/// The PDF/UA-1 checks that a claim of PDF/A-2 level A must also pass (ISO 19005-2, 6.7).
const LEVEL_A: [&str; 5] = [
    "pdfua.stopped",
    "pdfua.mark_info",
    "pdfua.lang",
    "pdfua.struct_tree_root",
    "pdfua.balanced_marked_content",
];

pub(super) fn settle(bytes: &mut Vec<u8>) -> Result<Option<String>> {
    let source = SliceSource(&bytes[..]);
    let output = CosDoc::open(&source, limits(false)).map_err(failed)?;
    let claims = StandardClaims::of(&output).map_err(failed)?;
    let ua = claims.is_pdfua1().then_some(ComplianceStandard::PdfUa1);
    let pdfa = claims.pdfa.as_ref().filter(|claim| claim.part == "2");
    let archive = pdfa.map(|claim| match &*claim.conformance {
        "A" => ComplianceStandard::All,
        "B" => ComplianceStandard::PdfA2b,
        _ => ComplianceStandard::PdfA2u,
    });
    let mut broken = claims.invalid();
    let mut messages = Vec::new();
    let mut settled = None;
    if broken != StandardClaims::default() {
        settled = Some(without(&output, &broken)?);
        let message = cold!(
            "The metadata of the PDF names a standard but has no valid claim. The new PDF does not name that standard."
        );
        messages.push(message.to_owned());
    }
    // A PDF/UA-1 claim can break PDF/A, so its check comes first.
    for (standard, name) in [(ua, "PDF/UA-1"), (archive, "PDF/A-2")] {
        let Some(standard) = standard else {
            continue;
        };
        let mut report = check_pdf_compliance(settled.as_deref().unwrap_or(bytes), standard);
        report.checks.retain(|check| {
            let is_rule = standard != ComplianceStandard::All
                || !check.id.starts_with("pdfua.")
                || LEVEL_A.contains(&&*check.id);
            is_rule && !check.passed
        });
        if report.checks.is_empty() {
            continue;
        }
        match standard {
            ComplianceStandard::PdfUa1 => broken.pdfua.clone_from(&claims.pdfua),
            _ => broken.pdfa.clone_from(&claims.pdfa),
        }
        let mut message = say!("The new PDF does not claim {}.", name);
        for check in &report.checks {
            message.push(' ');
            message.push_str(&check.message);
        }
        messages.push(message);
        settled = Some(without(&output, &broken)?);
    }
    let Some(settled) = settled else {
        return Ok(None);
    };
    *bytes = settled;
    Ok(Some(messages.join("\n")))
}

fn without(doc: &CosDoc<'_>, broken: &StandardClaims) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    remove_claims(doc, broken, &mut out).map_err(failed)?;
    Ok(out)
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

        let message = settle(&mut bytes).unwrap().unwrap();

        assert!(message.contains("does not claim PDF/A-2."), "{message}");
        let output = SliceSource(bytes);
        let output = CosDoc::open(&output, limits(false)).unwrap();
        let claims = StandardClaims::of(&output).unwrap();
        assert_eq!(claims.pdfa, None);
        assert!(claims.is_pdfua1());
    }
}

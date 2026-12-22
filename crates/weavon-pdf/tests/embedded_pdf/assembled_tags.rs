use super::*;
use weavon_core::byte_source::SliceSource;
use weavon_cos::{
    CosDoc, CosLimits, Dict, IncrementalWriter, Object, StandardClaims, parse_object,
};
use weavon_pdf::{
    ComplianceStandard, check_pdf_compliance, write_embedded_pdf_from_writer_options_with_assembly,
};

const UNTAGGED: &str = "W_PDF_ASSEMBLY_UNTAGGED";

/// A file with a heading, a list and a link, so it has page content and an
/// annotation in its structure tree.
fn part(name: &str) -> Pandoc {
    doc(
        &[("title", meta_text(&format!("{name} title")))],
        vec![
            header(1, "start", &format!("{name} heading")),
            Block::BulletList(vec![vec![para(&format!("{name} item"))]]),
            Block::Para(vec![link("https://example.org/", &format!("{name} link"))]),
        ],
    )
}

fn untagged_pdf() -> Vec<u8> {
    let mut pdf = b"%PDF-1.7\n".to_vec();
    let objects = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] /Contents 4 0 R >>",
        "<< /Length 21 >>\nstream\n0 g 10 10 50 50 re f \nendstream",
    ];
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend_from_slice(format!("{} 0 obj\n{object}\nendobj\n", index + 1).as_bytes());
    }
    let xref = pdf.len();
    pdf.extend_from_slice(b"xref\n0 5\n0000000000 65535 f \n");
    for offset in offsets {
        pdf.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
    }
    pdf.extend_from_slice(
        format!("trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").as_bytes(),
    );
    pdf
}

fn assembled(
    variables: &[(&str, &str)],
    prepend: Vec<Vec<u8>>,
    append: Vec<Vec<u8>>,
    context: &mut Context,
) -> weavon_core::Result<Vec<u8>> {
    let mut options = WriterOptions::default();
    for (name, value) in variables {
        options.variables.insert(*name, *value);
    }
    write_embedded_pdf_from_writer_options_with_assembly(
        &part("Body"),
        &options,
        prepend,
        append,
        context,
    )
}

/// Changes the dictionary of the first page of `pdf`.
fn with_page(
    pdf: Vec<u8>,
    change: impl FnOnce(&mut IncrementalWriter<'_, '_>, &mut Dict),
) -> Vec<u8> {
    let source = SliceSource(pdf);
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    let page = doc.pages().unwrap().remove(0);
    let mut writer = IncrementalWriter::new(&doc).unwrap();
    let mut dict = page.materialized();
    change(&mut writer, &mut dict);
    writer.set_object(page.r, Object::Dict(dict));
    let mut out = Vec::new();
    writer.write_to(&mut out).unwrap();
    out
}

fn assert_passes(pdf: &[u8], standard: ComplianceStandard) {
    let report = check_pdf_compliance(pdf, standard);
    assert!(report.passed, "{}", report.format_human());
}

/// The text of each block in the order of the structure tree.
fn reading_order(pdf: &[u8]) -> Vec<String> {
    fn blocks(list: &[Block], out: &mut Vec<String>) {
        for block in list {
            match block {
                Block::Header(header) => out.push(format!("H{} {}", header.0, text_of(&header.2))),
                Block::Para(inlines) | Block::Plain(inlines) => out.push(text_of(inlines)),
                Block::BulletList(items) => items.iter().for_each(|item| blocks(item, out)),
                Block::Div(div) => blocks(&div.1, out),
                other => panic!("unexpected block {other:?}"),
            }
        }
    }
    fn text_of(inlines: &[Inline]) -> String {
        weavon_core::shared::stringify(inlines).to_string()
    }
    let read = weavon_pdf::read_pdf(
        pdf,
        &weavon_core::ReaderOptions::default(),
        &mut Context::pure(),
    )
    .unwrap();
    let mut out = Vec::new();
    blocks(&read.blocks, &mut out);
    out
}

fn order_of(names: &[&str]) -> Vec<String> {
    names
        .iter()
        .flat_map(|name| {
            [
                format!("{name} title"),
                format!("H1 {name} heading"),
                format!("{name} item"),
                format!("{name} link"),
            ]
        })
        .collect()
}

#[test]
fn assembly_tagged_files_keep_pdfua1_and_the_reading_order() {
    let mut context = Context::pure();
    let pdf = assembled(
        &[("pdf-standard", "pdfa-2u,pdfua-1")],
        vec![render(&part("Cover")), render(&part("Preface"))],
        vec![render(&part("Annex")), render(&part("Index"))],
        &mut context,
    )
    .unwrap();

    assert_passes(&pdf, ComplianceStandard::All);
    assert!(!codes(&context).iter().any(|code| code == UNTAGGED));
    assert_eq!(
        reading_order(&pdf),
        order_of(&["Cover", "Preface", "Body", "Annex", "Index"])
    );
}

#[test]
fn assembly_tagged_files_keep_both_default_claims_below_a_stamp() {
    let mut context = Context::pure();
    let pdf = assembled(
        &[("pdf-watermark", "DRAFT"), ("pdf-bates", "CASE-0001")],
        vec![render(&part("Cover"))],
        vec![render(&part("Annex"))],
        &mut context,
    )
    .unwrap();

    assert_passes(&pdf, ComplianceStandard::All);
    assert!(!codes(&context).iter().any(|code| code == UNTAGGED));
    let pages = weavon_pdf::extract_pdf_audit_surface(&pdf)
        .unwrap()
        .page_texts;
    for (page, name) in ["Cover", "Body", "Annex"].into_iter().enumerate() {
        let text = &pages[page].1;
        assert!(text.contains(&format!("{name} item")), "{text}");
        assert!(text.contains(&format!("CASE-000{}", page + 1)), "{text}");
    }
}

#[test]
fn assembly_tagged_output_can_be_part_of_another_assembly() {
    let stamped = assembled(
        &[("pdf-watermark", "DRAFT")],
        vec![render(&part("Cover"))],
        Vec::new(),
        &mut Context::pure(),
    )
    .unwrap();

    for variables in [&[][..], &[("pdf-bates", "CASE-0001")]] {
        let pdf = assembled(
            variables,
            vec![stamped.clone()],
            Vec::new(),
            &mut Context::pure(),
        )
        .unwrap();
        assert_passes(&pdf, ComplianceStandard::All);
        let order = reading_order(&pdf);
        let covers = order.iter().filter(|text| *text == "Cover item").count();
        let bodies = order.iter().filter(|text| *text == "Body item").count();
        assert_eq!((covers, bodies), (1, 2), "{order:?}");
    }
}

#[test]
fn assembly_tagged_files_can_have_indirect_annotations_and_resources() {
    let cover = with_page(render(&part("Cover")), |writer, page| {
        let annotations = page.get(b"Annots").unwrap().clone();
        assert!(matches!(annotations, Object::Array(_)));
        page.insert("Annots", Object::Ref(writer.add_object(annotations)));
        assert!(matches!(page.get(b"Resources"), Some(Object::Ref(_))));
    });
    let mut context = Context::pure();
    let pdf = assembled(
        &[("pdf-standard", "pdfa-2u,pdfua-1")],
        vec![cover],
        Vec::new(),
        &mut context,
    )
    .unwrap();

    assert_eq!(codes(&context), Vec::<String>::new());
    assert_passes(&pdf, ComplianceStandard::All);
    assert_eq!(reading_order(&pdf), order_of(&["Cover", "Body"]));
}

#[test]
fn assembly_tagged_claims_need_a_claim_of_each_file() {
    let files = || vec![render(&part("Cover")), untagged_pdf()];
    let mut context = Context::pure();
    let pdf = assembled(
        &[("pdf-standard", "none")],
        files(),
        Vec::new(),
        &mut context,
    )
    .unwrap();
    assert!(!check_pdf_compliance(&pdf, ComplianceStandard::PdfUa1).passed);

    let mut context = Context::pure();
    let pdf = assembled(&[], files(), Vec::new(), &mut context).unwrap();
    assert!(!check_pdf_compliance(&pdf, ComplianceStandard::PdfUa1).passed);
    let warnings: Vec<&str> = context
        .diagnostics()
        .iter()
        .filter(|diagnostic| diagnostic.code == UNTAGGED)
        .map(|diagnostic| diagnostic.message.as_str())
        .collect();
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(warnings[0].contains("prepended PDF #2"), "{warnings:?}");

    let error = assembled(
        &[("pdf-standard", "pdfua-1")],
        files(),
        Vec::new(),
        &mut Context::pure(),
    )
    .unwrap_err()
    .to_string();
    assert!(error.contains("PDF/UA-1"), "{error}");
    assert!(error.contains("prepended PDF #2"), "{error}");
}

fn claims(pdf: &[u8]) -> StandardClaims {
    let source = SliceSource(pdf);
    StandardClaims::of(&CosDoc::open(&source, CosLimits::default()).unwrap()).unwrap()
}

/// Asserts that an assembly with `file` makes no PDF/A claim, and that it
/// stops when the caller names PDF/A.
fn assert_no_archive_claim(file: &[u8], reason: &str) {
    for is_prepended in [true, false] {
        let files = |variables: &[(&str, &str)], context: &mut Context| {
            let (this, other) = (vec![file.to_vec()], vec![render(&part("Annex"))]);
            let (before, after) = if is_prepended {
                (this, other)
            } else {
                (other, this)
            };
            assembled(variables, before, after, context)
        };
        let mut context = Context::pure();
        let pdf = files(&[], &mut context).unwrap();
        assert_eq!(claims(&pdf).pdfa, None);
        let warning = context
            .diagnostics()
            .iter()
            .find(|diagnostic| diagnostic.code == "W_PDF_ASSEMBLY_NON_PDFA")
            .unwrap();
        assert!(warning.message.contains(reason), "{}", warning.message);

        for name in ["pdfa-2b", "pdfa-2u", "pdfa-2u,pdfua-1"] {
            let error = files(&[("pdf-standard", name)], &mut Context::pure()).unwrap_err();
            assert!(error.to_string().contains(reason), "{name} {error}");
        }
    }
}

#[test]
fn an_assembly_claims_pdfa_only_when_each_file_claims_it() {
    let mut options = WriterOptions::default();
    options.variables.insert("pdf-standard", "pdfua-1");
    let file =
        write_embedded_pdf_from_writer_options(&part("Cover"), &options, &mut Context::pure())
            .unwrap();
    assert_no_archive_claim(&file, "PDF #1 does not claim");
    let mut context = Context::pure();
    let pdf = assembled(&[], vec![file], Vec::new(), &mut context).unwrap();
    assert!(claims(&pdf).is_pdfua1());
    assert_passes(&pdf, ComplianceStandard::PdfUa1);

    options.variables.insert("pdf-standard", "pdfa-2b");
    let file =
        write_embedded_pdf_from_writer_options(&part("Cover"), &options, &mut Context::pure())
            .unwrap();
    let mut assemble = |name| {
        assembled(
            &[("pdf-standard", name)],
            vec![file.clone()],
            Vec::new(),
            &mut context,
        )
    };
    assert_passes(&assemble("pdfa-2b").unwrap(), ComplianceStandard::PdfA2b);
    assert!(assemble("pdfa-2u").is_err());
}

fn with_annotation(entries: &str) -> Vec<u8> {
    with_page(render(&part("Cover")), |writer, page| {
        let annotation = format!("<</Type /Annot /Rect [10 10 50 50] /Contents (x) {entries}>>");
        let annotation = parse_object(annotation.as_bytes(), &CosLimits::default()).unwrap();
        let mut all = page.get(b"Annots").unwrap().as_array().unwrap().to_vec();
        all.push(Object::Ref(writer.add_object(annotation)));
        page.insert("Annots", Object::Array(all));
    })
}

#[test]
fn an_annotation_without_a_structure_tag_removes_the_pdfua1_claim() {
    for (entries, is_claimed) in [
        ("/Subtype /Square /F 4", false),
        ("/Subtype /Widget /F 4", false),
        ("/Subtype /Link /F 4", false),
        ("/Subtype /Square /F 2", true),
        ("/Subtype /PrinterMark /F 4", true),
    ] {
        let file = with_annotation(entries);
        let pdf = assembled(&[], vec![file], Vec::new(), &mut Context::pure()).unwrap();
        assert_eq!(claims(&pdf).is_pdfua1(), is_claimed, "{entries}");
    }
}

#[test]
fn an_annotation_that_pdfa_does_not_permit_removes_the_claim() {
    for entries in [
        "/Subtype /Square /F 4",
        "/Subtype /Square /F 0 /AP <</N 1 0 R>>",
        "/Subtype /Link",
        "/Subtype /Link /F 6",
    ] {
        let file = with_annotation(entries);
        let report = check_pdf_compliance(&file, ComplianceStandard::PdfA2u);
        let failed = report.checks.iter().filter(|check| !check.passed);
        let failed: Vec<&str> = failed.map(|check| &*check.id).collect();
        assert_eq!(failed, ["pdfa.annotations"], "{entries}");
        assert_no_archive_claim(&file, "pdfa.annotations");
    }
}

#[test]
fn an_archive_standard_keeps_the_pdfua1_claim_of_a_document_that_passes() {
    for (name, archive) in [
        ("pdfa-2b", ComplianceStandard::PdfA2b),
        ("pdfa-2u", ComplianceStandard::PdfA2u),
    ] {
        let mut options = WriterOptions::default();
        options.variables.insert("pdf-standard", name);
        let write = |document: &Pandoc, context: &mut Context| {
            write_embedded_pdf_from_writer_options(document, &options, context).unwrap()
        };

        let pdf = write(&part("Body"), &mut Context::pure());
        assert_passes(&pdf, archive);
        assert_passes(&pdf, ComplianceStandard::PdfUa1);

        let skips = doc(&[], vec![header(1, "a", "One"), header(3, "b", "Three")]);
        let mut context = Context::pure();
        let pdf = write(&skips, &mut context);
        assert_passes(&pdf, archive);
        assert!(!check_pdf_compliance(&pdf, ComplianceStandard::PdfUa1).passed);
        assert_eq!(codes(&context), Vec::<String>::new());
    }
}

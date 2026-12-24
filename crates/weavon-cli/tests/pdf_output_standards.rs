//! Tests that each command that writes a PDF keeps PDF/A-2u and PDF/UA-1.
//! `tools/verapdf/each_command.py` does the same check with veraPDF.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a fixture error must stop the test"
)]

use std::path::{Path, PathBuf};
use std::process::Command;

use weavon::byte_source::SliceSource;
use weavon_cos::{
    CosDoc, CosLimits, Dict, IncrementalWriter, Indirect, ObjRef, Object, RedactTarget,
    StandardClaims, parse_object, verify_redaction,
};
use weavon_pdf::{ComplianceStandard, check_pdf_compliance, extract_pdf_audit_surface};

#[path = "pdf_output_standards/false_claims.rs"]
mod false_claims;
#[path = "pdf_output_standards/hidden_text.rs"]
mod hidden_text;

const DOCUMENT: &str = "---\ntitle: Contract\nlang: en\n---\n\n\
    # Terms\n\nThe client Ann Lee pays by 1 May. Write to ann@example.org.\n\n\
    - [The price list](https://example.org/prices)\n\n\
    | Item | Price |\n|:-----|------:|\n| Desk | 20 |\n\n\
    ## Delivery\n\nThe carrier brings each item in one week.\n";

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("weavon-pdf-std-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn ok(&self, folder: &str, args: &[&str]) -> String {
        let result = Command::new(env!("CARGO_BIN_EXE_weavon"))
            .current_dir(self.0.join(folder))
            .env_remove("WEAVON_COMPAT")
            .env("HOME", self.0.join("home"))
            .args(args)
            .output()
            .unwrap();
        let messages = String::from_utf8_lossy(&result.stderr).into_owned();
        assert!(result.status.success(), "{args:?} {messages}");
        messages
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn check(path: &Path, standard: ComplianceStandard) {
    let report = check_pdf_compliance(&std::fs::read(path).unwrap(), standard);
    assert!(report.passed, "{path:?} {}", report.format_human());
}

#[test]
fn each_project_template_builds_a_pdf_that_passes_each_check() {
    let work = Work::new("templates");
    for name in ["paper", "resume", "book", "slides", "invoice", "report"] {
        work.ok(".", &["init", "--template", name, "--dir", name]);
        work.ok(name, &["build"]);
        let mut pdfs: Vec<PathBuf> = std::fs::read_dir(work.0.join(name).join("dist"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        pdfs.retain(|path| path.extension().is_some_and(|kind| kind == "pdf"));
        assert_eq!(pdfs.len(), 1, "{name}");
        check(&pdfs[0], ComplianceStandard::All);
    }
}

fn with_text_field(pdf: &[u8], entries: &str) -> Vec<u8> {
    let source = SliceSource(pdf);
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    let mut edit = IncrementalWriter::new(&doc).unwrap();
    let object = |text: String| parse_object(text.as_bytes(), &CosLimits::default()).unwrap();
    let dict = |value: &Object| -> Dict { doc.resolve(value).unwrap().dict().unwrap().clone() };
    let with = |list: Option<&Object>, items: &[Object]| {
        let list = list.map(|list| doc.resolve(list).unwrap());
        let old = list.as_ref().and_then(|list| list.as_object()?.as_array());
        Object::Array([old.unwrap_or_default(), items].concat())
    };

    let root_ref = doc.root().unwrap();
    let mut root = dict(&Object::Ref(root_ref));
    let tree_ref = root.get_ref(b"StructTreeRoot").unwrap();
    let mut tree = dict(&Object::Ref(tree_ref));
    let top_ref = tree.get_ref(b"K").unwrap();
    let mut top = dict(&Object::Ref(top_ref));
    let page_ref = doc.pages().unwrap()[0].r;
    let mut page = dict(&Object::Ref(page_ref));
    let key = tree.get_int(b"ParentTreeNextKey").unwrap();

    let (page_num, top_num) = (page_ref.num, top_ref.num);
    let field = edit.add_object(object(format!(
        "<</Type /Annot /Subtype /Widget /FT /Tx /T (name) /TU (Name) /Rect [72 20 272 40] \
         /F 4 /P {page_num} 0 R /StructParent {key} {entries}>>"
    )));
    let element = edit.add_object(object(format!(
        "<</Type /StructElem /S /Form /P {top_num} 0 R \
         /K <</Type /OBJR /Pg {page_num} 0 R /Obj {} 0 R>>>>",
        field.num
    )));
    let (field, element) = (Object::Ref(field), Object::Ref(element));

    page.insert(
        "Annots",
        with(page.get(b"Annots"), std::slice::from_ref(&field)),
    );
    page.insert("Tabs", Object::Name("S".into()));
    top.insert("K", with(top.get(b"K"), std::slice::from_ref(&element)));
    let mut parents = dict(tree.get(b"ParentTree").unwrap());
    parents.insert(
        "Nums",
        with(parents.get(b"Nums"), &[Object::Int(key), element]),
    );
    tree.insert("ParentTree", Object::Dict(parents));
    tree.insert("ParentTreeNextKey", Object::Int(key + 1));
    let mut form = Dict::new();
    form.insert("Fields", Object::Array(vec![field]));
    form.insert("DA", object("(/Helv 12 Tf 0 g)".to_owned()));
    root.insert("AcroForm", Object::Dict(form));
    for (r, dict) in [
        (page_ref, page),
        (top_ref, top),
        (tree_ref, tree),
        (root_ref, root),
    ] {
        edit.set_object(r, Object::Dict(dict));
    }
    let mut out = Vec::new();
    edit.write_to(&mut out).unwrap();
    out
}

#[test]
fn each_command_that_writes_a_pdf_keeps_both_standards() {
    let work = Work::new("commands");
    std::fs::write(work.0.join("doc.md"), DOCUMENT).unwrap();
    work.ok(".", &["doc.md", "-o", "a.pdf"]);
    work.ok(".", &["doc.md", "-V", "title=Annex", "-o", "b.pdf"]);
    let form = with_text_field(&std::fs::read(work.0.join("a.pdf")).unwrap(), "");
    std::fs::write(work.0.join("form.pdf"), form).unwrap();
    work.ok(".", &["pdf", "merge", "a.pdf", "b.pdf", "-o", "two.pdf"]);

    let commands: &[&[&str]] = &[
        &["pdf", "rotate", "two.pdf", "90"],
        &["pdf", "crop", "two.pdf", "20", "20", "500", "700"],
        &["pdf", "set-info", "two.pdf", "Author", "Ann"],
        &["pdf", "extract", "two.pdf", "2"],
        &["pdf", "reorder", "two.pdf", "2,1"],
        &["pdf", "merge", "two.pdf", "a.pdf"],
        &["pdf", "repair", "two.pdf"],
        &["pdf", "optimize", "two.pdf"],
        &["pdf", "stamp", "two.pdf", "--text", "DRAFT"],
        &["pdf", "fill", "form.pdf", "--set", "name=Ann Lee"],
        &[
            "pdf",
            "fill",
            "form.pdf",
            "--set",
            "name=Ann Lee",
            "--flatten",
        ],
        &["pdf", "redact", "two.pdf", "--term", "Ann Lee"],
        &["redact", "a.pdf", "--profile", "pii", "--term", "Ann Lee"],
        &["redact", "doc.md", "--profile", "pii", "--term", "Ann Lee"],
        &["doc.md", "--pdf-prepend=b.pdf"],
        &["doc.md", "--pdf-append=b.pdf"],
        &[
            "doc.md",
            "--pdf-prepend=two.pdf",
            "--pdf-append=b.pdf",
            "--pdf-bates=C-0001",
        ],
        &["doc.md", "--pdf-watermark=DRAFT"],
        &["doc.md", "--pdf-standard=pdfa-2u"],
        &[
            "doc.md",
            "--pdf-standard=pdfa-2u,pdfua-1",
            "--pdf-prepend=b.pdf",
        ],
    ];
    for (index, command) in commands.iter().enumerate() {
        let out = format!("out-{index}.pdf");
        work.ok(".", &[command, &["-o", &out][..]].concat());
        check(&work.0.join(out), ComplianceStandard::All);
    }
}

fn searchable(pdf: Vec<u8>) -> Vec<Vec<u8>> {
    let source = SliceSource(pdf);
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    let mut parts: Vec<Vec<u8>> = (1..doc.size())
        .filter_map(|num| match doc.get_object(ObjRef::new(num, 0)) {
            Ok(Indirect::Stream(stream)) => doc.decode_stream(&stream).ok(),
            _ => None,
        })
        .collect();
    parts.push(source.0);
    parts
}

#[test]
fn a_flattened_password_field_shows_asterisks_in_an_embedded_font() {
    let work = Work::new("password");
    std::fs::write(work.0.join("doc.md"), DOCUMENT).unwrap();
    work.ok(".", &["doc.md", "-o", "a.pdf"]);
    let form = with_text_field(&std::fs::read(work.0.join("a.pdf")).unwrap(), "/Ff 8192");
    std::fs::write(work.0.join("form.pdf"), form).unwrap();

    for (out, password) in [("plain.pdf", "Q7z"), ("star.pdf", "Q*7z")] {
        let value = format!("name={password}");
        let fill = ["pdf", "fill", "form.pdf", "--set", &value, "--flatten"];
        work.ok(".", &[&fill[..], &["-o", out]].concat());
        let path = work.0.join(out);
        check(&path, ComplianceStandard::All);
        let pdf = std::fs::read(path).unwrap();
        let shown = extract_pdf_audit_surface(&pdf).unwrap().page_texts;
        assert!(
            shown[0].1.contains(&"*".repeat(password.len())),
            "{shown:?}"
        );
        for part in searchable(pdf) {
            let part = String::from_utf8_lossy(&part);
            for code in ["<0051>", "<0037>", "<007A>"] {
                assert!(!part.contains(code), "{out} {part}");
            }
        }
    }
}

#[test]
fn a_pdf_with_no_metadata_after_a_redaction_keeps_the_archive_standard() {
    let work = Work::new("scrub");
    std::fs::write(work.0.join("doc.md"), DOCUMENT).unwrap();
    work.ok(".", &["doc.md", "-o", "a.pdf"]);
    for (input, out) in [("a.pdf", "pdf.pdf"), ("doc.md", "text.pdf")] {
        let term = ["redact", input, "--term", "Ann Lee", "--verify", "-o", out];
        work.ok(".", &term);
        let path = work.0.join(out);
        check(&path, ComplianceStandard::PdfA2u);
        let surface = extract_pdf_audit_surface(&std::fs::read(path).unwrap()).unwrap();
        assert!(
            !surface
                .xmp_metadata
                .unwrap_or_default()
                .contains("Contract")
        );
    }
}

fn holds(path: &Path, text: &str) -> bool {
    let source = SliceSource(std::fs::read(path).unwrap());
    let text = RedactTarget::Text {
        text: text.to_owned(),
        ignore_case: true,
    };
    !verify_redaction(&source, &[text], CosLimits::default())
        .unwrap()
        .clean
}

#[test]
fn a_redaction_finds_the_matches_that_only_a_form_field_holds() {
    let work = Work::new("hidden");
    std::fs::write(work.0.join("doc.md"), DOCUMENT).unwrap();
    work.ok(".", &["doc.md", "-o", "a.pdf"]);
    let default = "/DV (carl@example.org)";
    let form = with_text_field(&std::fs::read(work.0.join("a.pdf")).unwrap(), default);
    std::fs::write(work.0.join("form.pdf"), form).unwrap();
    let value = "name=Mail bob@example.org, room 7";
    work.ok(
        ".",
        &["pdf", "fill", "form.pdf", "--set", value, "-o", "in.pdf"],
    );
    let addresses = ["ann@example.org", "bob@example.org", "carl@example.org"];
    for address in addresses {
        assert!(holds(&work.0.join("in.pdf"), address), "{address}");
    }

    work.ok(
        ".",
        &["redact", "in.pdf", "--profile", "pii", "-o", "out.pdf"],
    );
    let path = work.0.join("out.pdf");
    for address in addresses {
        assert!(!holds(&path, address), "{address}");
    }
    for kept in ["Ann Lee", "room 7"] {
        assert!(holds(&path, kept), "{kept}");
    }
    check(&path, ComplianceStandard::PdfA2u);
}

#[test]
fn a_redaction_writes_no_file_when_the_term_forms_again() {
    let work = Work::new("again");
    let text = "Code SECSECRETRET ends.\n";
    std::fs::write(work.0.join("doc.md"), text).unwrap();
    work.ok(".", &["doc.md", "-o", "a.pdf"]);
    let result = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .current_dir(&work.0)
        .args(["redact", "a.pdf", "--term", "SECRET", "-o", "out.pdf"])
        .output()
        .unwrap();
    assert!(!result.status.success());
    let messages = String::from_utf8(result.stderr).unwrap();
    assert!(messages.contains("Nothing was written."), "{messages}");
    assert!(!work.0.join("out.pdf").exists());
}

#[test]
fn a_redaction_of_a_word_of_the_pdf_syntax_works() {
    let work = Work::new("words");
    let text = "---\ntitle: The Page Title\nlang: en\n---\n\n# Page\n\nThe Font of the Title.\n";
    std::fs::write(work.0.join("doc.md"), text).unwrap();
    work.ok(".", &["doc.md", "-o", "a.pdf"]);
    for term in ["Title", "Page", "Font"] {
        let out = format!("{term}.pdf");
        work.ok(".", &["redact", "a.pdf", "--term", term, "-o", &out]);
        let path = work.0.join(out);
        let shown = extract_pdf_audit_surface(&std::fs::read(&path).unwrap()).unwrap();
        let shown = &shown.page_texts[0].1;
        assert!(!shown.contains(term) && shown.contains("The"), "{shown}");
        check(&path, ComplianceStandard::PdfA2u);
    }
}

fn packet(path: &Path) -> String {
    let surface = extract_pdf_audit_surface(&std::fs::read(path).unwrap()).unwrap();
    surface.xmp_metadata.unwrap_or_default()
}

#[test]
fn a_redaction_of_a_metadata_value_with_a_syntax_removes_the_whole_property() {
    let work = Work::new("typed");
    std::fs::write(work.0.join("doc.md"), DOCUMENT).unwrap();
    work.ok(".", &["doc.md", "-o", "a.pdf"]);
    let before = packet(&work.0.join("a.pdf"));
    let date = before.split("<xmp:CreateDate>").nth(1).unwrap();
    let (day, time) = (&date[4..10], &date[10..16]);
    for (term, gone, kept) in [
        (
            day,
            "xmp:CreateDate",
            "<dc:format>application/pdf</dc:format>",
        ),
        (
            time,
            "xmp:ModifyDate",
            "<dc:format>application/pdf</dc:format>",
        ),
        ("application/pdf", "dc:format", "xmp:CreateDate"),
    ] {
        let term = format!("--term={term}");
        work.ok(".", &["pdf", "redact", "a.pdf", &term, "-o", "out.pdf"]);
        let path = work.0.join("out.pdf");
        let after = packet(&path);
        assert!(!after.contains(gone), "{term} {after}");
        assert!(after.contains(kept), "{term} {after}");
        assert!(claims(&path).pdfa.is_some(), "{term}");
        check(&path, ComplianceStandard::All);
        std::fs::remove_file(path).unwrap();
    }
}

#[test]
fn a_merged_pdf_claims_no_standard_that_one_source_does_not_claim() {
    let work = Work::new("merge-claims");
    std::fs::write(work.0.join("doc.md"), DOCUMENT).unwrap();
    work.ok(".", &["doc.md", "-o", "a.pdf"]);
    work.ok(".", &["doc.md", "--pdf-standard=none", "-o", "b.pdf"]);
    work.ok(".", &["pdf", "merge", "a.pdf", "b.pdf", "-o", "out.pdf"]);
    let pdf = std::fs::read(work.0.join("out.pdf")).unwrap();
    for standard in [ComplianceStandard::PdfA2u, ComplianceStandard::PdfUa1] {
        assert!(!check_pdf_compliance(&pdf, standard).passed);
    }
}

fn with_catalog(from: &Path, to: &Path, change: impl FnOnce(&mut Dict, &mut String)) {
    let source = SliceSource(std::fs::read(from).unwrap());
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    let root = doc.root().unwrap();
    let mut catalog = doc.get_object(root).unwrap().dict().unwrap().clone();
    let metadata = catalog.get_ref(b"Metadata").unwrap();
    let Indirect::Stream(stream) = doc.get_object(metadata).unwrap() else {
        panic!("the metadata is not a stream");
    };
    let mut packet = String::from_utf8(doc.decode_stream(&stream).unwrap()).unwrap();
    change(&mut catalog, &mut packet);
    let mut edit = IncrementalWriter::new(&doc).unwrap();
    edit.set_object(root, Object::Dict(catalog));
    edit.set_stream(metadata, stream.dict.clone(), packet.into_bytes());
    let mut out = Vec::new();
    edit.write_to(&mut out).unwrap();
    std::fs::write(to, out).unwrap();
}

fn with_streams(from: &Path, to: &Path, streams: &[(&str, Vec<u8>)], page: &str) {
    let source = SliceSource(std::fs::read(from).unwrap());
    let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
    let mut edit = IncrementalWriter::new(&doc).unwrap();
    let mut references: Vec<String> = Vec::new();
    let dict = |text: &str, references: &[String]| {
        let numbered = references.iter().enumerate();
        let text = numbered.fold(format!("<<{text}>>"), |text, (index, reference)| {
            text.replace(&format!("@{index}"), reference)
        });
        let object = parse_object(text.as_bytes(), &CosLimits::default()).unwrap();
        object.as_dict().unwrap().clone()
    };
    for (entries, data) in streams {
        let r = edit.add_stream(dict(entries, &references), data.clone());
        references.push(format!("{} 0 R", r.num));
    }
    let first = doc.pages().unwrap().remove(0);
    let mut page_dict = first.materialized();
    for (key, value) in dict(page, &references).iter() {
        let old = page_dict
            .get(key.as_bytes())
            .map(|old| doc.resolve(old).unwrap());
        let value = match (old.as_ref().and_then(Indirect::dict), value) {
            (Some(old), Object::Dict(new)) => {
                let mut all = old.clone();
                for (key, value) in new.iter() {
                    all.insert(key.clone(), value.clone());
                }
                Object::Dict(all)
            }
            _ => value.clone(),
        };
        page_dict.insert(key.clone(), value);
    }
    edit.set_object(first.r, Object::Dict(page_dict));
    let mut out = Vec::new();
    edit.write_to(&mut out).unwrap();
    std::fs::write(to, out).unwrap();
}

fn claims(path: &Path) -> StandardClaims {
    let source = SliceSource(std::fs::read(path).unwrap());
    StandardClaims::of(&CosDoc::open(&source, CosLimits::default()).unwrap()).unwrap()
}

#[test]
fn a_merged_pdf_makes_no_claim_that_a_source_makes_falsely() {
    let work = Work::new("false-claims");
    let path = |name: &str| work.0.join(name);
    std::fs::write(path("doc.md"), DOCUMENT).unwrap();
    std::fs::write(
        path("no-alt.md"),
        "---\ntitle: Art\nlang: en\n---\n\n# Art\n\n![](art.svg)\n",
    )
    .unwrap();
    std::fs::write(
        path("art.svg"),
        r#"<svg xmlns="http://www.w3.org/2000/svg"/>"#,
    )
    .unwrap();
    work.ok(".", &["doc.md", "-o", "a.pdf"]);
    work.ok(".", &["no-alt.md", "-o", "no-alt.pdf"]);
    with_catalog(&path("a.pdf"), &path("untagged.pdf"), |catalog, _| {
        catalog.remove(b"StructTreeRoot");
        catalog.remove(b"MarkInfo");
    });
    let claim = "<rdf:Description rdf:about=\"\" \
         xmlns:pdfuaid=\"http://www.aiim.org/pdfua/ns/id/\">\
         <pdfuaid:part>1</pdfuaid:part></rdf:Description></rdf:RDF>";
    with_catalog(&path("no-alt.pdf"), &path("figure.pdf"), |_, packet| {
        *packet = packet.replace("</rdf:RDF>", claim);
    });
    assert!(claims(&path("figure.pdf")).is_pdfua1());

    for files in [
        ["a.pdf", "untagged.pdf"],
        ["figure.pdf", "a.pdf"],
        ["figure.pdf", "figure.pdf"],
    ] {
        let messages = work.ok(".", &["pdf", "merge", files[0], files[1], "-o", "out.pdf"]);
        let found = claims(&path("out.pdf"));
        assert_eq!(found.pdfua, None, "{files:?}");
        assert!(found.pdfa.is_some(), "{files:?} {messages}");
        check(&path("out.pdf"), ComplianceStandard::PdfA2u);
        std::fs::remove_file(path("out.pdf")).unwrap();
    }
}

fn claims_pdfua1(path: &Path) -> bool {
    let pdf = std::fs::read(path).unwrap();
    let report = check_pdf_compliance(&pdf, ComplianceStandard::PdfUa1);
    let mut checks = report.checks.iter();
    checks
        .find(|check| check.id == "pdfua.xmp_metadata")
        .unwrap()
        .passed
}

#[test]
fn an_edit_that_breaks_a_rule_of_pdfua1_removes_the_claim() {
    let work = Work::new("broken-claims");
    let text =
        "---\ntitle: Contract\nlang: en\n---\n\n# One\n\nOpening page.\n\n## Two\n\nLast page.\n";
    std::fs::write(work.0.join("doc.md"), text).unwrap();
    std::fs::write(work.0.join("page.css"), "h2 { break-before: page; }").unwrap();
    work.ok(".", &["doc.md", "--css", "page.css", "-o", "a.pdf"]);
    check(&work.0.join("a.pdf"), ComplianceStandard::All);

    let commands: &[(&[&str], bool)] = &[
        (&["pdf", "extract", "a.pdf", "1"], true),
        (&["pdf", "extract", "a.pdf", "2"], false),
        (&["pdf", "reorder", "a.pdf", "2,1"], false),
        (&["pdf", "merge", "a.pdf", "a.pdf"], true),
        (&["pdf", "redact", "a.pdf", "--term", "Opening"], true),
        (&["pdf", "redact", "a.pdf", "--term", "Contract"], false),
        (
            &["redact", "a.pdf", "--profile", "pii", "--term", "Contract"],
            false,
        ),
    ];
    for (index, (command, claims)) in commands.iter().enumerate() {
        let out = format!("out-{index}.pdf");
        let messages = work.ok(".", &[command, &["-o", &out][..]].concat());
        let path = work.0.join(out);
        check(&path, ComplianceStandard::PdfA2u);
        assert_eq!(claims_pdfua1(&path), *claims, "{command:?}");
        let told = messages.contains("does not claim PDF/UA-1");
        assert_eq!(told, !claims, "{command:?} {messages}");
    }
}

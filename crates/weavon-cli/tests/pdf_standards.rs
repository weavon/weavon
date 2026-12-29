//! Tests of `weavon check --pdfx` and `weavon check --facturx`.

#![forbid(unsafe_code)]
#![cfg(feature = "pdf-edit")]
#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

#[path = "fixtures/pdf_file.rs"]
mod pdf_file;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use serde_json::{Value, json};

use pdf_file::{pdf, stream};

const TRAILER: &str =
    "/Info 5 0 R/ID[<0123456789ABCDEF0123456789ABCDEF><0123456789ABCDEF0123456789ABCDEF>]";
const INFO: &str =
    "/Title(Sheet)/Creator(Test)/CreationDate(D:20260102030405Z)/ModDate(D:20260102030405Z)";
const BLACK: &str = "0 0 0 1 k 20 20 40 40 re f";
const INVOICE: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<rsm:CrossIndustryInvoice \
    xmlns:rsm=\"urn:un:unece:uncefact:data:standard:CrossIndustryInvoice:100\"/>";

fn xmp(properties: &str) -> String {
    let packet = format!(
        "<?xpacket begin=\"\" id=\"W5M0MpCehiHzreSzNTczkc9d\"?>\
         <x:xmpmeta xmlns:x=\"adobe:ns:meta/\">\
         <rdf:RDF xmlns:rdf=\"http://www.w3.org/1999/02/22-rdf-syntax-ns#\" \
         xmlns:dc=\"http://purl.org/dc/elements/1.1/\" \
         xmlns:pdf=\"http://ns.adobe.com/pdf/1.3/\" \
         xmlns:xmp=\"http://ns.adobe.com/xap/1.0/\">\
         <rdf:Description rdf:about=\"\" xmp:CreatorTool=\"Test\">\
         <dc:title><rdf:Alt><rdf:li xml:lang=\"x-default\">Sheet</rdf:li></rdf:Alt></dc:title>\
         <xmp:CreateDate>2026-01-02T03:04:05Z</xmp:CreateDate>\
         <xmp:ModifyDate>2026-01-02T03:04:05Z</xmp:ModifyDate>\
         </rdf:Description>{properties}</rdf:RDF></x:xmpmeta><?xpacket end=\"r\"?>"
    );
    stream("/Type/Metadata/Subtype/XML", &packet)
}

fn x1a(content: &str) -> Vec<u8> {
    older(content, "/GTS_PDFXVersion(PDF/X-1a:2003)")
}

fn older(content: &str, version: &str) -> Vec<u8> {
    let intent = "/OutputIntents[<</Type/OutputIntent/S/GTS_PDFX/Info(SWOP)\
         /OutputConditionIdentifier(CGATS TR 001)/RegistryName(http://www.color.org)>>]";
    pdf(
        "1.4",
        &[
            format!("<</Type/Catalog/Pages 2 0 R{intent}>>"),
            "<</Type/Pages/Kids[3 0 R]/Count 1>>".to_owned(),
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]/TrimBox[10 10 190 190]\
             /Resources<<>>/Contents 4 0 R>>"
                .to_owned(),
            stream("", content),
            format!("<<{INFO}/Trapped/False{version}>>"),
        ],
        TRAILER,
    )
}

/// The header of an ICC profile for a CMYK printer, and no tag.
fn printer_profile() -> String {
    let mut profile = [0u8; 132];
    profile[3] = 132;
    profile[8] = 2;
    profile[12..24].copy_from_slice(b"prtrCMYKLab ");
    profile[36..40].copy_from_slice(b"acsp");
    let hex: String = profile.iter().map(|byte| format!("{byte:02x}")).collect();
    stream("/N 4/Filter/ASCIIHexDecode", &format!("{hex}>"))
}

fn x4(page_boxes: &str) -> Vec<u8> {
    newer(page_boxes, "PDF/X-4")
}

fn newer(page_boxes: &str, version: &str) -> Vec<u8> {
    let id = format!(
        "<rdf:Description rdf:about=\"\" xmlns:pdfxid=\"http://www.npes.org/pdfx/ns/id/\" \
         pdfxid:GTS_PDFXVersion=\"{version}\"><pdf:Trapped>False</pdf:Trapped></rdf:Description>"
    );
    let intent = "/OutputIntents[<</Type/OutputIntent/S/GTS_PDFX/Info(Press)\
         /OutputConditionIdentifier(Press)/DestOutputProfile 7 0 R>>]";
    pdf(
        "1.6",
        &[
            format!("<</Type/Catalog/Pages 2 0 R/Metadata 6 0 R{intent}>>"),
            "<</Type/Pages/Kids[3 0 R]/Count 1>>".to_owned(),
            format!(
                "<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]{page_boxes}\
                 /Resources<<>>/Contents 4 0 R>>"
            ),
            stream("", BLACK),
            format!("<<{INFO}/Trapped/False>>"),
            xmp(&id),
            printer_profile(),
        ],
        TRAILER,
    )
}

fn invoice(part: u8, relationship: &str, params: &str) -> Vec<u8> {
    let uri = "urn:factur-x:pdfa:CrossIndustryDocument:invoice:1p0#";
    let names = [
        "DocumentFileName",
        "DocumentType",
        "Version",
        "ConformanceLevel",
    ];
    let properties: String = names
        .iter()
        .map(|name| {
            format!(
                "<rdf:li rdf:parseType=\"Resource\"><pdfaProperty:name>{name}</pdfaProperty:name>\
                 <pdfaProperty:valueType>Text</pdfaProperty:valueType>\
                 <pdfaProperty:category>external</pdfaProperty:category>\
                 <pdfaProperty:description>{name}</pdfaProperty:description></rdf:li>"
            )
        })
        .collect();
    let metadata = format!(
        "<rdf:Description rdf:about=\"\" xmlns:pdfaid=\"http://www.aiim.org/pdfa/ns/id/\">\
         <pdfaid:part>{part}</pdfaid:part><pdfaid:conformance>B</pdfaid:conformance>\
         </rdf:Description>\
         <rdf:Description rdf:about=\"\" xmlns:fx=\"{uri}\">\
         <fx:DocumentType>INVOICE</fx:DocumentType>\
         <fx:DocumentFileName>factur-x.xml</fx:DocumentFileName>\
         <fx:Version>1.0</fx:Version>\
         <fx:ConformanceLevel>EN 16931</fx:ConformanceLevel></rdf:Description>\
         <rdf:Description rdf:about=\"\" \
         xmlns:pdfaExtension=\"http://www.aiim.org/pdfa/ns/extension/\" \
         xmlns:pdfaSchema=\"http://www.aiim.org/pdfa/ns/schema#\" \
         xmlns:pdfaProperty=\"http://www.aiim.org/pdfa/ns/property#\">\
         <pdfaExtension:schemas><rdf:Bag><rdf:li rdf:parseType=\"Resource\">\
         <pdfaSchema:schema>Factur-X</pdfaSchema:schema>\
         <pdfaSchema:namespaceURI>{uri}</pdfaSchema:namespaceURI>\
         <pdfaSchema:prefix>fx</pdfaSchema:prefix>\
         <pdfaSchema:property><rdf:Seq>{properties}</rdf:Seq></pdfaSchema:property>\
         </rdf:li></rdf:Bag></pdfaExtension:schemas></rdf:Description>"
    );
    pdf(
        "1.7",
        &[
            "<</Type/Catalog/Pages 2 0 R/Metadata 6 0 R/AF[7 0 R]\
             /Names<</EmbeddedFiles<</Names[(factur-x.xml)7 0 R]>>>>>>"
                .to_owned(),
            "<</Type/Pages/Kids[3 0 R]/Count 1>>".to_owned(),
            "<</Type/Page/Parent 2 0 R/MediaBox[0 0 200 200]/Resources<<>>/Contents 4 0 R>>"
                .to_owned(),
            stream("", BLACK),
            format!("<<{INFO}>>"),
            xmp(&metadata),
            format!(
                "<</Type/Filespec/F(factur-x.xml)/UF(factur-x.xml){relationship}\
                 /EF<</F 8 0 R/UF 8 0 R>>>>"
            ),
            stream(
                &format!("/Type/EmbeddedFile/Subtype/text#2Fxml{params}"),
                INVOICE,
            ),
        ],
        TRAILER,
    )
}

fn write(name: &str, file: &[u8]) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join("standards");
    fs::create_dir_all(&folder).unwrap();
    let path = folder.join(name);
    fs::write(&path, file).unwrap();
    path
}

fn run(path: &Path, args: &[&str]) -> (i32, String, String) {
    let output = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .arg("check")
        .arg(path)
        .args(args)
        .env_remove("WEAVON_COMPAT")
        .stdin(Stdio::null())
        .output()
        .unwrap();
    let text = |bytes| String::from_utf8(bytes).unwrap().replace("\r\n", "\n");
    (
        output.status.code().unwrap(),
        text(output.stdout),
        text(output.stderr),
    )
}

fn report(path: &Path, args: &[&str]) -> (i32, Value) {
    let (code, stdout, _) = run(path, &[args, &["--json"]].concat());
    (code, serde_json::from_str(&stdout).unwrap())
}

fn codes(report: &Value) -> Vec<&str> {
    let findings = report["findings"].as_array().unwrap();
    findings
        .iter()
        .map(|finding| finding["code"].as_str().unwrap())
        .collect()
}

#[test]
fn a_file_that_conforms_to_the_profile_it_names_passes() {
    let trim = "/TrimBox[10 10 190 190]";
    for (name, file, profile, option) in [
        (
            "x1a.pdf",
            x1a(BLACK),
            "PDF/X-1a:2003",
            "--pdfx=PDF/X-1a:2003",
        ),
        ("x4.pdf", x4(trim), "PDF/X-4", "--pdfx=x-4"),
    ] {
        let path = write(name, &file);
        let (code, text, _) = run(&path, &["--pdfx"]);
        assert_eq!(
            (code, text),
            (
                0,
                format!("{profile}: conforms\nNo findings (checked: pdfx).\n")
            )
        );
        let result = json!({"profile": profile, "conforming": true, "findings": []});
        let (code, found) = report(&path, &["--pdfx"]);
        assert_eq!(code, 0);
        assert_eq!(
            found,
            json!({"schema":"weavon.check","schema_version":"1.0","findings": [], "audit":null,"pdfx": result})
        );
        assert_eq!(report(&path, &[option]).0, 0);
    }
}

#[test]
fn each_broken_rule_of_pdfx_is_an_error_with_its_place() {
    let rgb = write("x1a-rgb.pdf", &x1a("1 0 0 rg 20 20 40 40 re f"));
    let (code, found) = report(&rgb, &["--pdfx"]);
    assert_eq!(code, 1);
    assert_eq!(codes(&found), ["W_PDFX_COLOR_DEVICE"]);
    let finding = &found["pdfx"]["findings"][0];
    assert_eq!(finding["rule"], "pdfx.color.device");
    assert_eq!(finding["severity"], "error");
    assert_eq!(finding["page"], 1);

    let no_trim = write("x4-no-trim.pdf", &x4(""));
    let (code, text, _) = run(&no_trim, &["--pdfx"]);
    assert_eq!(code, 1);
    assert!(
        text.starts_with("PDF/X-4: does not conform (1 error)\n"),
        "{text}"
    );
    assert!(text.contains(", page 1"), "{text}");
}

#[test]
fn a_file_with_another_profile_or_with_none_fails() {
    let path = write("x4-as-x1a.pdf", &x4("/TrimBox[10 10 190 190]"));
    let (code, found) = report(&path, &["--pdfx=x-1a"]);
    assert_eq!(code, 1);
    assert_eq!(found["pdfx"]["profile"], "PDF/X-1a:2003");
    assert!(codes(&found).contains(&"W_PDFX_IDENTIFICATION"), "{found}");

    let path = write("plain.pdf", &invoice(3, "", ""));
    let (code, found) = report(&path, &["--pdfx"]);
    assert_eq!(code, 1);
    assert_eq!(codes(&found), ["W_PDFX_IDENTIFICATION"]);
    assert_eq!(found["pdfx"]["profile"], Value::Null);

    let (code, stdout, stderr) = run(&path, &["--pdfx=x-9"]);
    assert_eq!((code, stdout.as_str()), (6, ""));
    assert!(stderr.contains("unknown --pdfx profile 'x-9'"), "{stderr}");
}

#[test]
fn the_check_finds_each_profile_that_a_file_names() {
    let first = "/GTS_PDFXVersion(PDF/X-1:2001)/GTS_PDFXConformance(PDF/X-1a:2001)";
    for (at, (file, profile)) in [
        (older(BLACK, first), json!("PDF/X-1a:2001")),
        (x1a(BLACK), json!("PDF/X-1a:2003")),
        (
            older(BLACK, "/GTS_PDFXVersion(PDF/X-3:2002)"),
            json!("PDF/X-3:2002"),
        ),
        (
            older(BLACK, "/GTS_PDFXVersion(PDF/X-3:2003)"),
            json!("PDF/X-3:2003"),
        ),
        (x4(""), json!("PDF/X-4")),
        (newer("", "PDF/X-6"), json!("PDF/X-6")),
        (newer("", "PDF/X-9"), Value::Null),
    ]
    .into_iter()
    .enumerate()
    {
        let path = write(&format!("profile-{at}.pdf"), &file);
        assert_eq!(report(&path, &["--pdfx"]).1["pdfx"]["profile"], profile);
    }
}

#[test]
fn an_encrypted_file_names_no_profile() {
    let file = String::from_utf8_lossy(&x1a(BLACK)).into_owned();
    let encrypt = "/Encrypt<</Filter/Standard/V 1/R 2/P -4/O()/U()>>";
    let file = file.replacen("/ID[", &format!("{encrypt}/ID["), 1);
    let path = write("encrypted.pdf", file.as_bytes());
    let (code, found) = report(&path, &["--pdfx"]);
    assert_eq!(code, 1);
    assert_eq!(codes(&found), ["W_PDFX_ENCRYPTION"]);
    assert_eq!(found["pdfx"]["profile"], Value::Null);
    assert_eq!(found["pdfx"]["conforming"], false);
    assert_eq!(found["pdfx"]["findings"][0]["rule"], "pdfx.encryption");
    let (_, text, _) = run(&path, &["--pdfx"]);
    assert!(
        text.starts_with("PDF/X: does not conform (1 error)\n"),
        "{text}"
    );

    let (code, found) = report(&path, &["--pdfx=x-1a"]);
    assert_eq!(code, 1);
    assert_eq!(codes(&found), ["W_PDFX_ENCRYPTION"]);
    assert_eq!(found["pdfx"]["profile"], "PDF/X-1a:2003");
}

#[test]
fn a_facturx_invoice_passes_and_a_broken_one_fails() {
    let alternative = "/AFRelationship/Alternative";
    let date = "/Params<</ModDate(D:20260102030405Z)>>";
    let good = write("invoice.pdf", &invoice(3, alternative, date));
    let (code, text, _) = run(&good, &["--facturx"]);
    assert_eq!(
        (code, text.as_str()),
        (
            0,
            "Factur-X EN 16931 factur-x.xml: conforms\nNo findings (checked: facturx).\n"
        )
    );
    let (code, found) = report(&good, &["--facturx"]);
    assert_eq!(code, 0);
    assert_eq!(found["facturx"]["level"], "EN 16931");
    assert_eq!(found["facturx"]["file_name"], "factur-x.xml");

    for (file, expected) in [
        (invoice(2, alternative, date), "W_FACTURX_PDFA3"),
        (invoice(3, "", date), "W_FACTURX_RELATIONSHIP"),
        (x1a(BLACK), "W_FACTURX_INVOICE_FILE"),
    ] {
        let (code, found) = report(&write("invoice-bad.pdf", &file), &["--facturx"]);
        assert_eq!(code, 1, "{expected}");
        assert!(codes(&found).contains(&expected), "{found}");
        assert_eq!(found["facturx"]["conforming"], false);
    }
}

#[test]
fn a_warning_of_facturx_fails_only_when_the_user_wants_it() {
    let path = write(
        "invoice-no-date.pdf",
        &invoice(3, "/AFRelationship/Alternative", ""),
    );
    let (code, found) = report(&path, &["--facturx"]);
    assert_eq!(code, 0);
    assert_eq!(codes(&found), ["W_FACTURX_MOD_DATE"]);
    assert_eq!(report(&path, &["--facturx", "--fail-on=warning"]).0, 1);
}

#[test]
fn the_pdf_checks_need_a_pdf_file_and_go_together() {
    let text = write("a.md", b"text\n");
    let (code, stdout, stderr) = run(&text, &["--pdfx", "--facturx"]);
    assert_eq!((code, stdout.as_str()), (6, ""));
    assert!(
        stderr.contains("use --pdfx and --facturx with a PDF file"),
        "{stderr}"
    );
    let path = write("both.pdf", &x1a(BLACK));
    let (_, found) = report(&path, &["--pdfx", "--facturx", "--signatures"]);
    let keys: Vec<_> = found.as_object().unwrap().keys().collect();
    assert_eq!(
        keys,
        [
            "audit",
            "facturx",
            "findings",
            "pdfx",
            "schema",
            "schema_version",
            "signatures"
        ]
    );
}

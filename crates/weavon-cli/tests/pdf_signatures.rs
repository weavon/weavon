//! Tests of `weavon pdf sign` and `weavon check --signatures`. The keys are
//! the example keys of RFC 6979 and an Ed25519 key from one repeated byte.

#![forbid(unsafe_code)]
#![cfg(feature = "pdf-edit")]
#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

#[path = "fixtures/pdf_file.rs"]
mod pdf_file;

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};

use serde_json::{Value, json};
use weavon::byte_source::SliceSource;
use weavon_cos::{CosDoc, CosLimits, Dict, IncrementalWriter, ObjRef, Object, parse_object};

use pdf_file::{pdf, stream};

const P256: (&str, &[u8]) = (
    "C9AFA9D845BA75166B5C215767B1D6934E50C3DB36E89B127B8A622B120F6721",
    &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x07],
);
const P384: (&str, &[u8]) = (
    "6B9D3DAD2E1B8C1C05B19875B6659F4DE23C3B667BF297BA9AA47740787137D896D5724E4C70A825F872C9EA60D2EDF5",
    &[0x2B, 0x81, 0x04, 0x00, 0x22],
);
const EC_KEY: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01];
const ED25519: &[u8] = &[0x2B, 0x65, 0x70];
/// 2026-06-01T00:00:00Z.
const SIGNED_AT: &str = "1780272000";

const PAGE_1: u32 = 3;
const FONT: u32 = 4;
const CONTENT_1: u32 = 6;

fn tlv(tag: u8, parts: &[&[u8]]) -> Vec<u8> {
    let value = parts.concat();
    [&[tag, u8::try_from(value.len()).unwrap()], &value[..]].concat()
}

fn sec1((number, curve): (&str, &[u8])) -> Vec<u8> {
    let number: Vec<u8> = (0..number.len())
        .step_by(2)
        .map(|at| u8::from_str_radix(&number[at..at + 2], 16).unwrap())
        .collect();
    let curve = tlv(6, &[curve]);
    tlv(
        0x30,
        &[&[2, 1, 1], &tlv(4, &[&number]), &tlv(0xA0, &[&curve])],
    )
}

fn pkcs8(algorithm: &[&[u8]], key: &[u8]) -> Vec<u8> {
    let algorithm: Vec<_> = algorithm.iter().map(|oid| tlv(6, &[oid])).collect();
    let algorithm = tlv(0x30, &[&algorithm.concat()]);
    tlv(0x30, &[&[2, 1, 0], &algorithm, &tlv(4, &[key])])
}

fn pem(label: &str, der: &[u8]) -> String {
    let body = weavon_archive::media::base64_encode(der);
    format!("-----BEGIN {label}-----\n{body}\n-----END {label}-----\n")
}

const PASSWORD_HEADERS: [&str; 6] = [
    "Proc-Type: 4,ENCRYPTED\nDEK-Info: AES-256-CBC,00",
    "proc-type: 4,encrypted\ndek-info: AES-256-CBC,00",
    "Proc-Type: 4, ENCRYPTED",
    "PROC-TYPE:4 ,Encrypted",
    "Proc-Type: 4,\n ENCRYPTED",
    "dek-info: AES-256-CBC,00",
];

fn with_headers(block: &str, headers: &str) -> String {
    let (begin, body) = block.split_once('\n').unwrap();
    format!("{begin}\n{headers}\n\n{body}")
}

fn certificate(name: &str) -> String {
    format!(
        "{}/tests/data/pdf_sign/{name}.der",
        env!("CARGO_MANIFEST_DIR")
    )
}

fn contract() -> Vec<u8> {
    let objects = [
        "<</Type/Catalog/Pages 2 0 R>>".to_owned(),
        "<</Type/Pages/Kids[3 0 R 5 0 R]/Count 2/MediaBox[0 0 612 792]\
         /Resources<</Font<</F1 4 0 R>>>>>>"
            .to_owned(),
        "<</Type/Page/Parent 2 0 R/Contents 6 0 R>>".to_owned(),
        "<</Type/Font/Subtype/Type1/BaseFont/Helvetica/Encoding/WinAnsiEncoding>>".to_owned(),
        "<</Type/Page/Parent 2 0 R/Contents 7 0 R>>".to_owned(),
        stream("", "BT /F1 14 Tf 72 700 Td (The buyer pays 100 EUR.) Tj ET"),
        stream(
            "",
            "BT /F1 14 Tf 72 700 Td (The contract ends in 2030.) Tj ET",
        ),
    ];
    pdf("1.7", &objects, "")
}

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Self {
        let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("signatures-{name}"));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        let work = Self(folder);
        work.write("contract.pdf", contract());
        work.write("p384.key", pem("EC PRIVATE KEY", &sec1(P384)));
        work.write("p256.key", pem("EC PRIVATE KEY", &sec1(P256)));
        work
    }

    fn write(&self, name: &str, data: impl AsRef<[u8]>) {
        fs::write(self.0.join(name), data).unwrap();
    }

    fn read(&self, name: &str) -> Vec<u8> {
        fs::read(self.0.join(name)).unwrap()
    }

    fn exists(&self, name: &str) -> bool {
        self.0.join(name).exists()
    }

    fn run_at(&self, time: &str, args: &[&str]) -> (i32, String, String) {
        let Output {
            status,
            stdout,
            stderr,
        } = Command::new(env!("CARGO_BIN_EXE_weavon"))
            .args(args)
            .current_dir(&self.0)
            .env("SOURCE_DATE_EPOCH", time)
            .env_remove("WEAVON_COMPAT")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let text = |bytes| String::from_utf8(bytes).unwrap().replace("\r\n", "\n");
        (status.code().unwrap(), text(stdout), text(stderr))
    }

    fn run(&self, args: &[&str]) -> (i32, String, String) {
        self.run_at(SIGNED_AT, args)
    }

    fn sign(&self, file: &str, key: &str, name: &str, more: &[&str]) {
        let certificate = certificate(name);
        let mut args = vec!["pdf", "sign", file, "--key", key, "--cert", &certificate];
        args.extend(more);
        let done = self.run(&args);
        assert_eq!(done, (0, String::new(), String::new()));
    }

    fn check(&self, file: &str, more: &[&str]) -> (i32, Value) {
        let mut args = vec!["check", file, "--signatures", "--json"];
        args.extend(more);
        let (code, stdout, stderr) = self.run(&args);
        assert_eq!(
            stderr.contains("\"code\":\"E_CHECK\""),
            code == 1,
            "{stderr}"
        );
        (code, serde_json::from_str(&stdout).unwrap())
    }

    /// Writes `changed.pdf`, the file `contract.signed.pdf` with an
    /// incremental update.
    fn update(&self, change: impl FnOnce(&mut IncrementalWriter<'_, '_>)) {
        let file = self.read("contract.signed.pdf");
        let source = SliceSource(&file);
        let doc = CosDoc::open(&source, CosLimits::default()).unwrap();
        let mut writer = IncrementalWriter::new(&doc).unwrap();
        change(&mut writer);
        let mut out = Vec::new();
        writer.write_to(&mut out).unwrap();
        assert!(out.starts_with(&file));
        self.write("changed.pdf", out);
    }
}

fn dict(text: &str) -> Dict {
    let object = parse_object(text.as_bytes(), &CosLimits::default()).unwrap();
    object.as_dict().unwrap().clone()
}

fn codes(report: &Value) -> Vec<&str> {
    let findings = report["findings"].as_array().unwrap();
    findings
        .iter()
        .map(|finding| finding["code"].as_str().unwrap())
        .collect()
}

#[test]
fn a_p384_signature_passes_the_check() {
    let work = Work::new("p384");
    work.sign("contract.pdf", "p384.key", "p384", &["--reason", "I agree"]);
    let signed = work.read("contract.signed.pdf");
    assert!(signed.starts_with(&work.read("contract.pdf")));

    let (code, text, _) = work.run(&["check", "contract.signed.pdf", "--signatures"]);
    assert_eq!(code, 0, "{text}");
    let line = |start: &str| text.lines().find(|line| line.starts_with(start)).unwrap();
    assert_eq!(line("Signature1"), "Signature1: valid (approval)");
    assert_eq!(line("  Signer"), "  Signer: CN=Ann P-384, O=Weavon Test");
    assert_eq!(
        line("  Issuer"),
        "  Issuer: CN=Weavon Test CA, O=Weavon Test, C=DE"
    );
    assert_eq!(line("  Algorithm"), "  Algorithm: ECDSA P-384 with SHA-384");
    assert!(line("  Certificate").contains("not checked against a trusted certificate"));
    assert!(
        text.ends_with("No findings (checked: signatures).\n"),
        "{text}"
    );

    let (code, report) = work.check("contract.signed.pdf", &[]);
    assert_eq!(code, 0);
    assert_eq!(report["findings"], json!([]));
    let signature = &report["signatures"][0];
    assert_eq!(signature["status"], "valid");
    assert_eq!(signature["covers_file"], true);
    assert_eq!(signature["certificate"]["trusted"], Value::Null);
    assert_eq!(
        signature["certificate"]["not_after"],
        "2099-12-31T23:59:59Z"
    );
    let range: Vec<usize> = serde_json::from_value(signature["byte_range"].clone()).unwrap();
    assert_eq!((range[0], range[2] + range[3]), (0, signed.len()));
}

#[test]
fn a_trusted_certificate_decides_the_trust() {
    let work = Work::new("trust");
    work.sign("contract.pdf", "p384.key", "p384", &[]);
    let root = certificate("ca");
    let (code, report) = work.check("contract.signed.pdf", &["--trust", &root]);
    assert_eq!(code, 0);
    assert_eq!(report["signatures"][0]["certificate"]["trusted"], true);

    let other = certificate("p256");
    let (code, report) = work.check("contract.signed.pdf", &["--trust", &other]);
    assert_eq!(code, 1);
    assert_eq!(codes(&report), ["W_SIGNATURE_UNTRUSTED"]);
    assert_eq!(report["signatures"][0]["status"], "untrusted");

    let (code, _, stderr) = work.run(&["check", "contract.pdf", "--trust", &root]);
    assert_eq!(code, 6);
    assert_eq!(stderr, "--trust needs --signatures.\n");
}

#[test]
fn a_certificate_with_encrypted_in_its_base64_text_signs() {
    let work = Work::new("word-sign");
    let own = pem("CERTIFICATE", &fs::read(certificate("p384-word")).unwrap());
    assert!(own.contains("ENCRYPTED"), "{own}");
    work.write("own.pem", own);
    let sign = ["pdf", "sign", "contract.pdf", "--key", "p384.key"];
    let (code, _, stderr) = work.run(&[&sign[..], &["--cert", "own.pem"]].concat());
    assert_eq!(code, 0, "{stderr}");
    assert_eq!(work.check("contract.signed.pdf", &[]).0, 0);
}

#[test]
fn a_trust_file_gives_each_certificate_or_an_error() {
    let work = Work::new("trust-file");
    work.sign("contract.pdf", "p384.key", "p384-word", &[]);
    let [own, other] =
        ["p384-word", "p256"].map(|name| pem("CERTIFICATE", &fs::read(certificate(name)).unwrap()));
    work.write("one.pem", &own);
    work.write("two.pem", format!("{other}{own}"));
    work.write(
        "two-crlf.pem",
        format!("{other}{own}").replace('\n', "\r\n"),
    );
    let [lf, crlf] = ["\n", "\r\n"].map(|end| {
        let headers = format!("X-Owner: test{end}{end}");
        let block = own.replacen('\n', &format!("\n{headers}"), 1);
        block.replace("\n-----END", &format!("{end}{end}-----END"))
    });
    work.write(
        "lf-crlf.pem",
        lf.replace("\n\n-----END", "\r\n\r\n-----END"),
    );
    work.write(
        "crlf-lf.pem",
        crlf.replace("\r\n\r\n-----END", "\n\n-----END"),
    );
    let files = ["one.pem", "two.pem", "two-crlf.pem"];
    for file in files.into_iter().chain(["lf-crlf.pem", "crlf-lf.pem"]) {
        let (code, report) = work.check("contract.signed.pdf", &["--trust", file]);
        assert_eq!(code, 0, "{file}: {report}");
        assert_eq!(report["signatures"][0]["certificate"]["trusted"], true);
    }

    let cut = other.replace("\n-----END", "*\n-----END");
    let locked = PASSWORD_HEADERS.map(|headers| {
        let block = with_headers(&other, headers);
        (block, "has a certificate with a password")
    });
    for (bad, problem) in locked.into_iter().chain([(cut, "has a damaged PEM block")]) {
        work.write("bad.pem", format!("{own}{bad}"));
        let (code, _, stderr) = work.run(&[
            "check",
            "contract.signed.pdf",
            "--signatures",
            "--trust",
            "bad.pem",
        ]);
        assert_eq!(code, 6, "{stderr}");
        assert!(stderr.contains(problem), "{problem}: {stderr}");
    }
}

#[test]
fn a_key_with_a_password_header_gives_the_password_error() {
    let work = Work::new("password-headers");
    let key = pem("EC PRIVATE KEY", &sec1(P384));
    let own = certificate("p384");
    let sign = |key: String| {
        work.write("key.pem", key);
        let sign = ["pdf", "sign", "contract.pdf", "--key", "key.pem"];
        work.run(&[&sign[..], &["--cert", &own]].concat())
    };
    for headers in PASSWORD_HEADERS {
        let locked = with_headers(&key, headers);
        for key in [locked.replace('\n', "\r\n"), locked] {
            let (code, _, stderr) = sign(key);
            assert_eq!(code, 4, "{headers}: {stderr}");
            let problem = "The key in key.pem has a password";
            assert!(stderr.contains(problem), "{headers}: {stderr}");
            assert!(!work.exists("contract.signed.pdf"), "{headers}");
        }
    }
    for headers in ["Proc-Type: 4,MIC-ONLY", "Comment: 4,ENCRYPTED"] {
        let (code, _, stderr) = sign(with_headers(&key, headers));
        assert_eq!(code, 0, "{headers}: {stderr}");
        fs::remove_file(work.0.join("contract.signed.pdf")).unwrap();
    }
}

#[test]
fn the_sandbox_reads_a_trust_file_only_in_the_current_folder() {
    let work = Work::new("trust-sandbox");
    work.sign("contract.pdf", "p384.key", "p384", &[]);
    fs::create_dir(work.0.join("project")).unwrap();
    let copy = |from: &str, to: &str| fs::copy(from, work.0.join(to)).unwrap();
    copy(&certificate("ca"), "ca.der");
    copy(&certificate("ca"), "project/ca.der");
    let signed = work.0.join("contract.signed.pdf");
    copy(signed.to_str().unwrap(), "project/signed.pdf");
    let project = Work(work.0.join("project"));
    let check = |trust| {
        let check = ["check", "signed.pdf", "--signatures", "--sandbox", "--json"];
        project.run(&[&check[..], &["--trust", trust]].concat())
    };
    let (code, stdout, stderr) = check("ca.der");
    assert_eq!(code, 0, "{stderr}");
    assert!(stdout.contains("\"trusted\":true"), "{stdout}");
    let absolute = work.0.join("ca.der");
    #[cfg_attr(not(unix), expect(unused_mut, reason = "only Unix adds links"))]
    let mut paths = vec!["../ca.der", "../missing.der", absolute.to_str().unwrap()];
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("../ca.der", project.0.join("link.der")).unwrap();
        paths.push("link.der");
    }
    for path in paths {
        let (code, stdout, stderr) = check(path);
        assert_eq!((code, stdout.as_str()), (1, ""), "{path}: {stderr}");
        assert!(stderr.contains("E_PERMISSION"), "{path}: {stderr}");
    }
}

#[test]
fn a_changed_byte_breaks_the_signature() {
    let work = Work::new("changed-byte");
    work.sign("contract.pdf", "p384.key", "p384", &[]);
    let mut signed = work.read("contract.signed.pdf");
    let at = signed.windows(7).position(|text| text == b"100 EUR");
    signed[at.unwrap()] = b'9';
    work.write("changed.pdf", signed);

    let (code, report) = work.check("changed.pdf", &[]);
    assert_eq!(code, 1);
    assert_eq!(codes(&report), ["W_SIGNATURE_BROKEN"]);
    assert_eq!(report["signatures"][0]["status"], "broken");
    assert_eq!(
        report["signatures"][0]["reason"],
        "the signed bytes changed"
    );

    let (code, text, _) = work.run(&["check", "changed.pdf", "--signatures"]);
    assert_eq!(code, 1);
    assert!(
        text.starts_with("Signature1: broken (approval)\n"),
        "{text}"
    );
    assert!(
        text.contains("The signature Signature1 is not valid because the signed bytes changed."),
        "{text}"
    );
}

#[test]
fn an_update_that_hides_or_replaces_content_fails() {
    let work = Work::new("update");
    work.sign("contract.pdf", "p384.key", "p384", &[]);
    let expect = |class: &str, message: &str| {
        let (code, report) = work.check("changed.pdf", &[]);
        assert_eq!(code, 1, "{class}");
        assert!(codes(&report).contains(&"W_SIGNATURE_CHANGED"), "{report}");
        let signature = &report["signatures"][0];
        assert_eq!(signature["status"], "changed");
        assert_eq!(signature["covers_file"], false);
        let findings = signature["findings"].as_array().unwrap();
        assert!(
            findings
                .iter()
                .any(|finding| finding["class"] == class && finding["message"] == message),
            "{report}"
        );
        let (code, text, _) = work.run(&["check", "changed.pdf", "--signatures"]);
        assert_eq!(code, 1);
        assert!(text.contains(message), "{text}");
        let class = class.replace('_', " ");
        assert!(
            text.contains(&format!("This is the shadow attack \"{class}\".")),
            "{text}"
        );
    };

    work.update(|writer| {
        let content = b"BT /F1 14 Tf 72 700 Td (The buyer pays 900 EUR.) Tj ET";
        writer.set_stream(ObjRef::new(CONTENT_1, 0), dict("<<>>"), content.to_vec());
    });
    expect("hide", "the content of a page changed");

    work.update(|writer| {
        let font = "<</Type/Font/Subtype/Type1/BaseFont/Helvetica\
             /Encoding<</Type/Encoding/Differences[49/nine]>>>>";
        writer.set_object(ObjRef::new(FONT, 0), Object::Dict(dict(font)));
    });
    expect(
        "replace",
        "the fonts, the images or other resources of a page changed",
    );

    work.update(|writer| {
        let look = "<</Type/XObject/Subtype/Form/BBox[0 0 250 26]>>";
        let look = writer.add_stream(dict(look), b"1 g 0 0 250 26 re f".to_vec());
        let stamp = format!(
            "<</Type/Annot/Subtype/Stamp/Rect[70 690 320 716]/F 4/AP<</N {} 0 R>>>>",
            look.num
        );
        let stamp = writer.add_object(Object::Dict(dict(&stamp)));
        let page = format!(
            "<</Type/Page/Parent 2 0 R/Contents 6 0 R/Annots[{} 0 R]>>",
            stamp.num
        );
        writer.set_object(ObjRef::new(PAGE_1, 0), Object::Dict(dict(&page)));
    });
    expect("hide_and_replace", "new content covers signed content");
}

#[test]
fn a_p256_key_needs_an_explicit_permission() {
    let work = Work::new("p256");
    let certificate = certificate("p256");
    let args = [
        "pdf",
        "sign",
        "contract.pdf",
        "--key",
        "p256.key",
        "--cert",
        &certificate,
    ];
    let (code, stdout, stderr) = work.run(&args);
    assert_eq!((code, stdout.as_str()), (4, ""));
    assert!(stderr.contains("--allow-p256"), "{stderr}");
    assert!(!work.exists("contract.signed.pdf"));

    work.sign("contract.pdf", "p256.key", "p256", &["--allow-p256"]);
    let (code, report) = work.check("contract.signed.pdf", &[]);
    assert_eq!(code, 0);
    assert_eq!(
        report["signatures"][0]["algorithm"],
        "ECDSA P-256 with SHA-256"
    );
}

#[test]
fn each_key_form_signs() {
    let work = Work::new("key-forms");
    let p384 = pkcs8(&[EC_KEY, P384.1], &sec1(P384));
    let ed25519 = pkcs8(&[ED25519], &tlv(4, &[&[7; 32]]));
    let own = fs::read(certificate("p384")).unwrap();
    let root = fs::read(certificate("ca")).unwrap();
    let all = [
        pem("CERTIFICATE", &root),
        pem("PRIVATE KEY", &p384),
        pem("CERTIFICATE", &own),
    ];
    work.write("pkcs8.pem", pem("PRIVATE KEY", &p384));
    work.write("pkcs8.der", &p384);
    work.write("sec1.der", sec1(P384));
    work.write("ed25519.pem", pem("PRIVATE KEY", &ed25519));
    work.write("all.pem", all.concat());
    for (key, name, algorithm) in [
        ("pkcs8.pem", "p384", "ECDSA P-384 with SHA-384"),
        ("pkcs8.der", "p384", "ECDSA P-384 with SHA-384"),
        ("sec1.der", "p384", "ECDSA P-384 with SHA-384"),
        ("ed25519.pem", "ed25519", "Ed25519"),
    ] {
        let out = format!("{key}.pdf");
        work.sign("contract.pdf", key, name, &["-o", &out]);
        let (code, report) = work.check(&out, &[]);
        assert_eq!(code, 0, "{key}");
        assert_eq!(report["signatures"][0]["algorithm"], algorithm, "{key}");
    }
    let one_file = ["pdf", "sign", "contract.pdf", "--key", "all.pem"];
    assert_eq!(work.run(&one_file).0, 0);
    let (code, report) = work.check("contract.signed.pdf", &["--trust", &certificate("ca")]);
    assert_eq!(code, 0, "{report}");
}

#[test]
fn a_certificate_with_a_compressed_public_key_signs() {
    let work = Work::new("compressed-key");
    let own = certificate("p384-compressed");
    work.sign("contract.pdf", "p384.key", "p384-compressed", &[]);
    let (code, report) = work.check("contract.signed.pdf", &["--trust", &own]);
    assert_eq!(code, 0, "{report}");
    let signature = &report["signatures"][0];
    assert_eq!(signature["algorithm"], "ECDSA P-384 with SHA-384");

    let other = ["pdf", "sign", "contract.pdf", "--key", "p256.key", "--cert"];
    let (code, _, stderr) = work.run(&[&other[..], &[&own, "-o", "other.pdf"]].concat());
    assert_eq!(code, 4, "{stderr}");
    assert!(stderr.contains("belongs to the key"), "{stderr}");
    assert!(!work.exists("other.pdf"));
}

#[test]
fn a_key_or_certificate_that_cannot_sign_gives_an_error_and_no_file() {
    let work = Work::new("key-errors");
    let locked =
        "-----BEGIN ENCRYPTED PRIVATE KEY-----\nAAAA\n-----END ENCRYPTED PRIVATE KEY-----\n";
    let locked_sec1 = "-----BEGIN EC PRIVATE KEY-----\r\nProc-Type: 4,ENCRYPTED\r\n\
        DEK-Info: AES-256-CBC,00112233445566778899AABBCCDDEEFF\r\n\r\nAAAA\r\n\
        -----END EC PRIVATE KEY-----\r\n";
    work.write("locked.key", locked);
    work.write("locked-sec1.key", locked_sec1);
    work.write("text.key", "no key\n");
    work.write("empty.key", "");
    let own = certificate("p384");
    let other = certificate("p256");
    let expired = certificate("p384-expired");
    for (key, certificate, problem) in [
        (
            "locked.key",
            Some(&own),
            "The key in locked.key has a password",
        ),
        (
            "locked-sec1.key",
            Some(&own),
            "The key in locked-sec1.key has a password",
        ),
        (
            "text.key",
            Some(&own),
            "The file text.key has no private key",
        ),
        (
            "empty.key",
            Some(&own),
            "The file empty.key has no private key",
        ),
        ("p384.key", None, "The file p384.key has no certificate"),
        ("p384.key", Some(&other), "belongs to the key"),
        ("p384.key", Some(&expired), "is not valid at the time"),
    ] {
        let mut args = vec!["pdf", "sign", "contract.pdf", "--key", key];
        args.extend(certificate.into_iter().flat_map(|path| ["--cert", path]));
        let (code, stdout, stderr) = work.run(&args);
        assert_eq!((code, stdout.as_str()), (4, ""), "{stderr}");
        assert!(stderr.contains(problem), "{problem}: {stderr}");
        assert!(!work.exists("contract.signed.pdf"));
    }
}

#[test]
fn a_second_signature_keeps_the_first_one_valid() {
    let work = Work::new("second");
    work.sign("contract.pdf", "p384.key", "p384", &[]);
    work.sign(
        "contract.signed.pdf",
        "p384.key",
        "p384",
        &["-o", "two.pdf"],
    );
    let (code, report) = work.check("two.pdf", &[]);
    assert_eq!(code, 0, "{report}");
    let signatures = report["signatures"].as_array().unwrap();
    let fields: Vec<_> = signatures.iter().map(|one| &one["field"]).collect();
    assert_eq!(fields, ["Signature1", "Signature2"]);
    assert_eq!(signatures[0]["covers_file"], false);
    assert_eq!(signatures[0]["changes"][0]["message"], "a signature");
    assert_eq!(signatures[1]["covers_file"], true);
}

#[test]
fn an_expired_certificate_gives_a_warning() {
    let work = Work::new("expired");
    let expired = certificate("p384-expired");
    let sign = ["pdf", "sign", "contract.pdf", "--key", "p384.key", "--cert"];
    let args = [&sign[..], &[&expired]].concat();
    assert_eq!(work.run_at("1600000000", &args).0, 0);
    let (code, report) = work.check("contract.signed.pdf", &[]);
    assert_eq!(code, 0);
    assert_eq!(codes(&report), ["W_SIGNATURE_CERTIFICATE"]);
    let (code, _) = work.check("contract.signed.pdf", &["--fail-on=warning"]);
    assert_eq!(code, 1);
}

#[test]
fn a_file_without_a_signature_fails_and_another_format_is_refused() {
    let work = Work::new("missing");
    let (code, report) = work.check("contract.pdf", &[]);
    assert_eq!(code, 1);
    assert_eq!(codes(&report), ["W_SIGNATURE_MISSING"]);
    assert_eq!(report["signatures"], json!([]));

    work.write("a.md", "text\n");
    let (code, stdout, stderr) = work.run(&["check", "a.md", "--signatures"]);
    assert_eq!((code, stdout.as_str()), (6, ""));
    assert!(
        stderr.contains("use --signatures with a PDF file"),
        "{stderr}"
    );
}

#[test]
fn the_signature_check_goes_together_with_the_other_checks() {
    let work = Work::new("together");
    work.sign("contract.pdf", "p384.key", "p384", &[]);
    let args = ["--checks", "injection"];
    let (code, report) = work.check("contract.signed.pdf", &args);
    assert_eq!(code, 0);
    assert_eq!(report["signatures"][0]["status"], "valid");
    let args = ["check", "contract.signed.pdf", "--signatures"];
    let (_, text, _) = work.run(&[&args[..], &["--checks", "injection"]].concat());
    assert!(
        text.ends_with("No findings (checked: injection, signatures).\n"),
        "{text}"
    );
}

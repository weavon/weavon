//! Signed local installations and the public CLI.
#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

mod packs;

use packs::{KEY_ID, Work, entry, index_of, stderr, stdout};
use serde_json::{Value, json};
use std::fs;
use std::io::Write as _;
use std::process::{Command, Output};
use weavon::byte_source::SliceSource;
use weavon::pack::{
    PackBuilder, PackKind, PackName, PackProduct, ProductPolicy, RootKeyRing, SigningKey,
};
use weavon::revision::Sha256Digest;
use weavon_cli::companion::InstalledHost;
use weavon_companion_ipc::{
    CompanionHost, Error, Request,
    protocol::{FailCode, Grant, JobMeta},
};

fn hash(bytes: &[u8]) -> String {
    Sha256Digest::of(bytes).to_string()
}

fn key() -> SigningKey {
    let mut seed = [0; 32];
    getrandom::fill(&mut seed).unwrap();
    SigningKey::from_seed(seed)
}

struct Install {
    work: Work,
    root: SigningKey,
    index: Value,
}

fn press() -> Value {
    json!({"protocol":"companion-ipc-v1","ops":{"pdf.brotli":1}})
}

impl Install {
    fn new(specs: &[(&str, Value, &str)]) -> Self {
        let root = key();
        let signer = key();
        let work = Work::new(&root.public_key().to_string());
        work.trust(&[&root]);
        let mut packs = Vec::new();
        let os = if cfg!(target_os = "macos") {
            "apple-darwin"
        } else if cfg!(target_env = "musl") {
            "unknown-linux-musl"
        } else {
            "unknown-linux-gnu"
        };
        for (peer, descriptor, mode) in specs {
            let program = include_str!("packs/peer.py").replace("FIXTURE_MODE", mode);
            let mut descriptor = descriptor.clone();
            if let Some(invoice) = descriptor.get_mut("invoice") {
                invoice["engine_build"] = hash(program.as_bytes()).into();
            }
            let mut bytes = Vec::new();
            PackBuilder::new(
                PackName::new(peer).unwrap(),
                "1.0.0",
                PackKind::Executable,
                KEY_ID,
            )
            .product(ProductPolicy::new(PackProduct::NativeCompanion, "0.3.3", None).unwrap())
            .target(format!("{}-{os}", std::env::consts::ARCH))
            .file(
                "companion.json",
                "MIT",
                "",
                &SliceSource(descriptor.to_string().as_bytes()),
            )
            .file(
                format!("bin/weavon-{peer}"),
                "MIT",
                "",
                &SliceSource(program.as_bytes()),
            )
            .write_to(&signer, &mut bytes)
            .unwrap();
            fs::write(work.path(&format!("from/{peer}.wvpk")), &bytes).unwrap();
            packs.push(entry(peer, "1.0.0", PackKind::Executable, &bytes));
        }
        let mut index: Value = serde_json::from_slice(&index_of(2, packs)).unwrap();
        index["keys"][0]["public_key"] = signer.public_key().to_string().into();
        work.publish(&serde_json::to_vec(&index).unwrap(), &root);
        Self { work, root, index }
    }

    fn command(&self) -> Command {
        let mut cmd = self.work.command();
        cmd.env_clear()
            .env("PATH", "/usr/bin:/bin")
            .env("HOME", &self.work.0)
            .env("TMPDIR", &self.work.0)
            .env("WEAVON_PACK_PATH", self.work.packs())
            .env("WEAVON_PACK_ROOT_KEY", self.root.public_key().to_string());
        cmd
    }

    fn cli(&self, args: &[&str], code: i32) -> Output {
        let output = self.command().args(args).output().unwrap();
        assert_eq!(
            output.status.code(),
            Some(code),
            "{args:?} {} {}",
            stdout(&output),
            stderr(&output)
        );
        output
    }

    fn install(&self, name: &str) {
        let out = self.cli(&["pack", "install", name, "--from", "from"], 0);
        assert!(stdout(&out).contains(&format!("{name} 1.0.0 generation 2")));
        let verified = self.cli(&["pack", "verify", name], 0);
        assert_eq!(verified.stdout, out.stdout);
    }

    fn events(&self) -> Vec<Value> {
        fs::read_to_string(self.work.packs().join("events"))
            .unwrap_or_default()
            .lines()
            .map(|s| serde_json::from_str(s).unwrap())
            .collect()
    }

    fn host(&self) -> InstalledHost {
        InstalledHost::new(
            self.work.packs(),
            RootKeyRing::new(vec![self.root.public_key()]),
        )
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        fs::write(self.work.path(name), bytes).unwrap();
    }
}

fn request(body: &[u8]) -> Request<'_> {
    Request {
        meta: JobMeta::PdfBrotli,
        body,
        grant: Grant {
            max_out: 1024,
            bytes: 1 << 20,
            steps: 1 << 20,
            depth: 32,
            ms: 10000,
        },
    }
}

#[test]
fn only_authenticated_current_programs_receive_documents() {
    for fault in [
        "root",
        "malformed",
        "wrong",
        "signature",
        "generation",
        "revoked",
        "key",
        "binary",
    ] {
        let mut f = Install::new(&[("press", press(), "normal")]);
        let args = ["pack", "install", "press", "--from", "from"];
        match fault {
            "root" | "malformed" | "wrong" => {
                let mut cmd = f.command();
                if fault == "root" {
                    cmd.env_remove("WEAVON_PACK_ROOT_KEY");
                } else {
                    cmd.env(
                        "WEAVON_PACK_ROOT_KEY",
                        if fault == "wrong" {
                            key().public_key().to_string()
                        } else {
                            "bad".into()
                        },
                    );
                }
                let result = cmd.args(args).output().unwrap();
                assert_eq!(result.status.code(), Some(4), "{fault}");
                assert!(!f.work.packs().join("index.signed").exists());
            }
            "signature" => {
                f.work
                    .publish(&serde_json::to_vec(&f.index).unwrap(), &key());
                f.cli(&args, 4);
            }
            _ => {
                f.install("press");
                match fault {
                    "generation" => {
                        f.index["sequence"] = 1.into();
                        f.work
                            .publish(&serde_json::to_vec(&f.index).unwrap(), &f.root);
                        f.cli(&args, 4);
                        f.cli(&["pack", "verify", "press"], 0);
                    }
                    "binary" => {
                        let dir = fs::read_dir(f.work.packs())
                            .unwrap()
                            .map(|e| e.unwrap().path())
                            .find(|p| p.join("bin/weavon-press").is_file())
                            .unwrap();
                        fs::write(dir.join("bin/weavon-press"), b"changed").unwrap();
                    }
                    _ => {
                        f.index["sequence"] = 3.into();
                        if fault == "revoked" {
                            f.index["revoked_packs"] = json!([f.index["packs"][0]["sha256"]]);
                        } else {
                            f.index["revoked_keys"] = json!([KEY_ID]);
                        }
                        f.work.keep(&serde_json::to_vec(&f.index).unwrap(), &f.root);
                    }
                }
                if fault != "generation" {
                    assert_eq!(f.host().call(request(b"input")), Err(Error::UnverifiedPeer));
                }
            }
        }
        assert!(f.events().is_empty(), "{fault}");
    }
}

#[test]
fn handshake_and_job_refusals_are_distinct() {
    for (mode, error, count) in [
        ("operation", Error::UnsupportedOperation, 1),
        ("version", Error::UnverifiedPeer, 1),
        ("protocol", Error::VersionMismatch, 1),
        ("oversized", Error::HeaderLength, 1),
        ("truncated", Error::Truncated, 1),
        ("nested", Error::NestedCall, 1),
        ("nested-reply", Error::NestedCall, 2),
        ("extra", Error::TrailingData, 2),
        ("grant", Error::GrantExceeded, 2),
        ("cancel", Error::PeerFailed(FailCode::Cancelled), 2),
        ("late", Error::Deadline, 2),
    ] {
        let f = Install::new(&[("press", press(), mode)]);
        f.install("press");
        let mut job = request(&[11, 0, 128, 97, 3]);
        if mode == "late" {
            job.grant.ms = 2000;
        }
        assert_eq!(f.host().call(job), Err(error), "{mode}");
        let events = f.events();
        assert_eq!(events.len(), count, "{mode}");
        assert_eq!(events[0][2], 0);
        if count == 2 {
            assert_eq!(events[1][3], hash(job.body));
        }
    }
}

fn stream(dict: &str, bytes: &[u8], coded: bool) -> Vec<u8> {
    let (filter, data) = if coded {
        let mut predictor = vec![0];
        predictor.extend(bytes);
        let mut stage = (0x80000b_u32 | (bytes.len() as u32) << 7).to_le_bytes()[..3].to_vec();
        stage.extend(&predictor);
        stage.push(3);
        let mut raw = String::new();
        for b in stage {
            raw.push_str(&format!("{b:02x}"));
        }
        raw.push('>');
        (
            format!(
                "/Filter [/ASCIIHexDecode /BrotliDecode] /DecodeParms [null << /Predictor 15 /Columns {} >>]",
                bytes.len()
            ),
            raw.into_bytes(),
        )
    } else {
        (String::new(), bytes.to_vec())
    };
    [
        format!("<< {dict} {filter} /Length {} >>\nstream\n", data.len()).as_bytes(),
        &data,
        b"\nendstream",
    ]
    .concat()
}

fn pdf(coded: bool) -> Vec<u8> {
    pdf_with_mapping(coded, None)
}

fn pdf_with_mapping(coded: bool, mapped: Option<&str>) -> Vec<u8> {
    let mut objects = vec![
        b"<< /Type /Catalog /Pages 2 0 R /Metadata 6 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 7 0 R >> /XObject << /Fm 5 0 R >> >> /Contents 4 0 R >>".to_vec(),
        stream("", b"BT /F1 12 Tf 72 700 Td (ALPHA) Tj ET /Fm Do", coded),
        stream("/Type /XObject /Subtype /Form /BBox [0 0 612 792] /Resources << /Font << /F1 7 0 R >> >>", b"BT /F1 12 Tf 72 650 Td (BRAVO) Tj ET", coded),
        stream("/Type /Metadata /Subtype /XML", b"<x:xmpmeta xmlns:x='adobe:ns:meta/'/>", coded),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
    ];
    if let Some(scalar) = mapped {
        objects[6] =
            b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 8 0 R >>".to_vec();
        let cmap = format!(
            "begincmap\n1 begincodespacerange\n<00> <FF>\nendcodespacerange\n2 beginbfchar\n<41> <{scalar}>\n<42> <0042>\nendbfchar\nendcmap"
        );
        objects.push(stream("", cmap.as_bytes(), false));
    }
    document(&objects)
}

fn document(objects: &[Vec<u8>]) -> Vec<u8> {
    let size = objects.len() + 1;
    let mut data = b"%PDF-1.7\n".to_vec();
    let mut xref = format!("xref\n0 {size}\n0000000000 65535 f \n");
    for (i, object) in objects.iter().enumerate() {
        xref.push_str(&format!("{:010} 00000 n \n", data.len()));
        writeln!(data, "{} 0 obj", i + 1).unwrap();
        data.extend(object);
        data.extend(b"\nendobj\n");
    }
    let offset = data.len();
    writeln!(
        data,
        "{xref}trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{offset}\n%%EOF"
    )
    .unwrap();
    data
}

#[test]
fn chained_page_form_and_metadata_use_installed_press() {
    let f = Install::new(&[("press", press(), "normal")]);
    f.install("press");
    assert!(stdout(&f.cli(&["doctor", "pack"], 0)).contains("press 1.0.0"));
    assert!(stdout(&f.cli(&["pack", "list"], 0)).contains("press 1.0.0"));
    f.write("coded.pdf", &pdf(true));
    f.write("plain.pdf", &pdf(false));
    let plain = f.cli(&["plain.pdf", "-t", "plain"], 0);
    assert!(stdout(&plain).contains("ALPHA") && stdout(&plain).contains("BRAVO"));
    let decoded = f.cli(&["coded.pdf", "--strict", "-t", "plain"], 0);
    assert_eq!(decoded.stdout, plain.stdout, "{}", stderr(&decoded));
    let events = f.events();
    assert_eq!(events.len(), 6);
    for chunk in events.as_chunks::<2>().0 {
        assert_eq!(chunk[0][1]["t"], "hello");
        assert_eq!(chunk[1][1]["op"], "pdf.brotli");
        assert!(chunk[1][2].as_u64().unwrap() < 100);
    }
    f.cli(&["check", "coded.pdf", "--checks", "injection"], 0);
    f.cli(
        &["pdf", "verify-redaction", "coded.pdf", "--term", "REMOVED"],
        0,
    );
    for cmd in [vec!["pdf", "redact"], vec!["redact"]] {
        let out = if cmd.len() == 1 { "one.pdf" } else { "two.pdf" };
        f.cli(
            &[&cmd[..], &["coded.pdf", "--term", "ALPHA", "-o", out]].concat(),
            0,
        );
        let reopened = f.cli(&[out, "-t", "plain"], 0);
        assert!(!stdout(&reopened).contains("ALPHA"));
        assert!(stdout(&reopened).contains("BRAVO"));
    }
}

#[test]
fn required_operations_never_publish_with_missing_press() {
    let f = Install::new(&[]);
    let original = pdf(true);
    f.write("coded.pdf", &original);
    for root in [
        None,
        Some("invalid".to_string()),
        Some(f.root.public_key().to_string()),
    ] {
        let usable = root.as_ref().is_some_and(|s| s.len() == 64);
        for args in [
            &["coded.pdf", "--strict", "-t", "plain", "-o", "out.txt"][..],
            &[
                "check",
                "coded.pdf",
                "--checks",
                "injection",
                "--format",
                "json",
            ],
            &["redact", "coded.pdf", "--term", "ALPHA", "-o", "out.pdf"],
            &[
                "pdf",
                "redact",
                "coded.pdf",
                "--term",
                "ALPHA",
                "-o",
                "out.pdf",
            ],
            &["pdf", "verify-redaction", "coded.pdf", "--term", "ALPHA"],
        ] {
            let mut cmd = f.command();
            cmd.env_remove("WEAVON_PACK_ROOT_KEY");
            if let Some(key) = &root {
                cmd.env("WEAVON_PACK_ROOT_KEY", key);
            }
            let output = cmd.args(args).output().unwrap();
            let text = stderr(&output);
            assert_eq!(output.status.code(), Some(4), "{args:?} {text}");
            assert!(
                text.contains(if usable {
                    "E_COMPANION_MISSING"
                } else {
                    "E_PACK_ROOT_MISSING"
                }),
                "{text}"
            );
            assert!(
                text.contains(if usable {
                    "weavon pack install press"
                } else {
                    "weavon doctor pack"
                }),
                "{text}"
            );
            assert!(text.contains("BrotliDecode"), "{text}");
            if args[0] == "check" {
                let json: Value = serde_json::from_slice(&output.stderr).unwrap();
                assert_eq!(json.get("fix").is_some(), usable);
            }
            assert!(output.stdout.is_empty(), "{args:?}");
            for path in ["out.pdf", "out.txt"] {
                assert!(!f.work.path(path).exists());
            }
            assert_eq!(fs::read(f.work.path("coded.pdf")).unwrap(), original);
        }
    }
    f.write("plain.pdf", &pdf(false));
    let batch = f.cli(
        &[
            "check",
            "plain.pdf",
            "coded.pdf",
            "--checks",
            "injection",
            "--format",
            "json",
        ],
        4,
    );
    assert!(batch.stdout.is_empty());
    let results: Value = serde_json::from_slice(&batch.stderr).unwrap();
    assert_eq!(results[1]["code"], "E_COMPANION_MISSING");
    let read = f.cli(&["coded.pdf", "-t", "plain"], 0);
    for object in [4, 5, 6] {
        assert!(
            stderr(&read).contains(&format!("Object {object} 0 R, filter 1")),
            "{}",
            stderr(&read)
        );
    }
}

#[test]
fn malformed_and_exhausted_stages_keep_their_locations() {
    for (mode, cause) in [("normal", "invalid Brotli"), ("limit", "limit")] {
        let f = Install::new(&[("press", press(), mode)]);
        f.install("press");
        let mut bytes = pdf(true);
        if mode == "normal" {
            let offset = bytes.windows(7).position(|w| w == b"stream\n").unwrap() + 7;
            bytes[offset..offset + 2].copy_from_slice(b"ff");
        }
        f.write("bad.pdf", &bytes);
        let out = f.cli(
            &[
                "check",
                "bad.pdf",
                "--checks",
                "injection",
                "--format",
                "json",
            ],
            2,
        );
        let report = stdout(&out);
        assert!(
            report.contains("Object 4 0 R, filter 1 /BrotliDecode") && report.contains(cause),
            "{report}"
        );
        assert_eq!(fs::read(f.work.path("bad.pdf")).unwrap(), bytes);
    }
}

fn proof() -> Value {
    json!({"protocol":"companion-ipc-v1","ops":{"pdf.glyphs":1},
        "glyphs":{"policy_sha256":hash(b"policy"),"references_sha256":hash(b"references")}})
}

fn both(press_mode: &str, proof_mode: &str) -> Install {
    let f = Install::new(&[
        ("press", press(), press_mode),
        ("proof", proof(), proof_mode),
    ]);
    f.install("press");
    f.install("proof");
    f
}

#[test]
fn glyph_replay_redecodes_the_original_stages_and_detects_changed_mappings() {
    let f = both("normal", "normal");
    for spoof in [false, true] {
        let source = pdf_with_mapping(true, Some(if spoof { "0039" } else { "0041" }));
        f.write("doc.pdf", &source);
        let zip = if spoof { "changed.zip" } else { "clean.zip" };
        let out = f.cli(
            &[
                "check",
                "doc.pdf",
                "--checks",
                "glyphs",
                "--format",
                "json",
                "--evidence",
                zip,
            ],
            i32::from(spoof),
        );
        let response: Value = serde_json::from_slice(&out.stdout).unwrap();
        let cert = &response["glyphs"]["glyphs"][0]["certificate"];
        assert_eq!(cert["claim"], "glyph_mapping_evidence");
        assert_eq!(cert["coverage"]["covered"], 1);
        assert_eq!(cert["coverage"]["total"], 2);
        assert_eq!(stdout(&out).contains("GLYPH-MAPPING-MISMATCH"), spoof);
        let before = f.events().len();
        f.cli(&["verify", "evidence", zip], 0);
        let events = f.events();
        let replay = &events[before..];
        assert_eq!(replay.len(), 8);
        assert_eq!(replay[7][1]["op"], "pdf.glyphs");
        assert_eq!(replay[7][3], events[before - 1][3]);
        assert!(replay[7][1]["meta"]["transcript_bytes"].as_u64().unwrap() > 3 * 36);
    }
    let signed = fs::read(f.work.path("clean.zip")).unwrap();
    for peer in ["press", "proof"] {
        let other = Install::new(&[("press", press(), "normal"), ("proof", proof(), "normal")]);
        other.install(peer);
        other.write("clean.zip", &signed);
        let out = other.cli(&["verify", "evidence", "clean.zip"], 4);
        assert!(out.stdout.is_empty());
        assert!(stderr(&out).contains(if peer == "proof" {
            "install press"
        } else {
            "install proof"
        }));
    }
    let other = both("substitute", "normal");
    other.write("clean.zip", &signed);
    other.cli(&["verify", "evidence", "clean.zip"], 1);
}

#[test]
fn proof_requires_explicit_selection_and_a_complete_bound_bundle() {
    let no_peer = Install::new(&[]);
    no_peer.write("doc.pdf", &pdf(false));
    let missing = no_peer.cli(
        &["check", "doc.pdf", "--checks", "glyphs", "--format", "json"],
        4,
    );
    assert!(missing.stdout.is_empty());
    assert!(stderr(&missing).contains("install proof"));
    let untrusted = no_peer
        .command()
        .env_remove("WEAVON_PACK_ROOT_KEY")
        .args(["check", "doc.pdf", "--checks", "glyphs", "--format", "json"])
        .output()
        .unwrap();
    assert_eq!(untrusted.status.code(), Some(4));
    assert!(untrusted.stdout.is_empty());
    let record: Value = serde_json::from_slice(&untrusted.stderr).unwrap();
    assert_eq!(record["code"], "E_PACK_ROOT_MISSING");
    assert!(record.get("fix").is_none());
    let core = no_peer.cli(&["check", "injection", "doc.pdf"], 0);
    assert!(stderr(&core).contains("glyph checks omitted"));
    let all = no_peer.cli(
        &["check", "doc.pdf", "--checks", "all", "--fail-on", "never"],
        0,
    );
    assert!(stderr(&all).contains("glyph checks omitted"));
    assert!(no_peer.events().is_empty());
    for mode in [
        "verdict", "distance", "coverage", "profile", "pin", "mapping", "foreign", "digest",
    ] {
        let f = Install::new(&[("proof", proof(), mode)]);
        f.install("proof");
        f.write("doc.pdf", &pdf(false));
        let refused = f.cli(
            &[
                "check",
                "doc.pdf",
                "--checks",
                "glyphs",
                "--format",
                "json",
                "--evidence",
                "out.zip",
            ],
            2,
        );
        assert!(stdout(&refused).contains("E_GLYPH_EVIDENCE"), "{mode}");
        assert!(!f.work.path("out.zip").exists());
    }
}

fn closure(extra: bool) -> (String, Vec<u8>) {
    let members = [
        ("entry", b"local schema".as_slice()),
        ("rules", b"local rules"),
    ];
    let map = json!({"entry":hash(members[0].1),"rules":hash(members[1].1)}).to_string();
    let mut records = vec![map.as_bytes(), members[0].1, members[1].1];
    if extra {
        records.push(b"extra");
    }
    records.sort_by_key(|bytes| hash(bytes));
    let mut bytes = Vec::new();
    for record in records {
        bytes.extend_from_slice(Sha256Digest::of(record).as_bytes());
        bytes.extend_from_slice(&(record.len() as u32).to_le_bytes());
        bytes.extend_from_slice(record);
    }
    (hash(map.as_bytes()), bytes)
}

fn invoice_spec(edition: &str, profile: &str, date: &str, extra: bool) -> (Value, Vec<u8>) {
    let (published, effective, syntax) = match edition {
        "EN16931-1.3.17" => ("2026-10-12", "2026-10-12", "UblInvoice"),
        "XRechnung-3.0.2/KoSIT-2026-08-31" => ("2026-08-31", "2026-08-31", "CiiD16B"),
        _ => ("2026-12-08", "2027-01-04", "CiiD25A1"),
    };
    let (sha, body) = closure(extra);
    (
        json!({"protocol":"companion-ipc-v1","ops":{"invoice.xml":1},"invoice":{
            "edition":edition,"profile":profile,"scenario":"fixture","policy_date":date,
            "published":published,"applies_from":effective,"engine_build":null,"syntax":syntax,
            "stages":[{"member":"entry"},{"member":"rules","phase":"test"}],
            "closure_bytes":body.len(),"closure_sha256":sha
        }}),
        body,
    )
}

const XR: &str = "XRechnung-3.0.2/KoSIT-2026-08-31";

fn invoice_install(spec: Value, suffix: &[u8], mode: &str) -> Install {
    let f = Install::new(&[("press", spec, mode)]);
    f.install("press");
    f.write("closure.bin", suffix);
    f.write("invoice.xml", b"<Invoice/>");
    f
}

#[test]
fn invoice_uses_local_members_and_preserves_information_when_rules_fail() {
    let (spec, suffix) = invoice_spec(XR, "XRECHNUNG", "2026-08-31", false);
    let f = invoice_install(spec, &suffix, "normal");
    f.cli(&["pack", "import", "."], 0);
    assert!(f.events().is_empty());
    for (input, expected) in [
        (b"<Invoice/>".as_slice(), 0),
        (b"<Invoice>error</Invoice>", 1),
    ] {
        f.write("invoice.xml", input);
        let out = f.cli(
            &[
                "check",
                "invoice.xml",
                "--for",
                "fixture",
                "--format",
                "json",
            ],
            expected,
        );
        let value: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(value["invoice"]["xml_sha256"], hash(input));
        assert_eq!(value["invoice"]["closure_sha256"], closure(false).0);
        for rule in ["CII-SR-475", "CII-SR-476"] {
            assert!(stdout(&out).contains(rule));
        }
        for rule in ["CII-SR-465", "CII-SR-466"] {
            assert_eq!(stdout(&out).contains(rule), expected == 1);
        }
        let event = f.events().pop().unwrap();
        assert_eq!(event[3], hash(&[input, &suffix].concat()));
    }
    f.write(
        "invoice.xml",
        b"<!DOCTYPE invoice SYSTEM 'urn:external'><Invoice/>",
    );
    let unsafe_xml = f.cli(&["check", "invoice", "invoice.xml", "--format", "json"], 2);
    assert!(stdout(&unsafe_xml).contains("E_XML_UNSAFE"));
    f.write("invoice.xml", b"<Invoice>wrong-profile</Invoice>");
    assert!(
        stdout(&f.cli(&["check", "invoice", "invoice.xml", "--format", "json"], 1))
            .contains("FX-PROFILE-MISMATCH")
    );
}

#[test]
fn invoice_binds_every_edition_profile_and_effective_date() {
    for edition in ["Factur-X-1.10", "ZUGFeRD-2.6", "EN16931-1.3.17"] {
        for profile in ["MINIMUM", "BASIC WL", "BASIC", "EN 16931", "EXTENDED"] {
            if edition == "EN16931-1.3.17" && profile != "EN 16931" {
                continue;
            }
            let (spec, suffix) = invoice_spec(edition, profile, "2027-01-04", false);
            let f = invoice_install(spec, &suffix, "normal");
            f.cli(
                &[
                    "check",
                    "invoice",
                    "invoice.xml",
                    "--closure",
                    "closure.bin",
                ],
                0,
            );
            assert_eq!(f.events().len(), 2);
        }
    }
    for date in ["2026-12-07", "2026-12-08", "2027-01-03"] {
        let (spec, suffix) = invoice_spec("Factur-X-1.10", "BASIC", date, false);
        let f = invoice_install(spec, &suffix, "normal");
        let out = f.cli(
            &[
                "check",
                "invoice",
                "invoice.xml",
                "--closure",
                "closure.bin",
                "--format",
                "json",
            ],
            2,
        );
        assert!(stdout(&out).contains("E_FOR_UPSTREAM_MISMATCH"));
        assert!(f.events().is_empty());
    }
}

#[test]
fn invoice_refuses_missing_extra_or_changed_rules_before_launch() {
    for mode in [
        "missing", "extra", "changed", "digest", "scenario", "oversize", "sandbox",
    ] {
        let (mut spec, mut suffix) = invoice_spec(XR, "XRECHNUNG", "2026-12-25", mode == "extra");
        let mut args = vec![
            "check",
            "invoice",
            "invoice.xml",
            "--closure",
            "closure.bin",
            "--format",
            "json",
        ];
        match mode {
            "missing" => {
                suffix.pop();
            }
            "changed" => suffix[37] ^= 1,
            "digest" => spec["invoice"]["closure_sha256"] = hash(b"wrong").into(),
            "scenario" => args.extend(["--for", "wrong"]),
            "sandbox" => args.push("--sandbox"),
            _ => {}
        }
        let f = invoice_install(spec, &suffix, "normal");
        if mode == "oversize" {
            fs::File::create(f.work.path("invoice.xml"))
                .unwrap()
                .set_len((16 << 20) + 1)
                .unwrap();
        }
        let out = f.cli(&args, if mode == "sandbox" { 4 } else { 2 });
        if mode == "sandbox" {
            assert!(out.stdout.is_empty());
        } else {
            assert!(
                stdout(&out).contains(if mode == "oversize" {
                    "E_XML_UNSAFE"
                } else {
                    "E_FOR_UPSTREAM_MISMATCH"
                }),
                "{mode}"
            );
        }
        assert!(f.events().is_empty(), "{mode}");
    }
}

#[test]
fn invoice_rejects_stale_result_fields_and_changed_severities() {
    for mode in [
        "stages",
        "severity",
        "digest",
        "stale-edition",
        "stale-scenario",
        "stale-xml_sha256",
        "stale-xmp_sha256",
        "stale-outer_sha256",
        "stale-profile",
        "stale-syntax",
        "stale-engine_build",
        "stale-policy_date",
        "stale-closure_sha256",
        "stale-published",
        "stale-applies_from",
    ] {
        let (spec, suffix) = invoice_spec(XR, "XRECHNUNG", "2026-12-25", false);
        let f = invoice_install(spec, &suffix, mode);
        let out = f.cli(
            &[
                "check",
                "invoice",
                "invoice.xml",
                "--closure",
                "closure.bin",
                "--format",
                "json",
            ],
            2,
        );
        assert!(stdout(&out).contains("E_FOR_UPSTREAM_MISMATCH"), "{mode}");
        assert_eq!(f.events().len(), 2, "{mode}");
    }
}

#[test]
fn visible_glyphs_without_a_text_map_cannot_verify_even_without_proof() {
    let f = Install::new(&[]);
    for (mode, codes, expected) in [
        (0, "004100420043", 4),
        (3, "004100420043", 0),
        (7, "004100420043", 0),
        (0, "0041004100410041", 0),
    ] {
        let text = format!("BT /F1 12 Tf {mode} Tr 72 700 Td <{codes}> Tj ET");
        let source = document(&[
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>".to_vec(),
            stream("",text.as_bytes(),false),
            b"<< /Type /Font /Subtype /Type0 /BaseFont /Missing /Encoding /Identity-H /DescendantFonts [6 0 R] >>".to_vec(),
            b"<< /Type /Font /Subtype /CIDFontType2 /BaseFont /Missing /DW 500 >>".to_vec(),
        ]);
        f.write("nomap.pdf", &source);
        let output = f.cli(
            &["pdf", "verify-redaction", "nomap.pdf", "--term", "absent"],
            expected,
        );
        if expected == 4 {
            assert!(
                stderr(&output).contains("3 visible glyphs"),
                "{}",
                stderr(&output)
            );
            assert!(output.stdout.is_empty());
        }
    }
    assert!(f.events().is_empty());
}

#[test]
fn embedded_invoice_binds_outer_bytes_and_checks_the_xmp_profile() {
    let (spec, suffix) = invoice_spec("Factur-X-1.10", "BASIC", "2027-01-04", false);
    let f = invoice_install(spec, &suffix, "normal");
    for (level, expected) in [("BASIC", 0), ("EXTENDED", 1)] {
        let packet = format!(
            r#"<x:xmpmeta xmlns:x="adobe:ns:meta/"><rdf:RDF xmlns:rdf="http://www.w3.org/1999/02/22-rdf-syntax-ns#"><rdf:Description rdf:about="" xmlns:fx="urn:factur-x:pdfa:CrossIndustryDocument:invoice:1p0#"><fx:ConformanceLevel>{level}</fx:ConformanceLevel></rdf:Description></rdf:RDF></x:xmpmeta>"#
        );
        let container = document(&[
            b"<< /Type /Catalog /Pages 2 0 R /Metadata 4 0 R /AF [5 0 R] >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] >>".to_vec(),
            stream("/Type /Metadata /Subtype /XML", packet.as_bytes(), false),
            b"<< /Type /Filespec /F (factur-x.xml) /AFRelationship /Data /EF << /F 6 0 R >> >>"
                .to_vec(),
            stream("/Type /EmbeddedFile", b"<Invoice/>", false),
        ]);
        f.write("invoice.pdf", &container);
        let out = f.cli(
            &[
                "check",
                "invoice",
                "invoice.pdf",
                "--closure",
                "closure.bin",
                "--format",
                "json",
            ],
            expected,
        );
        let value: Value = serde_json::from_slice(&out.stdout).unwrap();
        assert_eq!(value["invoice"]["outer_sha256"], hash(&container));
        assert_eq!(value["invoice"]["xmp_sha256"], hash(packet.as_bytes()));
        assert_eq!(stdout(&out).contains("FX-PROFILE-MISMATCH"), expected == 1);
        assert_eq!(
            f.events().pop().unwrap()[3],
            hash(&[b"<Invoice/>".as_slice(), &suffix].concat())
        );
    }
}

#[test]
fn duplicate_reordered_and_foreign_transcripts_cannot_reach_proof() {
    use weavon_companion_ipc::Digest32;
    let f = both("normal", "normal");
    let coded = [11, 0, 128, 97, 3];
    let key = *Sha256Digest::of(&coded).as_bytes();
    let foreign = [255; 32];
    let record = |hash: &[u8], byte: u8| [hash, &1_u32.to_le_bytes(), &[byte]].concat();
    let first = record(&key, 97);
    let extra = record(&foreign, 98);
    for (suffix, error) in [
        ([&first[..], &first].concat(), Error::DuplicateKey),
        ([&extra[..], &first].concat(), Error::OutOfOrder),
        ([&first[..], &extra].concat(), Error::ForeignRecord),
        (record(&key, 98), Error::ReplayMismatch),
    ] {
        let body = [&pdf(false)[..], &suffix].concat();
        let mut job = request(&body);
        job.meta = JobMeta::PdfGlyphs {
            policy_sha256: Digest32::from_hex(&hash(b"policy")).unwrap(),
            references_sha256: Digest32::from_hex(&hash(b"references")).unwrap(),
            transcript_bytes: suffix.len() as u64,
        };
        assert_eq!(f.host().glyphs(job, &[(&coded, 1)]), Err(error));
        assert!(f.events().iter().all(|row| row[0] == "press"));
    }
    assert_eq!(f.events().len(), 2);
}

#[test]
fn signed_method_set_binds_each_press_reply_to_its_own_input() {
    use weavon_companion_ipc::Digest32;
    let digest = Digest32::from_hex(&hash(b"revision")).unwrap();
    let methods = [
        JobMeta::CurrentConsolidate {
            as_of: "2027-01-04",
        },
        JobMeta::ChartExtract { panel: 2 },
        JobMeta::ReportRollover {
            period: "Q4",
            workbook_sha256: digest,
        },
        JobMeta::IxbrlCheck {
            relations_sha256: digest,
        },
        JobMeta::XlsxCalculate {
            changes_sha256: digest,
            date_system: 1904,
        },
    ];
    let mut spec = press();
    for meta in methods {
        spec["ops"][meta.operation().name()] = 1.into();
    }
    for mode in ["normal", "digest"] {
        let f = Install::new(&[("press", spec.clone(), mode)]);
        f.install("press");
        for meta in methods {
            let op = meta.operation().name();
            let job = Request {
                meta,
                ..request(op.as_bytes())
            };
            let response = f.host().call(job);
            if mode == "digest" {
                assert_eq!(response, Err(Error::DigestMismatch));
            } else {
                let value: Value = serde_json::from_slice(&response.unwrap()).unwrap();
                assert_eq!(value["op"], op);
                assert_eq!(value["input_sha256"], hash(job.body));
            }
        }
        assert_eq!(f.events().len(), 10);
    }
}

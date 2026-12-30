//! Handshake, grants and operation contracts.

use Sender::{Companion, Host};
use weavon_base::{
    Fuel,
    hash::{Digest32, Sha256},
};
use weavon_companion_ipc::{
    Error, Frame, FrameDecoder, Result, encode_frame, protocol::*, records::InvoiceMeta,
};

const HELLO: &str = r#"{"t":"hello","protocol":"companion-ipc-v1","core":"0.4.0","ops":{"pdf.brotli":1,"invoice.xml":1}}"#;
const READY: &str = r#"{"t":"ready","protocol":"companion-ipc-v1","name":"press","version":"0.4.0","ops":{"pdf.brotli":1,"invoice.xml":1}}"#;
const JOB: &str = r#"{"t":"job","id":1,"op":"pdf.brotli","schema":1,"max_out":4,"bytes":20,"steps":30,"depth":2,"ms":50,"meta":{}}"#;
const DONE: &str = r#"{"t":"done","id":1,"bytes_used":20,"steps_used":30}"#;
const FAIL: &str = r#"{"t":"fail","id":1,"code":"limit"}"#;
const OPS: &[Operation] = &[Operation::InvoiceXml, Operation::PdfBrotli];
const ID: Identity<'static> = Identity {
    peer: Peer::Press,
    version: "0.4.0",
    generation: 17,
    executable_sha256: Digest32::from_bytes([1; 32]),
};
const VERIFIED: Installation<'static> = Installation {
    actual: ID,
    signature_valid: true,
    revoked: false,
    host_version_supported: true,
};
const GRANT: Grant = Grant {
    max_out: 4,
    bytes: 20,
    steps: 30,
    depth: 2,
    ms: 50,
};

fn message(header: &str, body: &[u8]) -> Result<Frame<Vec<u8>>> {
    let mut fuel = Fuel::new(65536, 65536, 10);
    let wire = encode_frame(header.as_bytes(), body, 4096, &mut fuel)?;
    let mut decoder = FrameDecoder::new(4096, &mut fuel);
    decoder.feed(&wire)?;
    decoder.finish()
}

fn start() -> Result<Session<'static>> {
    Session::new("0.4.0", ID, OPS, VERIFIED)
}

fn connected() -> Result<Session<'static>> {
    let mut s = start()?;
    assert_eq!(s.body_grant(Host, 1000), 0);
    assert_eq!(s.accept(Host, &message(HELLO, &[])?)?, Message::Hello);
    assert_eq!(s.body_grant(Host, 1000), 0);
    assert_eq!(s.accept(Companion, &message(READY, &[])?)?, Message::Ready);
    assert_eq!(s.body_grant(Host, 1000), 1000);
    Ok(s)
}

fn running() -> Result<Session<'static>> {
    let mut s = connected()?;
    assert_eq!(
        s.accept(Host, &message(JOB, b"abc")?)?,
        Message::Job {
            id: 1,
            grant: GRANT,
            meta: JobMeta::PdfBrotli
        }
    );
    Ok(s)
}

#[test]
fn hello_rejects_core_values_that_cannot_be_quoted() {
    for core in ["a\"b", "a\\b", "\n", "\u{7f}"] {
        assert_eq!(
            Session::new(core, ID, OPS, VERIFIED).err(),
            Some(Error::InvalidName)
        );
    }
}

#[test]
fn independent_installation_checks_precede_handshake() {
    let open = |installed| Session::new("0.4.0", ID, OPS, installed);
    for actual in [
        Identity {
            peer: Peer::Proof,
            ..ID
        },
        Identity {
            version: "0.4.1",
            ..ID
        },
        Identity {
            generation: 16,
            ..ID
        },
        Identity {
            executable_sha256: Sha256::digest(b"substitute"),
            ..ID
        },
    ] {
        assert_eq!(
            open(Installation { actual, ..VERIFIED }).err(),
            Some(Error::UnverifiedPeer)
        );
    }
    for installed in [
        Installation {
            signature_valid: false,
            ..VERIFIED
        },
        Installation {
            revoked: true,
            ..VERIFIED
        },
    ] {
        assert_eq!(open(installed).err(), Some(Error::UnverifiedPeer));
    }
    assert_eq!(
        open(Installation {
            host_version_supported: false,
            ..VERIFIED
        })
        .err(),
        Some(Error::VersionMismatch)
    );
    for ops in [
        &[][..],
        &[Operation::PdfBrotli, Operation::PdfBrotli],
        &[Operation::PdfGlyphs],
    ] {
        assert_eq!(
            Session::new("0.4.0", ID, ops, VERIFIED).err(),
            Some(Error::UnsupportedOperation)
        );
    }
}

#[test]
fn handshake_requires_matching_identity_protocol_and_exact_operations() -> Result<()> {
    let hello = message(HELLO, &[])?;
    assert_eq!(
        start()?.accept(Companion, &hello),
        Err(Error::UnexpectedMessage)
    );
    assert_eq!(
        start()?.accept(Host, &message(HELLO, b"a")?),
        Err(Error::InvalidMessage)
    );
    for changed in [HELLO.replace("v1", "v2"), HELLO.replace("0.4.0", "0.3.0")] {
        assert_eq!(
            start()?.accept(Host, &message(&changed, &[])?),
            Err(Error::VersionMismatch)
        );
    }
    for (header, err) in [
        (READY.replace("press", "proof"), Error::UnverifiedPeer),
        (READY.replace("0.4.0", "0.3.0"), Error::UnverifiedPeer),
        (READY.replace("v1", "v2"), Error::VersionMismatch),
        (
            READY.replace("invoice.xml", "pdf.glyphs"),
            Error::UnsupportedOperation,
        ),
        (
            READY.replace("invoice.xml", "forged"),
            Error::UnsupportedOperation,
        ),
        (
            READY.replace("}}", r#"},"signature_valid":true}"#),
            Error::InvalidMessage,
        ),
        (READY.replace("ready", "unknown"), Error::UnknownKind),
    ] {
        let mut s = start()?;
        s.accept(Host, &hello)?;
        assert_eq!(s.accept(Companion, &message(&header, &[])?), Err(err));
        assert_eq!(
            s.accept(Companion, &message(READY, &[])?),
            Err(Error::UnexpectedMessage)
        );
        assert_eq!(s.body_grant(Host, 4096), 0);
    }
    let mut s = start()?;
    s.accept(Host, &hello)?;
    assert_eq!(
        s.accept(Companion, &message(READY, b"body")?),
        Err(Error::InvalidMessage)
    );
    Ok(())
}

#[test]
fn no_early_job_or_nested_requests() -> Result<()> {
    let job = message(JOB, b"data")?;
    assert_eq!(start()?.accept(Host, &job), Err(Error::UnexpectedMessage));
    let mut s = start()?;
    s.accept(Host, &message(HELLO, &[])?)?;
    assert_eq!(s.accept(Host, &job), Err(Error::UnexpectedMessage));
    assert_eq!(connected()?.accept(Companion, &job), Err(Error::NestedCall));
    for sender in [Host, Companion] {
        let mut s = running()?;
        assert_eq!(s.accept(sender, &job), Err(Error::NestedCall));
        assert_eq!(s.finish(true), Err(Error::UncleanExit));
    }
    Ok(())
}

#[test]
fn matching_replies_and_monotonic_ids() -> Result<()> {
    let mut s = running()?;
    assert_eq!(s.body_grant(Companion, 100), 4);
    assert_eq!(s.body_grant(Companion, 2), 2);
    assert_eq!(s.body_grant(Host, 100), 0);
    let done = message(DONE, b"abcd")?;
    assert_eq!(
        s.accept(Companion, &done)?,
        Message::Done {
            id: 1,
            bytes_used: 20,
            steps_used: 30
        }
    );
    s.accept(Host, &message(&JOB.replace("id\":1", "id\":2"), b"next")?)?;
    s.accept(Companion, &message(&DONE.replace("id\":1", "id\":2"), b"")?)?;
    s.finish(true)?;
    let mut replay = running()?;
    replay.accept(Companion, &done)?;
    assert_eq!(
        replay.accept(Host, &message(JOB, b"")?),
        Err(Error::InvalidId)
    );
    let mut duplicate = running()?;
    duplicate.accept(Companion, &done)?;
    assert_eq!(
        duplicate.accept(Companion, &done),
        Err(Error::UnexpectedMessage)
    );
    assert_eq!(running()?.finish(true), Err(Error::UncleanExit));
    assert_eq!(connected()?.finish(false), Err(Error::UncleanExit));
    Ok(())
}

#[test]
fn invalid_grants_and_counter_overruns() -> Result<()> {
    for (job, err) in [
        (
            JOB.replace("depth\":2", "depth\":65536"),
            Error::InvalidGrant,
        ),
        (JOB.replace("ms\":50", "ms\":0"), Error::InvalidGrant),
        (
            JOB.replace("steps\":30", "steps\":1.0"),
            Error::InvalidMessage,
        ),
        (
            JOB.replace("steps\":30", "steps\":1e1"),
            Error::InvalidMessage,
        ),
        (
            JOB.replace("steps\":30", "steps\":18446744073709551616"),
            Error::InvalidMessage,
        ),
        (
            JOB.replace("steps\":30", "steps\":-1"),
            Error::InvalidMessage,
        ),
        (JOB.replace("id\":1", "id\":0"), Error::InvalidId),
        (
            JOB.replace("pdf.brotli", "pdf.glyphs"),
            Error::UnsupportedOperation,
        ),
        (JOB.replace("{}", r#"{"path":"/x"}"#), Error::InvalidMessage),
    ] {
        assert_eq!(connected()?.accept(Host, &message(&job, b"")?), Err(err));
    }
    for changed in [DONE.replace("20", "21"), DONE.replace("30", "31")] {
        assert_eq!(
            running()?.accept(Companion, &message(&changed, b"")?),
            Err(Error::GrantExceeded)
        );
    }
    assert_eq!(
        running()?.accept(Companion, &message(DONE, b"abcde")?),
        Err(Error::GrantExceeded)
    );
    assert_eq!(
        running()?.accept(Companion, &message(&DONE.replace("id\":1", "id\":2"), b"")?),
        Err(Error::InvalidId)
    );
    Ok(())
}

#[test]
fn failed_jobs_debit_the_whole_grant() -> Result<()> {
    let mut s = running()?;
    assert_eq!(
        s.accept(Companion, &message(FAIL, &[])?)?,
        Message::Fail {
            id: 1,
            code: FailCode::Limit,
            debit: GRANT
        }
    );
    assert_eq!(s.body_grant(Host, 100), 0);
    s.finish(true)?;
    assert_eq!(
        running()?.accept(Companion, &message(FAIL, b"child text")?),
        Err(Error::InvalidMessage)
    );
    assert_eq!(
        running()?.accept(Companion, &message(&FAIL.replace("limit", "other"), b"")?),
        Err(Error::InvalidMessage)
    );
    Ok(())
}

#[test]
fn typed_suffix_metadata_matches_operation() -> Result<()> {
    let key = Sha256::digest(b"map");
    let invoice = JOB.replace("pdf.brotli", "invoice.xml").replace(
        "{}",
        &format!(r#"{{"scenario":"ubl","closure_bytes":36,"closure_sha256":"{key}"}}"#),
    );
    assert_eq!(
        connected()?.accept(Host, &message(&invoice, &[1; 40])?),
        Err(Error::BodyLimit)
    );
    let invoice = invoice.replace(r#""bytes":20"#, r#""bytes":40"#);
    let frame = message(&invoice, &[1; 40])?;
    assert_eq!(
        connected()?.accept(Host, &frame)?,
        Message::Job {
            id: 1,
            grant: Grant { bytes: 40, ..GRANT },
            meta: JobMeta::InvoiceXml(InvoiceMeta {
                scenario: "ubl",
                closure_bytes: 36,
                closure_sha256: key
            })
        }
    );
    assert_eq!(
        connected()?.accept(Host, &message(&invoice, b"short")?),
        Err(Error::BodyLimit)
    );
    let proof = Identity {
        peer: Peer::Proof,
        ..ID
    };
    let mut s = Session::new(
        "0.4.0",
        proof,
        &[Operation::PdfGlyphs],
        Installation {
            actual: proof,
            ..VERIFIED
        },
    )?;
    s.accept(Host, &message(&s.hello(), &[])?)?;
    let ready = READY
        .replace("press", "proof")
        .replace(r#"pdf.brotli":1,"invoice.xml"#, "pdf.glyphs");
    s.accept(Companion, &message(&ready, &[])?)?;
    let glyphs = JOB.replace("pdf.brotli", "pdf.glyphs").replace(
        "{}",
        &format!(r#"{{"policy_sha256":"{key}","references_sha256":"{key}","transcript_bytes":0}}"#),
    );
    assert_eq!(
        s.accept(Host, &message(&glyphs, b"%PDF")?)?,
        Message::Job {
            id: 1,
            grant: GRANT,
            meta: JobMeta::PdfGlyphs {
                policy_sha256: key,
                references_sha256: key,
                transcript_bytes: 0
            }
        }
    );
    Ok(())
}

#[test]
fn only_a_valid_trusted_root_makes_the_fix_actionable() {
    for validation in [Err("malformed key"), Err("absent key"), Ok(())] {
        let d = missing_companion(Peer::Press, validation.is_ok());
        assert_eq!(d.exit as u8, 4);
        if validation.is_ok() {
            assert_eq!(d.code, "E_COMPANION_MISSING");
            assert_eq!(d.fix, Some("Fix: weavon pack install press"));
            assert_eq!(d.guidance, None);
        } else {
            assert_eq!(d.code, "E_PACK_ROOT_MISSING");
            assert_eq!(d.fix, None);
            assert_eq!(d.guidance, Some("weavon doctor pack"));
        }
    }
}

#[test]
fn exit_priority_is_order_independent() {
    use Exit::*;
    for a in [Clean, Finding, Incomplete, RequiredCompanion] {
        for b in [Clean, Finding, Incomplete, RequiredCompanion] {
            assert_eq!(a.combine(b) as u8, (a as u8).max(b as u8));
        }
    }
    assert_eq!(Finding.combine(Incomplete) as u8, 2);
    assert_eq!(
        Incomplete.combine(RequiredCompanion).combine(Finding) as u8,
        4
    );
}

#[test]
fn each_schema_binds_the_peer_grant_and_result() -> Result<()> {
    use weavon_companion_ipc::{Request, schema::descriptor};
    let key = Sha256::digest(b"input");
    for (meta, rows) in [
        (JobMeta::PdfBrotli, ""),
        (
            JobMeta::PdfGlyphs {
                policy_sha256: key,
                references_sha256: key,
                transcript_bytes: 0,
            },
            "glyphs",
        ),
        (
            JobMeta::InvoiceXml(InvoiceMeta {
                scenario: "ubl",
                closure_sha256: key,
                closure_bytes: 1,
            }),
            "findings",
        ),
        (
            JobMeta::CurrentConsolidate {
                as_of: "2026-01-01",
            },
            "amendments",
        ),
        (JobMeta::ChartExtract { panel: 2 }, "panels"),
        (
            JobMeta::ReportRollover {
                period: "Q4",
                workbook_sha256: key,
            },
            "edits",
        ),
        (
            JobMeta::IxbrlCheck {
                relations_sha256: key,
            },
            "relationships",
        ),
        (
            JobMeta::XlsxCalculate {
                changes_sha256: key,
                date_system: 1904,
            },
            "cells",
        ),
    ] {
        let op = meta.operation();
        let who = op.owner();
        let other = if who == Peer::Press {
            Peer::Proof
        } else {
            Peer::Press
        };
        let name = op.name();
        let desc = format!(r#"{{"protocol":"companion-ipc-v1","ops":{{"{name}":1}}}}"#);
        assert_eq!(descriptor(who, desc.as_bytes())?, [op]);
        assert_eq!(
            descriptor(other, desc.as_bytes()),
            Err(Error::UnsupportedOperation)
        );
        let id = Identity { peer: who, ..ID };
        let ops = [op];
        let start = || {
            let mut s = Session::new(
                "0.4.0",
                id,
                &ops,
                Installation {
                    actual: id,
                    ..VERIFIED
                },
            )?;
            s.accept(Host, &message(&s.hello(), b"")?)?;
            Ok::<_, Error>(s)
        };
        let ready = format!(
            r#"{{"t":"ready","protocol":"companion-ipc-v1","name":"{}","version":"0.4.0","ops":{{"{name}":1}}}}"#,
            who.name()
        );
        assert_eq!(
            start()?.accept(Companion, &message(&ready.replace(":1}", ":2}"), b"")?),
            Err(Error::VersionMismatch)
        );
        let connected = || {
            let mut s = start()?;
            s.accept(Companion, &message(&ready, b"")?)?;
            Ok::<_, Error>(s)
        };
        let grant = Grant {
            max_out: 4096,
            steps: 65536,
            bytes: 65536,
            depth: 8,
            ..GRANT
        };
        let request = Request {
            meta,
            body: b"input",
            grant,
        };
        let header = request.header()?;
        if let JobMeta::CurrentConsolidate { as_of } = meta {
            for date in [
                "9999-99-99",
                "2025-02-29",
                "1900-02-29",
                "2025-04-31",
                "2025-01-00",
                "2025-00-31",
                "2025-13-01",
                "2025-1-01",
            ] {
                let frame = message(&header.replace(as_of, date), request.body)?;
                assert_eq!(
                    connected()?.accept(Host, &frame),
                    Err(Error::InvalidMessage),
                    "{date}"
                );
            }
            for date in ["2024-02-29", "2000-02-29", "2025-04-30", "9999-12-31"] {
                let frame = message(&header.replace(as_of, date), request.body)?;
                connected()?.accept(Host, &frame)?;
            }
        }
        let invalid = header.replace(r#""schema":1"#, r#""schema":2"#);
        assert_eq!(
            connected()?.accept(Host, &message(&invalid, request.body)?),
            Err(Error::VersionMismatch)
        );
        let excessive = header.replace("4096", &(op.limits().1 + 1).to_string());
        assert_eq!(
            connected()?.accept(Host, &message(&excessive, request.body)?),
            Err(Error::InvalidGrant)
        );
        let running = || {
            let mut s = connected()?;
            let frame = message(&header, request.body)?;
            assert_eq!(s.accept(Host, &frame)?, Message::Job { id: 1, meta, grant });
            Ok::<_, Error>(s)
        };
        let result = format!(r#"{{"op":"{name}","schema":1,"input_sha256":"{key}","{rows}":[]}}"#);
        if !rows.is_empty() {
            for bad in [
                result.replace(rows, "unknown"),
                result.replace(&key.to_string(), &Sha256::digest(b"other").to_string()),
                result.replace("[]", "[true]"),
            ] {
                assert!(
                    running()?
                        .accept(Companion, &message(DONE, bad.as_bytes())?)
                        .is_err()
                );
            }
        }
        let mut s = running()?;
        s.accept(Companion, &message(DONE, result.as_bytes())?)?;
        s.finish(true)?;
    }
    Ok(())
}

#[test]
fn glyph_verify_rejects_malformed_occurrence_ids() -> Result<()> {
    use weavon_companion_ipc::glyph;

    let pdf = b"%PDF-1.7\n";
    let policy = b"policy";
    let refs = b"references";
    let pins = (Sha256::digest(policy), Sha256::digest(refs));
    let outline = Sha256::digest(b"outline");

    let build = |id0: &str, id1: &str, finding_id: Option<&str>| {
        let inventory = format!(
            r#"[{{"occurrence_id":"{id0}","code":"41","text":"A"}},{{"occurrence_id":"{id1}","code":"42","text":"B"}}]"#
        );
        let source_pdf = Sha256::digest(pdf);
        let inv_hash = Sha256::digest(inventory.as_bytes());
        let evidence = format!(
            r#"{{"schema":"weavon.glyph_evidence","schema_version":"1.0","source_pdf":"{source_pdf}","text_show_inventory":"{inv_hash}","references":"{}","normalization":"{}","glyphs":[{{"outline_sha256":"{outline}","distances":[[0,1,2,3]]}}],"occurrences":[{{"occurrence_id":"{id0}","glyph":0}},{{"occurrence_id":"{id1}","unavailable":"type3_font"}}]}}"#,
            pins.1, pins.0
        );
        let ev_hash = Sha256::digest(evidence.as_bytes());
        let tree_hash = Sha256::digest(format!(r#"{{"source_pdf":"{source_pdf}"}}"#).as_bytes());
        let findings = match finding_id {
            Some(fid) => {
                format!(r#"[{{"rule":"GLYPH-MAPPING-MISMATCH","occurrence_id":"{fid}"}}]"#)
            }
            None => String::from("[]"),
        };
        let inputs = format!(
            r#"[{{"artifact_id":"source_pdf","role":"source_pdf","byte_size":{},"digest_sha256":"{source_pdf}"}},{{"artifact_id":"text_show_inventory","role":"text_show_inventory","byte_size":{},"digest_sha256":"{inv_hash}"}},{{"artifact_id":"references","role":"references","byte_size":{},"digest_sha256":"{}"}},{{"artifact_id":"normalization","role":"normalization","byte_size":{},"digest_sha256":"{}"}}]"#,
            pdf.len(),
            inventory.len(),
            refs.len(),
            pins.1,
            policy.len(),
            pins.0
        );
        let output = format!(
            r#"{{"artifact_id":"glyph_evidence","role":"glyph_evidence","byte_size":{},"digest_sha256":"{ev_hash}"}}"#,
            evidence.len()
        );
        let bound = format!(
            r#"[{{"label":"source_pdf","digest_sha256":"{source_pdf}"}},{{"label":"text_show_inventory","digest_sha256":"{inv_hash}"}},{{"label":"references","digest_sha256":"{}"}},{{"label":"normalization","digest_sha256":"{}"}},{{"label":"glyph_evidence","digest_sha256":"{ev_hash}"}}]"#,
            pins.1, pins.0
        );
        format!(
            r#"{{"glyphs":[{{"certificate":{{"schema":"weavon.certificate","schema_version":"1.1","certificate_id":"cert_test","claim":"glyph_mapping_evidence","producer":"fixture","checker_version":"1.0.0","inputs":{inputs},"output":{output},"evidence":{{"kind":"digest_binding","proof_profile":"pdf.glyph-v1","artifact_schema":"weavon.glyph_evidence","artifact_bytes":{},"artifact_digest_sha256":"{ev_hash}","bound_digests":{bound}}},"policy":{{"policy_id":"pdf.glyph_policy_v1","policy_version":"1.0.0","policy_digest_sha256":"{}"}},"revision":{{"revision_id":"pdf","source_tree_digest_sha256":"{tree_hash}"}},"coverage":{{"unit":"glyph","total":2,"covered":1,"applicability":"applicable","population_source":"text_show_inventory","population_digest":"{inv_hash}"}}}},"evidence":{evidence},"findings":{findings},"inventory":{inventory}}}]}}"#,
            evidence.len(),
            pins.0
        )
    };

    let check = |body: &str| {
        let mut fuel = Fuel::new(1 << 20, 1 << 20, 32);
        glyph::verify(body.as_bytes(), pdf, pins, &mut fuel)
    };

    let ok = check(&build("g0", "g1", Some("g0")))?;
    assert_eq!(ok.covered, 1);
    assert_eq!(ok.total, 2);
    assert_eq!(
        ok.findings,
        vec![("GLYPH-MAPPING-MISMATCH".into(), "g0".into())]
    );

    for bad in ["g+0", "g+1", "g+01", "g-1", "g", "g1a", "g01"] {
        assert_eq!(
            check(&build(bad, "g1", None)).err(),
            Some(Error::InvalidMessage),
            "inventory slot 0 accepted {bad}"
        );
        assert_eq!(
            check(&build("g0", bad, None)).err(),
            Some(Error::InvalidMessage),
            "inventory slot 1 accepted {bad}"
        );
        assert_eq!(
            check(&build("g0", "g1", Some(bad))).err(),
            Some(Error::InvalidMessage),
            "finding accepted {bad}"
        );
    }
    Ok(())
}

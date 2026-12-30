//! Signed, local process fixtures. No installed companion or network is required.
#![cfg(unix)]
#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

mod packs;
use packs::{KEY_ID, Work, entry, index_of, root, signer};
use std::fs;
use weavon::byte_source::SliceSource;
use weavon::pack::{PackBuilder, PackKind, PackName, PackProduct, ProductPolicy, RootKeyRing};
use weavon_cli::companion::InstalledHost;
use weavon_companion_ipc::{
    CompanionHost, Digest32, Error, Fuel, Request, encode_frame,
    protocol::{FailCode, Grant, JobMeta, Peer},
    records::{InvoiceMeta, Record, RecordLimits, encode_records},
};

const DESCRIPTOR: &str = r#"{"protocol":"companion-ipc-v1","ops":{"pdf.brotli":1}}"#;
const READY: &str = r#"{"t":"ready","protocol":"companion-ipc-v1","name":"press","version":"1.0.0","ops":{"pdf.brotli":1}}"#;
const DONE: &str = r#"{"t":"done","id":1,"bytes_used":10,"steps_used":1}"#;

fn request() -> Request<'static> {
    Request {
        meta: JobMeta::PdfBrotli,
        body: b"document bytes",
        grant: Grant {
            max_out: 1024,
            bytes: 1 << 20,
            steps: 1 << 20,
            depth: 16,
            ms: 5000,
        },
    }
}

fn frame(header: &str, body: &[u8]) -> Vec<u8> {
    encode_frame(
        header.as_bytes(),
        body,
        4096,
        &mut Fuel::new(1 << 20, 1 << 20, 16),
    )
    .unwrap()
}

fn output(header: &str, body: &[u8]) -> String {
    use std::fmt::Write as _;
    let mut bytes = String::new();
    for byte in frame(header, body) {
        write!(bytes, "\\{byte:03o}").unwrap();
    }
    format!("printf '{bytes}'")
}

fn hello() -> Vec<u8> {
    hello_for("pdf.brotli")
}

fn hello_for(op: &str) -> Vec<u8> {
    frame(
        &format!(
            r#"{{"t":"hello","protocol":"companion-ipc-v1","core":"{}","ops":{{"{op}":1}}}}"#,
            weavon::WEAVON_VERSION
        ),
        b"",
    )
}

fn target() -> String {
    let os = if cfg!(target_os = "macos") {
        "apple-darwin"
    } else if cfg!(target_env = "musl") {
        "unknown-linux-musl"
    } else {
        "unknown-linux-gnu"
    };
    format!("{}-{os}", std::env::consts::ARCH)
}

fn publish(work: &Work, program: &str, triple: &str, min: &str, sequence: u64) -> Vec<u8> {
    let pack = sign(work, "press", DESCRIPTOR, program, triple, min);
    let index = index_of(sequence, vec![pack]);
    work.publish(&index, &root());
    index
}

fn sign(
    work: &Work,
    peer: &str,
    descriptor: &str,
    program: &str,
    triple: &str,
    min: &str,
) -> serde_json::Value {
    let mut bytes = Vec::new();
    PackBuilder::new(
        PackName::new(peer).unwrap(),
        "1.0.0",
        PackKind::Executable,
        KEY_ID,
    )
    .product(ProductPolicy::new(PackProduct::NativeCompanion, min, None).unwrap())
    .target(triple)
    .file(
        "companion.json",
        "MIT",
        "",
        &SliceSource(descriptor.as_bytes()),
    )
    .file(
        format!("bin/weavon-{peer}"),
        "MIT",
        "",
        &SliceSource(program.as_bytes()),
    )
    .write_to(&signer(), &mut bytes)
    .unwrap();
    fs::write(work.path(&format!("from/{peer}.wvpk")), &bytes).unwrap();
    entry(peer, "1.0.0", PackKind::Executable, &bytes)
}

fn job_peer(work: &Work, meta: JobMeta<'_>, result: &[u8], revision: u64) -> serde_json::Value {
    let op = meta.operation();
    let name = op.name();
    let peer = op.owner().name();
    let ready = READY
        .replace("press", peer)
        .replace("pdf.brotli", name)
        .replace(":1}", &format!(":{revision}}}"));
    let program = format!(
        "#!/bin/sh\nset -eu\n/bin/dd bs=1 count={} >../{peer}.in 2>/dev/null\n{}\n/bin/cat >>../{peer}.in\n{}\n",
        hello_for(name).len(),
        output(&ready, b""),
        output(DONE, result)
    );
    let mut descriptor = serde_json::json!({"protocol": "companion-ipc-v1", "ops": { (name): 1 }});
    if let JobMeta::InvoiceXml(invoice) = meta {
        descriptor["invoice"] = serde_json::json!({
            "scenario": invoice.scenario,
            "closure_sha256": invoice.closure_sha256.to_string(),
            "closure_bytes": invoice.closure_bytes,
        });
    }
    sign(
        work,
        peer,
        &descriptor.to_string(),
        &program,
        &target(),
        "0.3.3",
    )
}

fn digest(bytes: &[u8]) -> Digest32 {
    Digest32::from_bytes(*weavon::revision::Sha256Digest::of(bytes).as_bytes())
}

fn result(meta: JobMeta<'_>, body: &[u8], rows: &str) -> Vec<u8> {
    format!(
        r#"{{"op":"{}","schema":1,"input_sha256":"{}","{rows}":[]}}"#,
        meta.operation().name(),
        digest(body)
    )
    .into_bytes()
}

#[test]
fn press_methods_reject_another_revision_before_the_job() {
    let key = digest(b"revision");
    for (meta, rows) in [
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
        let job = Request { meta, ..request() };
        let body = result(meta, job.body, rows);
        for revision in [1, 2] {
            let work = Work::new(rows);
            let pack = job_peer(&work, meta, &body, revision);
            work.publish(&index_of(1, vec![pack]), &root());
            let host = host(&work);
            host.install_from(Peer::Press, &work.path("from")).unwrap();
            let mut expected = hello_for(meta.operation().name());
            if revision == 1 {
                assert_eq!(host.call(job).unwrap(), body);
                expected.extend(frame(&job.header().unwrap(), job.body));
            } else {
                assert_eq!(host.call(job), Err(Error::VersionMismatch));
            }
            assert_eq!(fs::read(work.packs().join("press.in")).unwrap(), expected);
        }
    }
}

#[test]
fn the_signed_invoice_closure_is_checked_before_press_starts() {
    let work = Work::new("invoice");
    let rule = b"<schema/>";
    let map = format!(r#"{{"tax.xsd":"{}"}}"#, digest(rule));
    let mut members = [rule.as_slice(), map.as_bytes()].map(|bytes| Record {
        key: digest(bytes),
        bytes,
    });
    members.sort_by_key(|member| member.key);
    let xml = b"<invoice/>";
    let body = encode_records(
        xml,
        &members,
        RecordLimits {
            max_record: 1024,
            max_suffix: 2048,
        },
        4096,
        &mut Fuel::new(4096, 4096, 8),
    )
    .unwrap();
    let signed = InvoiceMeta {
        scenario: "tax",
        closure_sha256: digest(map.as_bytes()),
        closure_bytes: (body.len() - xml.len()) as u64,
    };
    let meta = JobMeta::InvoiceXml(signed);
    let response = result(meta, &body, "findings");
    let pack = job_peer(&work, meta, &response, 1);
    work.publish(&index_of(1, vec![pack]), &root());
    let host = host(&work);
    host.install_from(Peer::Press, &work.path("from")).unwrap();
    let job = Request {
        meta,
        body: &body,
        ..request()
    };
    let other = JobMeta::InvoiceXml(InvoiceMeta {
        scenario: "other",
        ..signed
    });
    assert_eq!(
        host.call(Request { meta: other, ..job }),
        Err(Error::DescriptorMismatch)
    );
    let mut changed = body.clone();
    *changed.last_mut().unwrap() ^= 1;
    assert_eq!(
        host.call(Request {
            body: &changed,
            ..job
        }),
        Err(Error::DigestMismatch)
    );
    assert!(!work.packs().join("press.in").exists());
    assert_eq!(host.call(job).unwrap(), response);
}

#[test]
fn glyphs_reports_the_exhausted_stage_limit() {
    let work = Work::new("stage-limits");
    let host = host(&work);
    let mut job = Request {
        meta: JobMeta::PdfGlyphs {
            policy_sha256: digest(b"policy"),
            references_sha256: digest(b"references"),
            transcript_bytes: 0,
        },
        ..request()
    };
    assert_eq!(host.glyphs(job, &[(b"a", 0)]), Err(Error::DecodedLimit));
    job.grant.bytes = (job.body.len() + weavon_companion_ipc::records::RECORD_HEADER) as u64;
    assert_eq!(host.glyphs(job, &[(b"a", 1)]), Err(Error::SuffixLimit));
}

#[test]
fn only_host_generated_or_replayed_stages_reach_proof() {
    let work = Work::new("glyphs");
    let coded = b"coded";
    let decoded = b"decoded";
    let meta = |transcript_bytes| JobMeta::PdfGlyphs {
        policy_sha256: digest(b"policy"),
        references_sha256: digest(b"references"),
        transcript_bytes,
    };
    let body = [
        request().body,
        digest(coded).as_bytes(),
        &7_u32.to_le_bytes(),
        decoded,
    ]
    .concat();
    let response = result(meta(43), &body, "glyphs");
    let press = job_peer(&work, JobMeta::PdfBrotli, decoded, 1);
    let proof = job_peer(&work, meta(43), &response, 1);
    work.publish(&index_of(1, vec![press, proof]), &root());
    let host = host(&work);
    for peer in [Peer::Press, Peer::Proof] {
        host.install_from(peer, &work.path("from")).unwrap();
    }
    let stages = [(coded.as_slice(), 128), (coded.as_slice(), 7)];
    let job = Request {
        meta: meta(0),
        ..request()
    };
    assert_eq!(host.glyphs(job, &stages).unwrap(), response);
    let replay = Request {
        meta: meta(43),
        body: &body,
        ..job
    };
    let expected = [
        hello_for("pdf.glyphs"),
        frame(&replay.header().unwrap(), &body),
    ]
    .concat();
    assert_eq!(fs::read(work.packs().join("proof.in")).unwrap(), expected);
    assert_eq!(host.glyphs(replay, &stages).unwrap(), response);
    assert_eq!(host.call(replay), Err(Error::ForeignRecord));
    assert_eq!(
        host.glyphs(replay, &[(coded, 128), (coded, 6)]),
        Err(Error::DecodedLimit)
    );
    let mut changed = body.clone();
    *changed.last_mut().unwrap() ^= 1;
    assert_eq!(
        host.glyphs(
            Request {
                body: &changed,
                ..replay
            },
            &stages
        ),
        Err(Error::ReplayMismatch)
    );
}

fn host(work: &Work) -> InstalledHost {
    InstalledHost::new(work.packs(), RootKeyRing::new(vec![root().public_key()]))
}

fn fixture(name: &str, ready: &str, finish: &str) -> (Work, InstalledHost) {
    let work = Work::new(name);
    let program = format!(
        "#!/bin/sh\nset -eu\n/bin/dd bs=1 count={} >../received 2>/dev/null\n{}\n/bin/cat >>../received\n{finish}\n",
        hello().len(),
        output(ready, b"")
    );
    publish(&work, &program, &target(), "0.3.3", 1);
    let host = host(&work);
    for _ in 0..2 {
        host.install_from(Peer::Press, &work.path("from")).unwrap();
    }
    (work, host)
}

#[test]
fn one_complete_job_crosses_the_pipe_after_ready() {
    let (work, host) = fixture("wire", READY, &output(DONE, b"decoded"));
    assert_eq!(host.call(request()).unwrap(), b"decoded");
    let expected = [hello(), frame(&request().header().unwrap(), request().body)].concat();
    assert_eq!(fs::read(work.packs().join("received")).unwrap(), expected);
}

#[test]
fn refused_peers_receive_only_the_hello_frame() {
    for (name, ready, refusal) in [
        (
            "owner",
            READY.replace("press", "proof"),
            Error::UnverifiedPeer,
        ),
        (
            "revision",
            READY.replace(":1}", ":2}"),
            Error::VersionMismatch,
        ),
        ("nested", r#"{"t":"job"}"#.into(), Error::NestedCall),
    ] {
        let (work, host) = fixture(name, &ready, "exit 1");
        assert_eq!(host.call(request()), Err(refusal));
        assert_eq!(fs::read(work.packs().join("received")).unwrap(), hello());
    }
}

#[test]
fn a_frame_alone_does_not_complete_a_job() {
    let done = output(DONE, b"decoded");
    for (name, end, refusal) in [
        ("exit", format!("{done}\nexit 2"), Error::UncleanExit),
        ("extra", format!("{done}\nprintf x"), Error::TrailingData),
        (
            "id",
            output(&DONE.replace(":1,", ":2,"), b""),
            Error::InvalidId,
        ),
        ("limit", output(DONE, &[0; 1025]), Error::BodyLimit),
        (
            "stderr",
            format!("{done}\n/bin/dd if=/dev/zero bs=65537 count=1 >&2 2>/dev/null"),
            Error::StderrLimit,
        ),
        (
            "fail",
            output(r#"{"t":"fail","id":1,"code":"invalid"}"#, b""),
            Error::PeerFailed(FailCode::Invalid),
        ),
    ] {
        let (_work, host) = fixture(name, READY, &end);
        assert_eq!(host.call(request()), Err(refusal), "{name}");
    }
}

#[test]
fn a_timeout_releases_the_pipes_held_by_a_descendant() {
    use nix::fcntl::{Flock, FlockArg};
    let (work, host) = fixture(
        "inherited-pipes",
        READY,
        r#"exec /usr/bin/perl -e 'open F, ">", "../held" or die; flock F, 2 or die; fork and exit; sleep 5'"#,
    );
    let mut job = request();
    job.grant.ms = 500;
    assert_eq!(host.call(job), Err(Error::Deadline));
    let file = fs::File::open(work.packs().join("held")).unwrap();
    assert!(Flock::lock(file, FlockArg::LockExclusiveNonblock).is_ok());
}

#[test]
fn a_failed_install_removes_only_the_new_folder_and_an_upgrade_prunes_the_old_one() {
    let work = Work::new("generations");
    let host = host(&work);
    let install = || host.install_from(Peer::Press, &work.path("from"));
    let versions = || {
        fs::read_dir(work.packs())
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.join("bin/weavon-press").is_file())
            .map(|path| fs::read_to_string(path.join("bin/weavon-press")).unwrap())
            .collect::<Vec<_>>()
    };
    publish(&work, "first", &target(), "0.3.3", 1);
    install().unwrap();
    publish(&work, "second", &target(), "0.3.3", 2);
    let blocked = work.packs().join("index.signed.tmp");
    fs::create_dir(&blocked).unwrap();
    assert!(install().is_err());
    assert_eq!(versions(), ["first"]);
    fs::remove_dir(blocked).unwrap();
    install().unwrap();
    assert_eq!(versions(), ["second"]);
}

#[test]
fn deadline_includes_eof_and_wait_for_exit() {
    let (_work, host) = fixture(
        "timeout",
        READY,
        &format!(
            "{}\nexec 1>&- 2>&-\nexec /bin/sleep 20",
            output(DONE, b"ok")
        ),
    );
    let mut job = request();
    job.grant.ms = 400;
    let start = std::time::Instant::now();
    assert_eq!(host.call(job), Err(Error::Deadline));
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(start.elapsed() < std::time::Duration::from_secs(5));
    }
}

#[test]
fn detached_descendant_holding_pipes_stops_at_drain_cap() {
    use nix::sys::signal::{Signal, kill};
    use nix::unistd::Pid;

    let (work, host) = fixture(
        "detached-pipes",
        READY,
        &format!(
            "/usr/bin/perl -MPOSIX=setsid -e 'pipe my $r, my $w; my $pid = fork; die unless defined $pid; if ($pid) {{ close $w; scalar <$r>; exit 0 }} close $r; setsid(); open my $f, \">\", \"../detached.pid\" or die; print $f $$; close $f; close $w; sleep 8'\n{}",
            output(DONE, b"ok")
        ),
    );
    let mut job = request();
    job.grant.ms = 500;
    let start = std::time::Instant::now();
    let result = host.call(job);
    let elapsed = start.elapsed();
    let pid_text = fs::read_to_string(work.packs().join("detached.pid")).unwrap();
    let pid: i32 = pid_text.trim().parse().unwrap();
    assert!(pid > 0);
    let _ = kill(Pid::from_raw(pid), Signal::SIGKILL);
    assert_eq!(result, Err(Error::Deadline));
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(
            elapsed < std::time::Duration::from_secs(4),
            "detached drain took {elapsed:?}"
        );
    }
}

#[test]
fn only_a_signed_current_executable_for_this_host_runs() {
    let work = Work::new("policy");
    let host = host(&work);
    let from = work.path("from");
    let install = || host.install_from(Peer::Press, &from);
    publish(&work, "app", "other-unknown-linux-gnu", "0.3.3", 1);
    assert!(install().is_err());
    publish(&work, "app", &target(), "99.0.0", 1);
    assert!(install().is_err());
    let index = publish(&work, "app", &target(), "0.3.3", 2);
    work.publish(&index, &signer());
    assert!(install().is_err());
    assert!(!work.packs().join("index.signed").exists());
    work.publish(&index, &root());
    install().unwrap();
    publish(&work, "app", &target(), "0.3.3", 1);
    assert!(install().is_err());
    let folder = fs::read_dir(work.packs())
        .unwrap()
        .map(|e| e.unwrap().path())
        .find(|p| p.is_dir())
        .unwrap();
    fs::write(folder.join("bin/weavon-press"), b"changed").unwrap();
    assert_eq!(host.call(request()), Err(Error::UnverifiedPeer));
    fs::write(folder.join("bin/weavon-press"), b"app").unwrap();
    let mut revoked: serde_json::Value = serde_json::from_slice(&index).unwrap();
    revoked["sequence"] = 3.into();
    revoked["revoked_packs"] = serde_json::json!([revoked["packs"][0]["sha256"]]);
    work.keep(&serde_json::to_vec(&revoked).unwrap(), &root());
    assert_eq!(host.call(request()), Err(Error::UnverifiedPeer));
}

#[test]
#[cfg(feature = "server")]
fn server_requires_an_explicit_host_and_reuses_the_same_process_path() {
    use weavon_server::{McpConfig, McpServer};
    let server = McpServer::new(McpConfig::default()).unwrap();
    assert!(server.companion_host().is_none());
    let (_work, host) = fixture("server", READY, &output(DONE, b"decoded"));
    let server = server.with_companion_host(std::sync::Arc::new(host));
    assert_eq!(
        server.companion_host().unwrap().call(request()).unwrap(),
        b"decoded"
    );
}

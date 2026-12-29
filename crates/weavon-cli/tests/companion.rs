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
    CompanionHost, Error, Fuel, Request, encode_frame,
    protocol::{FailCode, Grant, JobMeta, Peer},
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
    frame(
        &format!(
            r#"{{"t":"hello","protocol":"companion-ipc-v1","core":"{}","ops":{{"pdf.brotli":1}}}}"#,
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
    let mut bytes = Vec::new();
    PackBuilder::new(
        PackName::new("press").unwrap(),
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
        &SliceSource(DESCRIPTOR.as_bytes()),
    )
    .file(
        "bin/weavon-press",
        "MIT",
        "",
        &SliceSource(program.as_bytes()),
    )
    .write_to(&signer(), &mut bytes)
    .unwrap();
    fs::write(work.path("from/press.wvpk"), &bytes).unwrap();
    let index = index_of(
        sequence,
        vec![entry("press", "1.0.0", PackKind::Executable, &bytes)],
    );
    work.publish(&index, &root());
    index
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
    assert!(start.elapsed() < std::time::Duration::from_secs(5));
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

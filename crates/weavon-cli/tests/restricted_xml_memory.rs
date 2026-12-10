//! The peak memory of `weavon server`, which reads with `Limits::restricted`,
//! for small packages whose XML parts hold many nodes.
//!
//! Each input goes to a new server, because the macOS allocator keeps the
//! freed large blocks of one request. Each test file is a separate program,
//! so the peak of the children of this program is the largest peak of one
//! input.
#![cfg(all(unix, feature = "server"))]
#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "a failed program start, socket or package build stops the test"
)]

use std::io::{BufRead, BufReader, Read, Write};
use std::net::TcpStream;
use std::process::{Command, Stdio};

use nix::sys::resource::{UsageWho, getrusage};
use weavon_archive::zip::ArchiveWriter;

const PEAK_LIMIT: u64 = 64 << 20;
const BUDGET_REFUSAL: &str = "XML DOM allocation exceeded limit";

fn package(parts: &[(&str, String)]) -> Vec<u8> {
    let mut zip = ArchiveWriter::new();
    for (name, text) in parts {
        zip.write_deflated(name, text.as_bytes()).unwrap();
    }
    zip.finish().unwrap()
}

/// Text that deflate cannot shrink much, so that a package of many equal
/// elements stays below the compression-ratio limit of the archive reader.
fn noise() -> String {
    let letters: String = (0..6_000u32)
        .map(|i| char::from(b'A' + u8::try_from((i * 37 + i / 7) % 26).unwrap()))
        .collect();
    format!("<!--{letters}-->")
}

fn odt(styles: &str, content: &str) -> Vec<u8> {
    package(&[
        ("mimetype", "application/vnd.oasis.opendocument.text".into()),
        (
            "META-INF/manifest.xml",
            r#"<?xml version="1.0"?><manifest:manifest xmlns:manifest="urn:oasis:names:tc:opendocument:xmlns:manifest:1.0"/>"#.into(),
        ),
        (
            "styles.xml",
            format!(
                r#"<?xml version="1.0"?><office:document-styles xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0">{styles}</office:document-styles>"#
            ),
        ),
        (
            "content.xml",
            format!(
                r#"<?xml version="1.0"?><office:document-content xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0"><office:body><office:text>{content}</office:text></office:body></office:document-content>"#
            ),
        ),
    ])
}

fn docx(doctype: &str, body: &str) -> Vec<u8> {
    package(&[
        (
            "[Content_Types].xml",
            r#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#.into(),
        ),
        (
            "_rels/.rels",
            r#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#.into(),
        ),
        (
            "word/document.xml",
            format!(
                r#"<?xml version="1.0" encoding="UTF-8"?>{doctype}<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>{body}</w:body></w:document>"#
            ),
        ),
    ])
}

fn epub(metadata: &str) -> Vec<u8> {
    package(&[
        ("mimetype", "application/epub+zip".into()),
        (
            "META-INF/container.xml",
            r#"<?xml version="1.0"?><container version="1.0" xmlns="urn:oasis:names:tc:opendocument:xmlns:container"><rootfiles><rootfile full-path="OEBPS/content.opf" media-type="application/oebps-package+xml"/></rootfiles></container>"#.into(),
        ),
        (
            "OEBPS/content.opf",
            format!(
                r#"<?xml version="1.0"?><package xmlns="http://www.idpf.org/2007/opf" version="3.0"><metadata xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>T</dc:title>{metadata}</metadata><manifest/><spine/></package>"#
            ),
        ),
    ])
}

struct Reply {
    status: u16,
    body: String,
}

fn post(addr: &str, from: &str, input: &[u8]) -> Reply {
    let mut stream = TcpStream::connect(addr).expect("the server accepts");
    write!(
        stream,
        "POST /v1/convert?from={from}&to=plain HTTP/1.1\r\nHost: {addr}\r\nContent-Type: application/octet-stream\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        input.len()
    )
    .unwrap();
    stream.write_all(input).unwrap();
    let mut reply = Vec::new();
    stream.read_to_end(&mut reply).unwrap();
    let reply = String::from_utf8_lossy(&reply).into_owned();
    let status = reply
        .split(' ')
        .nth(1)
        .and_then(|code| code.parse().ok())
        .unwrap_or(0);
    let body = reply
        .split_once("\r\n\r\n")
        .map(|(_, body)| body.to_owned())
        .unwrap_or_default();
    Reply { status, body }
}

fn peak_memory_of_children() -> u64 {
    let usage = getrusage(UsageWho::RUSAGE_CHILDREN).expect("usage of the children");
    let max_rss = u64::try_from(usage.max_rss()).unwrap_or(0);
    if cfg!(target_vendor = "apple") {
        max_rss
    } else {
        max_rss * 1024
    }
}

#[test]
fn many_small_xml_nodes_stay_below_64_mib_or_get_the_budget_refusal() {
    let noise = noise();
    let paragraphs = "<text:p>x</text:p>".repeat(49_000);
    let hostile = [
        (
            "two ODT parts of empty elements",
            "odt",
            odt(
                &format!("{}{noise}", "<a/>".repeat(995_000)),
                &format!("{}{noise}", "<a/>".repeat(995_000)),
            ),
        ),
        (
            "ODT styles and paragraphs",
            "odt",
            odt(
                &format!("{}{noise}", "<a/>".repeat(995_000)),
                &format!("{}{noise}", "<text:p>x</text:p>".repeat(495_000)),
            ),
        ),
        (
            "ODT empty paragraphs",
            "odt",
            odt("", &format!("{}{noise}", "<text:p/>".repeat(995_000))),
        ),
        (
            "DOCX with a DOCTYPE and empty elements",
            "docx",
            docx(
                "<!DOCTYPE w:document>",
                &format!("{}{noise}", "<a/>".repeat(995_000)),
            ),
        ),
        (
            "DOCX with a DOCTYPE and paragraphs",
            "docx",
            docx(
                "<!DOCTYPE w:document>",
                &"<w:p><w:r><w:t>x</w:t></w:r></w:p>".repeat(245_000),
            ),
        ),
        (
            "DOCX paragraphs",
            "docx",
            docx("", &"<w:p><w:r><w:t>x</w:t></w:r></w:p>".repeat(245_000)),
        ),
        (
            "EPUB package of empty elements",
            "epub",
            epub(&format!("{}{noise}", "<a/>".repeat(995_000))),
        ),
    ];
    let reference = odt("", &paragraphs);

    let converted = serve_one("odt", &reference);
    let mut outcomes = vec![format!(
        "49,000 ODT paragraphs: status {} with {} bytes",
        converted.status,
        converted.body.len()
    )];
    let mut wrong = Vec::new();
    if converted.status != 200 || converted.body.matches('x').count() != 49_000 {
        wrong.push("49,000 ODT paragraphs did not convert".to_owned());
    }
    for (label, from, input) in &hostile {
        let reply = serve_one(from, input);
        outcomes.push(format!(
            "{label}: status {} {:?}",
            reply.status,
            reply.body.chars().take(80).collect::<String>()
        ));
        if reply.status != 200 && !reply.body.contains(BUDGET_REFUSAL) {
            wrong.push(format!("{label}: a refusal that does not name the budget"));
        }
    }
    let peak = peak_memory_of_children();
    if peak > PEAK_LIMIT {
        wrong.push(format!(
            "peak memory {peak} bytes, limit {PEAK_LIMIT} bytes"
        ));
    }
    assert!(wrong.is_empty(), "{wrong:#?}\n{outcomes:#?}");
}

/// Starts a new server, converts `input` with it and stops it.
fn serve_one(from: &str, input: &[u8]) -> Reply {
    let mut child = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .args(["server", "--port", "0", "--timeout", "300"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .expect("weavon starts");
    let mut line = String::new();
    BufReader::new(child.stderr.take().unwrap())
        .read_line(&mut line)
        .expect("the server writes its address");
    let addr = line
        .split_whitespace()
        .find(|word| word.starts_with("127.0.0.1:"))
        .expect("an address")
        .trim_end_matches("...")
        .to_owned();
    let reply = post(&addr, from, input);
    let _ = child.kill();
    let _ = child.wait();
    reply
}

#![forbid(unsafe_code)]
#[path = "../../crates/weavon-einvoice-eval/tests/support/mod.rs"]
mod support;

use std::io::{self, Read};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use support::{fuel, sample};
use weavon_base::{
    hash::Sha256,
    json::{JsonKind, JsonValue},
};
use weavon_companion_ipc::{decode_frame, encode_frame, records::MAX_XML};
use weavon_einvoice_eval::{Edition, Profile, Syntax};
use weavon_press_service::{invoice_binding_sha256, serve};

const HELLO: &str = r#"{"t":"hello","core":"0.4.0","protocol":"companion-ipc-v1"}"#;
const RAW_A: &[u8] = &[11, 0, 128, 97, 3];

fn frame(header: &str, body: &[u8]) -> Vec<u8> {
    encode_frame(header.as_bytes(), body, 256 << 20, &mut fuel()).unwrap()
}

fn decode_all(mut wire: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut frames = Vec::new();
    while !wire.is_empty() {
        let hlen = u32::from_le_bytes(wire[..4].try_into().unwrap()) as usize;
        let blen = u64::from_le_bytes(wire[4..12].try_into().unwrap()) as usize;
        let (part, rest) = wire.split_at(12 + hlen + blen);
        let decoded = decode_frame(part, 8 << 20, &mut fuel()).unwrap();
        frames.push((
            std::str::from_utf8(decoded.header()).unwrap().to_owned(),
            decoded.body().to_vec(),
        ));
        wire = rest;
    }
    frames
}

struct CountingReader<R> {
    inner: R,
    read_bytes: Arc<AtomicUsize>,
}

impl<R: Read> Read for CountingReader<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let n = self.inner.read(buf)?;
        self.read_bytes.fetch_add(n, Ordering::Relaxed);
        Ok(n)
    }
}

#[test]
fn xlsx_calculate_enforces_text_bytes_budget_for_changed_formula_cells() {
    let rev = Sha256::digest(b"source");
    let body = format!(
        r#"{{"revision":"{rev}","date_system":1900,"sheets":["S"],"cells":[{{"sheet":0,"cell":"A1","formula":"\"0123456789\""}},{{"sheet":0,"cell":"B1","formula":"A1"}}],"changed":[{{"sheet":0,"cell":"A1"}},{{"sheet":0,"cell":"B1"}}],"limits":{{"formula_steps":1000,"total_steps":10000,"array_cells":100,"depth":16,"text_bytes":5}}}}"#
    );
    let digest = Sha256::digest(body.as_bytes());
    let header = format!(
        r#"{{"t":"job","id":1,"op":"xlsx.calculate","max_out":65536,"bytes":4194304,"steps":1000000,"depth":32,"ms":5000,"meta":{{"version":1,"request_sha256":"{digest}"}}}}"#
    );
    let wire = [frame(HELLO, &[]), frame(&header, body.as_bytes())].concat();
    let mut out = Vec::new();
    serve(&wire[..], &mut out, Some(r#"{"extended":true}"#)).unwrap();
    let frames = decode_all(&out);
    assert_eq!(frames.len(), 2);
    let reply = std::str::from_utf8(&frames[1].1).unwrap();
    let doc = JsonValue::parse(reply, &mut fuel()).unwrap();
    let results = doc.root().get("results").unwrap();
    let a1 = results.element(0).unwrap();
    let b1 = results.element(1).unwrap();
    assert_eq!(
        a1.get("refusal").map(|v| v.kind()),
        Some(JsonKind::String("E_FORMULA_BUDGET")),
        "A1 bypassed limits.text_bytes=5: {reply}"
    );
    assert_eq!(
        a1.get("budget").map(|v| v.kind()),
        Some(JsonKind::String("TextBytes")),
        "A1 missing TextBytes budget cause: {reply}"
    );
    assert_eq!(
        b1.get("refusal").map(|v| v.kind()),
        Some(JsonKind::String("E_FORMULA_BUDGET")),
        "B1 refusal mismatch: {reply}"
    );
}

fn host_hello(op: &str) -> Vec<u8> {
    frame(
        &format!(
            r#"{{"t":"hello","core":"0.4.0","protocol":"companion-ipc-v1","ops":{{"{op}":1}}}}"#
        ),
        &[],
    )
}

#[test]
fn host_checks_the_whole_invoice_grant_before_reserving_the_envelope() {
    let s = sample(Edition::Cen, Syntax::UblInvoice, 1);
    let job = s.job().unwrap();
    let cfg = invoice_config(&s);
    let cap = 8 << 20;
    for max in [cap, cap + 1, cap + 50] {
        let header = format!(
            r#"{{"t":"job","id":1,"op":"invoice.xml","schema":1,"max_out":{max},"bytes":134217728,"steps":500000000,"depth":64,"ms":30000,"meta":{{"scenario":"{}","closure_sha256":"{}","closure_bytes":{}}}}}"#,
            job.meta.scenario, job.meta.closure_sha256, job.meta.closure_bytes
        );
        let mut wire = host_hello("invoice.xml");
        wire.extend(frame(&header, &job.body));
        let mut out = Vec::new();
        serve(wire.as_slice(), &mut out, Some(&cfg)).unwrap();
        let frames = decode_all(&out);
        let reply = &frames[1].0;
        if max == cap {
            assert!(reply.contains(r#""t":"done""#), "{reply}");
        } else {
            assert!(reply.contains(r#""code":"limit""#), "{max}: {reply}");
        }
    }
}

#[test]
fn host_rejects_invalid_panel_before_reading_chart() {
    let mut wire = host_hello("chart.extract");
    let header = r#"{"t":"job","id":1,"op":"chart.extract","schema":1,"max_out":4096,"bytes":67108864,"steps":50000000,"depth":32,"ms":5000,"meta":{"panel":4294967296}}"#;
    let body = vec![0; 2 << 20];
    wire.extend(frame(header, &body));
    let count = Arc::new(AtomicUsize::new(0));
    let reader = CountingReader {
        inner: wire.as_slice(),
        read_bytes: Arc::clone(&count),
    };
    let mut out = Vec::new();
    serve(reader, &mut out, Some(r#"{"extended":true}"#)).unwrap();
    assert!(decode_all(&out)[1].0.contains(r#""code":"invalid""#));
    assert_eq!(count.load(Ordering::Relaxed) - (wire.len() - body.len()), 0);
}

#[test]
fn invalid_living_settings_fail_before_ready() {
    let hello = host_hello("living.list");
    let root = std::env::temp_dir()
        .to_str()
        .unwrap()
        .escape_debug()
        .to_string();
    for (reviewer, extra) in [
        ("ed", r#","extra_key":123"#),
        ("bad reviewer!", ""),
        ("", ""),
        ("-ed", ""),
    ] {
        let config = format!(
            r#"{{"extended":true,"living":{{"root":"{root}","reviewer":"{reviewer}"{extra}}}}}"#
        );
        let mut out = Vec::new();
        assert_eq!(
            serve(hello.as_slice(), &mut out, Some(&config)),
            Err(weavon_press_service::Error::Invalid),
            "{config}"
        );
        assert!(out.is_empty());
    }
}

fn invoice_config(s: &support::Sample) -> String {
    let job = s.job().unwrap();
    let m = Edition::Cen.metadata();
    format!(
        r#"{{"extended":false,"invoice":{{"scenario":"{}","closure_sha256":"{}","closure_bytes":{},"edition":"{}","profile":"{}","published":"{}","applies_from":"{}","policy_date":"2027-01-04","syntax":"UblInvoice","engine_build":"{}","stages":[{{"member":"schema/main.xsd"}},{{"member":"rules/main.sch","phase":"invoice"}}]}}}}"#,
        job.meta.scenario,
        job.meta.closure_sha256,
        job.meta.closure_bytes,
        m.id,
        Edition::Cen.profile(),
        m.published_date,
        m.applies_from,
        job.request.engine_build
    )
}

#[test]
fn invoice_xml_over_16_mib_returns_e_xml_unsafe_not_pipe_drop() {
    let s = sample(Edition::Cen, Syntax::UblInvoice, 1);
    let job = s.job().unwrap();
    let cfg = invoice_config(&s);
    let mut oversized = Vec::with_capacity(MAX_XML as usize + 1 + job.meta.closure_bytes as usize);
    oversized.extend_from_slice(s.xml.as_bytes());
    oversized.resize(MAX_XML as usize + 1, b' ');
    oversized.extend_from_slice(&job.body[s.xml.len()..]);
    let header = format!(
        r#"{{"t":"job","id":1,"op":"invoice.xml","max_out":32768,"bytes":134217728,"steps":500000000,"depth":64,"ms":30000,"meta":{{"scenario":"{}","closure_sha256":"{}","closure_bytes":{}}}}}"#,
        job.meta.scenario, job.meta.closure_sha256, job.meta.closure_bytes
    );
    let mut wire = frame(HELLO, &[]);
    wire.extend((header.len() as u32).to_le_bytes());
    wire.extend((oversized.len() as u64).to_le_bytes());
    wire.extend(header.as_bytes());
    let mut out = Vec::new();
    let status = serve(
        wire.as_slice().chain(oversized.as_slice()),
        &mut out,
        Some(&cfg),
    );
    assert_eq!(status, Ok(()), "invoice.xml 16 MiB + 1 B dropped session");
    let frames = decode_all(&out);
    assert_eq!(
        frames.len(),
        2,
        "expected ready and done frames: {frames:?}"
    );
    let body = std::str::from_utf8(&frames[1].1).unwrap();
    assert!(
        body.contains(r#""code":"E_XML_UNSAFE""#),
        "expected E_XML_UNSAFE, got: {body}"
    );
}

#[test]
fn invoice_validate_over_16_mib_rejects_malformed_meta_and_truncated_body() {
    let s = sample(Edition::FacturX(Profile::Minimum), Syntax::CiiD25A1, 1);
    let job = s.job().unwrap();
    let m = Edition::FacturX(Profile::Minimum).metadata();
    let cfg = format!(
        r#"{{"extended":true,"invoice":{{"scenario":"{}","closure_sha256":"{}","closure_bytes":{},"edition":"{}","profile":"{}","published":"{}","applies_from":"{}","policy_date":"2026-12-07","syntax":"CiiD25A1","engine_build":"{}","stages":[{{"member":"schema/main.xsd"}},{{"member":"rules/main.sch","phase":"invoice"}}]}}}}"#,
        job.meta.scenario,
        job.meta.closure_sha256,
        job.meta.closure_bytes,
        m.id,
        Edition::FacturX(Profile::Minimum).profile(),
        m.published_date,
        m.applies_from,
        job.request.engine_build
    );
    let bad_header = r#"{"t":"job","id":1,"op":"invoice.validate","max_out":32768,"bytes":1,"steps":1,"depth":1,"ms":1,"meta":{"version":1,"outer_bytes":0,"xmp_bytes":0}}"#;
    let mut bad_wire = frame(HELLO, &[]);
    bad_wire.extend((bad_header.len() as u32).to_le_bytes());
    bad_wire.extend((job.meta.closure_bytes + MAX_XML + 1).to_le_bytes());
    bad_wire.extend(bad_header.as_bytes());
    let mut bad_out = Vec::new();
    let bad_res = serve(&bad_wire[..], &mut bad_out, Some(&cfg));
    let bad_frames = decode_all(&bad_out);
    assert!(
        bad_res.is_err() || bad_frames.len() < 2 || !bad_frames[1].0.contains("\"done\""),
        "malformed truncated invoice.validate returned done: {bad_res:?} {bad_frames:?}"
    );
}

#[test]
fn invoice_validate_over_16_mib_does_not_emit_done_then_drop_subsequent_jobs() {
    let cen = sample(Edition::Cen, Syntax::UblInvoice, 1);
    let cen_job = cen.job().unwrap();
    let cen_m = Edition::Cen.metadata();
    let cen_cfg = format!(
        r#"{{"extended":true,"invoice":{{"scenario":"{}","closure_sha256":"{}","closure_bytes":{},"edition":"{}","profile":"{}","published":"{}","applies_from":"{}","policy_date":"2027-01-04","syntax":"UblInvoice","engine_build":"{}","stages":[{{"member":"schema/main.xsd"}},{{"member":"rules/main.sch","phase":"invoice"}}]}}}}"#,
        cen_job.meta.scenario,
        cen_job.meta.closure_sha256,
        cen_job.meta.closure_bytes,
        cen_m.id,
        Edition::Cen.profile(),
        cen_m.published_date,
        cen_m.applies_from,
        cen_job.request.engine_build
    );
    let mut oversized =
        Vec::with_capacity(MAX_XML as usize + 1 + cen_job.meta.closure_bytes as usize);
    oversized.extend_from_slice(cen.xml.as_bytes());
    oversized.resize(MAX_XML as usize + 1, b' ');
    oversized.extend_from_slice(&cen_job.body[cen.xml.len()..]);
    let bind = invoice_binding_sha256(&cen_cfg, 0, 0, &oversized);
    let h1 = format!(
        r#"{{"t":"job","id":1,"op":"invoice.validate","max_out":32768,"bytes":134217728,"steps":500000000,"depth":64,"ms":30000,"meta":{{"version":1,"binding_sha256":"{bind}","scenario":"{}","closure_sha256":"{}","closure_bytes":{},"outer_bytes":0,"xmp_bytes":0}}}}"#,
        cen_job.meta.scenario, cen_job.meta.closure_sha256, cen_job.meta.closure_bytes
    );
    let h2 = r#"{"t":"job","id":2,"op":"pdf.brotli","max_out":4096,"bytes":65536,"steps":100000,"depth":16,"ms":5000,"meta":{}}"#;
    let mut multi = frame(HELLO, &[]);
    multi.extend((h1.len() as u32).to_le_bytes());
    multi.extend((oversized.len() as u64).to_le_bytes());
    multi.extend(h1.as_bytes());
    let job2 = frame(h2, RAW_A);
    let mut multi_out = Vec::new();
    let multi_res = serve(
        multi
            .as_slice()
            .chain(oversized.as_slice())
            .chain(job2.as_slice()),
        &mut multi_out,
        Some(&cen_cfg),
    );
    let multi_frames = decode_all(&multi_out);
    if multi_res.is_ok() && multi_frames.len() >= 2 && multi_frames[1].0.contains("\"done\"") {
        assert_eq!(
            multi_frames.len(),
            3,
            "job 1 returned done but silently dropped job 2: {multi_frames:?}"
        );
        assert_eq!(multi_frames[2].1, b"a");
    }
}

#[test]
fn receive_rejects_disabled_ops_and_body_above_grant_before_buffering() {
    let payload = vec![0u8; 2 << 20];
    let cases = [
        (
            "disabled_op_and_bad_grant_basic_mode",
            None,
            r#"{"t":"job","id":999,"op":"pdf.brotli.decode","max_out":4096,"bytes":4096,"steps":0,"depth":0,"ms":1,"meta":{}}"#,
        ),
        (
            "disabled_op_valid_id_basic_mode",
            None,
            r#"{"t":"job","id":1,"op":"pdf.brotli.decode","max_out":4096,"bytes":4096,"steps":10000,"depth":8,"ms":5000,"meta":{}}"#,
        ),
        (
            "body_exceeds_grant_bytes_extended_mode",
            Some(r#"{"extended":true}"#),
            r#"{"t":"job","id":1,"op":"pdf.brotli.decode","max_out":4096,"bytes":4096,"steps":10000,"depth":8,"ms":5000,"meta":{"version":1,"transcript_bytes":0,"window_bits":24,"remaining":4096}}"#,
        ),
    ];
    for (label, cfg, header) in cases {
        let hello = frame(HELLO, &[]);
        let mut wire = hello.clone();
        wire.extend((header.len() as u32).to_le_bytes());
        wire.extend((payload.len() as u64).to_le_bytes());
        wire.extend(header.as_bytes());
        wire.extend_from_slice(&payload);
        let counter = Arc::new(AtomicUsize::new(0));
        let reader = CountingReader {
            inner: wire.as_slice(),
            read_bytes: Arc::clone(&counter),
        };
        let mut out = Vec::new();
        let _ = serve(reader, &mut out, cfg);
        let consumed = counter.load(Ordering::Relaxed);
        let max_allowed = hello.len() + 12 + header.len();
        assert!(
            consumed <= max_allowed,
            "{label}: buffered {} body bytes past header despite grant/op rejection",
            consumed.saturating_sub(max_allowed)
        );
    }
}

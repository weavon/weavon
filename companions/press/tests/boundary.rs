#![forbid(unsafe_code)]
#[path = "../../crates/weavon-einvoice-eval/tests/support/mod.rs"]
mod support;

use std::io::{self, Read};
use support::{fuel, sample};
use weavon_base::{Fuel, hash::Sha256};
use weavon_companion_ipc::{
    decode_frame,
    protocol::Grant,
    records::{MAX_XML, Record, RecordLimits, encode_records},
};
use weavon_einvoice_eval::{Edition, Profile, Syntax};
use weavon_press_service::{Error, invoice_binding_sha256, serve, transcript, verify_calculation};

const HELLO: &str = r#"{"t":"hello","core":"0.4.0","protocol":"companion-ipc-v1"}"#;
const EXTENDED: Option<&str> = Some(r#"{"extended":true}"#);
const RAW: &[u8] = &[11, 0, 128, 97, 3];
const MIB: u64 = 1 << 20;

fn head(header: &str, body: u64) -> Vec<u8> {
    let mut wire = (header.len() as u32).to_le_bytes().to_vec();
    wire.extend(body.to_le_bytes());
    wire.extend(header.as_bytes());
    wire
}
fn job(id: u32, op: &str, bytes: u64, meta: &str) -> String {
    format!(
        r#"{{"t":"job","id":{id},"op":"{op}","max_out":32768,"bytes":{bytes},"steps":500000000,"depth":64,"ms":30000,"meta":{meta}}}"#
    )
}
fn replies(mut wire: &[u8]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    while !wire.is_empty() {
        let n = 12
            + u32::from_le_bytes(wire[..4].try_into().unwrap()) as usize
            + u64::from_le_bytes(wire[4..12].try_into().unwrap()) as usize;
        let frame = decode_frame(&wire[..n], 8 * MIB, &mut fuel()).unwrap();
        out.push((
            String::from_utf8(frame.header().to_vec()).unwrap(),
            String::from_utf8(frame.body().to_vec()).unwrap(),
        ));
        wire = &wire[n..];
    }
    out
}
fn talk(cfg: Option<&str>, jobs: impl Read) -> (Result<(), Error>, Vec<(String, String)>) {
    let mut out = Vec::new();
    let status = serve(head(HELLO, 0).chain(jobs), &mut out, cfg);
    let mut frames = replies(&out);
    assert!(frames.remove(0).0.contains(r#""t":"ready""#));
    (status, frames)
}
fn used(header: &str) -> u64 {
    let (_, tail) = header.split_once(r#""bytes_used":"#).unwrap();
    tail.split_once(',').unwrap().0.parse().unwrap()
}

#[test]
fn a_refused_header_gets_its_answer_without_any_body_byte() {
    let config = invoice_config(Edition::Cen, Syntax::UblInvoice, "2027-01-04");
    let enabled = Some(config.as_str());
    let decode = r#"{"version":1,"transcript_bytes":0,"window_bits":24,"remaining":4096}"#;
    let chart = |size: &str| format!(r#"{{"version":1,"width":{size},"height":842}}"#);
    let cases = [
        (
            None,
            "pdf.brotli.decode",
            512 * MIB,
            decode.into(),
            32 * MIB,
            "unsupported",
        ),
        (
            EXTENDED,
            "pdf.glyphs",
            512 * MIB,
            "{}".into(),
            32 * MIB,
            "unsupported",
        ),
        (
            EXTENDED,
            "pdf.brotli.decode",
            4096,
            decode.into(),
            4097,
            "limit",
        ),
        (
            EXTENDED,
            "pdf.brotli.decode",
            512 * MIB,
            decode.into(),
            256 * MIB + 1,
            "limit",
        ),
        (
            enabled,
            "invoice.validate",
            512 * MIB,
            r#"{"version":1}"#.into(),
            u64::MAX,
            "limit",
        ),
        (
            enabled,
            "invoice.validate",
            512 * MIB,
            r#"{"version":1}"#.into(),
            256 * MIB + 1,
            "limit",
        ),
        (enabled, "invoice.xml", 4096, "{}".into(), 4097, "limit"),
        (
            None,
            "pdf.brotli",
            512 * MIB,
            "{}".into(),
            16 * MIB + 1,
            "limit",
        ),
        (
            EXTENDED,
            "current.consolidate",
            512 * MIB,
            r#"{"version":1}"#.into(),
            MIB + 1,
            "limit",
        ),
        (
            EXTENDED,
            "current.consolidate",
            512 * MIB,
            r#"{"version":2}"#.into(),
            MIB,
            "invalid",
        ),
        (
            EXTENDED,
            "xlsx.calculate",
            512 * MIB,
            r#"{"version":1}"#.into(),
            MIB,
            "invalid",
        ),
        (
            None,
            "pdf.brotli",
            512 * MIB,
            r#"{"extra":1}"#.into(),
            MIB,
            "invalid",
        ),
        (
            EXTENDED,
            "chart.extract",
            512 * MIB,
            chart("0"),
            MIB,
            "invalid",
        ),
        (
            EXTENDED,
            "chart.extract",
            512 * MIB,
            chart("-595.28"),
            MIB,
            "invalid",
        ),
        (
            EXTENDED,
            "chart.extract",
            512 * MIB,
            chart("1e999"),
            MIB,
            "invalid",
        ),
        (
            EXTENDED,
            "chart.extract",
            512 * MIB,
            chart("\"595\""),
            MIB,
            "invalid",
        ),
    ];
    for (cfg, op, bytes, meta, body, code) in cases {
        let (status, frames) = talk(cfg, &head(&job(1, op, bytes, &meta), body)[..]);
        assert_eq!(status, Ok(()), "{op} {meta} {body}");
        assert_eq!(
            frames,
            [(
                format!(r#"{{"t":"fail","id":1,"code":"{code}"}}"#),
                String::new()
            )],
            "{op} {meta} {body}"
        );
    }
}

#[test]
fn a_truncated_body_never_gets_a_reply() {
    let config = invoice_config(Edition::Cen, Syntax::UblInvoice, "2027-01-04");
    let enabled = Some(config.as_str());
    let cases = [
        (None, "pdf.brotli", "{}"),
        (enabled, "invoice.xml", "{}"),
        (enabled, "invoice.validate", r#"{"version":1}"#),
    ];
    for (cfg, op, meta) in cases {
        let mut wire = head(&job(1, op, 65536, meta), 6);
        wire.extend(RAW);
        assert_eq!(talk(cfg, &wire[..]), (Err(Error::Io), vec![]), "{op}");
    }
}

struct Oversized {
    config: String,
    meta: [String; 2],
    body: Vec<u8>,
}
fn invoice_config(edition: Edition, syntax: Syntax, date: &str) -> String {
    let s = sample(edition, syntax, 1);
    let job = s.job().unwrap();
    let m = edition.metadata();
    format!(
        r#"{{"extended":true,"invoice":{{"scenario":"{}","closure_sha256":"{}","closure_bytes":{},"edition":"{}","profile":"{}","published":"{}","applies_from":"{}","policy_date":"{date}","syntax":"{syntax:?}","engine_build":"{}","stages":[{{"member":"schema/main.xsd"}},{{"member":"rules/main.sch","phase":"invoice"}}]}}}}"#,
        job.meta.scenario,
        job.meta.closure_sha256,
        job.meta.closure_bytes,
        m.id,
        edition.profile(),
        m.published_date,
        m.applies_from,
        job.request.engine_build
    )
}
fn oversized(edition: Edition, syntax: Syntax, date: &str) -> Oversized {
    let s = sample(edition, syntax, 1);
    let job = s.job().unwrap();
    let config = invoice_config(edition, syntax, date);
    let mut body = s.xml.as_bytes().to_vec();
    body.resize(MAX_XML as usize + 1, b' ');
    body.extend(&job.body[s.xml.len()..]);
    let standard = format!(
        r#""scenario":"{}","closure_sha256":"{}","closure_bytes":{}"#,
        job.meta.scenario, job.meta.closure_sha256, job.meta.closure_bytes
    );
    let binding = invoice_binding_sha256(&config, 0, 0, &body);
    let bound = format!(
        r#"{{"version":1,"binding_sha256":"{binding}",{standard},"outer_bytes":0,"xmp_bytes":0}}"#
    );
    Oversized {
        config,
        meta: [format!("{{{standard}}}"), bound],
        body,
    }
}

#[test]
fn an_oversized_invoice_is_judged_like_any_other_and_keeps_the_session() {
    let cen = oversized(Edition::Cen, Syntax::UblInvoice, "2027-01-04");
    let early = oversized(
        Edition::FacturX(Profile::Minimum),
        Syntax::CiiD25A1,
        "2026-12-07",
    );
    let stale = Sha256::digest(b"stale").to_string();
    let bound = |x: &Oversized| invoice_binding_sha256(&x.config, 0, 0, &x.body).to_string();
    let [standard, full] = &cen.meta;
    let unsafe_xml = r#"{"disposition":"incomplete","code":"E_XML_UNSAFE"}"#;
    let mismatch = r#"{"disposition":"incomplete","code":"E_FOR_UPSTREAM_MISMATCH""#;
    let cases = [
        (&cen, "invoice.xml", standard.clone(), unsafe_xml),
        (&cen, "invoice.validate", full.clone(), unsafe_xml),
        (
            &cen,
            "invoice.validate",
            full.replace(&bound(&cen), &stale),
            mismatch,
        ),
        (
            &cen,
            "invoice.validate",
            full.replace("\"cen\"", "\"xr\""),
            mismatch,
        ),
        (
            &cen,
            "invoice.validate",
            full.replace(r#""xmp_bytes":0"#, r#""xmp_bytes":9"#),
            mismatch,
        ),
        (
            &cen,
            "invoice.xml",
            standard.replace("\"cen\"", "\"xr\""),
            mismatch,
        ),
        (&early, "invoice.xml", early.meta[0].clone(), mismatch),
        (&early, "invoice.validate", early.meta[1].clone(), mismatch),
    ];
    for (case, op, meta, expected) in cases {
        let size = case.body.len() as u64;
        let first = head(&job(1, op, 64 * MIB, &meta), size);
        let mut second = head(&job(2, "pdf.brotli", 65536, "{}"), 5);
        second.extend(RAW);
        let (status, frames) = talk(
            Some(&case.config),
            first[..].chain(&case.body[..]).chain(&second[..]),
        );
        assert_eq!(status, Ok(()), "{op} {meta}");
        assert_eq!(frames.len(), 2, "{op} {meta} {frames:?}");
        let ((done, report), (next, plain)) = (&frames[0], &frames[1]);
        assert!(
            done.contains(r#""t":"done","id":1"#) && report.starts_with(expected),
            "{report}"
        );
        assert_eq!(
            report.contains(r#""policy":"unpublished""#),
            case.config == early.config,
            "{report}"
        );
        assert!(used(done) >= size, "{done}");
        assert!(
            next.contains(r#""t":"done","id":2"#) && plain == "a",
            "{next}"
        );

        let short = first[..].chain(&case.body[1..]);
        assert_eq!(talk(Some(&case.config), short), (Err(Error::Io), vec![]));
    }
}

#[test]
fn the_grant_pays_for_the_body() {
    let stage = stored_stage(&[139, 255, 255]);
    let run = |bytes| {
        let mut wire = head(
            &job(1, "pdf.brotli", bytes, "{}").replace("32768", "65536"),
            stage.len() as u64,
        );
        wire.extend(&stage);
        talk(None, &wire[..]).1.remove(0).0
    };
    let cost = used(&run(MIB));
    assert!(cost >= (stage.len() + 65536) as u64, "{cost}");
    assert_eq!(used(&run(cost)), cost);
    assert!(run(cost - 1).contains(r#""code":"limit""#));
}

fn text_sheet(formula: &str, text_bytes: u64) -> String {
    let revision = Sha256::digest(b"source");
    format!(
        r#"{{"revision":"{revision}","date_system":1900,"sheets":["S"],"cells":[{{"sheet":0,"cell":"A1","formula":"{formula}"}},{{"sheet":0,"cell":"B1","formula":"LEN(A1)"}}],"changed":[{{"sheet":0,"cell":"A1"}},{{"sheet":0,"cell":"B1"}}],"limits":{{"formula_steps":10000,"total_steps":100000,"array_cells":100,"depth":16,"text_bytes":{text_bytes}}}}}"#
    )
}
fn calculate(input: &str, bytes: u64) -> (String, String) {
    let meta = format!(
        r#"{{"version":1,"request_sha256":"{}"}}"#,
        Sha256::digest(input.as_bytes())
    );
    let mut wire = head(&job(1, "xlsx.calculate", bytes, &meta), input.len() as u64);
    wire.extend(input.as_bytes());
    talk(EXTENDED, &wire[..]).1.remove(0)
}

#[test]
fn generated_text_counts_against_text_bytes_once_per_formula() {
    let formula = r#"REPT(\"X\",1000)"#;
    let refused = r#""refusal":"E_FORMULA_BUDGET","budget":"TextBytes""#;
    for short in [1, 999] {
        let (_, reply) = calculate(&text_sheet(formula, short), 4 * MIB);
        assert_eq!(reply.matches(refused).count(), 2, "{reply}");
        assert!(!reply.contains("XX"), "{reply}");
    }
    let (_, reply) = calculate(&text_sheet(formula, 1000), 4 * MIB);
    assert!(
        reply.contains(&"X".repeat(1000)) && reply.contains(r#""type":"number","value":1000"#),
        "{reply}"
    );
}

#[test]
fn replay_agrees_with_the_service_at_every_tight_grant() {
    let input = text_sheet(r#"REPT(\"X\",3000)"#, 32768);
    let (mut completed, mut refused) = (0, 0);
    for bytes in (4096..40960).step_by(256) {
        let (header, reply) = calculate(&input, bytes);
        if header.contains("\"fail\"") {
            continue;
        }
        let grant = Grant {
            max_out: 32768,
            bytes,
            steps: 500_000_000,
            depth: 64,
            ms: 30000,
        };
        assert_eq!(
            verify_calculation(input.as_bytes(), grant, reply.as_bytes()),
            Ok(()),
            "{bytes} {reply}"
        );
        if reply.contains("TextBytes") {
            refused += 1;
        } else {
            completed += 1;
        }
    }
    assert!(completed > 0 && refused > 0, "{completed} {refused}");
}

struct Interrupted<R> {
    inner: R,
    pending: bool,
}
impl<R: Read> Read for Interrupted<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.pending = !self.pending;
        if self.pending {
            return Err(io::ErrorKind::Interrupted.into());
        }
        self.inner.read(&mut buf[..1])
    }
}

#[test]
fn a_signal_before_any_read_does_not_end_the_session() {
    let mut wire = head(HELLO, 0);
    for (id, op) in [(1, "invoice.xml"), (2, "pdf.brotli")] {
        wire.extend(head(&job(id, op, 65536, "{}"), 5));
        wire.extend(RAW);
    }
    let mut out = Vec::new();
    let input = Interrupted {
        inner: &wire[..],
        pending: false,
    };
    let config = invoice_config(Edition::Cen, Syntax::UblInvoice, "2027-01-04");
    assert_eq!(serve(input, &mut out, Some(&config)), Ok(()));
    let frames = replies(&out);
    assert_eq!(frames.len(), 3);
    assert!(frames[1].1.contains("E_FOR_UPSTREAM_MISMATCH"));
    assert_eq!(frames[2].1, "a");
}

fn stored_stage(header: &[u8]) -> Vec<u8> {
    let mut stage = header.to_vec();
    stage.extend([65; 65536]);
    stage.push(3);
    stage
}

#[test]
fn the_decoder_and_its_output_split_one_grant() {
    let window_1008 = (0x21_u32 | 65535 << 10 | 1 << 26).to_le_bytes();
    let window_65520 = [139, 255, 255];
    for header in [&window_1008[..], &window_65520] {
        let stage = stored_stage(header);
        let key = Sha256::digest(&stage);
        let plan = format!(r#"[{{"key":"{key}","original_len":65536,"decoded_cap":65536}}]"#);
        let limits = RecordLimits {
            max_record: 1 << 20,
            max_suffix: 1 << 20,
        };
        let record = Record { key, bytes: &stage };
        let body = encode_records(plan.as_bytes(), &[record], limits, MIB, &mut fuel()).unwrap();
        let run = |bytes| {
            let mut f = Fuel::new(bytes, 100_000_000, 64);
            let suffix = (body.len() - plan.len()) as u64;
            let out = transcript(&body, suffix, 24, 65536, 65572, &mut f)?;
            assert_eq!(&out[36..], [65; 65536]);
            Ok(())
        };
        assert_eq!(run(2 * 65536), Err(Error::Limit));
        assert_eq!(run(2 * 65536 + 1024), Ok(()));
    }
}

#![forbid(unsafe_code)]
#[path = "../../crates/weavon-einvoice-eval/tests/support/mod.rs"]
mod support;
use support::{fuel, sample};
use weavon_base::hash::Sha256;
use weavon_companion_ipc::{decode_frame, encode_frame};
use weavon_einvoice_eval::{Edition, Syntax};
use weavon_press_service::serve;

use weavon_base::json::{JsonKind, JsonValue};
use weavon_companion_ipc::records::MAX_XML;
use weavon_einvoice_eval::{Disposition, Profile};
use weavon_press_service::{invoice_binding_sha256, verify_invoice_response};

fn fixture(s: &support::Sample) -> (String, Vec<u8>, String) {
    let job = s.job().unwrap();
    let e = s.edition;
    let m = e.metadata();
    let outer = job.request.outer.unwrap_or_default();
    let xmp = job.request.xmp.unwrap_or_default();
    let body = [outer, xmp, &job.body].concat();
    let config = format!(
        r#"{{"extended":true,"invoice":{{"scenario":"{}","closure_sha256":"{}","closure_bytes":{},"edition":"{}","profile":"{}","published":"{}","applies_from":"{}","policy_date":"2027-01-04","syntax":"{:?}","engine_build":"{}","stages":[{{"member":"schema/main.xsd"}},{{"member":"rules/main.sch","phase":"invoice"}}]}}}}"#,
        job.meta.scenario,
        job.meta.closure_sha256,
        job.meta.closure_bytes,
        m.id,
        e.profile(),
        m.published_date,
        m.applies_from,
        s.syntax,
        job.request.engine_build
    );
    let binding = invoice_binding_sha256(&config, outer.len() as u64, xmp.len() as u64, &body);
    let meta = format!(
        r#"{{"version":1,"binding_sha256":"{binding}","scenario":"{}","closure_sha256":"{}","closure_bytes":{},"outer_bytes":{},"xmp_bytes":{}}}"#,
        job.meta.scenario,
        job.meta.closure_sha256,
        job.meta.closure_bytes,
        outer.len(),
        xmp.len()
    );
    (config, body, meta)
}

fn run(config: &str, body: &[u8], meta: &str) -> String {
    let header = format!(
        r#"{{"t":"job","id":1,"op":"invoice.validate","max_out":32768,"bytes":134217728,"steps":500000000,"depth":64,"ms":30000,"meta":{meta}}}"#
    );
    let hello = encode_frame(
        br#"{"t":"hello","core":"0.4.0","protocol":"companion-ipc-v1"}"#,
        &[],
        0,
        &mut fuel(),
    )
    .unwrap();
    let mut input = hello;
    input.extend((header.len() as u32).to_le_bytes());
    input.extend((body.len() as u64).to_le_bytes());
    input.extend(header.as_bytes());
    let mut out = Vec::new();
    use std::io::Read;
    serve(input.as_slice().chain(body), &mut out, Some(config)).unwrap();
    let offset = 12 + u32::from_le_bytes(out[..4].try_into().unwrap()) as usize;
    let reply = decode_frame(&out[offset..], 32768, &mut fuel()).unwrap();
    assert_eq!(
        reply.json().get("t").unwrap().kind(),
        JsonKind::String("done")
    );
    std::str::from_utf8(reply.body()).unwrap().into()
}

fn assert_code(result: &str, code: &str) {
    let doc = JsonValue::parse(result, &mut fuel()).unwrap();
    let r = doc.root();
    assert_eq!(
        r.get("disposition").unwrap().kind(),
        JsonKind::String("incomplete"),
        "{result}"
    );
    assert_eq!(r.get("code").unwrap().kind(), JsonKind::String(code));
}

fn export(label: &str, cfg: &str, body: &[u8], meta: &str) {
    if let Some(folder) = std::env::var_os("INVOICE_FIXTURES") {
        let dir = std::path::Path::new(&folder);
        for (suffix, data) in [
            ("config", cfg.as_bytes()),
            ("body", body),
            ("meta", meta.as_bytes()),
        ] {
            std::fs::write(dir.join(format!("{label}.{suffix}")), data).unwrap();
        }
    }
}

#[test]
fn unbound_extended_job_cannot_authorize_a_different_container() {
    let s = sample(Edition::FacturX(Profile::Minimum), Syntax::CiiD25A1, 2);
    let (cfg, mut body, meta) = fixture(&s);
    let prefix = meta.find(r#""binding_sha256""#).unwrap();
    let suffix = meta.find(r#""scenario""#).unwrap();
    let unbound = format!("{}{}", &meta[..prefix], &meta[suffix..]);
    body[0] ^= 1;
    assert_code(&run(&cfg, &body, &unbound), "E_FOR_UPSTREAM_MISMATCH");
}

#[test]
fn every_edition_and_syntax_replays_the_original_job() {
    let mut cases = vec![];
    for syntax in [Syntax::UblInvoice, Syntax::UblCreditNote, Syntax::CiiD16B] {
        cases.extend([(Edition::Cen, syntax), (Edition::XRechnung, syntax)]);
    }
    for p in Profile::ALL {
        for e in [Edition::FacturX(p), Edition::Zugferd(p)] {
            cases.push((e, Syntax::CiiD25A1));
        }
    }
    let xr = Edition::XRechnung.metadata();
    assert_eq!(
        (xr.rules, xr.cen_version, xr.oracle),
        (
            Some("xrechnung-schematron 2.6.0"),
            Some("1.3.16"),
            Some("KoSIT 1.6.3")
        )
    );
    assert_eq!(Edition::Cen.metadata().cen_version, Some("1.3.17"));
    for (ed, syntax) in cases {
        let s = sample(ed, syntax, 2);
        let j = s.job().unwrap();
        let (cfg, body, meta) = fixture(&s);
        let response = run(&cfg, &body, &meta);
        assert_eq!(
            verify_invoice_response(
                j.request,
                &j.body,
                j.meta,
                256 << 20,
                response.as_bytes(),
                &mut fuel()
            ),
            Ok(Disposition::Accepted)
        );
        assert!(response.contains(r#""rule":"HAS-LINES""#));
        let label = format!(
            "{}-{:?}-{}",
            j.meta.scenario,
            syntax,
            ed.profile().replace(' ', "_")
        );
        export(&label, &cfg, &body, &meta);
        if syntax == Syntax::CiiD25A1 {
            for (date, status) in [
                ("2026-12-07", "unpublished"),
                ("2026-12-08", "published"),
                ("2027-01-03", "published"),
                ("2027-01-04", "applicable"),
            ] {
                let changed = cfg.replace(
                    r#""policy_date":"2027-01-04""#,
                    &format!(r#""policy_date":"{date}""#),
                );
                let bind = |config: &str| {
                    invoice_binding_sha256(
                        config,
                        j.request.outer.unwrap().len() as u64,
                        j.request.xmp.unwrap().len() as u64,
                        &body,
                    )
                    .to_string()
                };
                let out = run(&changed, &body, &meta.replace(&bind(&cfg), &bind(&changed)));
                assert!(out.contains(&format!(r#""policy":"{status}""#)), "{out}");
                if date != "2027-01-04" {
                    assert_code(&out, "E_FOR_UPSTREAM_MISMATCH");
                }
            }
        }
    }
}

#[test]
fn stale_request_and_returned_pins_are_incomplete() {
    let s = sample(Edition::FacturX(Profile::Minimum), Syntax::CiiD25A1, 1);
    let job = s.job().unwrap();
    let (cfg, body, meta) = fixture(&s);
    let ok = run(&cfg, &body, &meta);
    for (a, b) in [
        ("Factur-X-1.10", "ZUGFeRD-2.6"),
        ("MINIMUM", "BASIC"),
        ("2027-01-04", "2027-01-05"),
        ("schema/main.xsd", "schema/other.xsd"),
        ("rules/main.sch", "rules/other.sch"),
        ("CiiD25A1", "CiiD16B"),
        ("2026-12-08", "2026-12-09"),
        (&job.meta.closure_sha256.to_string(), "bad"),
        (&job.request.engine_build.to_string(), "bad"),
        ("\"fx\"", "\"stale\""),
    ] {
        assert_ne!(cfg, cfg.replace(a, b));
        assert_code(
            &run(&cfg.replace(a, b), &body, &meta),
            "E_FOR_UPSTREAM_MISMATCH",
        );
    }
    for field in [
        "outer_sha256",
        "xml_sha256",
        "closure_sha256",
        "edition",
        "policy_date",
        "engine_build",
        "profile",
        "scenario",
        "syntax",
        "xmp_sha256",
        "member",
        "phase",
        "outcome",
        "rule",
        "location",
        "disposition",
    ] {
        let start = format!(r#""{field}":""#);
        let changed = ok.replacen(&start, &format!("{start}x"), 1);
        assert_ne!(changed, ok);
        let error = verify_invoice_response(
            job.request,
            &job.body,
            job.meta,
            256 << 20,
            changed.as_bytes(),
            &mut fuel(),
        )
        .unwrap_err();
        assert_eq!(
            (error.code(), error.disposition()),
            ("E_FOR_UPSTREAM_MISMATCH", Disposition::Incomplete)
        );
    }
    let mut changed = body.clone();
    changed[0] ^= 1;
    assert_code(&run(&cfg, &changed, &meta), "E_FOR_UPSTREAM_MISMATCH");
    let stages = [
        job.request.descriptor.stages[1],
        job.request.descriptor.stages[0],
    ];
    let mut stale = job.request;
    stale.descriptor.stages = &stages;
    assert_eq!(
        verify_invoice_response(
            stale,
            &job.body,
            job.meta,
            256 << 20,
            ok.as_bytes(),
            &mut fuel()
        )
        .unwrap_err()
        .code(),
        "E_FOR_UPSTREAM_MISMATCH"
    );
}

#[test]
fn closure_integrity_and_external_resolution() {
    let s = sample(Edition::Cen, Syntax::UblInvoice, 2);
    let job = s.job().unwrap();
    let (cfg, body, meta) = fixture(&s);
    let start = s.xml.len();
    let len = u32::from_le_bytes(body[start + 32..start + 36].try_into().unwrap()) as usize;
    let mut missing = body.clone();
    missing.drain(start..start + 36 + len);
    let mut extra = body.clone();
    let value = b"unused";
    let key = Sha256::digest(value);
    let mut at = start;
    while at < body.len() && &body[at..at + 32] < key.as_bytes() {
        at += 36 + u32::from_le_bytes(body[at + 32..at + 36].try_into().unwrap()) as usize;
    }
    extra.splice(
        at..at,
        [
            key.as_bytes().as_slice(),
            &(value.len() as u32).to_le_bytes(),
            value,
        ]
        .concat(),
    );
    let mut changed = body.clone();
    changed[start + 36] ^= 1;
    for b in [missing, extra, changed] {
        let update = |text: &str| {
            text.replace(
                &job.meta.closure_bytes.to_string(),
                &(b.len() - start).to_string(),
            )
        };
        let new = update(&cfg);
        let m = update(&meta).replace(
            &invoice_binding_sha256(&cfg, 0, 0, &body).to_string(),
            &invoice_binding_sha256(&new, 0, 0, &b).to_string(),
        );
        assert_code(&run(&new, &b, &m), "E_FOR_UPSTREAM_MISMATCH");
    }
    for path in [
        "https://example.invalid/a",
        "file:///secret",
        "/tmp/x",
        "../../escape",
        "C:\\x",
    ] {
        let mut unsafe_case = sample(Edition::Cen, Syntax::UblInvoice, 1);
        unsafe_case.files[0].1 = unsafe_case.files[0].1.replace("../common/basic.xsd", path);
        let (cfg, b, m) = fixture(&unsafe_case);
        assert_code(&run(&cfg, &b, &m), "E_XML_UNSAFE");
    }
}

#[test]
fn xml_cap_includes_no_record_bytes() {
    let s = sample(Edition::Cen, Syntax::UblInvoice, 1);
    let (cfg, body, meta) = fixture(&s);
    let old = invoice_binding_sha256(&cfg, 0, 0, &body).to_string();
    let mut data = Vec::with_capacity(MAX_XML as usize + 1 + body.len());
    data.extend_from_slice(s.xml.as_bytes());
    data.resize(MAX_XML as usize, b' ');
    data.extend_from_slice(&body[s.xml.len()..]);
    let bind =
        |data: &[u8]| meta.replace(&old, &invoice_binding_sha256(&cfg, 0, 0, data).to_string());
    let result = run(&cfg, &data, &bind(&data));
    assert!(result.contains(r#""disposition":"accepted""#), "{result}");
    data.insert(MAX_XML as usize, b' ');
    assert_code(&run(&cfg, &data, &bind(&data)), "E_XML_UNSAFE");
}

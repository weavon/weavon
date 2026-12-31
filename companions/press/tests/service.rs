#![forbid(unsafe_code)]
#[path = "../../crates/weavon-einvoice-eval/tests/support/mod.rs"]
mod support;

use support::{fuel, sample};
use weavon_base::{hash::Sha256, json::JsonValue};
use weavon_companion_ipc::{
    decode_frame, encode_frame,
    protocol::{Grant, JobMeta},
    records::*,
};
use weavon_einvoice_eval::{Edition, Profile, Severity, Syntax};
use weavon_press_service::{Error, serve, transcript, validate_invoice, verify_calculation};

const HELLO: &str = r#"{"t":"hello","core":"0.4.0","protocol":"companion-ipc-v1"}"#;
const CFG: &str = r#"{"extended":true}"#;
const RAW: &[u8] = &[11, 0, 128, 97, 3];
fn frame(h: &str, b: &[u8]) -> Vec<u8> {
    encode_frame(h.as_bytes(), b, 256 << 20, &mut fuel()).unwrap()
}
fn split(data: &[u8]) -> (&[u8], &[u8]) {
    let n = 12
        + u32::from_le_bytes(data[..4].try_into().unwrap()) as usize
        + u64::from_le_bytes(data[4..12].try_into().unwrap()) as usize;
    data.split_at(n)
}
fn job(op: &str, meta: &str, b: &[u8]) -> Vec<u8> {
    frame(
        &format!(
            r#"{{"t":"job","id":1,"op":"{op}","max_out":8388608,"bytes":67108864,"steps":100000000,"depth":64,"ms":30000,"meta":{meta}}}"#
        ),
        b,
    )
}
fn run(cfg: &str, op: &str, meta: &str, b: &[u8]) -> (String, Vec<u8>) {
    let mut data = frame(HELLO, &[]);
    data.extend(job(op, meta, b));
    let mut out = Vec::new();
    serve(&data[..], &mut out, Some(cfg)).unwrap();
    let (ready, reply) = split(&out);
    let ready = decode_frame(ready, 0, &mut fuel()).unwrap();
    assert!(
        std::str::from_utf8(ready.header())
            .unwrap()
            .contains("\"name\":\"press\"")
    );
    let res = decode_frame(reply, 8 << 20, &mut fuel()).unwrap();
    let h = std::str::from_utf8(res.header()).unwrap();
    if let Some(folder) = std::env::var_os("SERVICE_FIXTURES")
        && h.contains("\"done\"")
        && (op != "extract.chart" || res.body().starts_with(br#"{"schema":"weavon.number_graph"#))
        && (op != "pdf.brotli" || res.body().len() == 65536)
        && (op != "xlsx.calculate" || res.body().windows(6).any(|s| s == b"number"))
        && (op != "invoice.xml" || res.body().starts_with(br#"{"disposition":"accepted"#))
        && (op != "invoice.validate"
            || (cfg.contains("ZUGFeRD")
                && cfg.contains("EXTENDED")
                && res.body().starts_with(br#"{"disposition":"accepted"#)))
    {
        let file = std::path::Path::new(&folder).join(op);
        std::fs::write(format!("{}.input", file.display()), data).unwrap();
        std::fs::write(format!("{}.config", file.display()), cfg).unwrap();
        std::fs::write(format!("{}.output", file.display()), out.as_slice()).unwrap();
    }
    (h.into(), res.body().into())
}
fn success(cfg: &str, op: &str, meta: &str, b: &[u8]) -> String {
    let (h, out) = run(cfg, op, meta, b);
    assert!(h.contains("\"done\""), "{h}");
    JsonValue::parse_bytes(&out, &mut fuel()).unwrap();
    String::from_utf8(out).unwrap()
}
#[test]
fn protocol() {
    for input in [
        frame(HELLO, &[1]),
        job("pdf.brotli", "{}", RAW),
        frame(&HELLO.replace("0.4.0", "9.0.0"), &[]),
        vec![0; 11],
        vec![255; 12],
    ] {
        assert!(serve(&input[..], Vec::new(), None).is_err());
    }
    assert!(
        run("{}", "xlsx.calculate", "{}", b"")
            .0
            .contains("unsupported")
    );
    assert!(
        run(CFG, "xlsx.calculate", r#"{"version":2}"#, b"")
            .0
            .contains("invalid")
    );
    let mut bytes = frame(HELLO, &[]);
    bytes.extend(job("pdf.brotli", "{}", RAW));
    bytes.extend(job("pdf.brotli", "{}", RAW));
    assert_eq!(serve(&bytes[..], Vec::new(), None), Err(Error::Invalid));
}
#[test]
fn brotli_raw() {
    assert_eq!(run("{}", "pdf.brotli", "{}", RAW).1, b"a");
    for bad in [&RAW[..4], b"invalid data", b""] {
        let (h, out) = run("{}", "pdf.brotli", "{}", bad);
        assert!(h.contains("invalid") && out.is_empty());
    }
}
fn batch(codes: &[&[u8]], cap: usize) -> (Vec<u8>, u64) {
    let mut stages = Vec::new();
    let mut plan = Vec::new();
    for &coded in codes {
        let key = Sha256::digest(coded);
        stages.push(Record { key, bytes: coded });
        plan.push(format!(
            r#"{{"key":"{key}","original_len":5,"decoded_cap":{cap}}}"#
        ));
    }
    stages.sort_by_key(|r| r.key);
    stages.dedup_by_key(|r| r.key);
    let plan = format!("[{}]", plan.join(","));
    let out = encode_records(
        plan.as_bytes(),
        &stages,
        RecordLimits {
            max_record: 50,
            max_suffix: 1024,
        },
        4096,
        &mut fuel(),
    )
    .unwrap();
    let n = (out.len() - plan.len()) as u64;
    (out, n)
}
#[test]
fn repeated_uses_pay_again() {
    let (b, n) = batch(&[RAW, RAW], 1);
    let m = format!(r#"{{"version":1,"transcript_bytes":{n},"window_bits":24,"remaining":2}}"#);
    let (h, out) = run(CFG, "pdf.brotli.decode", &m, &b);
    assert!(h.contains("done"));
    assert_eq!(out.len(), 37);
    assert_eq!(&out[..32], Sha256::digest(RAW).as_bytes());
    assert_eq!(&out[32..], b"\x01\0\0\0a");
    for (w, left, cap) in [(10, 2, 37), (24, 1, 37), (24, 2, 36)] {
        assert_eq!(
            transcript(&b, n, w, left, cap, &mut fuel()),
            Err(Error::Limit)
        );
    }
    let mut tiny = weavon_base::Fuel::new(65536, 2, 24);
    assert_eq!(transcript(&b, n, 24, 2, 37, &mut tiny), Err(Error::Limit));
    let (b, n) = batch(&[RAW, RAW], 0);
    assert_eq!(transcript(&b, n, 24, 2, 37, &mut fuel()), Err(Error::Limit));
}
#[test]
fn foreign_duplicate_and_out_of_order() {
    let (b, n) = batch(&[RAW, &[11, 0, 128, 98, 3]], 2);
    let i = b.len() - n as usize;
    let mut v = b.clone();
    v[i] ^= 1;
    assert!(transcript(&v, n, 24, 99, 99, &mut fuel()).is_err());
    for start in [i, i + 41] {
        let mut v = b[..i].to_vec();
        v.extend(&b[start..start + 41]);
        v.extend(&b[i..i + 41]);
        assert_eq!(
            transcript(&v, n, 24, 99, 99, &mut fuel()),
            Err(Error::Invalid)
        );
    }
    assert!(transcript(&b, n - 1, 24, 99, 99, &mut fuel()).is_err());
}
fn invoice(s: &support::Sample, policy: &str) -> String {
    let job = s.job().unwrap();
    let e = job.request.descriptor.edition;
    let m = e.metadata();
    let pin = job.meta.closure_sha256;
    let n = job.meta.closure_bytes;
    let config = format!(
        r#"{{"extended":true,"invoice":{{"scenario":"{}","closure_sha256":"{pin}","closure_bytes":{n},"edition":"{}","profile":"{}","published":"{}","applies_from":"{}","policy_date":"{policy}","syntax":"{:?}","engine_build":"{}","stages":[{{"member":"schema/main.xsd"}},{{"member":"rules/main.sch","phase":"invoice"}}]}}}}"#,
        job.meta.scenario,
        m.id,
        e.profile(),
        m.published_date,
        m.applies_from,
        s.syntax,
        job.request.engine_build
    );
    let outer = job.request.outer.unwrap_or_default();
    let xmp = job.request.xmp.unwrap_or_default();
    let body = [outer, xmp, &job.body].concat();
    let binding = weavon_press_service::invoice_binding_sha256(
        &config,
        outer.len() as u64,
        xmp.len() as u64,
        &body,
    );
    let meta = format!(
        r#"{{"version":1,"binding_sha256":"{binding}","scenario":"{}","closure_sha256":"{pin}","closure_bytes":{n},"outer_bytes":{},"xmp_bytes":{}}}"#,
        job.meta.scenario,
        outer.len(),
        xmp.len()
    );
    let report = success(&config, "invoice.validate", &meta, &body);
    if outer.is_empty() {
        let standard = format!(
            r#"{{"scenario":"{}","closure_sha256":"{pin}","closure_bytes":{n}}}"#,
            job.meta.scenario
        );
        let basic = config.replace(r#""extended":true"#, r#""extended":false"#);
        assert_eq!(success(&basic, "invoice.xml", &standard, &job.body), report);
        let result = host::run("0.3.3", &basic, JobMeta::InvoiceXml(job.meta), &job.body);
        assert!(result.ends_with(&[report.as_bytes(), b"]}"].concat()));
        let stale = basic.replace(&pin.to_string(), &Sha256::digest(b"old").to_string());
        assert!(
            success(&stale, "invoice.xml", &standard, &job.body)
                .contains("E_FOR_UPSTREAM_MISMATCH")
        );
    }
    report
}
#[test]
fn dates_and_profiles() {
    for p in Profile::ALL {
        for e in [Edition::FacturX(p), Edition::Zugferd(p)] {
            let mut s = sample(e, Syntax::CiiD25A1, 2);
            let report = invoice(&s, "2027-01-04");
            assert!(
                report.contains("\"accepted\"")
                    && report.contains("\"published\":\"2026-12-08\"")
                    && report.contains("\"applies_from\":\"2027-01-04\""),
                "{report}"
            );
            for date in ["2026-12-07", "2026-12-08", "2027-01-03", "2027-02-29"] {
                assert!(invoice(&s, date).contains("E_FOR_UPSTREAM_MISMATCH"));
            }
            s.xmp = Some(s.xmp.unwrap().replace(p.label(), "WRONG"));
            let out = invoice(&s, "2027-01-04");
            assert!(out.contains("FX-PROFILE-MISMATCH") && out.contains("rejected"));
        }
    }
}
#[test]
fn unsafe_xml_and_pin_tamper() {
    let mut s = sample(Edition::Cen, Syntax::UblInvoice, 3);
    let good = invoice(&s, "2026-10-12");
    assert!(
        good.contains("\"accepted\"")
            && good.contains("\"info\":[{\"stage\":1,\"rule\":\"HAS-LINES\"")
    );
    let mut job = s.job().unwrap();
    let last = job.body.len() - 1;
    job.body[last] ^= 1;
    let err =
        validate_invoice(job.request, &job.body, job.meta, 256 << 20, &mut fuel()).unwrap_err();
    assert_eq!(err.code(), "E_FOR_UPSTREAM_MISMATCH");
    s.xml
        .insert_str(0, r#"<!DOCTYPE bill SYSTEM "file:///private/data">"#);
    let result = invoice(&s, "2027-01-04");
    assert!(result.contains("E_XML_UNSAFE") && !result.contains("/private"));
}
#[test]
fn xml_limit_and_closure_shape() {
    let s = sample(Edition::Cen, Syntax::CiiD16B, 1);
    let job = s.job().unwrap();
    let mut too_big = vec![0; MAX_XML as usize + 1];
    too_big.extend_from_slice(&job.body[s.xml.len()..]);
    assert_eq!(
        validate_invoice(job.request, &too_big, job.meta, 256 << 20, &mut fuel())
            .unwrap_err()
            .code(),
        "E_XML_UNSAFE"
    );
    for delta in [-1, 1] {
        let meta = InvoiceMeta {
            closure_bytes: job.meta.closure_bytes.checked_add_signed(delta).unwrap(),
            ..job.meta
        };
        assert_eq!(
            validate_invoice(job.request, &job.body, meta, 256 << 20, &mut fuel())
                .unwrap_err()
                .code(),
            "E_FOR_UPSTREAM_MISMATCH"
        );
    }
    let mut extra = job.body.clone();
    extra.extend_from_slice(&[255; 32]);
    extra.extend_from_slice(&[0; 4]);
    let mut req = job.request;
    req.descriptor.ipc.declared_closure_bytes += 36;
    let meta = InvoiceMeta {
        closure_bytes: job.meta.closure_bytes + 36,
        ..job.meta
    };
    assert!(validate_invoice(req, &extra, meta, 256 << 20, &mut fuel()).is_err());
}
#[test]
fn kosit_info_stays_separate() {
    let mut s = sample(Edition::XRechnung, Syntax::CiiD16B, 1);
    s.files[6].1=s.files[6].1.replace("</rule>",r#"<report id="CII-SR-465" flag="warning" test="true()"/><report id="CII-SR-466" flag="warning" test="true()"/><report id="CII-SR-475" flag="fatal" test="true()"/><report id="CII-SR-476" flag="fatal" test="true()"/></rule>"#);
    let job = s.job().unwrap();
    let report =
        validate_invoice(job.request, &job.body, job.meta, 256 << 20, &mut fuel()).unwrap();
    assert_eq!(
        report
            .by_severity(Severity::Error)
            .map(|x| x.rule_id.as_str())
            .collect::<Vec<_>>(),
        ["CII-SR-465", "CII-SR-466"]
    );
    assert_eq!(report.by_severity(Severity::Info).count(), 3);
    let mut stale = job.request;
    stale.engine_build = Sha256::digest(b"wrong");
    assert!(report.verify(stale, s.xml.as_bytes(), &mut fuel()).is_err());
}
fn calc(n: u64) -> String {
    format!(
        r#"{{"revision":"{}","date_system":1900,"sheets":["Data"],"cells":[{{"sheet":0,"cell":"A1","value":2}},{{"sheet":0,"cell":"B1","formula":"A1*3"}},{{"sheet":0,"cell":"C1","formula":"RAND()"}},{{"sheet":0,"cell":"D1","formula":"1/0"}},{{"sheet":0,"cell":"E1","formula":"A1>1"}}],"changed":[{{"sheet":0,"cell":"B1"}},{{"sheet":0,"cell":"C1"}},{{"sheet":0,"cell":"D1"}},{{"sheet":0,"cell":"E1"}}],"limits":{{"formula_steps":{n},"total_steps":10000,"array_cells":100,"depth":40,"text_bytes":4096}}}}"#,
        Sha256::digest(b"source")
    )
}
fn calculate(input: &str) -> (String, Vec<u8>) {
    run(
        CFG,
        "xlsx.calculate",
        &format!(
            r#"{{"version":1,"request_sha256":"{}"}}"#,
            Sha256::digest(input.as_bytes())
        ),
        input.as_bytes(),
    )
}
#[test]
fn typed_and_bound() {
    let input = calc(100);
    let (_, body) = calculate(&input);
    let s = std::str::from_utf8(&body).unwrap();
    assert!(
        s.contains(r#""type":"number","value":6"#)
            && s.contains("E_FORMULA_UNEVALUATED")
            && s.contains("#DIV/0!")
            && s.contains(r#""type":"bool","value":true"#),
        "{s}"
    );
    let g = Grant {
        max_out: 8 << 20,
        bytes: 64 << 20,
        steps: 100000000,
        depth: 64,
        ms: 30000,
    };
    verify_calculation(input.as_bytes(), g, &body).unwrap();
    for bad in [
        s.replace("6}", "7}"),
        s.replace("B1", "C1"),
        s.replace("number", "text"),
        s.replace("E1", "F1"),
        s.replace("revision", "stale"),
    ] {
        assert!(verify_calculation(input.as_bytes(), g, bad.as_bytes()).is_err());
    }
    assert!(
        String::from_utf8(calculate(&calc(0)).1)
            .unwrap()
            .contains("E_FORMULA_BUDGET")
    );
    for wrong in ["C1", "Z1", "XFE1"] {
        assert!(
            calculate(&input.replace("\"B1\"", &format!("\"{wrong}\"")).replacen(
                &format!("\"{wrong}\""),
                "\"B1\"",
                1
            ))
            .0
            .contains("invalid")
        );
    }
}
#[test]
fn hooks() {
    let meta = r#"{"version":1}"#;
    let input=br#"{"text":"1. Term. The term is two years.\n2. Fee. The fee is $500 each month.\n","clause":"In Section 2, \"$500\" is replaced with \"$650\".","section":"Section 2","find":"$500","replace":"$650","effective":"2026-02-01","as_of":"2026-03-01"}"#;
    let out = success(CFG, "current.consolidate", meta, input);
    let result = host::run(
        "0.3.3",
        CFG,
        JobMeta::CurrentConsolidate {
            as_of: "2026-03-01",
        },
        input,
    );
    assert!(result.ends_with(&[out.as_bytes(), b"]}"].concat()));
    assert!(out.contains("fee is $650"));
    let rollover=br#"{"label":"Sales","history":[{"period":"P1","value":"20","reported":"20"},{"period":"P2","value":"30","reported":"30"}],"current":{"period":"P3","value":"40"}}"#;
    let out = success(CFG, "update.rollover", meta, rollover);
    let request = JobMeta::ReportRollover {
        period: "P3",
        workbook_sha256: Sha256::digest(rollover),
    };
    assert!(
        host::run("0.3.3", CFG, request, rollover).ends_with(&[out.as_bytes(), b"]}"].concat())
    );
    assert_eq!(out, success(CFG, "report.rollover", meta, rollover));
    assert!(out.contains("weavon.resolution") && out.contains("weavon.number_graph"));
    assert!(
        success(
            CFG,
            "extract.chart",
            r#"{"version":1,"width":595,"height":842}"#,
            b"bad"
        )
        .contains("refusal")
    );
}

#[test]
fn chart_extraction_with_calibrated_axes() {
    let page = b"q 1 0 0 1 20 30 cm 0 G 0 0 300 300 re S
0 0 m 0 -5 l S 150 0 m 150 -5 l S 300 0 m 300 -5 l S
0 0 m -4 0 l S 0 150 m -4 150 l S 0 300 m -4 300 l S
BT /F1 10 Tf 1 0 0 1 -2.5 -15 Tm (0) Tj 150 0 Td (1) Tj 150 0 Td (2) Tj ET
BT /F1 10 Tf 1 0 0 1 -12 -3 Tm (0) Tj 0 150 Td (10) Tj 0 150 Td (20) Tj ET
q 0 0 300 300 re W n 0 1 1 0 K 0 75 m 150 225 l 300 150 l S Q Q";
    let mut pdf = b"%PDF-1.4\n".to_vec();
    let mut xref = String::from("xref\n0 6\n0000000000 65535 f \n");
    for (i,object) in [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 420 420] /Resources << /Font << /F1 5 0 R >> >> /Contents 4 0 R >>",
        &format!("<< /Length {} >>\nstream\n{}\nendstream",page.len(),std::str::from_utf8(page).unwrap()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>",
    ].into_iter().enumerate(){
        xref.push_str(&format!("{:010} 00000 n \n",pdf.len()));
        pdf.extend(format!("{} 0 obj\n{object}\nendobj\n",i+1).as_bytes());
    }
    pdf.extend(
        format!(
            "{xref}trailer\n<< /Size 6 /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",
            pdf.len()
        )
        .as_bytes(),
    );
    let graph = success(
        CFG,
        "extract.chart",
        r#"{"version":1,"width":420,"height":420}"#,
        &pdf,
    );
    let result = host::run("0.3.3", CFG, JobMeta::ChartExtract { panel: 0 }, &pdf);
    assert!(result.ends_with(&[graph.as_bytes(), b"]}"].concat()));
    let a4 = success(
        CFG,
        "chart.extract",
        r#"{"version":1,"width":595.28,"height":841.89}"#,
        &pdf,
    );
    assert!(
        a4.contains(r#""page_width":595.28,"page_height":841.89"#),
        "{a4}"
    );
    assert_eq!(
        a4.replace("595.28", "420").replace("841.89", "420"),
        graph,
        "the page size changed a data point"
    );
    assert_eq!(
        graph,
        success(
            CFG,
            "chart.extract",
            r#"{"version":1,"width":420,"height":420}"#,
            &pdf
        )
    );
    assert!(
        graph.contains("weavon.number_graph") && graph.contains(&Sha256::digest(&pdf).to_string()),
        "{graph}"
    );
}
#[test]
fn raw_stage_crosses_chunk_boundary() {
    let mut coded = vec![139, 255, 255];
    let plain = vec![65; 65536];
    coded.extend(&plain);
    coded.push(3);
    let (h, out) = run("{}", "pdf.brotli", "{}", &coded);
    assert!(h.contains("done"), "{h}");
    assert_eq!(out, plain);
}

#[test]
fn invalid_grant_and_limit_are_terminal() {
    let h = r#"{"t":"job","id":1,"op":"pdf.brotli","max_out":1,"bytes":1024,"steps":1,"depth":8,"ms":30000,"meta":{}}"#;
    let mut out = Vec::new();
    let input = [
        frame(HELLO, &[]),
        frame(h, RAW),
        job("pdf.brotli", "{}", RAW),
    ]
    .concat();
    serve(&input[..], &mut out, None).unwrap();
    let response = decode_frame(split(&out).1, 0, &mut fuel()).unwrap();
    assert_eq!(response.header(), br#"{"t":"fail","id":1,"code":"limit"}"#);
    let input = [
        frame(HELLO, &[]),
        frame(&h.replace("\"steps\":1", "\"steps\":0"), RAW),
    ]
    .concat();
    assert!(serve(&input[..], Vec::new(), None).is_err());
}

#[test]
fn unconfigured_invoices_are_neither_advertised_nor_dispatched() {
    for config in ["{}", CFG] {
        let mut ready = Vec::new();
        serve(&frame(HELLO, &[])[..], &mut ready, Some(config)).unwrap();
        let frame = decode_frame(&ready, 0, &mut fuel()).unwrap();
        assert!(
            !std::str::from_utf8(frame.header())
                .unwrap()
                .contains("invoice.")
        );
        for op in ["invoice.xml", "invoice.validate"] {
            assert!(run(config, op, "{}", &[]).0.contains("unsupported"));
        }
    }
}

#[path = "../../tests/host.rs"]
mod host;

#[test]
fn host_negotiates_a_subset_and_receives_raw_brotli() {
    for core in ["0.3.3", "0.4.0"] {
        assert_eq!(host::run(core, CFG, JobMeta::PdfBrotli, RAW), b"a");
        let hello = HELLO.replace("0.4.0", core);
        let mut input = frame(&hello, &[]);
        input.extend(job("pdf.brotli", "{}", RAW));
        let mut out = Vec::new();
        serve(input.as_slice(), &mut out, None).unwrap();
        assert_eq!(
            decode_frame(split(&out).1, 1, &mut fuel()).unwrap().body(),
            b"a"
        );
    }
}

#[test]
fn host_requires_supported_schemas_and_configured_operations() {
    let hello = |ops: &str| {
        frame(
            &format!(r#"{{"t":"hello","core":"0.3.3","protocol":"companion-ipc-v1","ops":{ops}}}"#),
            &[],
        )
    };
    for ops in [
        "[]",
        "{}",
        r#"{"pdf.brotli":2}"#,
        r#"{"invoice.xml":1}"#,
        r#"{"pdf.brotli":1,"pdf.glyphs":1}"#,
    ] {
        let mut replies = Vec::new();
        assert!(serve(&hello(ops)[..], &mut replies, None).is_err());
        assert!(replies.is_empty());
    }
    let mut input = hello(r#"{"pdf.brotli":1}"#);
    input.extend(job("pdf.brotli", "{}", RAW));
    assert_eq!(
        serve(input.as_slice(), Vec::new(), None),
        Err(Error::Invalid)
    );
}

#[test]
fn host_binds_workbook_changes_and_date_system() {
    let body = calc(100);
    let meta = JobMeta::XlsxCalculate {
        changes_sha256: Sha256::digest(body.as_bytes()),
        date_system: 1900,
    };
    let result = host::run("0.3.3", CFG, meta, body.as_bytes());
    assert!(result.ends_with(&[calculate(&body).1.as_slice(), b"]}"].concat()));
}

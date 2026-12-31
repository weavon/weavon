#![forbid(unsafe_code)]
use weavon_base::{
    Fuel,
    hash::Sha256,
    json::{JsonKind, JsonValue},
};
use weavon_companion_ipc::{
    decode_frame, encode_frame,
    records::{Record, RecordLimits, encode_records},
};
use weavon_proof_service::{Error, pins, produce, replay, serve};
fn fuel() -> Fuel {
    Fuel::new(2 << 30, 200_000_000_000, 64)
}

const SEGMENTS: [u8; 10] = [63, 6, 91, 79, 102, 109, 125, 7, 127, 111];
fn digit(n: usize, inset: i16) -> Vec<[[i16; 2]; 4]> {
    let bars = [
        (10, 90, 50, 100),
        (50, 55, 60, 90),
        (50, 10, 60, 45),
        (10, 0, 50, 10),
        (0, 10, 10, 45),
        (0, 55, 10, 90),
        (10, 45, 50, 55),
    ];
    bars.into_iter()
        .enumerate()
        .filter(|(i, _)| SEGMENTS[n] & (1 << i) != 0)
        .map(|(_, (x, y, r, t))| [[x + inset, y], [x + inset, t], [r, t], [r, y]])
        .collect()
}
fn font() -> Vec<u8> {
    let mut loca = Vec::new();
    let mut glyf = Vec::new();
    loca.extend(0u32.to_be_bytes());
    for i in 0..10 {
        loca.extend((glyf.len() as u32).to_be_bytes());
        let data = digit(i, 0);
        glyf.extend((data.len() as i16).to_be_bytes());
        glyf.extend([0; 8]);
        for j in 1..=data.len() {
            glyf.extend(((j * 4 - 1) as u16).to_be_bytes())
        }
        glyf.extend([0; 2]);
        glyf.extend(vec![1; data.len() * 4]);
        for axis in 0..2 {
            let mut last = 0;
            for point in data.iter().flatten() {
                glyf.extend((point[axis] - last).to_be_bytes());
                last = point[axis];
            }
        }
    }
    loca.extend((glyf.len() as u32).to_be_bytes());
    loca.extend((glyf.len() as u32).to_be_bytes());
    let mut head = vec![0; 54];
    head[51] = 1;
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    let mut font = vec![0; 76];
    font[1] = 1;
    font[5] = 4;
    for (i, (name, data)) in [
        (b"head", head),
        (b"loca", loca),
        (b"glyf", glyf),
        (b"maxp", vec![0, 1, 0, 0, 0, 12]),
    ]
    .into_iter()
    .enumerate()
    {
        let p = 12 + i * 16;
        let off = font.len() as u32;
        font[p..p + 4].copy_from_slice(name);
        font[p + 8..p + 12].copy_from_slice(&off.to_be_bytes());
        font[p + 12..p + 16].copy_from_slice(&(data.len() as u32).to_be_bytes());
        font.extend(data);
    }
    font
}
fn config() -> String {
    let mut rows = Vec::new();
    for family in ["a", "b"] {
        for i in 0..10 {
            let shape = format!("{:?}", digit(i, i16::from(family == "b"))).replace(' ', "");
            rows.push(format!(r#"{{"reference_id":"{family}.{i}","text":"{i}","class":"d{i}","family":"{family}","outline":"{shape}"}}"#));
        }
    }
    format!(
        r#"{{"references":[{}],"normalization":"{{\"support\":{{\"distance\":50,\"margin\":5}},\"discrepancy\":{{\"distance\":5,\"rival\":15,\"margin\":5,\"next\":5,\"family\":175}}}}"}}"#,
        rows.join(",")
    )
}
fn stream(data: &[u8], filter: &str) -> Vec<u8> {
    [
        format!("<< /Length {} {filter} >>\nstream\n", data.len()).as_bytes(),
        data,
        b"\nendstream",
    ]
    .concat()
}
fn pdf(contents: &[u8], filter: &str, map: &[(u16, u16, &str)]) -> Vec<u8> {
    document(pdf_objects(contents, filter, map))
}
fn pdf_objects(contents: &[u8], filter: &str, map: &[(u16, u16, &str)]) -> [Vec<u8>; 11] {
    let mut cmap = format!("begincmap\n{} beginbfchar\n", map.len());
    let mut gids = vec![0; 2 * usize::from(map.iter().map(|r| r.0).max().unwrap_or(0) + 1)];
    for &(code, gid, text) in map {
        let at = usize::from(code) * 2;
        gids[at..at + 2].copy_from_slice(&gid.to_be_bytes());
        if !text.is_empty() {
            let unicode = text
                .encode_utf16()
                .map(|c| format!("{c:04x}"))
                .collect::<String>();
            cmap.push_str(&format!("<{code:04x}> <{unicode}>\n"));
        }
    }
    cmap.push_str("endbfchar\nendcmap");
    [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F 5 0 R /T 11 0 R >> >> >>".to_vec(),
        stream(contents,filter),
        b"<< /Type /Font /Subtype /Type0 /BaseFont /Seven /Encoding /Identity-H /DescendantFonts [6 0 R] /ToUnicode 7 0 R >>".to_vec(),
        b"<< /Type /Font /Subtype /CIDFontType2 /FontDescriptor 8 0 R /CIDToGIDMap 10 0 R >>".to_vec(),
        stream(cmap.as_bytes(),""),
        b"<< /Type /FontDescriptor /FontFile2 9 0 R >>".to_vec(),
        stream(&font(),""),
        stream(&gids,""),
        b"<< /Type /Font /Subtype /Type3 >>".to_vec()
    ]
}
fn document(objects: impl IntoIterator<Item = Vec<u8>, IntoIter: ExactSizeIterator>) -> Vec<u8> {
    let objects = objects.into_iter();
    let size = objects.len() + 1;
    let mut source = b"%PDF-1.7\n".to_vec();
    let mut entries = String::new();
    for (i, obj) in objects.enumerate() {
        entries.push_str(&format!("{:010} 00000 n \n", source.len()));
        source.extend(format!("{} 0 obj\n", i + 1).as_bytes());
        source.extend(obj);
        source.extend(b"\nendobj\n");
    }
    source.extend(format!("xref\n0 {size}\n0000000000 65535 f \n{entries}trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{}\n%%EOF\n",source.len()).as_bytes());
    source
}
fn launch(data: &[u8], suffix: u64, cfg: &str) -> (String, Vec<u8>) {
    let settings = JsonValue::parse(cfg, &mut fuel()).unwrap();
    let (p, r) = pins(settings.root(), &mut fuel()).unwrap();
    let mut input = encode_frame(
        br#"{"t":"hello","core":"0.4.0","protocol":"companion-ipc-v1"}"#,
        &[],
        0,
        &mut fuel(),
    )
    .unwrap();
    let h = format!(
        r#"{{"t":"job","id":1,"op":"pdf.glyphs","max_out":33554432,"bytes":2147483648,"steps":200000000000,"depth":64,"ms":60000,"meta":{{"policy_sha256":"{p}","references_sha256":"{r}","transcript_bytes":{suffix}}}}}"#
    );
    input.extend(encode_frame(h.as_bytes(), data, 256 << 20, &mut fuel()).unwrap());
    let mut output = Vec::new();
    serve(&input[..], &mut output, Some(cfg)).unwrap();
    let n = 12 + u32::from_le_bytes(output[..4].try_into().unwrap()) as usize;
    assert!(
        std::str::from_utf8(&output[12..n])
            .unwrap()
            .contains("\"ops\":[\"pdf.glyphs\"]")
    );
    let reply = decode_frame(&output[n..], 32 << 20, &mut fuel()).unwrap();
    if let Some(folder) = std::env::var_os("SERVICE_FIXTURES")
        && suffix == 0
        && !reply.body().is_empty()
    {
        let dir = std::path::Path::new(&folder);
        std::fs::write(dir.join("pdf.glyphs.config"), cfg).unwrap();
        std::fs::write(dir.join("pdf.glyphs.input"), input).unwrap();
        std::fs::write(dir.join("pdf.glyphs.output"), &output).unwrap();
    }
    (
        String::from_utf8(reply.header().into()).unwrap(),
        reply.body().to_vec(),
    )
}
#[test]
fn clean_and_all_directed_single_digit_swaps() {
    let cfg = config();
    let names = (0..10).map(|i| i.to_string()).collect::<Vec<_>>();
    for spoof in [false, true] {
        let mut codes = String::new();
        let mut map = Vec::new();
        for gid in 1..=10 {
            for (i, name) in names.iter().enumerate() {
                if (i + 1 == gid) == spoof {
                    continue;
                }
                let code = (map.len() + 1) as u16;
                codes.push_str(&format!("{code:04x}"));
                map.push((code, gid as u16, name.as_str()));
            }
        }
        let body = pdf(format!("BT /F 12 Tf <{codes}> Tj ET").as_bytes(), "", &map);
        let (h, out) = launch(&body, 0, &cfg);
        assert!(h.contains("done"), "{h}");
        let doc = JsonValue::parse_bytes(&out, &mut fuel()).unwrap();
        let root = doc.root();
        let cert = root.get("certificate").unwrap();
        assert_eq!(
            cert.get("schema_version").unwrap().kind(),
            JsonKind::String("1.1")
        );
        let coverage = cert.get("coverage").unwrap();
        let n = if spoof { "90" } else { "10" };
        for name in ["covered", "total"] {
            assert_eq!(coverage.get(name).unwrap().kind(), JsonKind::Number(n));
        }
        let response = std::str::from_utf8(&out).unwrap();
        if spoof {
            assert_eq!(response.matches("glyph_mapping_discrepancy").count(), 90);
        } else {
            assert_eq!(root.get("findings").unwrap().kind(), JsonKind::Array(0));
        }
    }
}
#[test]
fn all_structural_rules_and_visibility() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let body=pdf(b"BT /F 12 Tf <00010002000300040005> Tj 3 Tr <0006> Tj 7 Tr <0006> Tj 0 Tr /T 9 Tf (....) Tj ET","",&[(1,1,""),(2,1,"abcd"),(3,1,"0"),(4,1," "),(5,11,"ink"),(6,11,"hidden")]);
    let result = produce(&body, 0, cfg.root(), &mut fuel()).unwrap();
    assert_eq!(result.findings.matches("unmapped_visible_glyph").count(), 1);
    assert_eq!(
        result
            .findings
            .matches("ink_text_polarity_mismatch")
            .count(),
        2
    );
    assert!(
        result.findings.contains("multi_char_expansion")
            && result
                .findings
                .contains("duplicate_outline_divergent_mapping")
    );
    assert_eq!(result.evidence.matches("type3_font").count(), 4);
    assert!(result.certificate.contains("\"total\":9"));
    assert!(!result.inventory.contains("hidden"));
    replay(&body, 0, cfg.root(), &result, &mut fuel()).unwrap();
}
#[test]
fn ambiguity_ligatures_arabic_and_leaders() {
    let cfg = JsonValue::parse(
        &config().replace("\"class\":\"d0\"", "\"class\":\"d1\""),
        &mut fuel(),
    )
    .unwrap();
    let body = pdf(
        b"BT /F 12 Tf [<00010002> -80 <0003000400050006000700080009000a>] TJ /T 12 Tf (.-.-.-) Tj ET",
        "",
        &[
            (1, 1, "1"),
            (2, 2, "ffi"),
            (3, 3, "الله"),
            (4, 4, "ب"),
            (5, 4, "ﺑ"),
            (6, 5, "A\u{30a}"),
            (7, 5, "Å"),
            (8, 2, "ﬃ"),
            (9, 6, "각"),
            (10, 6, "각"),
        ],
    );
    let out = produce(&body, 0, cfg.root(), &mut fuel()).unwrap();
    assert_eq!(out.findings, "[]");
    assert!(out.certificate.contains("\"covered\":0") && out.certificate.contains("\"total\":16"));
    replay(&body, 0, cfg.root(), &out, &mut fuel()).unwrap();
}
#[test]
fn tampered_pins_distances_mapping_and_nested_verdicts() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let source = |s: &str| pdf(b"BT /F 12 Tf <00010001> Tj ET", "", &[(1, 1, s)]);
    let original = source("0");
    let mut b = produce(&original, 0, cfg.root(), &mut fuel()).unwrap();
    replay(&original, 0, cfg.root(), &b, &mut fuel()).unwrap();
    assert!(replay(&source("8"), 0, cfg.root(), &b, &mut fuel()).is_err());
    assert!(b.certificate.contains("\"covered\":2"));
    let correct = b.certificate.clone();
    for wrong in [
        correct.replace("\"covered\":2", "\"covered\":1"),
        correct.replace("\"1.1\"", "\"1.0\""),
        correct.replace("pdf.glyph-v1", "pdf.glyph-v2"),
    ] {
        b.certificate = wrong;
        assert!(replay(&original, 0, cfg.root(), &b, &mut fuel()).is_err());
    }
    b.certificate = correct;
    let good = b.evidence.clone();
    for k in [
        "verdict",
        "passed",
        "valid",
        "status",
        "is_valid",
        "checked",
        "accepted",
        "ok",
        "pass",
        "outcome",
        "decision",
        "verified",
        "proof_status",
        "checker_verdict",
    ] {
        b.evidence = good.replace("\"glyph\":0", &format!("\"glyph\":0,\"{k}\":true"));
        assert_eq!(
            replay(&original, 0, cfg.root(), &b, &mut fuel()),
            Err(Error::Invalid)
        );
    }
    b.evidence = good.replacen("[0,0,0,0]", "[1,0,0,0]", 1);
    let before = Sha256::digest(good.as_bytes()).to_string();
    let after = Sha256::digest(b.evidence.as_bytes()).to_string();
    assert_ne!(before, after);
    b.certificate = b
        .certificate
        .replace(&before, &after)
        .replace(&before[..32], &after[..32]);
    assert_eq!(
        weavon_proof_check::wire::replay_certificate(b.certificate.as_bytes(), &mut fuel())
            .unwrap(),
        weavon_proof_check::wire::CheckerResult::Verified
    );
    assert!(replay(&original, 0, cfg.root(), &b, &mut fuel()).is_err());
}
#[test]
fn transcript_binding() {
    let raw = b"BT /T 12 Tf (....) Tj ET";
    let coded = [
        &[
            11 | ((raw.len() - 1) << 7) as u8,
            ((raw.len() - 1) >> 1) as u8,
            128,
        ][..],
        raw,
        &[3],
    ]
    .concat();
    let source = pdf(&coded, "/Filter /BrotliDecode", &[]);
    let key = Sha256::digest(&coded);
    let good = Record { key, bytes: raw };
    let make = |records: &[Record<'_>]| {
        encode_records(
            &source,
            records,
            RecordLimits {
                max_record: 1024,
                max_suffix: 4096,
            },
            65536,
            &mut fuel(),
        )
        .unwrap()
    };
    let data = make(&[good]);
    let suffix = (data.len() - source.len()) as u64;
    let cfg = config();
    let (h, out) = launch(&data, suffix, &cfg);
    assert!(h.contains("done"), "{h}");
    assert!(std::str::from_utf8(&out).unwrap().contains("type3_font"));
    let mut extra = [
        good,
        Record {
            key: Sha256::digest(b"extra"),
            bytes: b"other",
        },
    ];
    extra.sort_by_key(|r| r.key);
    let mut altered = data.clone();
    *altered.last_mut().unwrap() ^= 1;
    let settings = JsonValue::parse(&cfg, &mut fuel()).unwrap();
    let evidence = produce(&data, suffix, settings.root(), &mut fuel()).unwrap();
    replay(&data, suffix, settings.root(), &evidence, &mut fuel()).unwrap();
    for invalid in [make(&extra), source.clone(), altered] {
        let length = (invalid.len() - source.len()) as u64;
        assert!(replay(&invalid, length, settings.root(), &evidence, &mut fuel()).is_err());
        assert!(
            launch(&invalid, (invalid.len() - source.len()) as u64, &cfg)
                .0
                .contains("invalid")
        );
    }
}
#[test]
fn malformed_pdf_and_budget() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let source = pdf(b"BT /F 12 Tf <0001> Tj ET", "", &[(1, 1, "1")]);
    for end in [0, 5, 48, source.len() - 12] {
        assert!(produce(&source[..end], 0, cfg.root(), &mut fuel()).is_err());
    }
    assert_eq!(
        produce(&source, 0, cfg.root(), &mut Fuel::new(65536, 1, 64)),
        Err(Error::Limit)
    );
}

#[test]
fn independent_clean_and_spoof_documents() {
    let c = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let mut clean = 0;
    let mut detected = 0;
    for digit in 0..10 {
        for claim in 0..10 {
            let source = pdf(
                b"BT /F 14 Tf <0001> Tj ET",
                "",
                &[(1, digit + 1, &claim.to_string())],
            );
            let b = produce(&source, 0, c.root(), &mut fuel()).unwrap();
            replay(&source, 0, c.root(), &b, &mut fuel()).unwrap();
            if digit == claim {
                assert_eq!(b.findings, "[]");
                clean += 1;
            } else {
                assert_eq!(
                    b.findings,
                    r#"[{"occurrence_id":"g0","rule":"glyph_mapping_discrepancy"}]"#
                );
                detected += 1;
            }
        }
    }
    assert_eq!((clean, detected), (10, 90));
}

fn simple_font_file(font_file: &str, program: Vec<u8>) -> Vec<u8> {
    document([
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /Font << /F 5 0 R >> >> >>".to_vec(),
        stream(b"BT /F 12 Tf (0) Tj ET",""),
        b"<< /Type /Font /Subtype /Type1 /Encoding << /Differences [48 /zero] >> /FontDescriptor 6 0 R /ToUnicode 7 0 R >>".to_vec(),
        format!("<< /Type /FontDescriptor /{font_file} 8 0 R >>").into_bytes(),
        stream(b"1 beginbfrange <30> <30> <0030> endbfrange",""),
        program,
        b"0".to_vec(),
    ])
}

#[test]
fn embedded_type1_charstring_and_bare_cff_adapter() {
    let mut private = b"abcd /lenIV -1 def /CharStrings 1 dict dup begin /zero 14 RD ".to_vec();
    private.extend([139, 200, 13, 139, 139, 21, 189, 6, 239, 7, 89, 6, 9, 14]);
    private.extend(b" ND end");
    let mut state = 55665u16;
    for b in &mut private {
        *b ^= (state >> 8) as u8;
        state = state
            .wrapping_add(u16::from(*b))
            .wrapping_mul(52845)
            .wrapping_add(22719);
    }
    let bytes = simple_font_file(
        "FontFile",
        stream(
            &private,
            &format!("/Length1 9 0 R /Length2 {}", private.len()),
        ),
    );
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let result = produce(&bytes, 0, cfg.root(), &mut fuel()).unwrap();
    let drawing = "[[[0,0],[50,0],[50,100],[0,100]]]";
    assert!(
        result
            .evidence
            .contains(&Sha256::digest(drawing.as_bytes()).to_string())
    );
    replay(&bytes, 0, cfg.root(), &result, &mut fuel()).unwrap();
    let program = b"synthetic bare CFF adapter fixture";
    let other = simple_font_file("FontFile3", stream(program, "/Subtype /Type1C"));
    let cfg = config().replacen(
        '{',
        &format!(
            r#"{{"adapters":{{"{}":{{"48":"{drawing}"}}}},"#,
            Sha256::digest(program)
        ),
        1,
    );
    let settings = JsonValue::parse(&cfg, &mut fuel()).unwrap();
    let result = produce(&other, 0, settings.root(), &mut fuel()).unwrap();
    assert!(
        result
            .evidence
            .contains(&Sha256::digest(drawing.as_bytes()).to_string())
    );
    replay(&other, 0, settings.root(), &result, &mut fuel()).unwrap();
}

#[test]
fn v1_0_fixture_bytes_and_claims_stay_intact() {
    use weavon_proof_check::wire::{Certificate, Version};
    let old = include_str!("../../crates/weavon-proof-check/tests/data/certificate.jsonl");
    assert_eq!(
        Sha256::digest(old.as_bytes()).to_string(),
        "c05d8398cf3b36deb709f8507038604038c45482da35bf324df5ead222dba4cc"
    );
    for line in old.lines() {
        let doc = JsonValue::parse(line, &mut fuel()).unwrap();
        let cert = Certificate::decode(&doc, &mut fuel()).unwrap();
        assert_eq!(cert.version, Version::V1_0);
        cert.replay(&mut fuel()).unwrap();
        let bytes = cert.encode(&mut fuel()).unwrap();
        let reopened = JsonValue::parse_bytes(&bytes, &mut fuel()).unwrap();
        assert_eq!(Certificate::decode(&reopened, &mut fuel()).unwrap(), cert);
    }
}

fn deflate(data: &[u8]) -> Vec<u8> {
    use weavon_base::deflate::{Encoding, encode_zlib};
    encode_zlib(data, Encoding::Fixed, &mut fuel()).unwrap()
}

fn packed_document(slot: u8, predictor: u8) -> Vec<u8> {
    let resources = b"<< /Font << /#46 5 0 R >> /ExtGState << /Hide << /ca 0 >> >> /XObject << /Form 6 0 R >> >>";
    let packed = [
        b"<< /Type /Catalog /Pages 2 0 R >>".as_slice(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 /Resources 4 0 R >>",
        b"<< /Type /Page /Contents 7 0 R /Parent 2 0 R >>",
        resources,
        b"<< /Type /Font /Subtype /Type3 /ToUnicode 8 0 R >>",
    ];
    let mut header = String::new();
    let mut values = Vec::new();
    for (i, obj) in packed.iter().enumerate() {
        header.push_str(&format!("{} {} ", i + 1, values.len()));
        values.extend_from_slice(obj);
        values.push(b' ');
    }
    let mut source = b"%PDF-1.7\n".to_vec();
    let mut rows = vec![[0, 0, 0, 0, 0, 255]];
    for i in 0..5 {
        rows.push([2, 0, 0, 0, 9, if i == 0 { slot } else { i }]);
    }
    let content = b"q /Hide gs BT /F 9 Tf (X) Tj ET Q /Form Do /Form Do";
    let encoded = deflate(content);
    let objects=[
        stream(b"/Span << /MCID 0 >> BDC BT /F 9 Tf (ABC) Tj 3 Tr (X) Tj 7 Tr (X) Tj ET EMC", "/Subtype /Form"),
        [b"<< /Length 10 0 R /Filter [/FlateDecode] /DecodeParms [null] >>\nstream\n".as_slice(),&encoded,b"\nendstream"].concat(),
        stream(b"1 beginbfrange <41> <42> [<D83DDE00> <00660069>] endbfrange 1 beginbfchar <43> <FE91> endbfchar",""),
        stream(&deflate(&[header.as_bytes(), &values].concat()),&format!("/Type /ObjStm /Filter /FlateDecode /N 5 /First {}",header.len())),
        encoded.len().to_string().into_bytes(),
    ];
    let offset = |n: usize| {
        let [a, b, c, d] = (n as u32).to_be_bytes();
        [1, a, b, c, d, 0]
    };
    for (i, obj) in objects.into_iter().enumerate() {
        rows.push(offset(source.len()));
        source.extend(format!("{} 0 obj\n", i + 6).as_bytes());
        source.extend(obj);
        source.extend(b"\nendobj\n");
    }
    let xref = source.len();
    rows.push(offset(xref));
    // The index does not count this row.
    rows.push([0; 6]);
    let mut bytes = Vec::new();
    let mut prior = [0u8; 6];
    for row in rows {
        bytes.push(predictor);
        bytes.extend(
            row.iter()
                .zip(prior)
                .map(|(value, last)| value.wrapping_sub(last)),
        );
        prior = row;
    }
    source.extend(b"11 0 obj\n");
    source.extend(stream(&deflate(&bytes),"/Type /XRef /Root 1 0 R /W [1 4 1] /Size 1 /Index [0 6 6 6] /Filter /FlateDecode /DecodeParms << /Predictor 12 /Columns 6 >>"));
    source.extend(format!("\nendobj\nstartxref\n{xref}\n%%EOF\n").as_bytes());
    source
}

#[test]
fn packed_pages_replay_forms_and_filter_nonpainting_text() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let source = packed_document(0, 2);
    let result = produce(&source, 0, cfg.root(), &mut fuel()).unwrap();
    assert_eq!(result.evidence.matches("type3_font").count(), 6);
    assert!(result.certificate.contains("\"total\":6"));
    for text in ["😀", "fi", "ﺑ"] {
        assert_eq!(
            result
                .inventory
                .matches(&format!("\"text\":\"{text}\""))
                .count(),
            2
        );
    }
    assert_eq!(result.findings, "[]");
    replay(&source, 0, cfg.root(), &result, &mut fuel()).unwrap();
    for bad in [packed_document(1, 2), packed_document(0, 5)] {
        assert_eq!(
            produce(&bad, 0, cfg.root(), &mut fuel()),
            Err(Error::Invalid)
        );
    }
}

#[test]
fn real_cff_charstrings_follow_the_font_encoding_and_cid_charset() {
    let simple = include_bytes!("data/synthetic.cff");
    let cid = include_bytes!("data/synthetic-cid.cff");
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let mut key = None;
    for composite in [false, true] {
        let (font, show, mapping, program, kind) = if composite {
            (b"<< /Type /Font /Subtype /Type0 /Encoding /Identity-H /DescendantFonts [9 0 R] /ToUnicode 7 0 R >>".as_slice(),b"<0458>".as_slice(),b"<0458>".as_slice(),cid.as_slice(),"/CIDFontType0C")
        } else {
            (
                b"<< /Type /Font /Subtype /Type1 /FontDescriptor 6 0 R /ToUnicode 7 0 R >>"
                    .as_slice(),
                b"(0)".as_slice(),
                b"<30>".as_slice(),
                simple.as_slice(),
                "/Type1C",
            )
        };
        let body=document([
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /Font << /F 5 0 R >> >> >>".to_vec(),
            stream(&[b"BT /F 12 Tf ".as_slice(),show,b" Tj ET"].concat(),""),
            font.to_vec(),
            b"<< /Type /FontDescriptor /FontFile3 8 0 R >>".to_vec(),
            stream(&[b"1 beginbfchar ".as_slice(),mapping,b" <0030> endbfchar"].concat(),""),
            stream(&deflate(program),&format!("/Subtype {kind} /Filter /FlateDecode")),
            b"<< /Subtype /CIDFontType0 /FontDescriptor 6 0 R >>".to_vec()
        ]);
        let out = produce(&body, 0, cfg.root(), &mut fuel()).unwrap();
        assert!(!out.evidence.contains("unavailable"));
        assert!(out.inventory.contains("\"text\":\"0\""));
        let evidence = JsonValue::parse(&out.evidence, &mut fuel()).unwrap();
        let hash = evidence
            .root()
            .get("glyphs")
            .unwrap()
            .element(0)
            .unwrap()
            .get("outline_sha256")
            .unwrap();
        let JsonKind::String(digest) = hash.kind() else {
            panic!("no digest")
        };
        if let Some(other) = key.replace(digest.to_owned()) {
            assert_eq!(digest, other);
        }
        replay(&body, 0, cfg.root(), &out, &mut fuel()).unwrap();
    }
}

#[test]
fn simple_truetype_uses_font_cmap_even_when_to_unicode_changes() {
    let ttf = include_bytes!("data/synthetic.ttf");
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let source = |text: &str| {
        document([
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /Font << /F 5 0 R >> >> >>".to_vec(),
        stream(b"BT /F 12 Tf <65E9> Tj ET",""),
        b"<< /Type /Font /Subtype /TrueType /Encoding /WinAnsiEncoding /FontDescriptor 6 0 R /ToUnicode 7 0 R >>".to_vec(),
        b"<< /Type /FontDescriptor /FontFile2 8 0 R >>".to_vec(),
        stream(format!("2 beginbfchar <65> <0065> <E9> <{text}> endbfchar").as_bytes(),""),
        stream(ttf,""),
    ])
    };
    let a = source("00E9");
    let b = source("00EA");
    let clean = produce(&a, 0, cfg.root(), &mut fuel()).unwrap();
    let changed = produce(&b, 0, cfg.root(), &mut fuel()).unwrap();
    assert!(clean.inventory.contains('é') && changed.inventory.contains('ê'));
    assert_eq!(clean.evidence.matches("outline_sha256").count(), 2);
    assert_eq!(
        clean.evidence.split("\"glyphs\":").nth(1),
        changed.evidence.split("\"glyphs\":").nth(1)
    );
    replay(&a, 0, cfg.root(), &clean, &mut fuel()).unwrap();
    assert!(replay(&b, 0, cfg.root(), &clean, &mut fuel()).is_err());
}

#[test]
fn a_wrong_font_length_changes_nothing() {
    let ttf = include_bytes!("data/synthetic.ttf");
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let evidence = |length: &str| {
        let filter = format!("/Filter /FlateDecode {length}");
        let body = document([
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Contents 4 0 R /Resources << /Font << /F 5 0 R >> >> >>".to_vec(),
            stream(b"BT /F 12 Tf <65E9> Tj ET", ""),
            b"<< /Type /Font /Subtype /TrueType /Encoding /WinAnsiEncoding /FontDescriptor 6 0 R >>".to_vec(),
            b"<< /Type /FontDescriptor /FontFile2 7 0 R >>".to_vec(),
            stream(&deflate(ttf), &filter),
        ]);
        let out = produce(&body, 0, cfg.root(), &mut fuel()).unwrap();
        out.evidence.split_once("\"glyphs\":").unwrap().1.to_owned()
    };
    let expected = evidence("");
    assert_eq!(expected.matches("outline_sha256").count(), 2);
    for length in [0, 1, ttf.len() - 1, ttf.len(), ttf.len() + 1, usize::MAX] {
        assert_eq!(evidence(&format!("/Length1 {length}")), expected);
    }
    for length in ["-1", "9 0 R", "[1]", "99999999999999999999999"] {
        assert_eq!(evidence(&format!("/Length1 {length}")), expected);
    }
}

#[test]
fn predicted_content_preserves_repeated_visible_glyphs() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let plain = b"BT /T 12 Tf (....) Tj ET";
    let make = |bytes: &[u8], predictor, columns| {
        pdf(
            &deflate(bytes),
            &format!(
                "/Filter /FlateDecode /DecodeParms << /Predictor {predictor} /Columns {columns} >>"
            ),
            &[],
        )
    };
    let expected = produce(&pdf(plain, "", &[]), 0, cfg.root(), &mut fuel()).unwrap();
    let mut diff = vec![plain[0]];
    diff.extend(plain.windows(2).map(|ab| ab[1].wrapping_sub(ab[0])));
    for source in [
        make(&diff, 2, plain.len()),
        make(&[&[1][..], &diff].concat(), 11, plain.len()),
        make(&[&[4][..], &diff].concat(), 15, plain.len()),
    ] {
        let b = produce(&source, 0, cfg.root(), &mut fuel()).unwrap();
        assert_eq!(b.inventory, expected.inventory);
        assert_eq!(b.findings, "[]");
        replay(&source, 0, cfg.root(), &b, &mut fuel()).unwrap();
    }
    assert!(produce(&make(&diff, 2, plain.len() + 1), 0, cfg.root(), &mut fuel()).is_err());
}

/// The offset that the last `startxref` states.
fn newest_section(source: &[u8]) -> usize {
    let tail = String::from_utf8_lossy(&source[source.len() - 30..]);
    tail.split_whitespace()
        .rev()
        .nth(1)
        .unwrap()
        .parse()
        .unwrap()
}

#[test]
fn incremental_contents_use_latest_revision_and_preserve_cmap_carry() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let mut source = packed_document(0, 2);
    let prev = newest_section(&source);
    let at = source.len();
    source.extend(b"8 0 obj\n");
    source.extend(stream(b"1 beginbfrange <41> <43> <00ff> endbfrange", ""));
    source.extend(b"\nendobj\n");
    let xref = source.len();
    source.extend(format!("xref\n8 1\n{at:010} 00000 n \ntrailer\n<< /Size 12 /Prev {prev} >>\nstartxref\n{xref}\n%%EOF\n").as_bytes());
    let result = produce(&source, 0, cfg.root(), &mut fuel()).unwrap();
    for text in ['ÿ', 'Ā', 'ā'] {
        assert_eq!(result.inventory.matches(text).count(), 2);
    }
    replay(&source, 0, cfg.root(), &result, &mut fuel()).unwrap();
}

#[test]
fn hybrid_stream_wins_over_the_free_table_entry() {
    let settings = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let mut body = packed_document(0, 2);
    let offset = newest_section(&body);
    let expected = produce(&body, 0, settings.root(), &mut fuel()).unwrap();
    let at = body.len();
    body.extend(format!("xref\n1 1\n0000000000 00000 f \ntrailer\n<< /Size 12 /Root 1 0 R /XRefStm {offset} >>\nstartxref\n{at}\n%%EOF\n").as_bytes());
    let actual = produce(&body, 0, settings.root(), &mut fuel()).unwrap();
    assert_eq!(expected.inventory, actual.inventory);
    assert_ne!(expected.certificate, actual.certificate);
    replay(&body, 0, settings.root(), &actual, &mut fuel()).unwrap();
}

#[test]
fn a_key_with_two_values_is_refused_only_where_it_counts() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let source = |font: &str| {
        document([
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Contents 4 0 R /Resources << /Font << /F 5 0 R >> >> >>".to_vec(),
            stream(b"BT /F 12 Tf (A) Tj ET", ""),
            format!("<< /Subtype /TrueType /Encoding /MacRomanEncoding {font} >>").into_bytes(),
            b"<< /Producer (a) /Producer (b) >>".to_vec(),
        ])
    };
    let unused = source("/Note 1 /Note 2 /Subtype /TrueType");
    let out = produce(&unused, 0, cfg.root(), &mut fuel()).unwrap();
    replay(&unused, 0, cfg.root(), &out, &mut fuel()).unwrap();
    let used = source("/#45ncoding /WinAnsiEncoding");
    let error = produce(&used, 0, cfg.root(), &mut fuel()).unwrap_err();
    assert_eq!(error, Error::Invalid);
}

#[test]
fn an_unused_object_may_have_offset_zero() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let mut source = pdf(b"BT /F 12 Tf <0001> Tj ET", "", &[(1, 1, "0")]);
    let expected = produce(&source, 0, cfg.root(), &mut fuel()).unwrap();
    let (prev, at) = (newest_section(&source), source.len());
    source.extend(format!("xref\n20 1\n0000000000 00000 n \ntrailer\n<< /Size 21 /Prev {prev} >>\nstartxref\n{at}\n%%EOF\n").as_bytes());
    let result = produce(&source, 0, cfg.root(), &mut fuel()).unwrap();
    assert_eq!(result.inventory, expected.inventory);
    replay(&source, 0, cfg.root(), &result, &mut fuel()).unwrap();
}

#[test]
fn split_strings_and_macroman_survive_page_stream_boundaries() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let body=document([
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /Contents [4 0 R 6 0 R] /Resources << /Font << /F 5 0 R >> >> >>".to_vec(),
        stream(b"BT /F 12 Tf (ab\\2",""),
        b"<< /Type /Font /Subtype /TrueType /Encoding /MacRomanEncoding >>".to_vec(),
        stream(b"16) Tj ET",""),
    ]);
    let out = produce(&body, 0, cfg.root(), &mut fuel()).unwrap();
    assert!(
        out.inventory
            .contains(r#""code":"8e","occurrence_id":"g2","text":"é""#)
    );
    assert_eq!(out.findings, "[]");
    replay(&body, 0, cfg.root(), &out, &mut fuel()).unwrap();
}

fn shows(objects: &[&[u8]], filter: &str) -> weavon_proof_service::Result<usize> {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let links = (0..objects.len()).map(|i| format!("{} 0 R ", i + 6));
    let page = format!(
        "<< /Type /Page /Parent 2 0 R /Contents [{}] /Resources << /Font << /F 4 0 R >> >> >>",
        links.collect::<String>()
    );
    let font = "<< /Type /Font /Subtype /TrueType /Encoding /MacRomanEncoding >>";
    let mut all = [
        "<< /Type /Catalog /Pages 2 0 R >>",
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>",
        &page,
        font,
        "null",
    ]
    .map(|x| x.as_bytes().to_vec())
    .to_vec();
    all.extend(objects.iter().map(|data| stream(data, filter)));
    let body = document(all);
    let out = produce(&body, 0, cfg.root(), &mut fuel())?;
    replay(&body, 0, cfg.root(), &out, &mut fuel())?;
    Ok(out.inventory.matches("occurrence_id").count())
}

#[test]
fn a_token_ends_with_its_stream() {
    let parts: [&[u8]; 2] = [b"BT /F 12 Tf (a) Tj", b"ET BT /F 12 Tf (b) Tj ET"];
    assert_eq!(shows(&parts, ""), Ok(2));
}

#[test]
fn operators_survive_every_piece_of_a_long_stream() {
    let mut text = Vec::new();
    for i in 0..9000 {
        text.extend(b"BT /F 12 Tf [(a) -20.5 <62>] TJ ET % ) >> note");
        text.extend(vec![b'x'; i % 23]);
        text.push(b'\n');
    }
    assert!(text.len() > 7 << 16);
    assert_eq!(shows(&[&text], ""), Ok(18_000));
    assert_eq!(
        shows(&[&deflate(&text)], "/Filter /FlateDecode"),
        Ok(18_000)
    );
}

#[test]
fn text_continues_after_an_inline_image() {
    let show = b" Q BT /F 12 Tf (a) Tj ET";
    let head = b"q BI /F /Other ID ";
    let noise = (0..150_000u32).map(|i| (i.wrapping_mul(i) >> 7) as u8 | 128);
    let noise = Vec::from_iter(noise);
    for data in [&b"abc\nEI"[..], &[&noise[..], b"\nEI"].concat()] {
        let image = [head, data, show].concat();
        assert_eq!(shows(&[&image], ""), Ok(1));
        assert_eq!(shows(&[&image, &image], ""), Ok(2));
    }
    for data in [
        &b"( EI \x01 << EI \xff\nEI"[..],
        &[&noise[..], b" EI \x80", &noise[..], b"\nEI"].concat(),
    ] {
        let image = [head, data, show].concat();
        assert_eq!(shows(&[&image], ""), Err(Error::Invalid));
    }
    let open = [&head[..], b"abc", show].concat();
    assert_eq!(shows(&[&open], ""), Err(Error::Invalid));
}

#[test]
fn equal_letterforms_and_emoji_do_not_hide_changed_digits() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let body = pdf(
        b"BT /F 12 Tf <00010002000300040005> Tj ET",
        "",
        &[
            (1, 1, "e"),
            (2, 1, "е"),
            (3, 2, "🦸‍♂️"),
            (4, 4, "3"),
            (5, 4, "4"),
        ],
    );
    let out = produce(&body, 0, cfg.root(), &mut fuel()).unwrap();
    assert_eq!(
        out.findings
            .matches("duplicate_outline_divergent_mapping")
            .count(),
        1
    );
    assert!(!out.findings.contains("multi_char_expansion"));
    assert!(
        out.findings
            .contains(r#""occurrence_id":"g4","rule":"glyph_mapping_discrepancy""#)
    );
    replay(&body, 0, cfg.root(), &out, &mut fuel()).unwrap();
}

#[test]
fn cached_pixels_still_check_every_claim_and_catalogue_change() {
    let mut batch = weavon_proof_service::Batch::default();
    let show = format!("BT /F 12 Tf <{}> Tj ET", "0001".repeat(1025));
    let clean = pdf(show.as_bytes(), "", &[(1, 1, "0")]);
    let changed = pdf(show.as_bytes(), "", &[(1, 1, "7")]);
    let normal = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let altered = JsonValue::parse(
        &config().replace(r#""text":"0""#, r#""text":"Z""#),
        &mut fuel(),
    )
    .unwrap();
    let first = batch.check(&clean, 0, normal.root(), &mut fuel()).unwrap();
    assert!(first.certificate.contains(r#""covered":1025"#));
    let bad = batch
        .check(&changed, 0, normal.root(), &mut fuel())
        .unwrap();
    assert_eq!(
        bad.findings.matches("glyph_mapping_discrepancy").count(),
        1025
    );
    let other = batch.check(&clean, 0, altered.root(), &mut fuel()).unwrap();
    assert!(other.certificate.contains(r#""covered":0"#));
    assert_eq!(
        batch.check(&clean, 0, normal.root(), &mut fuel()).unwrap(),
        first
    );
    replay(&clean, 0, normal.root(), &first, &mut fuel()).unwrap();
    let mut corrupt = first;
    corrupt.evidence =
        corrupt
            .evidence
            .replacen(r#""occurrence_id":"g1024""#, r#""occurrence_id":"g0""#, 1);
    assert!(replay(&clean, 0, normal.root(), &corrupt, &mut fuel()).is_err());
}

#[test]
fn a_collapsed_contour_has_no_ink_and_a_hairline_has_some() {
    let raw = font();
    let digest = Sha256::digest(&raw);
    let hairline = "[[0,0],[1000,0],[1000,4],[0,4]]";
    for (contour, reason, wrong) in [
        ("[[0,0],[0,0,0,0]]", "empty_outline", 1),
        (
            "[[0,0],[100,0],[100,100],[0,0],[100,100],[100,0],[50,0]]",
            "empty_outline",
            1,
        ),
        (hairline, "unsupported_program", 0),
    ] {
        let cfg = config().replacen(
            '{',
            &format!(r#"{{"adapters":{{"{digest}":{{"1":"[{contour}]"}}}},"#),
            1,
        );
        let cfg = JsonValue::parse(&cfg, &mut fuel()).unwrap();
        let body = pdf(
            b"BT /F 12 Tf <000100020003> Tj ET",
            "",
            &[(1, 1, " "), (2, 1, "A"), (3, 1, "")],
        );
        let result = produce(&body, 0, cfg.root(), &mut fuel()).unwrap();
        assert_eq!(result.evidence.matches(reason).count(), 3, "{reason}");
        let polarity = r#"{"occurrence_id":"g1","rule":"ink_text_polarity_mismatch"}"#;
        assert_eq!(
            result.findings,
            format!("[{}]", [polarity][..wrong].concat())
        );
        replay(&body, 0, cfg.root(), &result, &mut fuel()).unwrap();
    }
}

#[test]
fn inactive_thresholds_and_conflicting_cmaps_are_rejected() {
    let valid = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let zero = config().replacen(r#"\"margin\":5"#, r#"\"margin\":0"#, 1);
    let invalid = JsonValue::parse(&zero, &mut fuel()).unwrap();
    let show = b"BT /F 12 Tf <0001> Tj ET";
    let clean = pdf(show, "", &[(1, 1, "0"), (1, 1, "0")]);
    let conflict = pdf(show, "", &[(1, 1, "0"), (1, 1, "7")]);
    assert!(produce(&clean, 0, valid.root(), &mut fuel()).is_ok());
    assert!(produce(&clean, 0, invalid.root(), &mut fuel()).is_err());
    assert!(produce(&conflict, 0, valid.root(), &mut fuel()).is_err());
}

/// A pipe that hands over few bytes at a time and interrupts every other read.
struct Pipe<'a> {
    data: &'a [u8],
    interrupted: bool,
}
impl std::io::Read for Pipe<'_> {
    fn read(&mut self, out: &mut [u8]) -> std::io::Result<usize> {
        self.interrupted = !self.interrupted;
        if self.interrupted {
            return Err(std::io::ErrorKind::Interrupted.into());
        }
        let n = out.len().min(self.data.len()).min(5000);
        let (head, tail) = self.data.split_at(n);
        out[..n].copy_from_slice(head);
        self.data = tail;
        Ok(n)
    }
}

fn job(id: u32, bytes: u64, policy: Option<&str>, body: &[u8]) -> Vec<u8> {
    let settings = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let (p, r) = pins(settings.root(), &mut fuel()).unwrap();
    let p = policy.map_or(p.to_string(), str::to_owned);
    let header = format!(
        r#"{{"t":"job","id":{id},"op":"pdf.glyphs","max_out":33554432,"bytes":{bytes},"steps":200000000000,"depth":64,"ms":60000,"meta":{{"policy_sha256":"{p}","references_sha256":"{r}","transcript_bytes":0}}}}"#
    );
    encode_frame(header.as_bytes(), body, 256 << 20, &mut fuel()).unwrap()
}

fn session(jobs: &[Vec<u8>]) -> (weavon_proof_service::Result<()>, Vec<String>) {
    let hello = br#"{"t":"hello","core":"0.4.0","protocol":"companion-ipc-v1"}"#;
    let mut input = encode_frame(hello, &[], 0, &mut fuel()).unwrap();
    input.extend(jobs.concat());
    let pipe = Pipe {
        data: &input,
        interrupted: false,
    };
    let mut output = Vec::new();
    let result = serve(pipe, &mut output, Some(&config()));
    let mut answers = Vec::new();
    let mut rest = &output[..];
    while let Some((prefix, _)) = rest.split_first_chunk::<12>() {
        let header = u32::from_le_bytes(prefix[..4].try_into().unwrap()) as usize;
        let body = u64::from_le_bytes(prefix[4..].try_into().unwrap()) as usize;
        answers.push(String::from_utf8(rest[12..12 + header].to_vec()).unwrap());
        rest = &rest[12 + header + body..];
    }
    (result, answers)
}

#[test]
fn a_rejected_body_does_not_disturb_the_next_job() {
    let good = pdf(b"BT /F 12 Tf <0001> Tj ET", "", &[(1, 1, "0")]);
    let wrong = "0".repeat(64);
    let rejected = job(1, 2 << 30, Some(&wrong), &vec![b'%'; 100_000]);
    let (result, answers) = session(&[rejected.clone(), job(2, 2 << 30, None, &good)]);
    result.unwrap();
    assert_eq!(answers.len(), 3);
    assert_eq!(answers[1], r#"{"t":"fail","id":1,"code":"invalid"}"#);
    assert!(answers[2].starts_with(r#"{"t":"done","id":2,"#));

    // The peer can stop writing as soon as it knows about the rejection.
    let (result, answers) = session(&[rejected[..rejected.len() - 9].to_vec()]);
    result.unwrap();
    assert_eq!(answers.len(), 2);
}

#[test]
fn a_body_above_its_grant_ends_the_session() {
    let good = pdf(b"BT /F 12 Tf <0001> Tj ET", "", &[(1, 1, "0")]);
    let (result, answers) = session(&[job(1, 512, None, &good), job(2, 2 << 30, None, &good)]);
    result.unwrap();
    assert_eq!(answers.len(), 2);
    assert_eq!(answers[1], r#"{"t":"fail","id":1,"code":"limit"}"#);
}

#[test]
fn an_accepted_body_that_stops_early_is_an_io_error() {
    let good = pdf(b"BT /F 12 Tf <0001> Tj ET", "", &[(1, 1, "0")]);
    let whole = job(1, 2 << 30, None, &good);
    let (result, answers) = session(&[whole[..whole.len() - 1].to_vec()]);
    assert_eq!((result, answers.len()), (Err(Error::Io), 1));
}

fn findings(contents: &[u8], map: &[(u16, u16, &str)]) -> String {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let source = pdf(contents, "", map);
    produce(&source, 0, cfg.root(), &mut fuel())
        .unwrap()
        .findings
}
const DUPLICATE: &str = "duplicate_outline_divergent_mapping";

#[test]
fn only_characters_that_fonts_draw_alike_share_an_outline() {
    let show = b"BT /F 12 Tf <00010002> Tj ET";
    for (a, b) in [
        ("Α", "A"),
        ("µ", "μ"),
        ("Σ", "∑"),
        ("Π", "∏"),
        ("р", "p"),
        ("п", "n"),
        ("и", "u"),
        ("т", "m"),
        ("Ӓ", "Ä"),
        ("𝚨", "A"),
        ("l", "ا"),
        ("ـ", "۔"),
    ] {
        assert_eq!(findings(show, &[(1, 1, a), (2, 1, b)]), "[]", "{a} {b}");
    }
    for (a, b) in [
        ("x", "O"),
        ("0", "O"),
        ("1", "l"),
        ("I", "l"),
        ("σ", "o"),
        ("г", "r"),
        ("ς", "c"),
        ("ạ", "a"),
        ("m", "rn"),
        ("A", "B"),
    ] {
        let found = findings(show, &[(1, 1, a), (2, 1, b)]);
        assert_eq!(found.matches(DUPLICATE).count(), 1, "{a} {b}");
    }
}

#[test]
fn a_line_from_right_to_left_turns_its_brackets() {
    let show = b"BT /F 12 Tf <000100020003> Tj ET";
    for (letter, wrong) in [("ج", 0), ("א", 0), ("x", 1)] {
        let map = [(1, 1, ")"), (2, 1, "("), (3, 2, letter)];
        assert_eq!(findings(show, &map).matches(DUPLICATE).count(), wrong);
    }
    let other = [(1, 1, ")"), (2, 1, "["), (3, 2, "ج")];
    assert_eq!(findings(show, &other).matches(DUPLICATE).count(), 1);

    let brackets = config()
        .replace(r#""text":"1""#, r#""text":"(""#)
        .replace(r#""text":"7""#, r#""text":")""#);
    let cfg = JsonValue::parse(&brackets, &mut fuel()).unwrap();
    for (letter, wrong) in [("ج", 0), ("x", 1)] {
        let map = [(1, 2, ")"), (2, 9, letter)];
        let source = pdf(b"BT /F 12 Tf <00010002> Tj ET", "", &map);
        let out = produce(&source, 0, cfg.root(), &mut fuel()).unwrap();
        let found = out.findings.matches("glyph_mapping_discrepancy").count();
        assert_eq!(found, wrong, "{letter}");
        replay(&source, 0, cfg.root(), &out, &mut fuel()).unwrap();
    }
}

#[test]
fn one_glyph_may_draw_a_syllable_or_an_arabic_word() {
    let show = b"BT /F 12 Tf <0001> Tj ET";
    let expanded = |text| findings(show, &[(1, 1, text)]).contains("multi_char_expansion");
    for text in ["क्ष्म", "ক্ষ্ণ", "اللہ", "للّٰه", "ᾱ̓́", "ffi"] {
        assert!(!expanded(text), "{text}");
    }
    for text in ["ffix", "कखगघ", "ǖabc"] {
        assert!(expanded(text), "{text}");
    }
}

#[test]
fn a_syllable_reorders_its_own_text_only() {
    let show = b"BT /F 12 Tf <0001000200030004> Tj ET";
    // The sign for I stands before KA on the page, and the repha stands after it.
    let sign = [(1, 1, "क"), (2, 2, "ि"), (3, 2, "ख"), (4, 1, "ि")];
    assert_eq!(findings(show, &sign), "[]");
    let repha = [(1, 1, "र"), (2, 2, "्"), (3, 3, "क"), (4, 1, "्")];
    assert_eq!(findings(show, &repha), "[]");
    let letters = [(1, 1, "क"), (2, 2, "ख"), (3, 1, "ग"), (4, 2, "ख")];
    assert_eq!(findings(show, &letters).matches(DUPLICATE).count(), 1);
    let digits = [(1, 1, "0"), (2, 2, "1"), (3, 1, "8"), (4, 2, "1")];
    assert_eq!(findings(show, &digits).matches(DUPLICATE).count(), 1);
}

#[test]
fn a_blank_needs_no_ink_and_a_letter_does() {
    let show = b"BT /F 12 Tf <0001> Tj ET";
    for blank in ["\u{2060}", "\u{200b}", "\u{a0}", "\u{3000}"] {
        assert_eq!(findings(show, &[(1, 11, blank)]), "[]", "{blank:?}");
        let drawn = findings(show, &[(1, 1, blank)]);
        assert!(drawn.contains("ink_text_polarity_mismatch"), "{blank:?}");
    }
    // A soft hyphen is visible only at the end of a line, a symbol font decides what
    // its private codes show, and an image can draw an emoji.
    for either in [
        "\u{ad}",
        "\u{f020}",
        "\u{f038}",
        "\u{e000}",
        "🔥",
        "❤\u{fe0f}",
    ] {
        assert_eq!(findings(show, &[(1, 11, either)]), "[]", "{either:?}");
        assert_eq!(findings(show, &[(1, 1, either)]), "[]", "{either:?}");
    }
    let letter = findings(show, &[(1, 11, "x\u{2060}")]);
    assert!(letter.contains("ink_text_polarity_mismatch"));
}

/// One page with an Identity font whose dictionary stands in the resources.
fn inline(contents: &str, program: &[u8], cmap: &str) -> Vec<u8> {
    document([
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /Properties << /P 8 0 R >> /Font << /F << /Type /Font /Subtype /Type0 /Encoding /Identity-H /DescendantFonts [<< /Subtype /CIDFontType2 /FontDescriptor 5 0 R >>] /ToUnicode 7 0 R >> /T << /Subtype /Type3 >> >> >> >>".to_vec(),
        stream(contents.as_bytes(), ""),
        b"<< /Type /FontDescriptor /FontFile2 6 0 R >>".to_vec(),
        stream(program, ""),
        stream(cmap.as_bytes(), ""),
        b"<< /ActualText <FEFFD83DDE00> >>".to_vec(),
    ])
}

#[test]
fn inline_font_dictionaries_stay_apart() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let show = "BT /F 12 Tf <0001> Tj /T 12 Tf (0) Tj /F 9 Tf <0002> Tj ET";
    let source = inline(
        show,
        &font(),
        "2 beginbfchar <0001> <0030> <0002> <0031> endbfchar",
    );
    let out = produce(&source, 0, cfg.root(), &mut fuel()).unwrap();
    assert!(out.certificate.contains(r#""covered":2"#));
    assert_eq!(out.evidence.matches("type3_font").count(), 1);
    assert_eq!(out.findings, "[]");
    replay(&source, 0, cfg.root(), &out, &mut fuel()).unwrap();
}

#[test]
fn an_empty_stream_and_a_missing_resource_draw_nothing() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let covered = |contents: &[u8], filter: &str| {
        let source = pdf(contents, filter, &[(1, 1, "0")]);
        let out = produce(&source, 0, cfg.root(), &mut fuel()).unwrap();
        replay(&source, 0, cfg.root(), &out, &mut fuel()).unwrap();
        assert_eq!(out.findings, "[]");
        out.certificate.contains(r#""covered":1"#)
    };
    assert!(!covered(b"", "/Filter /FlateDecode"));
    assert!(covered(b"/G gs /X Do BT /F 12 Tf <0001> Tj ET", ""));
}

#[test]
fn a_font_with_another_character_map_is_unsupported() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let map = "1 beginbfchar <0001> <0030> endbfchar";
    let mut source = inline("BT /F 12 Tf <000101> Tj ET", &font(), map);
    let found = produce(&source, 0, cfg.root(), &mut fuel());
    assert!(matches!(found, Err(Error::Invalid)));
    let name = b"/Identity-H";
    let at = source.windows(name.len()).position(|part| part == name);
    source[at.unwrap()..][..name.len()].copy_from_slice(b"/GBK-EUC-H ");
    let found = produce(&source, 0, cfg.root(), &mut fuel());
    assert!(matches!(found, Err(Error::Unsupported)));
}

#[test]
fn an_unpaired_surrogate_is_no_text() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let cmap = "1 beginbfrange <0001> <0002> [<0030> <D800>] endbfrange";
    for (show, unmapped) in [("<0001>", 0), ("<00010002>", 1)] {
        let source = inline(&format!("BT /F 12 Tf {show} Tj ET"), &font(), cmap);
        let out = produce(&source, 0, cfg.root(), &mut fuel()).unwrap();
        let found = out.findings.matches("unmapped_visible_glyph").count();
        assert_eq!(found, unmapped);
        replay(&source, 0, cfg.root(), &out, &mut fuel()).unwrap();
    }
}

#[test]
fn glyph_names_complete_the_character_map() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    // An empty text leaves the glyph name, and a character map of the wrong type is no map.
    for (map, texts) in [("7 0 R", ["X", "2", "-"]), ("/Identity-H", ["A", "2", "-"])] {
        let source = document([
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Contents 4 0 R /Resources << /Font << /F 5 0 R >> >> >>".to_vec(),
            stream(b"BT /F 12 Tf (AB\xad) Tj ET", ""),
            format!("<< /Subtype /Type1 /BaseFont /Times-Roman /ToUnicode {map} /Encoding << /BaseEncoding /WinAnsiEncoding /Differences 6 0 R >> >>").into_bytes(),
            b"[66 /one 66 /two]".to_vec(),
            stream(b"2 beginbfchar <41> <0058> <42> <> endbfchar", ""),
        ]);
        let out = produce(&source, 0, cfg.root(), &mut fuel()).unwrap();
        for text in texts {
            let shown = format!(r#""text":"{text}""#);
            assert_eq!(out.inventory.matches(&shown).count(), 1, "{map} {text}");
        }
        replay(&source, 0, cfg.root(), &out, &mut fuel()).unwrap();
    }
}

#[test]
fn small_capitals_draw_a_letter_as_its_capital() {
    let show = b"BT /F 12 Tf <00010002> Tj ET";
    assert_eq!(findings(show, &[(1, 1, "M"), (2, 1, "m")]), "[]");
    assert_eq!(findings(show, &[(1, 1, "m"), (2, 1, "M")]), "[]");
    let other = findings(show, &[(1, 1, "M"), (2, 1, "n")]);
    assert_eq!(other.matches(DUPLICATE).count(), 1);

    let letters = config()
        .replace(r#""text":"1""#, r#""text":"M""#)
        .replace(r#""text":"7""#, r#""text":"m""#);
    let cfg = JsonValue::parse(&letters, &mut fuel()).unwrap();
    for (glyph, text, wrong) in [(2, "m", 0), (8, "M", 1)] {
        let source = pdf(b"BT /F 12 Tf <0001> Tj ET", "", &[(1, glyph, text)]);
        let out = produce(&source, 0, cfg.root(), &mut fuel()).unwrap();
        assert!(out.certificate.contains(r#""covered":1"#));
        let found = out.findings.matches("glyph_mapping_discrepancy").count();
        assert_eq!(found, wrong, "{text}");
        replay(&source, 0, cfg.root(), &out, &mut fuel()).unwrap();
    }
}

#[test]
fn a_font_can_slant_or_turn_a_straight_stroke() {
    let show = b"BT /F 12 Tf <00010002> Tj ET";
    for (one, seven, text, beside, wrong) in [
        ("|", "7", "/", "A", 0),
        ("l", "7", "/", "A", 0),
        ("/", "7", "|", "A", 0),
        ("1", "/", "/", "A", 1),
        ("|", "—", "—", "A", 1),
        ("|", "—", "—", "カ", 0),
        ("l", "–", "–", "中", 0),
        ("—", "|", "|", "한", 0),
        ("1", "—", "—", "カ", 1),
    ] {
        let strokes = config()
            .replace(r#""text":"1""#, &format!(r#""text":"{one}""#))
            .replace(r#""text":"7""#, &format!(r#""text":"{seven}""#));
        let strokes = strokes.replace(r#""text":"7""#, &format!(r#""text":"{text}""#));
        let cfg = JsonValue::parse(&strokes, &mut fuel()).unwrap();
        let source = pdf(show, "", &[(1, 2, text), (2, 1, beside)]);
        let out = produce(&source, 0, cfg.root(), &mut fuel()).unwrap();
        let found = out.findings.matches("glyph_mapping_discrepancy").count();
        assert_eq!(found, wrong, "{text} drawn as {one} beside {beside}");
        replay(&source, 0, cfg.root(), &out, &mut fuel()).unwrap();
    }
}

#[test]
fn a_turned_dash_shares_the_outline_of_a_bar() {
    let show = b"BT /F 12 Tf <000100020003> Tj ET";
    for (a, b, letter, wrong) in [
        ("|", "—", "中", 0),
        ("–", "|", "カ", 0),
        ("|", "—", "x", 1),
        ("l", "—", "中", 1),
        ("|", "7", "中", 1),
    ] {
        let found = findings(show, &[(1, 1, a), (2, 1, b), (3, 2, letter)]);
        assert_eq!(found.matches(DUPLICATE).count(), wrong, "{a} {b} {letter}");
    }
}

#[test]
fn a_replacement_gives_the_text_of_its_glyphs() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let found = |section: &str, map: &str| {
        let show = format!("BT /F 12 Tf /Span {section} BDC <00010002> Tj EMC <0004> Tj ET");
        let source = inline(&show, &font(), map);
        let out = produce(&source, 0, cfg.root(), &mut fuel()).unwrap();
        replay(&source, 0, cfg.root(), &out, &mut fuel()).unwrap();
        ["unmapped_visible_glyph", "ink_text_polarity_mismatch"]
            .map(|rule| out.findings.matches(rule).count())
    };
    let none = "0 beginbfchar endbfchar";
    let zero = "1 beginbfrange <0001> <0004> [<0000> <0000> <0000> <0000>] endbfrange";
    for given in ["<< /ActualText <FEFFD83DDE00> >>", "/P"] {
        assert_eq!(found(given, none), [1, 0], "{given}");
        assert_eq!(found(given, zero), [0, 1], "{given}");
    }
    for given in ["<< /MCID 0 >>", "<< /ActualText () >>", "/Missing"] {
        assert_eq!(found(given, none), [3, 0], "{given}");
        assert_eq!(found(given, zero), [0, 3], "{given}");
    }
    // A replacement does not hide the text that a glyph has.
    let wrong = "1 beginbfrange <0001> <0002> [<0031> <0030>] endbfrange";
    let show = "BT /F 12 Tf /Span /P BDC <00010002> Tj EMC ET";
    let out = produce(&inline(show, &font(), wrong), 0, cfg.root(), &mut fuel()).unwrap();
    assert_eq!(out.findings.matches("glyph_mapping_discrepancy").count(), 2);
}

#[test]
fn a_font_that_cannot_be_drawn_covers_nothing() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let map = "1 beginbfrange <0001> <0002> <0030> endbfrange";
    let mut damaged = font();
    let glyf = u32::from_be_bytes(damaged[52..56].try_into().unwrap()) as usize;
    damaged[glyf..glyf + 2].copy_from_slice(&i16::MAX.to_be_bytes());
    for (program, code, unread) in [
        (damaged, "00010002", 1),
        (b"no font".to_vec(), "00010002", 2),
    ] {
        let source = inline(&format!("BT /F 12 Tf <{code}> Tj ET"), &program, map);
        let out = produce(&source, 0, cfg.root(), &mut fuel()).unwrap();
        let found = out.evidence.matches("unsupported_program").count();
        assert_eq!(found, unread, "{code}");
        assert_eq!(out.findings, "[]");
        replay(&source, 0, cfg.root(), &out, &mut fuel()).unwrap();
    }
}

#[test]
fn any_value_can_be_a_reference() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let text = b"BT /F 12 Tf (A) Tj ET";
    // The row predictor adds the row above, which is zero for the first row.
    let packed = deflate(&[&[2], &text[..]].concat());
    let values = [
        "/Page",
        "/FlateDecode",
        "<< /Predictor 12 /Columns 21 >>",
        "/Type1",
        "/ABCDEF+ZapfDingbats",
        "<< /Differences [65 /a19] >>",
        "null",
    ];
    let source = |linked: bool| {
        let value = |i: usize| match linked {
            true => format!("{} 0 R", i + 6),
            false => values[i].to_owned(),
        };
        let filter = format!("/Filter {} /DecodeParms {}", value(1), value(2));
        let mut all = vec![
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            format!(
                "<< /Type {} /Contents 4 0 R /Resources << /Font << /F 5 0 R >> >> >>",
                value(0)
            )
            .into_bytes(),
            stream(&packed, &filter),
            format!(
                "<< /Subtype {} /BaseFont {} /Encoding {} /ToUnicode {} /FontDescriptor 99 0 R >>",
                value(3),
                value(4),
                value(5),
                value(6)
            )
            .into_bytes(),
        ];
        all.extend(values.map(|v| v.as_bytes().to_vec()));
        document(all)
    };
    let direct = produce(&source(false), 0, cfg.root(), &mut fuel()).unwrap();
    assert!(direct.inventory.contains(r#""text":"✓""#));
    let body = source(true);
    let linked = produce(&body, 0, cfg.root(), &mut fuel()).unwrap();
    assert_eq!(linked.inventory, direct.inventory);
    replay(&body, 0, cfg.root(), &linked, &mut fuel()).unwrap();
}

#[test]
fn a_layer_that_is_off_shows_nothing() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let shown = |config: &str, layer: &str| {
        let form = "BT /F 12 Tf (cd) Tj ET";
        let source = document([
            format!("<< /Type /Catalog /Pages 2 0 R {config} >>").into_bytes(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            format!("<< /Type /Page /Contents 4 0 R /Resources << /Properties << /L {layer} >> /XObject << /X 6 0 R >> /Font << /F 5 0 R >> >> >>").into_bytes(),
            stream(b"/OC /L BDC /Span BMC BT /F 12 Tf (a) Tj ET EMC EMC /OC /M BDC BT /F 12 Tf (b) Tj ET EMC /X Do", ""),
            b"<< /Type /Font /Subtype /TrueType /Encoding /MacRomanEncoding >>".to_vec(),
            stream(form.as_bytes(), &format!("/Subtype /Form /OC {layer}")),
            b"<< /Type /OCG /Name (on) >>".to_vec(),
            b"<< /Type /OCG /Name (off) >>".to_vec(),
        ]);
        let out = produce(&source, 0, cfg.root(), &mut fuel()).unwrap();
        replay(&source, 0, cfg.root(), &out, &mut fuel()).unwrap();
        match out.inventory.matches("occurrence_id").count() {
            4 => true,
            1 => false,
            n => panic!("{n} glyphs with {layer}"),
        }
    };
    let off = "/OCProperties << /OCGs [7 0 R 8 0 R] /D << /OFF [8 0 R] >> >>";
    for (layer, visible) in [
        ("7 0 R", true),
        ("8 0 R", false),
        ("<< /Type /OCMD /OCGs 8 0 R >>", false),
        ("<< /Type /OCMD >>", true),
        ("<< /Type /OCMD /OCGs [7 0 R null 8 0 R] >>", true),
        ("<< /Type /OCMD /OCGs [7 0 R 8 0 R] /P /AllOn >>", false),
        ("<< /Type /OCMD /OCGs [7 0 R 8 0 R] /P /AnyOff >>", true),
        ("<< /Type /OCMD /OCGs [7 0 R 8 0 R] /P /AllOff >>", false),
        ("<< /Type /OCMD /OCGs 7 0 R /VE [/Not 7 0 R] >>", false),
        ("<< /Type /OCMD /VE [/And 7 0 R [/Not 8 0 R]] >>", true),
        ("<< /Type /OCMD /VE [/Not [/Or 7 0 R 8 0 R]] >>", false),
    ] {
        assert_eq!(shown(off, layer), visible, "{layer}");
    }
    let base = "/OCProperties << /D << /BaseState /OFF /ON [8 0 R] >> >>";
    assert!(!shown(base, "7 0 R") && shown(base, "8 0 R"));
    assert!(shown("", "8 0 R"));
}

#[test]
fn a_truetype_font_names_its_own_codes() {
    let program = include_bytes!("data/synthetic.ttf");
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let texts = |program: &[u8], codes: &str| {
        let source = document([
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Contents 4 0 R /Resources << /Font << /F 5 0 R >> >> >>".to_vec(),
            stream(format!("BT /F 12 Tf <{codes}> Tj ET").as_bytes(), ""),
            b"<< /Subtype /TrueType /FontDescriptor 6 0 R >>".to_vec(),
            b"<< /Flags 4 /FontFile2 7 0 R >>".to_vec(),
            stream(program, ""),
        ]);
        let out = produce(&source, 0, cfg.root(), &mut fuel()).unwrap();
        replay(&source, 0, cfg.root(), &out, &mut fuel()).unwrap();
        let texts = out.inventory.split(r#""text":""#).skip(1);
        let texts: Vec<_> = texts
            .map(|s| s.split('"').next().unwrap().to_owned())
            .collect();
        (
            texts,
            out.findings.matches("unmapped_visible_glyph").count(),
        )
    };
    // The standard encoding selects a glyph by its Unicode value.
    let found = texts(program, "65C2");
    assert_eq!(found, (vec!["e".into(), "´".into()], 0));
    // A Macintosh table maps the code itself, and only the glyph name gives a text.
    let mut symbolic = program.to_vec();
    let table = symbolic
        .windows(4)
        .position(|name| name == b"cmap")
        .unwrap();
    let start = u32::from_be_bytes(symbolic[table + 8..][..4].try_into().unwrap()) as usize;
    symbolic[start + 4..][..4].copy_from_slice(&[0, 1, 0, 0]);
    symbolic[start + 12..][..4].copy_from_slice(&[0, 9, 0, 9]);
    let found = texts(&symbolic, "65E9");
    assert_eq!(found, (vec!["".into(), "é".into()], 1));
}

#[test]
fn a_character_collection_gives_the_text() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let source = |ordering: &str, map: &str| {
        let info = format!("/CIDSystemInfo << /Registry (Adobe) /Ordering ({ordering}) >>");
        document([
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            format!("<< /Type /Page /Contents 4 0 R /Resources << /Font << /F << /Subtype /Type0 /Encoding /Identity-H {map} /DescendantFonts [<< /Subtype /CIDFontType2 /CIDToGIDMap 7 0 R /FontDescriptor 5 0 R {info} >>] >> >> >> >>").into_bytes(),
            stream(b"BT /F 12 Tf <0011000A> Tj ET", ""),
            b"<< /FontFile2 6 0 R >>".to_vec(),
            stream(&font(), ""),
            stream(&(0..18).flat_map(|cid| [0, u8::from(cid == 17) + 1]).collect::<Vec<_>>(), ""),
            stream(b"1 beginbfchar <0011> <0030> endbfchar", ""),
        ])
    };
    for (ordering, map, texts, unmapped) in [
        ("Japan1", "", ["0", ")"], 0),
        ("Korea1", "", ["0", ")"], 0),
        ("Identity", "", ["", ""], 2),
        ("Japan1", "/ToUnicode 8 0 R", ["0", ")"], 0),
        ("Identity", "/ToUnicode 8 0 R", ["0", ""], 1),
    ] {
        let source = source(ordering, map);
        let out = produce(&source, 0, cfg.root(), &mut fuel()).unwrap();
        for text in texts {
            assert!(
                out.inventory.contains(&format!(r#""text":"{text}""#)),
                "{ordering}"
            );
        }
        let found = out.findings.matches("unmapped_visible_glyph").count();
        assert_eq!(found, unmapped, "{ordering} {map}");
        replay(&source, 0, cfg.root(), &out, &mut fuel()).unwrap();
    }
}

#[test]
fn an_embedded_cff_names_its_own_codes() {
    let program = include_bytes!("data/synthetic.cff");
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let source = |encoding: &str| {
        document([
            b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
            b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
            b"<< /Type /Page /Contents 4 0 R /Resources << /Font << /F 5 0 R >> >> >>".to_vec(),
            stream(b"BT /F 12 Tf (de) Tj ET", ""),
            format!("<< /Subtype /Type1 /FontDescriptor 6 0 R {encoding} >>").into_bytes(),
            b"<< /FontFile3 7 0 R >>".to_vec(),
            stream(program, "/Subtype /Type1C"),
        ])
    };
    let own = produce(&source(""), 0, cfg.root(), &mut fuel()).unwrap();
    assert!(
        own.inventory
            .contains(r#""code":"65","occurrence_id":"g1","text":"e""#)
    );
    assert!(
        own.inventory
            .contains(r#""code":"64","occurrence_id":"g0","text":"""#)
    );
    let changed = source("/Encoding << /Differences [101 /acute] >>");
    let changed = produce(&changed, 0, cfg.root(), &mut fuel()).unwrap();
    assert!(changed.inventory.contains(r#""text":"´""#));
    assert_ne!(own.evidence, changed.evidence);
}

#[test]
fn a_brotli_predictor_gives_the_plain_content() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let plain = b"BT /T 12 Tf (....) Tj ET";
    let mut predicted = vec![1, plain[0]];
    predicted.extend(plain.windows(2).map(|ab| ab[1].wrapping_sub(ab[0])));
    let n = predicted.len() - 1;
    let coded = [
        &[11 | (n << 7) as u8, (n >> 1) as u8, 128],
        &predicted[..],
        &[3],
    ]
    .concat();
    let parms = format!(
        "/Filter /BrotliDecode /DecodeParms << /Predictor 11 /Columns {} >>",
        plain.len()
    );
    let source = pdf(&coded, &parms, &[]);
    let record = Record {
        key: Sha256::digest(&coded),
        bytes: &predicted,
    };
    let limits = RecordLimits {
        max_record: 1024,
        max_suffix: 4096,
    };
    let body = encode_records(&source, &[record], limits, 65536, &mut fuel()).unwrap();
    let suffix = (body.len() - source.len()) as u64;
    let out = produce(&body, suffix, cfg.root(), &mut fuel()).unwrap();
    let expected = produce(&pdf(plain, "", &[]), 0, cfg.root(), &mut fuel()).unwrap();
    assert_eq!(out.inventory, expected.inventory);
}

#[test]
fn a_streamed_report_has_the_bytes_of_the_bundle() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let show = format!(
        "BT /F 12 Tf <{}> Tj /T 9 Tf (x) Tj ET",
        "00010002".repeat(600)
    );
    let source = pdf(show.as_bytes(), "", &[(1, 1, "0"), (2, 2, "8")]);
    let bundle = produce(&source, 0, cfg.root(), &mut fuel()).unwrap();
    let mut batch = weavon_proof_service::Batch::default();
    // The second pass finds every outline in the cache.
    for _ in 0..2 {
        let report = batch.report(&source, 0, cfg.root(), &mut fuel()).unwrap();
        let mut written = Vec::new();
        report.write_to(&mut written).unwrap();
        assert_eq!(report.len(), written.len() as u64);
        let whole = format!(
            r#"{{"certificate":{},"evidence":{},"findings":{},"inventory":{}}}"#,
            bundle.certificate, bundle.evidence, bundle.findings, bundle.inventory
        );
        assert!(written == whole.as_bytes());
    }
}

#[test]
fn dash_arrays_after_inline_images_preserve_every_show() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    for (pattern, second) in [
        ("1 2 3 4", true),
        ("1 2 3 4 5 6", true),
        ("1 2 3 4 5 6", false),
    ] {
        let image = "BI /W 1 /H 1 /CS /G /BPC 8 ID \x7f EI";
        let mut content = format!("{image} [{pattern}] 0 d BT /F 12 Tf <0001> Tj ET");
        if second {
            content.push_str(&format!(" {image} BT /F 12 Tf <0002> Tj ET"));
        }
        let source = pdf(content.as_bytes(), "", &[(1, 2, "7"), (2, 3, "2")]);
        let out = produce(&source, 0, cfg.root(), &mut fuel()).unwrap();
        let inventory = JsonValue::parse(&out.inventory, &mut fuel()).unwrap();
        let expected = if second { &["7", "2"][..] } else { &["7"][..] };
        assert_eq!(inventory.root().kind(), JsonKind::Array(expected.len()));
        for (i, text) in expected.iter().enumerate() {
            assert_eq!(
                inventory
                    .root()
                    .element(i)
                    .unwrap()
                    .get("text")
                    .unwrap()
                    .kind(),
                JsonKind::String(text)
            );
        }
        let cert = JsonValue::parse(&out.certificate, &mut fuel()).unwrap();
        let coverage = cert.root().get("coverage").unwrap();
        for key in ["covered", "total"] {
            assert_eq!(
                coverage.get(key).unwrap().kind(),
                JsonKind::Number(if second { "2" } else { "1" })
            );
        }
        assert_eq!(
            out.findings,
            r#"[{"occurrence_id":"g0","rule":"glyph_mapping_discrepancy"}]"#
        );
    }
}

#[test]
fn inline_samples_can_contain_operators_and_filtered_images_precede_compound_values() {
    let payload = " EI BT /F 12 Tf (x) Tj ET ";
    let show = "BT /F 12 Tf (a) Tj ET";
    let exact = format!(
        "BI /Width {} /Height 1 /ColorSpace /DeviceGray /BitsPerComponent 8 ID {payload} EI {show}",
        payload.len()
    );
    assert_eq!(shows(&[exact.as_bytes()], ""), Ok(1));
    let padded = format!(
        "BI /W 1 /H {} /CS /RGB /BPC 1 ID {payload} EI {show}",
        payload.len()
    );
    assert_eq!(shows(&[padded.as_bytes()], ""), Ok(1));
    for op in [
        "[1 2 3 4 5 6 7 8 9 10] 0 d",
        "/Tag << /A [(one) (two) << /B [3 4] >>] >> DP",
    ] {
        let filtered = format!("BI /F /AHx ID 00> EI {op} {show}");
        assert_eq!(shows(&[filtered.as_bytes()], ""), Ok(1));
    }
    let unknown = format!("BI /F /Fl ID data EI mystery {show} BI /F /Fl ID data EI {show}");
    assert_eq!(shows(&[unknown.as_bytes()], ""), Err(Error::Invalid));
    let ambiguous = format!("BI /F /Fl ID data EI {show} EI {show}");
    assert_eq!(shows(&[ambiguous.as_bytes()], ""), Err(Error::Invalid));
    let missing = format!("BI /F /Fl ID data {show} BI /F /Fl ID data EI {show}");
    assert_eq!(shows(&[missing.as_bytes()], ""), Err(Error::Invalid));
}

#[test]
fn hyphens_below_sample_resolution_are_not_blank() {
    let digest = Sha256::digest(&font());
    let source = pdf(b"BT /F 480 Tf <0001> Tj ET", "", &[(1, 1, "-")]);
    for h in [0, 1, 2, 4, 20] {
        let path = format!("[[[0,0],[0,{h}],[1000,{h}],[1000,0]]]");
        let cfg = config().replacen(
            '{',
            &format!(r#"{{"adapters":{{"{digest}":{{"1":"{path}"}}}},"#),
            1,
        );
        let cfg = JsonValue::parse(&cfg, &mut fuel()).unwrap();
        let out = produce(&source, 0, cfg.root(), &mut fuel()).unwrap();
        let evidence = match h {
            0 => "empty_outline",
            20 => r#""glyph":0"#,
            _ => "unsupported_program",
        };
        assert!(
            out.evidence.contains(evidence),
            "stroke{h} {}",
            out.evidence
        );
        assert_eq!(out.findings.contains("ink_text_polarity_mismatch"), h == 0);
    }
}

#[test]
fn lookalikes_cannot_bridge_incompatible_readings() {
    for (text, wrong) in [
        ("Il", true),
        ("IƖl", true),
        ("IlƖ", true),
        ("lƖI", true),
        ("ƖIl", true),
        ("ƖlI", true),
        ("lIƖ", true),
        ("IƖ", false),
        ("Ɩl", false),
    ] {
        let chars: Vec<_> = text.chars().map(|c| c.to_string()).collect();
        let map: Vec<_> = chars
            .iter()
            .enumerate()
            .map(|(i, c)| (i as u16 + 1, 1, c.as_str()))
            .collect();
        let codes = if chars.len() == 2 {
            "00010002"
        } else {
            "000100020003"
        };
        let found = findings(format!("BT /F 12 Tf <{codes}> Tj ET").as_bytes(), &map);
        assert_eq!(
            found.matches(DUPLICATE).count(),
            usize::from(wrong),
            "{text}"
        );
    }
    let indic = [(1, 1, "ल"), (2, 2, "ल"), (3, 1, "ि")];
    for content in ["<000100020003> Tj", "<00010002> Tj <0003> Tj"] {
        assert_eq!(
            findings(format!("BT /F 12 Tf {content} ET").as_bytes(), &indic),
            "[]"
        );
    }
}

#[test]
fn writing_hints_cross_operators_but_stop_at_the_page_boundary() {
    for (a, b, other) in [
        ("(", ")", "א"),
        ("∈", "∋", "א"),
        ("|", "—", "䷀"),
        ("|", "—", "中"),
    ] {
        let map = [(1, 2, a), (2, 2, b), (3, 3, other)];
        let cfg = config()
            .replace(r#""text":"1""#, &format!(r#""text":"{a}""#))
            .replace(r#""text":"7""#, &format!(r#""text":"{b}""#));
        let cfg = JsonValue::parse(&cfg, &mut fuel()).unwrap();
        let source = pdf(b"BT /F 12 Tf <00010002> Tj <0003> Tj ET", "", &map);
        let out = produce(&source, 0, cfg.root(), &mut fuel()).unwrap();
        assert_eq!(out.findings == "[]", other != "䷀", "{a}{b} {other}");
        let mut pages = pdf_objects(b"BT /F 12 Tf <00010002> Tj ET", "", &map).to_vec();
        pages[1] = b"<< /Type /Pages /Count 2 /Kids [3 0 R 12 0 R] >>".to_vec();
        pages.push(b"<< /Type /Page /Parent 2 0 R /Resources << /Font << /F 5 0 R >> >> /Contents 13 0 R >>".to_vec());
        pages.push(stream(b"BT /F 12 Tf <0003> Tj ET", ""));
        let two_pages = produce(&document(pages), 0, cfg.root(), &mut fuel()).unwrap();
        assert!(two_pages.findings.contains(DUPLICATE));
        assert!(two_pages.findings.contains("glyph_mapping_discrepancy"));
        assert!(two_pages.findings.contains(r#""occurrence_id":"g1""#));
    }
}

#[test]
fn writing_context_applies_to_repeated_codes_on_the_page() {
    let map = [(1, 2, "|"), (2, 2, "—"), (3, 3, "中")];
    let cfg = config()
        .replace(r#""text":"1""#, r#""text":"|""#)
        .replace(r#""text":"7""#, r#""text":"—""#);
    let cfg = JsonValue::parse(&cfg, &mut fuel()).unwrap();
    let mut objects = pdf_objects(b"BT /F 12 Tf <000100020003> Tj <00010002> Tj ET", "", &map);
    let source = document(objects.clone());
    let out = produce(&source, 0, cfg.root(), &mut fuel()).unwrap();
    assert_eq!(out.findings, "[]");
    objects[3] = stream(b"BT /F 12 Tf <00010002> Tj ET", "");
    objects[4] = String::from_utf8(objects[4].clone())
        .unwrap()
        .replace("/Identity-H", "/Identity-V")
        .into_bytes();
    let vertical = produce(&document(objects), 0, cfg.root(), &mut fuel()).unwrap();
    assert_eq!(vertical.findings, "[]");
}

#[test]
fn opening_view_applies_only_listed_view_rules() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    for (state, rule, usage, visible) in [
        ("ON", "", "OFF", true),
        ("ON", "/Event /View /OCGs [11 0 R]", "OFF", true),
        (
            "ON",
            "/Event /View /Category [/View] /OCGs null",
            "OFF",
            true,
        ),
        (
            "ON",
            "/Event /View /Category [/View] /OCGs [99 0 R]",
            "OFF",
            true,
        ),
        (
            "ON",
            "/Event /View /Category [/View] /OCGs [99 0 R 11 0 R]",
            "OFF",
            false,
        ),
        (
            "ON",
            "/Event /View /Category [/View] /OCGs [11 0 R]",
            "Unknown",
            true,
        ),
        ("OFF", "", "ON", false),
        (
            "ON",
            "/Event /View /Category [/View] /OCGs [11 0 R]",
            "OFF",
            false,
        ),
        (
            "OFF",
            "/Event /View /Category [/View] /OCGs [11 0 R]",
            "ON",
            true,
        ),
        (
            "ON",
            "/Event /Print /Category [/View] /OCGs [11 0 R]",
            "OFF",
            true,
        ),
        ("ON", "/Event /View /Category [/View]", "OFF", true),
        (
            "ON",
            "/Event /View /Category [/Zoom] /OCGs [11 0 R]",
            "OFF",
            true,
        ),
    ] {
        let mut objects = pdf_objects(
            b"/OC /L BDC BT /F 12 Tf <0001> Tj ET EMC BT /F 12 Tf <0002> Tj ET",
            "",
            &[(1, 2, "7"), (2, 3, "2")],
        );
        let auto = if rule.is_empty() {
            String::new()
        } else {
            format!("/AS [<< {rule} >>]")
        };
        objects[0] = format!("<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [11 0 R] /D << /BaseState /ON /{state} [11 0 R] {auto} >> >> >>").into_bytes();
        objects[2] = b"<< /Type /Page /Contents 4 0 R /Resources << /Properties << /L 11 0 R >> /Font << /F 5 0 R >> >> >>".to_vec();
        objects[10] =
            format!("<< /Type /OCG /Name (Layer) /Usage << /View << /ViewState /{usage} >> >> >>")
                .into_bytes();
        let source = document(objects);
        let out = produce(&source, 0, cfg.root(), &mut fuel()).unwrap();
        assert_eq!(
            out.inventory.contains(r#""text":"7""#),
            visible,
            "{state} {rule} {usage}"
        );
        assert!(out.inventory.contains(r#""text":"2""#));
        assert_eq!(out.findings.contains("glyph_mapping_discrepancy"), visible);
        replay(&source, 0, cfg.root(), &out, &mut fuel()).unwrap();
    }
}

#[test]
fn inline_filter_data_can_spell_ei() {
    use weavon_base::deflate::{Encoding, encode_zlib};
    let samples = b" EI mystery ".repeat(10_000);
    let stored = encode_zlib(&samples, Encoding::Stored, &mut fuel()).unwrap();
    let coded = deflate(&samples);
    for (filter, bytes) in [
        ("/Fl", &stored[..]),
        ("/FlateDecode", &coded),
        ("/ASCII85Decode", b"EI/ab~>"),
        ("[/A85 /Fl]", b"EI/ab~>"),
        ("/ASCIIHexDecode", b"4549>"),
    ] {
        let image = [
            format!("BI /Filter {filter} ID ").as_bytes(),
            bytes,
            b" EI BT /F 12 Tf (a) Tj ET",
        ]
        .concat();
        assert_eq!(shows(&[&image], ""), Ok(1), "{filter}");
    }
    let unknown = b"BI /F /Other ID abc EI \x80 EI bad EI BT /F 12 Tf (a) Tj ET";
    assert_eq!(shows(&[unknown], ""), Err(Error::Invalid));
}

#[test]
fn inline_lengths_must_agree_with_the_image_end() {
    let compressed = deflate(b"\x7f");
    for (filter, data) in [
        ("", &b"\x7f"[..]),
        ("/F /Fl", &compressed),
        ("/F /AHx", b"7F>"),
        ("/F /A85", b"If~>"),
        ("/F /RL", b"\x00\x7f\x80"),
        ("/F /LZW", b"\x80\x1f\xe0\x20"),
        ("/F [/RunLengthDecode /AHx]", b"\x027F>\x80"),
        ("/F [/LZWDecode /AHx]", b"\x80\r\xc8\xc3\xe8\x08"),
        ("/F /Other", b"x"),
    ] {
        let image = |len, middle: &[u8]| {
            [
                format!("BI /W 1 /H 1 /CS /G /BPC 8 {filter} /L {len} ID ").as_bytes(),
                data,
                middle,
                b"\nEI BT /F 12 Tf (2) Tj ET",
            ]
            .concat()
        };
        assert_eq!(shows(&[&image(data.len(), b"")], ""), Ok(1), "{filter}");
        let middle = b"\nEI BT /F 12 Tf (7) Tj ET\n";
        let long = image(data.len() + middle.len(), middle);
        assert_eq!(shows(&[&long], ""), Err(Error::Invalid), "{filter}");
    }
}

#[test]
fn an_unknown_inline_filter_cannot_skip_to_the_next_image() {
    for end in [&b"x EI "[..], b"x EI", b"xEI ", b"xEI", b"x EI \x80 "] {
        let data = [
            end,
            b"BT /F 12 Tf (7) Tj ET BI /W 1 /H 1 /CS /G /BPC 8 ID y",
        ]
        .concat();
        let image = [
            format!("BI /F /Other /L {} ID ", data.len()).as_bytes(),
            &data,
            b" EI BT /F 12 Tf (2) Tj ET",
        ]
        .concat();
        assert_eq!(shows(&[&image], ""), Err(Error::Invalid), "{end:?}");
    }
}

#[test]
fn inline_runlength_and_lzw_stop_at_their_end_codes() {
    for (filter, data) in [("/RL", &b"\x00\x7f\x80"[..]), ("/LZW", b"\x80\x1f\xe0\x20")] {
        let image = [
            format!("BI /W 1 /H 1 /CS /G /BPC 8 /F {filter} ID ").as_bytes(),
            data,
            b"\nEI \x80 BT /F 12 Tf (7) Tj ET\nEI BT /F 12 Tf (2) Tj ET",
        ]
        .concat();
        assert_eq!(shows(&[&image], ""), Err(Error::Invalid), "{filter}");
    }
    for (filter, data) in [
        ("/RunLengthDecode", &b"\xff\x80\x05 EI BT\x80"[..]),
        ("/LZWDecode", b"\x80\x00\x00 EI BT @@"),
    ] {
        for length in [String::new(), format!("/L {}", data.len())] {
            let image = [
                format!("BI /W 8 /H 1 /CS /G /BPC 8 /F {filter} {length} ID ").as_bytes(),
                data,
                b"\nEI BT /F 12 Tf (2) Tj ET",
            ]
            .concat();
            assert_eq!(shows(&[&image], ""), Ok(1), "{filter} {length}");
        }
    }
}

#[test]
fn inline_lengths_count_data_bytes_even_when_they_are_whitespace() {
    for head in [
        "BI /W 2 /H 1 /CS /G /BPC 8 /L 1 ID ",
        "BI /W 1 /H 1 /CS /G /BPC 8 /L 2 ID ",
        "BI /W 2 /H 1 /CS /G /BPC 8 /L 1 /L 2 ID ",
    ] {
        let image = format!("{head}x  EI BT /F 12 Tf (a) Tj ET");
        assert_eq!(
            shows(&[image.as_bytes()], ""),
            Err(Error::Invalid),
            "{head}"
        );
    }
}

#[test]
fn inline_lzw_width_grows_to_twelve_bits_and_resets() {
    for (params, literals) in [
        ("", 254),
        ("/DP << /EarlyChange 0 >>", 255),
        ("/DecodeParms [<< /EarlyChange 1 >>]", 254),
    ] {
        let zeros = "0".repeat(9 * literals + 10 * 512 + 11 * 1024);
        let bits = format!("{:09b}{zeros}{:012b}{:09b}{:09b}", 256, 256, 127, 257);
        let data: Vec<_> = bits
            .as_bytes()
            .chunks(8)
            .map(|chunk| {
                chunk
                    .iter()
                    .enumerate()
                    .fold(0u8, |byte, (i, b)| byte | ((b - b'0') << (7 - i)))
            })
            .collect();
        let header = format!("BI /F [/LZW] {params} ID ");
        let image = [header.as_bytes(), &data, b" EI BT /F 12 Tf (a) Tj ET"].concat();
        assert_eq!(shows(&[&image], ""), Ok(1), "{params}");
        let missing = [
            header.as_bytes(),
            &data[..data.len() - 2],
            b" EI BT /F 12 Tf (a) Tj ET",
        ]
        .concat();
        assert_eq!(shows(&[&missing], ""), Err(Error::Invalid), "{params}");
    }
}

#[test]
fn an_ei_name_cannot_hide_a_show_after_an_image() {
    let compressed = deflate(b"x");
    let after = b"BT /F 12 Tf (7) Tj ET /EI BMC EMC BT /F 12 Tf (2) Tj ET";
    for (head, data) in [
        ("BI /W 1 /H 1 /CS /G /BPC 8 ID ", &b"x"[..]),
        ("BI /F /Fl ID ", &compressed),
        ("BI /L 1 /F /Other ID ", b"x"),
    ] {
        let image = |end: &[u8]| [head.as_bytes(), data, end, after].concat();
        assert_eq!(shows(&[&image(b"\nEI")], ""), Ok(2));
        assert_eq!(shows(&[&image(b"EI ")], ""), Ok(2));
        assert_eq!(shows(&[&image(b" junk ")], ""), Err(Error::Invalid));
        assert_eq!(shows(&[&image(b" EI \x80 ")], ""), Err(Error::Invalid));
    }
    for data in ["abcEI BT ET", "abc /EI BMC EMC", "abc EI BT ET EI BT ET"] {
        let unknown = format!("BI /F /Other ID {data}");
        assert_eq!(shows(&[unknown.as_bytes()], ""), Err(Error::Invalid));
    }
}

#[test]
fn arimo_mirrored_brackets_in_separate_shows() {
    let arimo = include_bytes!("../../../crates/weavon-data/data/fonts/arimo-regular.ttf");
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let map = [
        (1, 9, "("),
        (2, 9, ")"),
        (3, 1805, "א"),
        (4, 10, "("),
        (5, 18, "1"),
    ];
    for body in [
        "<000200030004> Tj",
        "[<0002>] TJ <0003> Tj [<0004>] TJ",
        "<0002> Tj <0005> Tj <0004> Tj <0003> Tj",
    ] {
        let content = format!("BT /F 12 Tf {body} 0 -20 Td <00010005> Tj ET");
        let mut objects = pdf_objects(content.as_bytes(), "", &map);
        objects[8] = stream(arimo, "");
        let out = produce(&document(objects), 0, cfg.root(), &mut fuel()).unwrap();
        assert!(out.inventory.contains('א'));
        assert_eq!(out.findings, "[]", "{body}");
    }
}

#[test]
fn repeated_lookalikes_give_one_conflict() {
    let text = format!("BT /F 12 Tf <{}> Tj ET", "000100020003".repeat(2000));
    let found = findings(text.as_bytes(), &[(1, 1, "I"), (2, 1, "l"), (3, 1, "Ɩ")]);
    assert_eq!(found.matches(DUPLICATE).count(), 1);
}

#[test]
fn one_wrong_reading_does_not_mark_fifty_correct_commas() {
    let text = format!("BT /F 12 Tf <0001{}> Tj ET", "0002".repeat(50));
    let found = findings(text.as_bytes(), &[(1, 1, "ا"), (2, 1, "،")]);
    assert_eq!(found.matches(DUPLICATE).count(), 1);
    assert!(found.contains(r#""occurrence_id":"g0""#));
}

const JPEG: &[u8] = include_bytes!("progressive.jpg");

fn jpeg_segment(marker: u8, payload: &[u8]) -> Vec<u8> {
    let mut bytes = vec![0xff, marker];
    bytes.extend((payload.len() as u16 + 2).to_be_bytes());
    bytes.extend(payload);
    bytes
}

fn jpeg_fixture(components: u8, progressive: bool, restart: bool) -> Vec<u8> {
    let mut bytes = vec![0xff, 0xd8];
    bytes.extend(jpeg_segment(0xdb, &[&[0][..], &[1; 64]].concat()));
    let mut frame = vec![8, 0, 48, 0, 48, components];
    let mut scan = vec![components];
    for id in 1..=components {
        frame.extend([id, 0x11, 0]);
        scan.extend([id, 0]);
    }
    bytes.extend(jpeg_segment(if progressive { 0xc2 } else { 0xc0 }, &frame));
    let mut tables = vec![0, 1];
    tables.extend([0; 15]);
    tables.extend([if progressive { 7 } else { 5 }, 0x10, 0, 2]);
    tables.extend([0; 14]);
    tables.extend([1, 0]);
    bytes.extend(jpeg_segment(0xc4, &tables));
    if restart {
        bytes.extend(jpeg_segment(0xdd, &[0, 4]));
    }
    scan.extend([0, if progressive { 0 } else { 63 }, 0]);
    bytes.extend(jpeg_segment(0xda, &scan));
    // Each byte holds one DC difference and, in a sequential scan, the two-bit EOB.
    for group in 0..9 {
        if restart && group > 0 {
            bytes.extend([0xff, 0xd0 + group - 1]);
        }
        for _ in 0..components {
            bytes.extend(if progressive { b"EI:6" } else { b"EI95" });
        }
    }
    if progressive {
        bytes.extend(jpeg_segment(0xda, &[1, 1, 0, 1, 63, 0]));
        for group in 0..9 {
            if restart && group > 0 {
                bytes.extend([0xff, 0xd0 + group - 1]);
            }
            bytes.push(0x55);
        }
    }
    bytes.extend([0xff, 0xd9]);
    bytes
}

fn check_image(dict: &str, data: &[u8], expected: weavon_proof_service::Result<usize>) {
    for length in [None, Some(data.len())] {
        let len = length.map_or_else(String::new, |n| format!("/L {n} "));
        for (before, after) in [
            ("BT /F 12 Tf (7) Tj ET ", "BT /F 12 Tf (2) Tj ET"),
            ("BT /F 12 Tf (7) Tj ", "(2) Tj ET"),
        ] {
            let head = format!("{before}BI {dict} {len}ID ");
            let content = [head.as_bytes(), data, b"\nEI ", after.as_bytes()].concat();
            assert_eq!(shows(&[&content], ""), expected, "{head}");
        }
    }
}

const GRAY_DCT: &str = "/W 48 /H 48 /CS /G /BPC 8 /F /DCT";

#[test]
fn jpeg_entropy_bytes_can_spell_ei() {
    for (components, space) in [(1, "/G"), (3, "/RGB"), (4, "/CMYK")] {
        let dict = format!("/W 48 /H 48 /CS {space} /BPC 8 /F [/DCT]");
        for restart in [false, true] {
            let jpeg = jpeg_fixture(components, false, restart);
            assert!(jpeg.windows(2).any(|p| p == b"EI"));
            check_image(&dict, &jpeg, Ok(2));
        }
    }
    check_image(GRAY_DCT, &jpeg_fixture(1, true, false), Ok(2));
}

#[test]
fn separate_jpeg_scans_allow_ei_through_the_end_marker() {
    let mut jpeg = jpeg_fixture(3, false, false);
    let scan = jpeg.windows(2).position(|p| p == b"\xff\xda").unwrap();
    jpeg.truncate(scan);
    for component in 1..=3 {
        jpeg.extend(jpeg_segment(0xda, &[1, component, 0, 0, 63, 0]));
        jpeg.extend(b"EI95".repeat(9));
    }
    jpeg.extend(jpeg_segment(0xfe, b" EI "));
    jpeg.extend(b"\xff\xd9");
    check_image(&GRAY_DCT.replace("/G", "/RGB"), &jpeg, Ok(2));
}

#[test]
fn progressive_jpeg_with_restart_markers_can_spell_ei() {
    let valid = jpeg_fixture(1, true, true);
    assert!(valid.windows(2).any(|p| p == b"EI"));
    check_image(GRAY_DCT, &valid, Ok(2));

    let mut subsampled = vec![0xff, 0xd8];
    subsampled.extend(jpeg_segment(0xdb, &[&[0][..], &[1; 64]].concat()));
    subsampled.extend(jpeg_segment(
        0xc2,
        &[8, 0, 48, 0, 48, 3, 1, 0x22, 0, 2, 0x11, 0, 3, 0x11, 0],
    ));
    let mut tables = vec![0, 1];
    tables.extend([0; 15]);
    tables.extend([7, 0x10, 0, 2]);
    tables.extend([0; 14]);
    tables.extend([1, 0]);
    subsampled.extend(jpeg_segment(0xc4, &tables));
    subsampled.extend(jpeg_segment(0xdd, &[0, 4]));
    subsampled.extend(jpeg_segment(0xda, &[3, 1, 0, 2, 0, 3, 0, 0, 0, 0]));
    for group in 0..3u8 {
        if group > 0 {
            subsampled.extend([0xff, 0xd0 + group - 1]);
        }
        subsampled.extend(b"EI:6");
    }
    for (component, groups) in [(1u8, 9u8), (2, 3), (3, 3)] {
        subsampled.extend(jpeg_segment(0xda, &[1, component, 0, 1, 63, 0]));
        for group in 0..groups {
            if group > 0 {
                subsampled.extend([0xff, 0xd0 + group - 1]);
            }
            subsampled.extend(b"EI");
        }
    }
    subsampled.extend([0xff, 0xd9]);
    check_image(&GRAY_DCT.replace("/G", "/RGB"), &subsampled, Ok(2));
}

#[test]
fn progressive_jpeg_wrong_restart_marker_cannot_hide_a_show() {
    let hidden = b" EI BT /F 12 Tf (7) Tj ET ";
    let jpeg = jpeg_fixture(1, true, true);
    let sos = jpeg.windows(2).position(|p| p == b"\xff\xda").unwrap();
    let scan = sos + 2 + usize::from(u16::from_be_bytes([jpeg[sos + 2], jpeg[sos + 3]]));
    let wrong_marker = [&jpeg[..scan], b"\xff\xd3", hidden, &jpeg[scan..]].concat();
    check_image(GRAY_DCT, &wrong_marker, Err(Error::Invalid));

    let rst0 = jpeg.windows(2).position(|p| p == b"\xff\xd0").unwrap();
    let out_of_order = [&jpeg[..rst0], b"\xff\xd3", hidden, &jpeg[rst0 + 2..]].concat();
    check_image(GRAY_DCT, &out_of_order, Err(Error::Invalid));

    let no_interval = jpeg_fixture(1, true, false);
    let sos = no_interval
        .windows(2)
        .position(|p| p == b"\xff\xda")
        .unwrap();
    let scan = sos
        + 2
        + usize::from(u16::from_be_bytes([
            no_interval[sos + 2],
            no_interval[sos + 3],
        ]));
    let stray = [
        &no_interval[..scan],
        b"\xff\xd0",
        hidden,
        &no_interval[scan..],
    ]
    .concat();
    check_image(GRAY_DCT, &stray, Err(Error::Invalid));
}

#[test]
fn separate_jpeg_scans_missing_restart_marker_cannot_hide_a_show() {
    let rgb = GRAY_DCT.replace("/G", "/RGB");
    let build = |groups: u8| {
        let mut jpeg = jpeg_fixture(3, false, true);
        let scan = jpeg.windows(2).position(|p| p == b"\xff\xda").unwrap();
        jpeg.truncate(scan);
        for component in 1..=3 {
            jpeg.extend(jpeg_segment(0xda, &[1, component, 0, 0, 63, 0]));
            for group in 0..groups {
                if group > 0 {
                    jpeg.extend([0xff, 0xd0 + group - 1]);
                }
                jpeg.extend(b"EI95");
            }
        }
        jpeg.extend(jpeg_segment(0xfe, b" EI BT /F 12 Tf (7) Tj ET "));
        jpeg.extend(b"\xff\xd9");
        jpeg
    };
    check_image(&rgb, &build(8), Err(Error::Invalid));
    check_image(&rgb, &build(9), Ok(2));
}

#[test]
fn flate_empty_trailing_block_cannot_hide_an_inline_end() {
    use weavon_base::deflate::{Encoding, Trailing, decode_zlib, encode_zlib};
    let hidden = b" EI BT /F 12 Tf (7) Tj ET ";
    let mut data = vec![0x78, 0x01, 0x00, 0x01, 0x00, 0xfe, 0xff, b'x'];
    let (mut buf, mut bits) = (0u64, 0u32);
    let mut put = |val: u64, n: u32, out: &mut Vec<u8>| {
        buf |= val << bits;
        bits += n;
        while bits >= 8 {
            out.push(buf as u8);
            buf >>= 8;
            bits -= 8;
        }
    };
    put(1, 1, &mut data);
    put(2, 2, &mut data);
    put(29, 5, &mut data);
    put(0, 5, &mut data);
    put(2, 4, &mut data);
    for w in [0u64, 0, 0, 1, 0, 1] {
        put(w, 3, &mut data);
    }
    put(0, 5, &mut data);
    for &byte in hidden {
        put(u64::from(byte), 8, &mut data);
    }
    let hidden_ones: usize = hidden.iter().map(|b| b.count_ones() as usize).sum();
    let eob_rank = hidden_ones + 43;
    for _ in 0..43 {
        put(1, 1, &mut data);
    }
    put(1, 1, &mut data);
    let remaining_ones = 128 - eob_rank - 1;
    for i in 0..29 {
        put(u64::from(i < remaining_ones), 1, &mut data);
    }
    put(0, 1, &mut data);
    put(
        u64::from((eob_rank as u8).reverse_bits() >> 1),
        7,
        &mut data,
    );
    if bits > 0 {
        data.push(buf as u8);
    }
    data.extend_from_slice(&[0x00, 0x79, 0x00, 0x79]);
    assert_eq!(
        decode_zlib(&data, Trailing::AllowPdfLf, &mut fuel()).unwrap(),
        b"x"
    );
    assert!(data.windows(hidden.len()).any(|w| w == hidden));
    let dict = "/W 1 /H 1 /CS /G /BPC 8 /F /Fl";
    check_image(dict, &data, Err(Error::Invalid));

    let mut harmless_checksum = encode_zlib(b"x", Encoding::Stored, &mut fuel()).unwrap();
    let end = harmless_checksum.len();
    harmless_checksum[end - 4..end - 2].copy_from_slice(b"EI");
    check_image(dict, &harmless_checksum, Ok(2));
}

#[test]
fn jpeg_last_block_precedes_the_end_marker() {
    let hidden = b" EI BT /F 12 Tf (7) Tj ET ";
    for (components, space) in [(1, "/G"), (3, "/RGB")] {
        let dict = format!("/W 48 /H 48 /CS {space} /BPC 8 /F /DCT");
        let jpeg = jpeg_fixture(components, false, false);
        for extra in [
            jpeg_segment(0xfe, hidden),
            jpeg_segment(0xe1, hidden),
            [&[0; 64][..], hidden].concat(),
            [b"\xff\xd0".as_slice(), hidden].concat(),
        ] {
            let data = [&jpeg[..jpeg.len() - 2], &extra, b"\xff\xd9"].concat();
            check_image(&dict, &data, Err(Error::Invalid));
        }
        for marker in [0xfe, 0xe1, 0xdd, 0xf0] {
            let data = [&jpeg[..2], &jpeg_segment(marker, hidden), &jpeg[2..]].concat();
            let expected = if matches!(marker, 0xfe | 0xe1) {
                Ok(2)
            } else {
                Err(Error::Invalid)
            };
            check_image(&dict, &data, expected);
        }
    }
}

#[test]
fn unconfirmed_jpeg_cannot_skip_ei() {
    let jpeg = jpeg_fixture(1, false, false);
    let frame = jpeg.windows(2).position(|p| p == b"\xff\xc0").unwrap();
    let table = jpeg.windows(2).position(|p| p == b"\xff\xc4").unwrap();
    let hidden = jpeg_segment(0xfe, b" EI BT /F 12 Tf (7) Tj ET ");
    for (at, byte) in [
        (frame + 6, 8),
        (frame + 6, 0),
        (frame + 1, 0xc1),
        (frame + 1, 0xc3),
        (frame + 1, 0xc9),
        (frame + 4, 7),
        (table + 5, 3),
        (table + 21, 12),
    ] {
        let mut data = jpeg[..jpeg.len() - 2].to_vec();
        data[at] = byte;
        check_image(
            GRAY_DCT,
            &[&data[..], b"\xff\xd9"].concat(),
            Err(Error::Invalid),
        );
        if byte == 0 {
            data.extend(jpeg_segment(0xdc, &[0, 48]));
        }
        data.extend(&hidden);
        data.extend(b"\xff\xd9");
        check_image(GRAY_DCT, &data, Err(Error::Invalid));
    }
    for dict in [
        GRAY_DCT.replace("/G", "/Resource"),
        GRAY_DCT.replace("W 48", "W 8"),
        GRAY_DCT.replace("H 48", "H 8"),
    ] {
        check_image(&dict, &jpeg, Err(Error::Invalid));
    }
}

#[test]
fn huge_jpeg_dimensions_do_not_set_the_decode_budget() {
    let mut data = jpeg_fixture(1, false, false);
    let frame = data.windows(2).position(|p| p == b"\xff\xc0").unwrap();
    data[frame + 5..frame + 9].fill(0xff);
    check_image(&GRAY_DCT.replace("48", "65535"), &data, Err(Error::Invalid));
}

#[test]
fn surplus_samples_cannot_hide_an_inline_end() {
    use weavon_base::deflate::{Encoding, encode_zlib};
    let samples = b"x EI BT /F 12 Tf (7) Tj ET ";
    let literal = [&[(samples.len() - 1) as u8][..], samples, &[128]].concat();
    let repeated = [
        &[255, b'x', (samples.len() - 2) as u8][..],
        &samples[1..],
        &[128],
    ]
    .concat();
    let flate = encode_zlib(samples, Encoding::Stored, &mut fuel()).unwrap();
    for (filter, data, width) in [
        ("/RL", literal, samples.len()),
        ("/RunLengthDecode", repeated, samples.len() + 1),
        ("/Fl", flate, samples.len()),
    ] {
        let dict = format!("/W 1 /H 1 /CS /G /BPC 8 /F {filter}");
        check_image(&dict, &data, Err(Error::Invalid));
        check_image(&dict.replace("W 1", &format!("W {width}")), &data, Ok(2));
    }
}

#[test]
fn flate_counts_predictor_bytes_and_keeps_its_window_at_the_sample_end() {
    use weavon_base::deflate::{Encoding, encode_zlib};
    let dict = "/W 16 /H 4096 /CS /G /BPC 8 /F /Fl /DP << /Predictor 12 /Columns 16 >>";
    let mut samples = [0; 17].repeat(4096);
    let end = samples.len();
    samples[end - 2..].copy_from_slice(b"EI");
    for extra in [&b"x"[..], b" EI BT /F 12 Tf (7) Tj ET "] {
        let data = encode_zlib(
            &[&samples[..], extra].concat(),
            Encoding::Stored,
            &mut fuel(),
        )
        .unwrap();
        let expected = if extra == b"x" {
            Ok(2)
        } else {
            Err(Error::Invalid)
        };
        check_image(dict, &data, expected);
    }
}

fn image_data(dict: &str, bytes: &[u8], length: Option<usize>) -> Vec<u8> {
    let length = length.map_or_else(String::new, |n| format!("/L {n} "));
    [
        format!("BI /W 48 /H 48 /BPC 8 {dict} {length}ID ").as_bytes(),
        bytes,
        b"\nEI ",
    ]
    .concat()
}

#[test]
fn declared_inline_length_catches_hidden_shows_and_accepts_chance_ei_bytes() {
    let mut large = JPEG[..2].to_vec();
    let comment = b" EI BT \xff\xd9 ".repeat(6_000);
    for _ in 0..14 {
        large.extend(b"\xff\xfe");
        large.extend(((comment.len() + 2) as u16).to_be_bytes());
        large.extend(&comment);
    }
    large.extend(&JPEG[2..]);
    for jpeg in [JPEG, &large] {
        for filter in ["/DCT", "/DCTDecode"] {
            for length in [None, Some(jpeg.len()), Some(jpeg.len() + 3)] {
                let data = [jpeg, b"\r\n\0\t "].concat();
                let image = image_data(&format!("/CS /G /F {filter}"), &data, length);
                let content = [
                    b"BT /F 12 Tf (7) Tj ET ".as_slice(),
                    &image,
                    b"BT /F 12 Tf (2) Tj ET",
                ]
                .concat();
                assert_eq!(shows(&[&content], ""), Ok(2), "{filter} {length:?}");
            }
        }
    }
}

#[test]
fn inline_jpeg_lengths_and_segments_must_end_at_eoi() {
    let check = |data: &[u8], length| {
        let image = image_data("/CS /G /F /DCT", data, length);
        let content = [image.as_slice(), b"BT /F 12 Tf (2) Tj ET"].concat();
        assert_eq!(shows(&[&content], ""), Err(Error::Invalid), "{length:?}");
    };
    check(JPEG, Some(JPEG.len() - 1));
    check(JPEG, Some(JPEG.len() + 2));
    for data in [
        &b"\xff\xd8\xff\xe0\x00\x00\xff\xd9"[..],
        b"\xff\xd8\xff\xe0\x00\x01\xff\xd9",
        b"\xff\xd8\xff\xe0\xff\xff",
        b"\xff\xd8\xff\xda\x00",
        b"\xff\xd8\xff\xda\x00\x02\xff\xd9",
        b"\xff\xd8\xff\xd9",
        b"not a JPEG",
        b"\xff\xd8\xff\xda\x00\x08\x01\x01\x00\x00\x3f\x00abc\xff",
        &JPEG[..JPEG.len() - 2],
        &[JPEG, b"x"].concat(),
        &[JPEG, b" \tx"].concat(),
    ] {
        check(data, None);
        check(data, Some(data.len()));
    }
    assert_eq!(
        shows(&[b"BI /F /DCT ID \xff\xd8\xff"], ""),
        Err(Error::Invalid)
    );
}

#[test]
fn inline_jpeg_filter_chains_use_the_outer_end_marker() {
    let hex = JPEG.iter().map(|b| format!("{b:02x}")).collect::<String>() + ">";
    let mut ascii85 = Vec::new();
    for chunk in JPEG.chunks(4) {
        let mut word = [0; 4];
        word[..chunk.len()].copy_from_slice(chunk);
        let mut n = u32::from_be_bytes(word);
        let mut digits = [0; 5];
        for d in digits.iter_mut().rev() {
            *d = b'!' + (n % 85) as u8;
            n /= 85;
        }
        ascii85.extend(&digits[..=chunk.len()]);
    }
    ascii85.extend(b"~>");
    for (filter, data) in [("/AHx", hex.as_bytes()), ("/A85", &ascii85)] {
        for length in [None, Some(data.len())] {
            let image = image_data(&format!("/CS /G /F [{filter} /DCT]"), data, length);
            let content = [b"BT /F 12 Tf (7) Tj ".as_slice(), &image, b"(2) Tj ET"].concat();
            assert_eq!(shows(&[&content], ""), Ok(2));
        }
    }
}

#[test]
fn inline_images_cannot_hide_shows_or_visibility_changes() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let one = "BT /F 12 Tf 40 710 Td <0001> Tj ET ";
    let two = b"BT /F 12 Tf 40 640 Td <0002> Tj ET";
    let quote = "1 0 0 1 40 710 Tm <0001> '";
    for (before, hidden, after) in [
        ("BT /F 12 Tf ET", quote, ""),
        ("BT /F 12 Tf ET", "1 0 0 1 40 710 Tm 0 0 <0001> \"", ""),
        ("/F 12 Tf", quote, ""),
        ("/F 12 Tf", "0BT 1 0 0 1 40 710 Tm <0001> '", ""),
        ("/F 12 Tf", "qBT 1 0 0 1 40 710 Tm <0001> '", ""),
        ("/F 12 Tf /X Do", quote, ""),
        ("3 Tr", "0 Tr", "0 Tr "),
        ("q 3 Tr", "Q", "Q "),
        ("/H gs", "/V gs", "/V gs "),
        ("/OC /Off BDC", "EMC", "EMC "),
        ("", one, ""),
    ] {
        let after = if after.is_empty() {
            String::new()
        } else {
            format!("{one}{after}")
        };
        let data = [JPEG, b"EI foo ", hidden.as_bytes()].concat();
        for dict in ["/CS /G /F /DCT", "/CS /Cal"] {
            for length in [None, Some(data.len())] {
                let image = image_data(dict, &data, length);
                let content = [before.as_bytes(), b" ", &image, after.as_bytes(), two].concat();
                let mut objects = pdf_objects(&content, "", &[(1, 2, "7"), (2, 3, "2")]).to_vec();
                objects[0] = b"<< /Type /Catalog /Pages 2 0 R /OCProperties << /OCGs [11 0 R] /D << /OFF [11 0 R] >> >> >>".to_vec();
                objects[2] = b"<< /Type /Page /Contents 4 0 R /Resources << /Font << /F 5 0 R >> /XObject << /X 12 0 R >> /ExtGState << /H << /ca 0 >> /V << /ca 1 >> >> /Properties << /Off 11 0 R >> /ColorSpace << /Cal [/CalGray << /WhitePoint [1 1 1] >>] >> >> >>".to_vec();
                objects[10] = b"<< /Type /OCG /Name (off) >>".to_vec();
                objects.push(stream(b"BT", "/Subtype /Form /BBox [0 0 10 10]"));
                assert_eq!(
                    produce(&document(objects), 0, cfg.root(), &mut fuel()),
                    Err(Error::Invalid),
                    "{before} {hidden} {dict} {length:?}"
                );
            }
        }
    }
}

#[test]
fn unreadable_first_ei_never_skips_to_a_later_end() {
    for end in [
        &b"EI foo "[..],
        b"EI \x80 ",
        b"EI ) ",
        b"EI\0\xff\xd9EIBT ",
        b"xEI ",
    ] {
        let data = [JPEG, b" ", end, b"BT /F 12 Tf (7) Tj ET"].concat();
        for dict in ["/F /DCT", "/F /Other", "/F /CCF", ""] {
            for length in [None, Some(data.len())] {
                let image = image_data(dict, &data, length);
                let content = [image.as_slice(), b"BT /F 12 Tf (2) Tj ET"].concat();
                assert_eq!(
                    shows(&[&content], ""),
                    Err(Error::Invalid),
                    "{dict} {end:?} {length:?}"
                );
            }
        }
    }
    for data in ["EI", "abcEI", "EIxyz", "xEIy", "abc EI q Q"] {
        let image = image_data("/F /Other", data.as_bytes(), Some(data.len()));
        let content = [image.as_slice(), b"BT /F 12 Tf (2) Tj ET"].concat();
        assert_eq!(shows(&[&content], ""), Err(Error::Invalid), "{data}");
    }
    for data in ["abc EI", "abc EI %comment", "abc EIBT ET", "abc xEI BT ET"] {
        let content = format!("BI /F /Other ID {data}");
        assert_eq!(shows(&[content.as_bytes()], ""), Err(Error::Invalid));
    }
}

#[test]
fn unmeasured_inline_image_inside_open_text_object_is_invalid() {
    for prefix in ["BT /F 12 Tf ", "BT /F 12 Tf q Q "] {
        for length in [None, Some(JPEG.len())] {
            for op in ["(7) '", "0 0 (7) \""] {
                let content = |dict| {
                    [
                        prefix.as_bytes(),
                        &image_data(dict, JPEG, length),
                        op.as_bytes(),
                        b" ET BT /F 12 Tf (2) Tj ET",
                    ]
                    .concat()
                };
                assert_eq!(shows(&[&content("/F /Other")], ""), Err(Error::Invalid));
                assert_eq!(shows(&[&content("/CS /G /F /DCT")], ""), Ok(2));
            }
        }
    }
}

#[test]
fn duplicate_inline_image_keys_and_aliases_are_invalid() {
    let show = b"BT /F 12 Tf (7) Tj ET";
    let two = b"BT /F 12 Tf (2) Tj ET";
    let hidden = [b"\x7f EI ".as_slice(), show, b" "].concat();
    let alias_hide = [
        format!("BI /W 1 /Width {} /H 1 /CS /G /BPC 8 ID ", hidden.len()).as_bytes(),
        &hidden,
        b"EI ",
        two,
    ]
    .concat();
    assert_eq!(shows(&[&alias_hide], ""), Err(Error::Invalid));
    for dup in [
        "/W 1 /W 1 /H 1 /CS /G /BPC 8",
        "/W 1 /Width 1 /H 1 /CS /G /BPC 8",
        "/#57 1 /Width 1 /H 1 /CS /G /BPC 8",
        "/W 1 /H 1 /Height 1 /CS /G /BPC 8",
        "/W 1 /H 1 /CS /G /ColorSpace /DeviceGray /BPC 8",
        "/W 1 /H 1 /CS /G /BPC 8 /BitsPerComponent 8",
        "/W 1 /H 1 /CS /G /BPC 8 /F /Other /Filter /Other",
        "/W 1 /H 1 /CS /G /BPC 8 /DP null /DecodeParms null",
        "/W 1 /H 1 /CS /G /BPC 8 /IM false /ImageMask false",
        "/W 1 /H 1 /CS /G /BPC 8 /D [0 1] /Decode [0 1]",
        "/W 1 /H 1 /CS /G /BPC 8 /I false /Interpolate false",
        "/W 1 /H 1 /CS /G /BPC 8 /Intent /Perceptual /Intent /Perceptual",
        "/W 1 /H 1 /CS /G /BPC 8 /L 1 /Length 1",
    ] {
        let image = format!("BI {dup} ID x EI BT /F 12 Tf (2) Tj ET");
        assert_eq!(shows(&[image.as_bytes()], ""), Err(Error::Invalid), "{dup}");
    }
}

#[test]
fn hostile_inline_ei_openers_are_bounded_and_linear() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    for opener in [b" EI(" as &[u8], b"xEI(", b" EI<", b" EI%"] {
        let data = opener.repeat(80_000);
        for length in [String::new(), format!("/L {}", data.len())] {
            let content = [
                format!("BI /F /Other {length} ID ").as_bytes(),
                &data,
                b"\nEI BT /F 12 Tf <0001> Tj ET",
            ]
            .concat();
            let source = pdf(&content, "", &[(1, 1, "0")]);
            for mut budget in [Fuel::new(64 << 20, 5_000_000, 64), fuel()] {
                assert_eq!(
                    produce(&source, 0, cfg.root(), &mut budget),
                    Err(Error::Invalid),
                    "{opener:?} {length}"
                );
            }
        }
    }
}

#[path = "../../tests/host.rs"]
mod host;

#[test]
fn host_accepts_glyph_evidence_bound_to_the_request() {
    use weavon_companion_ipc::protocol::JobMeta;
    let config = config();
    let settings = JsonValue::parse(&config, &mut fuel()).unwrap();
    let (policy_sha256, references_sha256) = pins(settings.root(), &mut fuel()).unwrap();
    let meta = JobMeta::PdfGlyphs {
        policy_sha256,
        references_sha256,
        transcript_bytes: 0,
    };
    let body = pdf(b"BT /F 12 Tf <0001> Tj ET", "", &[(1, 1, "0")]);
    let (_, raw) = launch(&body, 0, &config);
    assert!(!raw.is_empty());
    for core in ["0.3.3", "0.4.0"] {
        let result = host::run(core, &config, meta, &body);
        assert!(result.ends_with(&[raw.as_slice(), b"]}"].concat()));
    }
}

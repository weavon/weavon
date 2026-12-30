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
    digit_font(false)
}

fn digit_font(simple: bool) -> Vec<u8> {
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
    let mut tables = vec![
        (b"head", head),
        (b"loca", loca),
        (b"glyf", glyf),
        (b"maxp", vec![0, 1, 0, 0, 0, 12]),
    ];
    if simple {
        // A format 0 cmap maps the two WinAnsi codes independently of ToUnicode.
        let mut cmap = vec![0, 0, 0, 1, 0, 3, 0, 1, 0, 0, 0, 12, 0, 0, 1, 6, 0, 0];
        cmap.resize(18 + 256, 0);
        cmap[18 + 0x65] = 1;
        cmap[18 + 0xe9] = 2;
        tables.push((b"cmap", cmap));
    }
    let mut font = vec![0; 12 + 16 * tables.len()];
    font[1] = 1;
    font[5] = tables.len() as u8;
    for (i, (name, data)) in tables.into_iter().enumerate() {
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
    let objects=[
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
    ];
    document(objects)
}
fn document<const N: usize>(objects: [Vec<u8>; N]) -> Vec<u8> {
    let size = N + 1;
    let mut source = b"%PDF-1.7\n".to_vec();
    let mut entries = String::new();
    for (i, obj) in objects.into_iter().enumerate() {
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
        stream(&private, &format!("/Length1 0 /Length2 {}", private.len())),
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
    source.extend(stream(&deflate(&bytes),"/Type /XRef /Root 1 0 R /W [1 4 1] /Size 12 /Index [0 6 6 6] /Filter /FlateDecode /DecodeParms << /Predictor 12 /Columns 6 >>"));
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
    let ttf = digit_font(true);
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
        stream(&ttf,""),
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

#[test]
fn incremental_contents_use_latest_revision_and_preserve_cmap_carry() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).unwrap();
    let mut source = packed_document(0, 2);
    let prev = std::str::from_utf8(&source[source.len() - 15..])
        .unwrap()
        .split_whitespace()
        .rev()
        .nth(1)
        .unwrap()
        .parse::<usize>()
        .unwrap();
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
    let marker = b"startxref\n";
    let index = body
        .windows(marker.len())
        .rposition(|s| s == marker)
        .unwrap();
    let offset = std::str::from_utf8(&body[index + marker.len()..])
        .unwrap()
        .lines()
        .next()
        .unwrap()
        .to_owned();
    let expected = produce(&body, 0, settings.root(), &mut fuel()).unwrap();
    let at = body.len();
    body.extend(format!("xref\n1 1\n0000000000 00000 f \ntrailer\n<< /Size 12 /Root 1 0 R /XRefStm {offset} >>\nstartxref\n{at}\n%%EOF\n").as_bytes());
    let actual = produce(&body, 0, settings.root(), &mut fuel()).unwrap();
    assert_eq!(expected.inventory, actual.inventory);
    assert_ne!(expected.certificate, actual.certificate);
    replay(&body, 0, settings.root(), &actual, &mut fuel()).unwrap();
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
fn collapsed_contours_have_no_ink() {
    let raw = font();
    let digest = Sha256::digest(&raw);
    let cfg = config().replacen(
        '{',
        &format!(r#"{{"adapters":{{"{digest}":{{"1":"[[[0,0],[0,0,0,0]]]"}}}},"#),
        1,
    );
    let cfg = JsonValue::parse(&cfg, &mut fuel()).unwrap();
    let body = pdf(
        b"BT /F 12 Tf <000100020003> Tj ET",
        "",
        &[(1, 1, " "), (2, 1, "A"), (3, 1, "")],
    );
    let result = produce(&body, 0, cfg.root(), &mut fuel()).unwrap();
    assert_eq!(result.evidence.matches("empty_outline").count(), 3);
    assert_eq!(
        result.findings,
        r#"[{"occurrence_id":"g1","rule":"ink_text_polarity_mismatch"}]"#
    );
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

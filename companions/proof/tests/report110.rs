#![forbid(unsafe_code)]

use std::io::{self, Read};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};
use weavon_base::{Fuel, hash::Sha256, json::JsonValue};
use weavon_companion_ipc::{
    decode_frame, encode_frame,
    records::{Record, RecordLimits, encode_records},
};
use weavon_proof_service::{Batch, Error, pins, produce, serve};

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
            glyf.extend(((j * 4 - 1) as u16).to_be_bytes());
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
    let mut out = vec![0; 76];
    out[1] = 1;
    out[5] = 4;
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
        let off = out.len() as u32;
        out[p..p + 4].copy_from_slice(name);
        out[p + 8..p + 12].copy_from_slice(&off.to_be_bytes());
        out[p + 12..p + 16].copy_from_slice(&(data.len() as u32).to_be_bytes());
        out.extend(data);
    }
    out
}

fn config() -> String {
    let mut rows = Vec::new();
    for family in ["a", "b"] {
        for i in 0..10 {
            let shape = format!("{:?}", digit(i, i16::from(family == "b"))).replace(' ', "");
            rows.push(format!(
                r#"{{"reference_id":"{family}.{i}","text":"{i}","class":"d{i}","family":"{family}","outline":"{shape}"}}"#
            ));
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

fn document(objects: &[Vec<u8>]) -> Vec<u8> {
    let size = objects.len() + 1;
    let mut source = b"%PDF-1.7\n".to_vec();
    let mut entries = String::new();
    for (i, obj) in objects.iter().enumerate() {
        entries.push_str(&format!("{:010} 00000 n \n", source.len()));
        source.extend(format!("{} 0 obj\n", i + 1).as_bytes());
        source.extend(obj);
        source.extend(b"\nendobj\n");
    }
    let start = source.len();
    source.extend(
        format!(
            "xref\n0 {size}\n0000000000 65535 f \n{entries}trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n"
        )
        .as_bytes(),
    );
    source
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
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Contents 4 0 R /Resources << /Font << /F 5 0 R /T 11 0 R >> >> >>".to_vec(),
        stream(contents, filter),
        b"<< /Type /Font /Subtype /Type0 /BaseFont /Seven /Encoding /Identity-H /DescendantFonts [6 0 R] /ToUnicode 7 0 R >>".to_vec(),
        b"<< /Type /Font /Subtype /CIDFontType2 /FontDescriptor 8 0 R /CIDToGIDMap 10 0 R >>".to_vec(),
        stream(cmap.as_bytes(), ""),
        b"<< /Type /FontDescriptor /FontFile2 9 0 R >>".to_vec(),
        stream(&font(), ""),
        stream(&gids, ""),
        b"<< /Type /Font /Subtype /Type3 >>".to_vec(),
    ];
    document(&objects)
}

struct CountingZeroBodyReader {
    prefix: Vec<u8>,
    pos: usize,
    zero_remaining: usize,
    bytes_read: Arc<AtomicUsize>,
}

impl CountingZeroBodyReader {
    fn new(prefix: Vec<u8>, zero_body_len: usize) -> (Self, Arc<AtomicUsize>) {
        let counter = Arc::new(AtomicUsize::new(0));
        (
            Self {
                prefix,
                pos: 0,
                zero_remaining: zero_body_len,
                bytes_read: Arc::clone(&counter),
            },
            counter,
        )
    }
}

impl Read for CountingZeroBodyReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.pos < self.prefix.len() {
            let n = buf.len().min(self.prefix.len() - self.pos);
            buf[..n].copy_from_slice(&self.prefix[self.pos..self.pos + n]);
            self.pos += n;
            self.bytes_read.fetch_add(n, Ordering::Relaxed);
            return Ok(n);
        }
        if self.zero_remaining > 0 {
            let n = buf.len().min(self.zero_remaining);
            buf[..n].fill(0);
            self.zero_remaining -= n;
            self.bytes_read.fetch_add(n, Ordering::Relaxed);
            return Ok(n);
        }
        Ok(0)
    }
}

fn hello_wire() -> Vec<u8> {
    encode_frame(
        br#"{"t":"hello","core":"0.4.0","protocol":"companion-ipc-v1"}"#,
        &[],
        0,
        &mut fuel(),
    )
    .expect("hello frame")
}

#[test]
fn f01_disabled_op_must_not_buffer_body_before_header_validation() {
    let cfg = config();
    let bad_hdr = br#"{"t":"job","id":1,"op":"disabled.op","max_out":1024,"bytes":1024,"steps":1024,"depth":16,"ms":1000,"meta":{}}"#;
    let body_len = 16usize << 20;
    let mut prefix = hello_wire();
    prefix.extend_from_slice(&(bad_hdr.len() as u32).to_le_bytes());
    prefix.extend_from_slice(&(body_len as u64).to_le_bytes());
    prefix.extend_from_slice(bad_hdr);
    let max_expected = prefix.len();
    let (reader, read_count) = CountingZeroBodyReader::new(prefix, body_len);
    let mut out = Vec::new();
    let _ = serve(reader, &mut out, Some(&cfg));
    let pulled = read_count.load(Ordering::Relaxed);
    assert!(
        pulled <= max_expected,
        "serve() buffered {} body bytes before rejecting disabled op (expected <= {})",
        pulled.saturating_sub(max_expected),
        max_expected
    );
}

#[test]
fn f01_bogus_header_and_over_max_out_must_not_buffer_body() {
    let cfg = config();
    let settings = JsonValue::parse(&cfg, &mut fuel()).expect("cfg");
    let (p, r) = pins(settings.root(), &mut fuel()).expect("pins");
    let over_max_out = format!(
        r#"{{"t":"job","id":1,"op":"pdf.glyphs","max_out":33554433,"bytes":1024,"steps":1024,"depth":16,"ms":1000,"meta":{{"policy_sha256":"{p}","references_sha256":"{r}","transcript_bytes":0}}}}"#
    );
    let body_len = 16usize << 20;
    for (label, hdr) in [
        ("bogus_kind", br#"{"t":"bogus"}"#.as_slice()),
        ("over_max_out", over_max_out.as_bytes()),
    ] {
        let mut prefix = hello_wire();
        prefix.extend_from_slice(&(hdr.len() as u32).to_le_bytes());
        prefix.extend_from_slice(&(body_len as u64).to_le_bytes());
        prefix.extend_from_slice(hdr);
        let max_expected = prefix.len();
        let (reader, read_count) = CountingZeroBodyReader::new(prefix, body_len);
        let mut out = Vec::new();
        let _ = serve(reader, &mut out, Some(&cfg));
        let pulled = read_count.load(Ordering::Relaxed);
        assert!(
            pulled <= max_expected,
            "{label}: serve() buffered {} body bytes before validating header",
            pulled.saturating_sub(max_expected)
        );
    }
}

#[test]
fn f01_unset_config_must_not_advertise_disabled_pdf_glyphs_op() {
    let input = hello_wire();
    let mut output = Vec::new();
    let res = serve(&input[..], &mut output, None);
    if res.is_ok() {
        let ready = decode_frame(&output, 0, &mut fuel()).expect("ready frame");
        let hdr = std::str::from_utf8(ready.header()).expect("utf8");
        assert!(
            !hdr.contains("\"pdf.glyphs\""),
            "serve(None) falsely advertised pdf.glyphs in ready frame: {hdr}"
        );
    }
}

#[test]
fn f01_grant_bytes_must_bound_frame_body_for_non_direct_type3_pdf() {
    let cfg = config();
    let settings = JsonValue::parse(&cfg, &mut fuel()).expect("cfg");
    let (p, r) = pins(settings.root(), &mut fuel()).expect("pins");
    let padding = vec![b'A'; 2 << 20];
    let dots = ".".repeat(1025);
    let content = format!("BT /T 12 Tf ({dots}) Tj ET");
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /Font << /T 5 0 R >> >> >>"
            .to_vec(),
        stream(content.as_bytes(), ""),
        b"<< /Type /Font /Subtype /Type3 >>".to_vec(),
        stream(&padding, ""),
    ];
    let source = document(&objects);
    assert!(source.len() > 2 << 20);
    let job_hdr = format!(
        r#"{{"t":"job","id":1,"op":"pdf.glyphs","max_out":33554432,"bytes":524288,"steps":200000000,"depth":32,"ms":60000,"meta":{{"policy_sha256":"{p}","references_sha256":"{r}","transcript_bytes":0}}}}"#
    );
    let mut wire = hello_wire();
    wire.extend(encode_frame(job_hdr.as_bytes(), &source, 256 << 20, &mut fuel()).expect("job"));
    let mut output = Vec::new();
    serve(&wire[..], &mut output, Some(&cfg)).expect("serve");
    let ready_len = 12 + u32::from_le_bytes(output[..4].try_into().expect("len")) as usize;
    let reply = decode_frame(&output[ready_len..], 32 << 20, &mut fuel()).expect("reply");
    let hdr = std::str::from_utf8(reply.header()).expect("utf8");
    assert!(
        hdr.contains("\"t\":\"fail\"") && hdr.contains("\"code\":\"limit\""),
        "serve() bypassed 512 KiB grant.bytes on a {} byte PDF and replied: {hdr}",
        source.len()
    );
}

#[test]
fn f02_check_rows_must_not_re_charge_full_source_pdf_per_chunk() {
    let mut rows = Vec::new();
    for i in 0..250 {
        let shape = "[[[10,0],[10,100],[50,100],[50,0]]]";
        rows.push(format!(
            r#"{{"reference_id":"r.{i:03}","text":"{i}","class":"c{i}","family":"f0","outline":"{shape}"}}"#
        ));
    }
    let mut adapters = Vec::new();
    let raw_font = font();
    let font_sha = Sha256::digest(&raw_font);
    for i in 1..=100u16 {
        let w = 20 + i;
        let shape = format!("[[[0,0],[0,100],[{w},100],[{w},0]]]");
        adapters.push(format!(r#""{i}":"{shape}""#));
    }
    let cfg_text = format!(
        r#"{{"adapters":{{"{font_sha}":{{{}}}}},"references":[{}],"normalization":"{{\"support\":{{\"distance\":50,\"margin\":5}},\"discrepancy\":{{\"distance\":5,\"rival\":15,\"margin\":5,\"next\":5,\"family\":175}}}}"}}"#,
        adapters.join(","),
        rows.join(",")
    );
    let cfg = JsonValue::parse(&cfg_text, &mut fuel()).expect("cfg");
    let mut codes = String::new();
    let mut cmap = String::from("begincmap\n100 beginbfchar\n");
    let mut gids = vec![0u8; 202];
    for i in 1..=100u16 {
        codes.push_str(&format!("{i:04x}"));
        gids[usize::from(i) * 2..usize::from(i) * 2 + 2].copy_from_slice(&i.to_be_bytes());
        cmap.push_str(&format!("<{i:04x}> <0030>\n"));
    }
    cmap.push_str("endbfchar\nendcmap");
    let padding = vec![b'P'; 8 << 20];
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /Font << /F 5 0 R >> >> >>"
            .to_vec(),
        stream(format!("BT /F 12 Tf <{codes}> Tj ET").as_bytes(), ""),
        b"<< /Type /Font /Subtype /Type0 /BaseFont /Pad /Encoding /Identity-H /DescendantFonts [6 0 R] /ToUnicode 7 0 R >>".to_vec(),
        b"<< /Type /Font /Subtype /CIDFontType2 /FontDescriptor 8 0 R /CIDToGIDMap 10 0 R >>"
            .to_vec(),
        stream(cmap.as_bytes(), ""),
        b"<< /Type /FontDescriptor /FontFile2 9 0 R >>".to_vec(),
        stream(&raw_font, ""),
        stream(&gids, ""),
        stream(&padding, ""),
    ];
    let source = document(&objects);
    let mut tight = Fuel::new(280 << 20, 200_000_000_000, 64);
    let start_bytes = tight.bytes_left();
    let res = Batch::default().check(&source, 0, cfg.root(), &mut tight);
    let used = start_bytes - tight.bytes_left();
    assert!(
        res.is_ok() && used < 200 << 20,
        "100 outlines with 250 refs on 8 MiB PDF failed ({:?}) or burned excessive monotonic fuel ({used} bytes)",
        res.as_ref().err()
    );
}

#[test]
fn f03a_f03b_word_joiner_and_symbol_pua_space_must_not_trigger_polarity() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).expect("cfg");
    let body = pdf(
        b"BT /F 12 Tf <00010002> Tj ET",
        "",
        &[(1, 11, "\u{2060}"), (2, 11, "\u{f020}")],
    );
    let out = produce(&body, 0, cfg.root(), &mut fuel()).expect("produce");
    assert_eq!(
        out.findings, "[]",
        "U+2060 WORD JOINER and U+F020 symbol space triggered false polarity findings: {}",
        out.findings
    );
}

#[test]
fn f03c_canonical_math_and_greek_homoglyphs_must_not_trigger_duplicate_outline() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).expect("cfg");
    let body = pdf(
        b"BT /F 12 Tf <000100020003000400050006> Tj ET",
        "",
        &[
            (1, 1, "\u{0394}"),
            (2, 1, "\u{2206}"),
            (3, 2, "v"),
            (4, 2, "\u{03bd}"),
            (5, 3, "\u{03bc}"),
            (6, 3, "\u{00b5}"),
        ],
    );
    let out = produce(&body, 0, cfg.root(), &mut fuel()).expect("produce");
    assert_eq!(
        out.findings, "[]",
        "canonical homoglyphs (Delta/Increment, v/nu, mu/micro) triggered false findings: {}",
        out.findings
    );
}

#[test]
fn f03d_winansi_differences_agl_name_must_not_be_dropped_to_unmapped() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).expect("cfg");
    let drawing = "[[[0,0],[50,0],[50,100],[0,100]]]";
    let mut private =
        b"abcd /lenIV -1 def /CharStrings 1 dict dup begin /copyright 14 RD ".to_vec();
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
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /Font << /F 5 0 R >> >> >>"
            .to_vec(),
        stream(b"BT /F 12 Tf <a9> Tj ET", ""),
        b"<< /Type /Font /Subtype /Type1 /Encoding << /BaseEncoding /WinAnsiEncoding /Differences [169 /copyright] >> /FontDescriptor 6 0 R >>".to_vec(),
        b"<< /Type /FontDescriptor /FontFile 7 0 R >>".to_vec(),
        stream(&private, &format!("/Length1 0 /Length2 {}", private.len())),
    ];
    let body = document(&objects);
    let out = produce(&body, 0, cfg.root(), &mut fuel()).expect("produce");
    assert!(
        out.evidence
            .contains(&Sha256::digest(drawing.as_bytes()).to_string())
    );
    assert!(
        out.inventory.contains(r#""text":"©""#) && out.findings == "[]",
        "standard AGL /copyright in /Differences was dropped: inv={} findings={}",
        out.inventory,
        out.findings
    );
}

#[test]
fn f03d_zapf_dingbats_builtin_encoding_must_resolve_to_unicode() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).expect("cfg");
    let clear = b"dup 46 /a15 put\n";
    let mut private = b"abcd /lenIV -1 def /CharStrings 1 dict dup begin /a15 14 RD ".to_vec();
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
    let program = [clear.as_slice(), &private].concat();
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /Contents 4 0 R /Resources << /Font << /F 5 0 R >> >> >>"
            .to_vec(),
        stream(b"BT /F 12 Tf <2e> Tj ET", ""),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /ZapfDingbats /FontDescriptor 6 0 R >>".to_vec(),
        b"<< /Type /FontDescriptor /FontName /ZapfDingbats /Flags 6 /FontFile 7 0 R >>".to_vec(),
        stream(
            &program,
            &format!("/Length1 {} /Length2 {}", clear.len(), private.len()),
        ),
    ];
    let body = document(&objects);
    let out = produce(&body, 0, cfg.root(), &mut fuel()).expect("produce");
    assert!(
        out.inventory.contains(r#""text":"✎""#) && out.findings == "[]",
        "ZapfDingbats built-in encoding 0x2e (/a15 -> U+270E) failed to map: inv={} findings={}",
        out.inventory,
        out.findings
    );
}

#[test]
fn f03e_indic_devanagari_reordered_cluster_must_not_trigger_duplicate_outline() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).expect("cfg");
    let body = pdf(
        b"BT /F 12 Tf <000100020003> Tj ET",
        "",
        &[(1, 1, "\u{0932}"), (2, 2, "\u{0932}"), (3, 1, "\u{093f}")],
    );
    let out = produce(&body, 0, cfg.root(), &mut fuel()).expect("produce");
    assert_eq!(
        out.findings, "[]",
        "Devanagari pre-base matra reordering triggered false duplicate_outline_divergent_mapping: {}",
        out.findings
    );
}

#[test]
fn f04_brotli_stream_with_decode_parms_must_apply_or_return_unsupported() {
    let cfg = JsonValue::parse(&config(), &mut fuel()).expect("cfg");
    let plain = b"BT /T 12 Tf (....) Tj ET";
    let mut predicted = vec![1u8];
    predicted.push(plain[0]);
    predicted.extend(plain.windows(2).map(|ab| ab[1].wrapping_sub(ab[0])));
    let coded = [
        &[
            11 | ((predicted.len() - 1) << 7) as u8,
            ((predicted.len() - 1) >> 1) as u8,
            128,
        ][..],
        &predicted,
        &[3],
    ]
    .concat();
    let source = pdf(
        &coded,
        &format!(
            "/Filter /BrotliDecode /DecodeParms << /Predictor 11 /Columns {} >>",
            plain.len()
        ),
        &[],
    );
    let key = Sha256::digest(&coded);
    let rec = Record {
        key,
        bytes: &predicted,
    };
    let wire = encode_records(
        &source,
        &[rec],
        RecordLimits {
            max_record: 4096,
            max_suffix: 8192,
        },
        65536,
        &mut fuel(),
    )
    .expect("encode_records");
    let suffix = (wire.len() - source.len()) as u64;
    let res = produce(&wire, suffix, cfg.root(), &mut fuel());
    match res {
        Ok(bundle) => assert!(
            bundle.inventory.contains(r#""code":"2e""#),
            "decoded Brotli+DecodeParms did not recover glyphs: {}",
            bundle.inventory
        ),
        Err(Error::Unsupported) => {}
        Err(other) => panic!(
            "BrotliDecode with /DecodeParms silently ignored predictor and failed with {other:?} instead of Ok or Err(Unsupported)"
        ),
    }
}

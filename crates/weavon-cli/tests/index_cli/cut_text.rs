use std::io::Write as _;
use std::process::{Command, Stdio};

use serde_json::{Value, json};

use super::{WEAVON, Work};

const ENTRIES_OVER_THE_CMAP_LIMIT: usize = 100_000;

fn cut_cmap_pdf() -> Vec<u8> {
    let mut cmap = format!(
        "begincmap 1 begincodespacerange <00> <FF> endcodespacerange \
         {} beginbfchar <48> <0048> <69> <0069> ",
        ENTRIES_OVER_THE_CMAP_LIMIT + 2
    );
    cmap.push_str(&"<01> <0041> ".repeat(ENTRIES_OVER_THE_CMAP_LIMIT));
    cmap.push_str("endbfchar endcmap");
    let mut zlib = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    zlib.write_all(cmap.as_bytes()).unwrap();
    let cmap = zlib.finish().unwrap();
    let content = b"BT /F1 12 Tf 72 700 Td (Hi) Tj ET";
    let stream = |entries: String, data: &[u8]| {
        [
            format!("<< {entries} >>\nstream\n").as_bytes(),
            data,
            b"\nendstream",
        ]
        .concat()
    };
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] \
          /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>"
            .to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica /ToUnicode 6 0 R >>".to_vec(),
        stream(format!("/Length {}", content.len()), content),
        stream(
            format!("/Length {} /Filter /FlateDecode", cmap.len()),
            &cmap,
        ),
    ];
    let mut pdf = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (number, object) in (1..).zip(&objects) {
        offsets.push(pdf.len());
        pdf.extend(format!("{number} 0 obj\n").bytes());
        pdf.extend(object);
        pdf.extend(b"\nendobj\n");
    }
    let xref = pdf.len();
    let size = objects.len() + 1;
    pdf.extend(format!("xref\n0 {size}\n0000000000 65535 f \n").bytes());
    for offset in offsets {
        pdf.extend(format!("{offset:010} 00000 n \n").bytes());
    }
    pdf.extend(
        format!("trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n").bytes(),
    );
    pdf
}

fn mcp_read(work: &Work, arguments: &Value) -> Value {
    let calls = [
        json!({"jsonrpc": "2.0", "id": 0, "method": "initialize",
               "params": {"protocolVersion": "2025-06-18"}}),
        json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call",
               "params": {"name": "read", "arguments": arguments}}),
    ];
    let input: String = calls.iter().map(|call| format!("{call}\n")).collect();
    let mut child = Command::new(WEAVON)
        .args(["mcp", "--root", "."])
        .current_dir(&work.0)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(input.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    let replies = String::from_utf8(output.stdout).unwrap();
    let reply: Value = serde_json::from_str(replies.lines().last().unwrap()).unwrap();
    reply["result"]["structuredContent"].clone()
}

#[test]
fn read_and_mcp_read_warn_when_the_reader_cuts_a_cmap() {
    let work = Work::new();
    work.put("cut.pdf", cut_cmap_pdf());
    for address in ["cut.pdf", "cut.pdf#p1/b1"] {
        let output = work.run(&["read", address]);
        assert_eq!(output.status.code(), Some(0), "{address}");
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            "Hi\n",
            "{address}"
        );
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(
            stderr.starts_with("cut.pdf: warning[W_PDF_PAGE_TRUNCATED]: a font CMap"),
            "{address}: {stderr}"
        );
    }
    for arguments in [
        json!({"path": "cut.pdf"}),
        json!({"path": "cut.pdf", "address": "p1/b1"}),
    ] {
        let read = mcp_read(&work, &arguments);
        assert_eq!(read["text"].as_str().map(str::trim), Some("Hi"), "{read}");
        let warnings = read["warnings"].as_array().expect("a list of warnings");
        assert_eq!(warnings.len(), 1, "{read}");
        assert_eq!(warnings[0]["code"], "W_PDF_PAGE_TRUNCATED");
        assert!(
            warnings[0]["message"].as_str().unwrap().contains("CMap"),
            "{read}"
        );
    }
}

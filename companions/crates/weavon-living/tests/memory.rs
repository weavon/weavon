include!("../examples/shared/mod.rs");
use weavon_base::deflate::{Encoding, encode_zlib};

fn compressed(decoded: usize) -> Result<Vec<u8>> {
    let mut text = b"BT /F1 12 Tf 30 710 Td (115) Tj ET\n".to_vec();
    text.resize(decoded, b' ');
    let z = encode_zlib(
        &text,
        Encoding::Fixed,
        &mut Fuel::new(usize::MAX, usize::MAX, 8),
    )
    .map_err(|_| Error::Invalid)?;
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut table = "xref\n0 6\n0000000000 65535 f \n".to_string();
    let head = format!("<< /Length {} /Filter /FlateDecode >>\nstream\n", z.len());
    let objects = [
        b"<< /Type /Catalog /Pages 2 0 R >>".to_vec(),
        b"<< /Type /Pages /Count 1 /Kids [3 0 R] >>".to_vec(),
        b"<< /Type /Page /Parent 2 0 R /MediaBox [0 0 612 792] /Resources << /Font << /F1 4 0 R >> >> /Contents 5 0 R >>".to_vec(),
        b"<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_vec(),
        [head.as_bytes(), &z, b"\nendstream"].concat(),
    ];
    for (i, o) in objects.iter().enumerate() {
        table.push_str(&format!("{:010} 00000 n \n", out.len()));
        out.extend(format!("{} 0 obj\n", i + 1).bytes());
        out.extend(o);
        out.extend(b"\nendobj\n");
    }
    let start = out.len();
    out.extend(
        format!("{table}trailer\n<< /Root 1 0 R /Size 6 >>\nstartxref\n{start}\n%%EOF\n").bytes(),
    );
    Ok(out)
}
const LIMIT: usize = 2_000_000;

#[cfg(target_os = "macos")]
fn rss(doc: &[u8], action: &str) -> std::io::Result<usize> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut child = Command::new("/usr/bin/time")
        .arg("-l")
        .arg(std::env::current_exe()?)
        .args(["--exact", "m12_the_byte_budget_covers_a_compressed_pdf"])
        .env("LIVING_PDF_PROBE", action)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()?;
    child
        .stdin
        .take()
        .ok_or(std::io::ErrorKind::BrokenPipe)?
        .write_all(doc)?;
    let output = child.wait_with_output()?;
    let stats = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "{} {stats}",
        String::from_utf8_lossy(&output.stdout)
    );
    stats
        .lines()
        .find(|s| s.contains("maximum resident set size"))
        .and_then(|line| line.split_whitespace().next()?.parse().ok())
        .ok_or_else(|| std::io::ErrorKind::InvalidData.into())
}

#[test]
fn m12_the_byte_budget_covers_a_compressed_pdf()
-> std::result::Result<(), Box<dyn std::error::Error>> {
    #[cfg(target_os = "macos")]
    {
        use std::io::Read;
        if let Ok(action) = std::env::var("LIVING_PDF_PROBE") {
            let mut doc = Vec::new();
            std::io::stdin().read_to_end(&mut doc)?;
            check_limit(doc, action == "read")?;
        } else {
            let doc = compressed(15_000_000)?;
            let control = rss(&doc, "control")?;
            let read = rss(&doc, "read")?;
            println!(
                "pdf={} limit={LIMIT} control_rss={control} read_rss={read}",
                doc.len()
            );
            assert!(read.saturating_sub(control) <= 2 * LIMIT);
        }
    }
    #[cfg(not(target_os = "macos"))]
    check_limit(compressed(15_000_000)?, true)?;
    Ok(())
}

fn check_limit(doc: Vec<u8>, read: bool) -> Result<()> {
    let f = &mut budget();
    let mut io = project(Case::Clean, 0, None, f)?.io;
    io.sites.retain(|id, _| id == "printed");
    let size = doc.len();
    let files = BTreeMap::from([("paper.pdf".into(), File::new(doc, "s", None, f)?)]);
    let base = Snapshot::new("p", "r", 0, files, vec![], f)?;
    if !read {
        return Ok(());
    }
    let limit = LIMIT;
    let read = io
        .inventory(&base, &mut Fuel::new(limit, 800_000_000, 96))
        .map(|i| i.nodes.len());
    assert!(
        matches!(read, Err(Error::Budget(BudgetError::BytesExhausted))),
        "pdf={size} limit={limit} {read:?}"
    );
    Ok(())
}

#[test]
fn small_compressed_pdf_fits_the_same_budget() -> Result<()> {
    let f = &mut budget();
    let mut io = project(Case::Clean, 0, None, f)?.io;
    io.sites.retain(|id, _| id == "printed");
    let files = BTreeMap::from([(
        "paper.pdf".into(),
        File::new(compressed(512)?, "s", None, f)?,
    )]);
    let base = Snapshot::new("p", "r", 0, files, vec![], f)?;
    let read = io.inventory(&base, &mut Fuel::new(2_000_000, 800_000_000, 96))?;
    assert_eq!(read.nodes["printed"].value, Value::Number(115));
    Ok(())
}

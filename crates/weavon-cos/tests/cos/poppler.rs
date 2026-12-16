use std::io::Write;
use std::process::{Command, Stdio};

/// Runs a Poppler tool on `pdf` through standard input, and returns its
/// output. Returns `None` when the tool is not installed.
fn run(tool: &str, args: &[&str], pdf: &[u8]) -> Option<String> {
    let mut child = Command::new(tool)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    child.stdin.take().unwrap().write_all(pdf).unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{tool} failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.stderr.is_empty(),
        "{tool} found an error: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    Some(String::from_utf8_lossy(&output.stdout).into_owned())
}

/// Returns the text of each page as `pdftotext` reads it.
pub(crate) fn pdftotext(pdf: &[u8]) -> Option<String> {
    run("pdftotext", &["-", "-"], pdf).or_else(|| {
        eprintln!("pdftotext is not installed, so the check of the text does not run");
        None
    })
}

/// Returns the number of pages that `pdfinfo` reads.
pub(crate) fn pdfinfo_pages(pdf: &[u8]) -> Option<usize> {
    let info = run("pdfinfo", &["-"], pdf)?;
    info.lines()
        .find_map(|line| line.strip_prefix("Pages:"))
        .and_then(|count| count.trim().parse().ok())
}

/// A word that `pdftotext -bbox` finds, in the coordinates of the page as a
/// viewer shows it, from the top-left corner. The `<page>` element of the
/// output has the size before the `/Rotate` of the page, so the word does
/// not take it.
#[derive(Debug)]
pub(crate) struct Word {
    pub(crate) text: String,
    pub(crate) x_min: f64,
    pub(crate) y_min: f64,
    pub(crate) x_max: f64,
    pub(crate) y_max: f64,
}

/// Returns each word of the file with its box.
pub(crate) fn words(pdf: &[u8]) -> Option<Vec<Word>> {
    let html = run("pdftotext", &["-bbox", "-", "-"], pdf)?;
    let attribute = |line: &str, name: &str| -> f64 {
        let start = line.find(&format!("{name}=\"")).unwrap() + name.len() + 2;
        let end = start + line[start..].find('"').unwrap();
        line[start..end].parse().unwrap()
    };
    let mut out = Vec::new();
    for line in html.lines().map(str::trim) {
        if line.starts_with("<word ") {
            let text_start = line.find('>').unwrap() + 1;
            let text_end = line.rfind("</word>").unwrap();
            out.push(Word {
                text: line[text_start..text_end].to_owned(),
                x_min: attribute(line, "xMin"),
                y_min: attribute(line, "yMin"),
                x_max: attribute(line, "xMax"),
                y_max: attribute(line, "yMax"),
            });
        }
    }
    Some(out)
}

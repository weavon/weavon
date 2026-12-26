//! The program on Windows reads `--resource-path` as <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> does.

#![cfg(windows)]
#![allow(
    clippy::expect_used,
    reason = "a broken fixture of the test stops the test"
)]

use std::path::{Path, PathBuf};
use std::process::Command;

const DOC: &str = "\\documentclass{article}\n\\usepackage{graphicx}\n\\begin{document}\n\\includegraphics{fig.png}\n\\end{document}\n";

const TINY_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8, 0xCF, 0xC0, 0x00,
    0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E,
    0x44, 0xAE, 0x42, 0x60, 0x82,
];

struct Work(PathBuf);

impl Work {
    fn new(label: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "weavon-resource-path-{label}-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("proj")).expect("create proj");
        std::fs::create_dir_all(dir.join("empty")).expect("create empty");
        std::fs::write(dir.join("proj").join("fig.png"), TINY_PNG).expect("write image");
        std::fs::write(dir.join("doc.tex"), DOC).expect("write document");
        Self(dir)
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

struct Converted {
    embedded: bool,
    stderr: String,
}

fn convert(dir: &Path, argument: &str) -> Converted {
    let output = Command::new(env!("CARGO_BIN_EXE_weavon"))
        .current_dir(dir)
        .env("WEAVON_COMPAT", "pandoc-3.14")
        .args([
            "-f",
            "latex",
            "-t",
            "html",
            "--standalone",
            "--embed-resources",
            &format!("--resource-path={argument}"),
            "doc.tex",
        ])
        .output()
        .expect("run weavon");
    let stdout = String::from_utf8_lossy(&output.stdout);
    Converted {
        embedded: stdout.contains("data:image/png;base64,"),
        stderr: String::from_utf8_lossy(&output.stderr).into_owned(),
    }
}

#[test]
fn r01_a_semicolon_list_is_searched() {
    let work = Work::new("r01");
    let result = convert(&work.0, "proj;empty");
    assert!(
        result.embedded,
        "the image of proj is not embedded: {}",
        result.stderr
    );
}

#[test]
fn r03_a_colon_does_not_separate_entries() {
    let work = Work::new("r03");
    let result = convert(&work.0, "empty:proj");
    assert!(!result.embedded, "the image of proj is embedded");
    assert!(
        result.stderr.contains("Could not fetch resource fig.png"),
        "no warning for the missing image: {}",
        result.stderr
    );
}

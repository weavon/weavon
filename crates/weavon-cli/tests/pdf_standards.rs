//! Tests that each command that writes a PDF keeps PDF/A-2u and PDF/UA-1.
//! `tools/verapdf/each_command.py` does the same check with veraPDF.

#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

use std::path::{Path, PathBuf};
use std::process::Command;

use weavon_pdf::{ComplianceStandard, check_pdf_compliance};

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Self {
        let dir =
            std::env::temp_dir().join(format!("weavon-pdf-std-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        Self(dir)
    }

    fn ok(&self, folder: &str, args: &[&str]) {
        let result = Command::new(env!("CARGO_BIN_EXE_weavon"))
            .current_dir(self.0.join(folder))
            .env_remove("WEAVON_COMPAT")
            .env("HOME", self.0.join("home"))
            .args(args)
            .output()
            .unwrap();
        assert!(
            result.status.success(),
            "{args:?} {}",
            String::from_utf8_lossy(&result.stderr)
        );
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn check(path: &Path, standard: ComplianceStandard) {
    let report = check_pdf_compliance(&std::fs::read(path).unwrap(), standard);
    assert!(report.passed, "{path:?} {}", report.format_human());
}

#[test]
fn each_project_template_builds_a_pdf_that_passes_each_check() {
    let work = Work::new("templates");
    for name in ["paper", "resume", "book", "slides", "invoice", "report"] {
        work.ok(".", &["init", "--template", name, "--dir", name]);
        work.ok(name, &["build"]);
        let mut pdfs: Vec<PathBuf> = std::fs::read_dir(work.0.join(name).join("dist"))
            .unwrap()
            .map(|entry| entry.unwrap().path())
            .collect();
        pdfs.retain(|path| path.extension().is_some_and(|kind| kind == "pdf"));
        assert_eq!(pdfs.len(), 1, "{name}");
        check(&pdfs[0], ComplianceStandard::All);
    }
}

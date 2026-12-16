#![cfg(unix)]

use super::programs::executable;
use super::{Work, converts};

#[test]
fn a_step_that_only_the_command_line_names_runs_after_trust() {
    let work = Work::project("command-line-steps");
    let trust = work.run("p", &["trust"]);
    assert_eq!(trust.code, 0, "{}", trust.stderr);
    executable(&work, "p/mine.sh", &crate::tool_path::sh_script("cat\n"));
    work.write("p/mine.lua", "pandoc.pipe('./mine.sh', {}, '')\n");
    work.write(
        "p/w.lua",
        "function Writer(doc, opts) return pandoc.pipe('./mine.sh', {}, 'piped') end\n",
    );
    converts(
        &work.run("p", &["--filter", "./mine.sh", "doc.md"]),
        "WORD\n",
    );
    converts(
        &work.run("p", &["--lua-filter", "mine.lua", "doc.md"]),
        "WORD\n",
    );
    converts(&work.run("p", &["-t", "w.lua", "doc.md"]), "piped\n");
}

#[test]
fn a_pdf_engine_that_only_the_command_line_names_starts_after_trust() {
    let work = Work::project("command-line-engine");
    let trust = work.run("p", &["trust"]);
    assert_eq!(trust.code, 0, "{}", trust.stderr);
    executable(
        &work,
        "p/bin/pdflatex",
        &crate::tool_path::sh_script(&format!(": > '{}'\n", work.path("ENGINE-RAN").display())),
    );
    let run = work.run(
        "p",
        &[
            "--pdf-engine",
            "./bin/pdflatex",
            "doc.md",
            "-t",
            "latex",
            "-o",
            "out.pdf",
        ],
    );
    assert!(work.path("ENGINE-RAN").exists(), "{}", run.stderr);
    assert!(!run.stderr.contains("did not record"), "{}", run.stderr);
}

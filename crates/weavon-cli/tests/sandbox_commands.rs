//! Tests of `--sandbox`.

#![forbid(unsafe_code)]
#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const SECRET: &str = "The code is KESTREL.";
const DOCUMENT: &str = "# Note\n\nIt says \"The code is KESTREL.\" [@k1].\n";

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Self {
        let folder = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join(format!("sandbox-{name}"));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(folder.join("private")).unwrap();
        fs::create_dir_all(folder.join("project/notes")).unwrap();
        let work = Self(folder);
        for name in ["../secret.md", "../private/secret.md", "notes/source.md"] {
            work.write(name, SECRET);
        }
        work.write("note.md", DOCUMENT);
        work.write("other.md", "Another text.\n");
        work
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.0.join("project").join(name), text).unwrap();
    }

    fn run(&self, args: &[&str]) -> (i32, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_weavon"))
            .args(args)
            .current_dir(self.0.join("project"))
            .env_remove("WEAVON_COMPAT")
            .stdin(Stdio::null())
            .output()
            .unwrap();
        let text = String::from_utf8([output.stdout, output.stderr].concat()).unwrap();
        (output.status.code().unwrap(), text.replace("\r\n", "\n"))
    }

    fn run_each_command(&self, path: &str) -> Vec<(&'static str, i32, String)> {
        let source = format!("k1={path}");
        let commands: [(_, &[&str]); 4] = [
            (
                "check",
                &["check", "note.md", "--citations", "--source", &source],
            ),
            ("lint", &["lint", path]),
            ("diff", &["diff", "other.md", path]),
            ("matrix", &["diff", "--matrix", "other.md", path]),
        ];
        let runs = commands.into_iter().map(|(name, args)| {
            let (code, text) = self.run(&[args, &["--sandbox", "--json"]].concat());
            (name, code, text)
        });
        runs.collect()
    }
}

#[test]
fn the_sandbox_includes_no_file() {
    let work = Work::new("include");
    work.write("secret.md", SECRET);
    work.write(
        "include.md",
        "{{< include secret.md >}}\n\nA quote [@k1].\n",
    );
    let from = ["-f", "markdown+x_include"];
    let check = ["check", "include.md", "--citations"];
    let source = ["--source", "k1=other.md", "--json"];
    let (_, text) = work.run(&[&check[..], &from, &source].concat());
    assert!(!text.contains("E_INCLUDE_READ"), "{text}");
    let commands: [&[&str]; 4] = [
        &[&check[..], &source].concat(),
        &["lint", "include.md"],
        &["diff", "other.md", "include.md"],
        &["diff", "--matrix", "other.md", "include.md"],
    ];
    for command in commands {
        let (code, text) = work.run(&[command, &from, &["--sandbox"]].concat());
        assert_eq!(code, 4, "{command:?}: {text}");
        assert!(text.contains("E_INCLUDE_READ"), "{command:?}: {text}");
        assert!(!text.contains("KESTREL"), "{command:?}: {text}");
    }
}

#[test]
fn a_file_outside_the_current_folder_stays_unread() {
    let work = Work::new("outside");
    let absolute = work.0.join("secret.md");
    let mut paths = vec!["../secret.md", absolute.to_str().unwrap()];
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink("../secret.md", work.0.join("project/link.md")).unwrap();
        symlink("../private", work.0.join("project/linked")).unwrap();
        paths.extend(["link.md", "linked/secret.md", "notes/../../secret.md"]);
    }
    for path in paths {
        for (command, code, text) in work.run_each_command(path) {
            assert_ne!(code, 0, "{command} {path}: {text}");
            assert!(
                text.contains("outside the current folder"),
                "{command} {path}: {text}"
            );
            assert!(!text.contains("KESTREL"), "{command} {path}: {text}");
        }
    }
}

#[test]
fn check_reads_no_input_outside_the_current_folder() {
    let work = Work::new("check-outside");
    let absolute = work.0.join("secret.md");
    let mut paths = vec!["../secret.md", absolute.to_str().unwrap()];
    #[cfg(unix)]
    {
        use std::os::unix::fs::symlink;
        symlink("../secret.md", work.0.join("project/link.md")).unwrap();
        symlink("../private", work.0.join("project/linked")).unwrap();
        paths.extend(["link.md", "linked/secret.md", "notes/../../secret.md"]);
    }
    let options: [&[&str]; 9] = [
        &[],
        &["--checks", "lint"],
        &["--checks", "audit", "--to", "plain"],
        &["--checks", "fonts"],
        &["--checks", "injection"],
        &["--citations", "--source", "k1=other.md"],
        &["--citations", "--evidence", "bundle.zip"],
        &["--pdfx"],
        &["--preflight"],
    ];
    for path in paths {
        for options in options {
            let check = ["check", path, "--sandbox", "--json"];
            let (code, text) = work.run(&[&check, options].concat());
            assert_eq!(code, 1, "{options:?} {path}: {text}");
            for part in ["E_PERMISSION", "outside the current folder"] {
                assert!(text.contains(part), "{options:?} {path}: {text}");
            }
            assert!(!text.contains("KESTREL"), "{options:?} {path}: {text}");
            assert!(!work.0.join("project/bundle.zip").exists(), "{path}");
        }
    }
}

#[test]
fn check_gives_the_same_result_for_an_input_in_the_current_folder() {
    let work = Work::new("check-inside");
    let absolute = work.0.join("project/note.md");
    let options: [&[&str]; 4] = [
        &["--checks", "lint,injection"],
        &["--checks", "audit", "--to", "plain"],
        &["--citations", "--source", "k1=other.md"],
        &["--preflight"],
    ];
    for path in ["note.md", absolute.to_str().unwrap()] {
        for options in options {
            let check = [&["check", path, "--json"], options].concat();
            let plain = work.run(&check);
            assert!(!plain.1.contains("\"E_PERMISSION"), "{}", plain.1);
            let sandbox = work.run(&[&check[..], &["--sandbox"]].concat());
            assert_eq!(sandbox, plain, "{options:?} {path}");
        }
    }
    let evidence = ["check", "note.md", "--sandbox", "--evidence", "bundle.zip"];
    assert_eq!(work.run(&evidence).0, 0);
    let verify = work.run(&["check", "--evidence", "bundle.zip"]);
    assert_eq!(verify.0, 0, "{}", verify.1);
}

#[test]
fn a_file_in_the_current_folder_stays_readable() {
    let work = Work::new("inside");
    let absolute = work.0.join("project/notes/source.md");
    let mut paths = vec!["notes/source.md", absolute.to_str().unwrap()];
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink("notes/source.md", work.0.join("project/link.md")).unwrap();
        paths.push("link.md");
    }
    for path in paths {
        for (command, code, text) in work.run_each_command(path) {
            assert_eq!(code, 0, "{command} {path}: {text}");
            let shows = command != "lint";
            assert_eq!(text.contains("KESTREL"), shows, "{command} {path}: {text}");
        }
    }
    let (code, text) = work.run(&["lint", "notes", "--sandbox"]);
    assert_ne!(code, 0, "{text}");
    assert!(text.contains("is a directory"), "{text}");
}

#[test]
fn the_sandbox_changes_no_output_of_a_diff() {
    let work = Work::new("same");
    for matrix in [&["--matrix"][..], &[]] {
        for format in ["markdown", "html", "json"] {
            let diff = ["diff", "note.md", "other.md", "-t", format];
            let args = [&diff, matrix].concat();
            let plain = work.run(&args);
            assert_eq!(plain.0, 0, "{}", plain.1);
            assert_eq!(work.run(&[&args[..], &["--sandbox"]].concat()), plain);
        }
    }
    for output in ["out.pdf", "out.docx"] {
        let args = ["diff", "--matrix", "note.md", "other.md", "-o", output];
        let (code, text) = work.run(&[&args[..], &["--sandbox"]].concat());
        assert_eq!(code, 0, "{text}");
        assert!(work.0.join("project").join(output).is_file());
    }
}

#[test]
fn the_sandbox_checks_the_keys_that_the_document_names() {
    let work = Work::new("keys");
    let references = "---\nreferences:\n- id: k1\n  type: book\n  title: A Book\n";
    let text = "---\n\nA text [@k1] and [@typo].\n";
    work.write("inline.md", &format!("{references}{text}"));
    work.write(
        "file.md",
        &format!("{references}bibliography: refs.bib\n{text}"),
    );
    let check = |name| work.run(&["check", name, "--citations", "--sandbox"]);
    let (code, text) = check("inline.md");
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("W009") && text.contains("typo"), "{text}");
    let (code, text) = work.run(&["lint", "inline.md", "--sandbox"]);
    assert_eq!(code, 1, "{text}");
    assert!(text.contains("W009"), "{text}");
    let (code, text) = check("file.md");
    assert_eq!(code, 0, "{text}");
    assert!(text.contains("W_CITATION_BIBLIOGRAPHY"), "{text}");
}

#[test]
fn lint_in_the_sandbox_reads_only_its_inputs() {
    let work = Work::new("lint");
    work.write("links.md", "# Links\n\nSee [the list](missing.md).\n");
    let (code, text) = work.run(&["lint", "links.md"]);
    assert_eq!(code, 1, "{text}");
    let (code, text) = work.run(&["lint", "links.md", "--sandbox"]);
    assert_eq!(code, 0, "{text}");
    for option in ["--config", "--bibliography"] {
        let (code, text) = work.run(&["lint", "links.md", "--sandbox", option, "other.md"]);
        assert_eq!(code, 6, "{text}");
        assert!(text.contains(option), "{text}");
    }
}

//! A native command line with more than one `-o` reads the inputs one time
//! and writes each output. `--depfile` writes a Make dependency file of the
//! outputs and of the files that the conversion read.

#![allow(
    clippy::expect_used,
    clippy::unwrap_used,
    reason = "a failed program start or file read stops the test"
)]

use std::fs;
use std::io::Write as _;
use std::path::PathBuf;
use std::process::{Command, Output, Stdio};
use std::sync::atomic::{AtomicUsize, Ordering};

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

const PIXEL_PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x01, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x77, 0x53,
    0xDE, 0x00, 0x00, 0x00, 0x0C, 0x49, 0x44, 0x41, 0x54, 0x08, 0xD7, 0x63, 0xF8, 0xCF, 0xC0, 0x00,
    0x00, 0x03, 0x01, 0x01, 0x00, 0x18, 0xDD, 0x8D, 0xB0, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E,
    0x44, 0xAE, 0x42, 0x60, 0x82,
];

const FORMAT_FILTER: &str = "function Pandoc(doc)
  io.stderr:write('FILTER ', FORMAT, '\\n')
  doc.blocks:insert(pandoc.Para{pandoc.Str('only-' .. FORMAT)})
  return doc
end
";

const COUNTING_READER: &str = "function Reader(input, opts)
  local log = io.open('parses.log', 'a')
  log:write('parse\\n')
  log:close()
  return pandoc.Pandoc({pandoc.Para({pandoc.Str('counted')})})
end
";

struct Work(PathBuf);

impl Work {
    fn new(label: &str) -> Self {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "weavon-multi-output-{label}-{}-{id}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("data")).unwrap();
        Self(dir)
    }

    fn paper(label: &str, main: &str, chapter: &str) -> Self {
        let work = Self::new(label);
        work.write(
            main,
            format!(
                "# Paper\n\nIntro cites [@knuth].\n\n::: {{.include file=\"{chapter}\"}}\n:::\n\n![A pixel](pixel.png)\n"
            )
            .as_bytes(),
        );
        work.write(chapter, b"Included chapter text.\n");
        work.write(
            "refs.bib",
            b"@book{knuth, author={Donald Knuth}, title={The Art}, year={1968}, publisher={AW}}\n",
        );
        work.write("meta.yaml", b"title: Meta Title\n");
        work.write("pixel.png", PIXEL_PNG);
        work.write("format.lua", FORMAT_FILTER.as_bytes());
        work
    }

    fn write(&self, name: &str, bytes: &[u8]) {
        fs::write(self.0.join(name), bytes).unwrap();
    }

    fn read(&self, name: &str) -> Vec<u8> {
        fs::read(self.0.join(name)).unwrap()
    }

    fn exists(&self, name: &str) -> bool {
        self.0.join(name).exists()
    }

    fn run(&self, args: &[&str]) -> Output {
        self.run_with_stdin(args, b"")
    }

    fn run_with_stdin(&self, args: &[&str], stdin: &[u8]) -> Output {
        let mut child = Command::new(WEAVON)
            .current_dir(&self.0)
            .args(["--data-dir", "data"])
            .args(args)
            .env("SOURCE_DATE_EPOCH", "1700000000")
            .env_remove("WEAVON_COMPAT")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child.stdin.take().unwrap().write_all(stdin).unwrap();
        child.wait_with_output().unwrap()
    }

    fn plain(&self, name: &str) -> String {
        let output = self.run(&[name, "-t", "plain"]);
        assert!(output.status.success(), "{name}: {}", stderr(&output));
        String::from_utf8(output.stdout).unwrap()
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

const PAPER_OPTIONS: [&str; 11] = [
    "--no-config",
    "-f",
    "markdown+x_include",
    "paper.md",
    "--citeproc",
    "--bibliography",
    "refs.bib",
    "--metadata-file",
    "meta.yaml",
    "-L",
    "format.lua",
];

fn paper_run(work: &Work, outputs: &[&str]) -> Output {
    let args: Vec<&str> = PAPER_OPTIONS
        .iter()
        .copied()
        .chain(outputs.iter().flat_map(|output| ["-o", output]))
        .collect();
    work.run(&args)
}

#[test]
fn each_output_of_one_read_equals_the_output_of_its_own_run() {
    let work = Work::paper("same", "paper.md", "chapter.md");
    let fan_out = paper_run(&work, &["a.html", "b.docx", "c.pdf"]);
    assert!(fan_out.status.success(), "{}", stderr(&fan_out));
    let filter_runs = stderr(&fan_out)
        .lines()
        .filter(|line| line.starts_with("FILTER "))
        .count();
    assert_eq!(filter_runs, 3, "the filter runs one time for each output");
    for (shared, single) in [
        ("a.html", "one.html"),
        ("b.docx", "one.docx"),
        ("c.pdf", "one.pdf"),
    ] {
        let run = paper_run(&work, &[single]);
        assert!(run.status.success(), "{single}: {}", stderr(&run));
        assert!(
            work.read(shared) == work.read(single),
            "{shared} differs from {single}"
        );
    }
    for (name, own) in [("a.html", "only-html"), ("b.docx", "only-docx")] {
        let text = work.plain(name);
        assert!(text.contains("Included chapter text."), "{name}: {text}");
        assert!(text.contains("Knuth"), "{name}: {text}");
        assert!(text.contains(own), "{name}: {text}");
        assert_eq!(text.matches("only-").count(), 1, "{name}: {text}");
    }
    let pdf = work.plain("c.pdf");
    assert!(pdf.contains("Included chapter text."), "{pdf}");
    assert_eq!(pdf.matches("only-").count(), 1, "{pdf}");
    assert!(
        !pdf.contains("only-html") && !pdf.contains("only-docx"),
        "{pdf}"
    );
}

fn counted_parses(label: &str, outputs: &[&str]) -> (Work, usize) {
    let work = Work::new(label);
    work.write("count.lua", COUNTING_READER.as_bytes());
    work.write("in.txt", b"anything\n");
    let mut args = vec!["--no-config", "-f", "count.lua", "in.txt"];
    args.extend(outputs.iter().flat_map(|output| ["-o", output]));
    let run = work.run(&args);
    assert!(run.status.success(), "{}", stderr(&run));
    let parses = String::from_utf8(work.read("parses.log"))
        .unwrap()
        .lines()
        .count();
    (work, parses)
}

#[test]
fn outputs_with_the_same_reader_setup_share_one_parse() {
    let (work, parses) = counted_parses("parses", &["a.html", "b.docx", "c.md"]);
    assert_eq!(parses, 1);
    assert!(work.plain("b.docx").contains("counted"));
    assert_eq!(String::from_utf8(work.read("c.md")).unwrap(), "counted\n");
}

#[test]
fn a_custom_reader_parses_again_for_a_standalone_output() {
    let (_work, parses) = counted_parses("standalone", &["a.html", "b.pdf"]);
    assert_eq!(parses, 2);
}

#[test]
fn standard_input_is_read_one_time_for_all_outputs() {
    let work = Work::new("stdin");
    let run = work.run_with_stdin(
        &[
            "--no-config",
            "-f",
            "markdown",
            "-o",
            "a.html",
            "-o",
            "b.docx",
            "-o",
            "c.md",
        ],
        b"# Title\n\nFrom standard input.\n",
    );
    assert!(run.status.success(), "{}", stderr(&run));
    for name in ["a.html", "b.docx", "c.md"] {
        assert!(work.plain(name).contains("From standard input."), "{name}");
    }
}

#[test]
fn a_notebook_on_standard_input_cannot_feed_outputs_of_two_formats() {
    let work = Work::new("notebook");
    let notebook = br#"{"cells":[],"metadata":{},"nbformat":4,"nbformat_minor":5}"#;
    let run = work.run_with_stdin(
        &["--no-config", "-f", "ipynb", "-o", "n.html", "-o", "n.tex"],
        notebook,
    );
    assert_eq!(run.status.code(), Some(6), "{}", stderr(&run));
    assert!(
        stderr(&run).contains("Give the input as a file."),
        "{}",
        stderr(&run)
    );
    assert!(!work.exists("n.html") && !work.exists("n.tex"));
}

#[test]
fn compat_mode_keeps_the_last_output_and_has_no_depfile() {
    let work = Work::new("compat");
    work.write("in.md", b"Text.\n");
    let run = work.run(&[
        "--compat=pandoc-3.14",
        "in.md",
        "-o",
        "first.html",
        "-o",
        "second.html",
    ]);
    assert!(run.status.success(), "{}", stderr(&run));
    assert!(!work.exists("first.html"));
    assert_eq!(work.read("second.html"), b"<p>Text.</p>\n");

    let run = work.run(&[
        "--compat=pandoc-3.14",
        "in.md",
        "-o",
        "c.html",
        "--depfile",
        "c.d",
    ]);
    assert_eq!(run.status.code(), Some(6));
    assert!(
        stderr(&run).contains("Unknown option --depfile."),
        "{}",
        stderr(&run)
    );
    assert!(!work.exists("c.html") && !work.exists("c.d"));
}

#[test]
fn a_wrong_list_of_outputs_is_refused_before_any_write() {
    let work = Work::new("refused");
    work.write("in.md", b"Text.\n");
    let too_many: Vec<String> = (0..17).map(|index| format!("o{index}.html")).collect();
    let mut cap = vec!["in.md"];
    cap.extend(too_many.iter().flat_map(|output| ["-o", output.as_str()]));
    let cases: [(&[&str], &str); 10] = [
        (
            &["in.md", "-o", "a.html", "-o", "a.html"],
            "the output a.html is given two times",
        ),
        (
            &["in.md", "-o", "a.html", "-o", "./a.html"],
            "the output ./a.html is given two times",
        ),
        (
            &["in.md", "-o", "-", "-o", "a.html"],
            "the output - is standard output",
        ),
        (
            &["in.md", "-o", "-", "-o", "-"],
            "the output - is standard output",
        ),
        (
            &["in.md", "-o", "a.html", "-o", "b.zzz"],
            "the output b.zzz has an extension that names no format",
        ),
        (
            &["in.md", "-o", "a.html", "-o", "in.md"],
            "the output in.md is an input file",
        ),
        (
            &["in.md", "-o", "-", "--depfile", "a.d"],
            "--depfile needs an output file",
        ),
        (
            &["in.md", "--depfile", "a.d"],
            "--depfile needs an output file",
        ),
        (
            &["in.md", "-o", "a.html", "--depfile", "in.md"],
            "--depfile in.md is an input or an output",
        ),
        (&cap, "give 16 outputs or fewer"),
    ];
    for (args, message) in cases {
        let mut args = args.to_vec();
        args.insert(0, "--no-config");
        let run = work.run(&args);
        assert_eq!(run.status.code(), Some(6), "{args:?}: {}", stderr(&run));
        assert!(stderr(&run).contains(message), "{args:?}: {}", stderr(&run));
        assert!(run.stdout.is_empty(), "{args:?}");
        assert!(!work.exists("a.html") && !work.exists("a.d") && !work.exists("o0.html"));
        assert_eq!(work.read("in.md"), b"Text.\n");
    }
}

#[test]
fn a_failed_conversion_writes_no_output_and_no_depfile() {
    let work = Work::new("failed");
    work.write("in.md", b"Text.\n");
    let run = work.run(&[
        "--no-config",
        "in.md",
        "-L",
        "missing.lua",
        "-o",
        "a.html",
        "-o",
        "b.docx",
        "--depfile",
        "out.d",
    ]);
    assert!(!run.status.success());
    for name in ["a.html", "b.docx", "out.d"] {
        assert!(!work.exists(name), "{name}");
    }
}

#[test]
fn the_depfile_lists_each_output_and_each_file_that_the_conversion_read() {
    let work = Work::paper("depfile", "my doc.md", "cost$1.md");
    let mut args = PAPER_OPTIONS.to_vec();
    args[3] = "my doc.md";
    args.extend(["-o", "a.html", "-o", "b.docx", "--depfile", "deps.d"]);
    let run = work.run(&args);
    assert!(run.status.success(), "{}", stderr(&run));
    assert_eq!(
        String::from_utf8(work.read("deps.d")).unwrap(),
        "a.html b.docx: cost$$1.md format.lua meta.yaml my\\ doc.md pixel.png refs.bib\n"
    );
    assert_no_temporary_files(&work);
}

#[test]
fn the_depfile_of_an_html_output_leaves_out_a_linked_image() {
    let work = Work::paper("linked", "my doc.md", "cost$1.md");
    let run = work.run(&[
        "--no-config",
        "-f",
        "markdown+x_include",
        "my doc.md",
        "-o",
        "my page.html",
        "--depfile",
        "deps.d",
    ]);
    assert!(run.status.success(), "{}", stderr(&run));
    assert_eq!(
        String::from_utf8(work.read("deps.d")).unwrap(),
        "my\\ page.html: cost$$1.md my\\ doc.md\n"
    );
    assert_no_temporary_files(&work);
}

#[test]
fn the_depfile_lists_a_filter_that_the_data_folder_holds() {
    let work = Work::new("data-filter");
    work.write("in.md", b"Text.\n");
    fs::create_dir_all(work.0.join("data/filters")).unwrap();
    work.write("data/filters/mark.lua", FORMAT_FILTER.as_bytes());
    let run = work.run(&[
        "--no-config",
        "in.md",
        "-L",
        "mark.lua",
        "-o",
        "a.html",
        "--depfile",
        "deps.d",
    ]);
    assert!(run.status.success(), "{}", stderr(&run));
    assert_eq!(
        String::from_utf8(work.read("deps.d")).unwrap(),
        "a.html: data/filters/mark.lua in.md\n"
    );
}

fn assert_no_temporary_files(work: &Work) {
    let names: Vec<String> = fs::read_dir(&work.0)
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|name| name.contains(".weavon-"))
        .collect();
    assert!(names.is_empty(), "temporary files stay: {names:?}");
}

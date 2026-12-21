use super::*;

#[test]
fn compat_mode_rejects_native_options_with_the_pandoc_message() {
    let work = Work::new("compat-options");
    for run in compat_runs(&work, &["--clean"], "") {
        assert_eq!((run.code, run.stderr.as_str()), (6, PANDOC_UNKNOWN_CLEAN));
    }
    for option in [
        "--main-content",
        "--base-url=x",
        "--diagnostics=json",
        "--profile=x",
        "--print-config",
        "--no-config",
        "--output-dir=x",
        "--jobs=2",
        "--keep-going",
        "--emit-llms-txt",
        "--math-svg",
    ] {
        for run in compat_runs(&work, &[option], "") {
            let name = option.split('=').next().unwrap_or(option);
            assert_eq!(run.code, 6, "{option}");
            assert_eq!(
                run.stderr,
                format!("Unknown option {name}.\nTry pandoc --help for more information.\n")
            );
        }
    }
    for run in compat_runs(&work, &["--tabel-of-contents"], "") {
        assert_eq!(
            run.stderr,
            "Unknown option --tabel-of-contents.\nTry pandoc --help for more information.\n"
        );
        assert!(!run.stderr.contains("Did you mean"));
    }
}

#[test]
fn compat_mode_rejects_native_formats_and_extensions() {
    let work = Work::new("compat-formats");
    for run in compat_runs(&work, &["-f", "markdown+x_include"], "x") {
        assert_eq!(run.code, 23);
        assert_eq!(
            run.stderr,
            "The extension 'x_include' is not supported for markdown.\n\
             Use --list-extensions=markdown to list supported extensions.\n"
        );
    }
    for run in compat_runs(&work, &["-f", "obsidian"], "x") {
        assert_eq!(
            (run.code, run.stderr.as_str()),
            (21, "Unknown input format 'obsidian'\n")
        );
    }
    for run in compat_runs(&work, &["-t", "docux"], "x") {
        assert_eq!(
            (run.code, run.stderr.as_str()),
            (22, "Unknown output format 'docux'\n")
        );
    }
}

#[test]
fn compat_mode_treats_subcommand_words_as_files_and_stdin_as_markdown() {
    let work = Work::new("compat-files");
    for run in compat_runs(&work, &["lint"], "") {
        assert_eq!(run.code, 1);
        assert!(
            run.stderr
                .ends_with("lint: withBinaryFile: does not exist (No such file or directory)\n"),
            "{}",
            run.stderr
        );
    }
    for run in compat_runs(&work, &["-t", "native"], "<p>hi</p>\n") {
        assert_eq!(run.code, 0);
        assert!(
            run.stdout.contains("RawBlock (Format \"html\") \"<p>\""),
            "{}",
            run.stdout
        );
    }
}

#[test]
fn native_mode_gives_did_you_mean_hints() {
    let work = Work::new("hints");
    let run = work.run(&["--tabel-of-contents"], "");
    assert_eq!(run.code, 6);
    assert_eq!(
        run.stderr,
        "Unknown option --tabel-of-contents.\nDid you mean '--table-of-contents'?\nTry weavon --help-all or weavon help convert for more information.\n"
    );
    let run = work.run(&["--embed-resourcez"], "");
    assert!(run.stderr.contains("Did you mean '--embed-resources'?"));
    let run = work.run(&["-t", "docux"], "x");
    assert_eq!(
        (run.code, run.stderr.as_str()),
        (
            22,
            "Unknown output format 'docux'\nDid you mean 'docx'? Run 'weavon --list-output-formats' to see supported formats.\n"
        )
    );
    let run = work.run(&["-f", "bogus"], "x");
    assert_eq!(
        (run.code, run.stderr.as_str()),
        (
            21,
            "Unknown input format 'bogus'\nRun 'weavon --list-input-formats' to see supported formats.\n"
        )
    );
    let run = work.run(&["-t", "bogus"], "x");
    assert_eq!(
        (run.code, run.stderr.as_str()),
        (
            22,
            "Unknown output format 'bogus'\nRun 'weavon --list-output-formats' to see supported formats.\n"
        )
    );
    let run = work.run(&["-f", "markdown+fenced-divs"], "x");
    assert_eq!(run.code, 23);
    assert!(
        run.stderr.ends_with("Did you mean 'fenced_divs'?\n"),
        "{}",
        run.stderr
    );
    let run = work.run(&["lint", "--fail-onn=never"], "");
    assert!(
        run.stderr.contains("Did you mean '--fail-on'?"),
        "{}",
        run.stderr
    );
}

#[test]
fn the_command_line_wins_over_the_variable_and_the_program_name() {
    let work = Work::new("mode-order");
    let run = work.run_with(
        &["--compat=native", "-t", "plain"],
        "<p>hi <b>x</b></p>",
        |c| {
            c.env("WEAVON_COMPAT", "pandoc-3.14");
        },
    );
    assert_eq!(run.stdout, "hi x\n");
    let run = work.run(&["--compat=pandoc-3.12"], "");
    assert_eq!(run.code, 6);
}

#[test]
fn native_mode_sniffs_html_on_standard_input() {
    let work = Work::new("sniff");
    let run = work.run(
        &["-t", "plain"],
        "<html><body><p>Hello <b>world</b></p></body></html>\n",
    );
    assert_eq!((run.code, run.stdout.as_str()), (0, "Hello world\n"));
}

#[test]
fn main_content_and_clean_give_llm_markdown() {
    let work = Work::new("llm");
    work.write(
        "page.html",
        "<html><head><title>T</title><script>var tracking = 1;</script></head><body>\n\
         <nav><a href=\"/\">Home</a> <a href=\"/about\">About</a></nav>\n\
         <main><article><h1>Real Title</h1>\n\
         <p class=\"lead\">This is the main article text with <a href=\"/doc/x\">a link</a> and many words so the text density wins.</p>\n\
         <p>Second paragraph of the main article, long enough to count as dense text.</p></article></main>\n\
         <footer>Copyright 2026 Footer text</footer></body></html>\n",
    );
    let run = work.run(
        &[
            "page.html",
            "--main-content",
            "--clean",
            "--base-url=https://ex.test/",
            "--to=llm-markdown",
        ],
        "",
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(run.stdout.starts_with("# Real Title\n"), "{}", run.stdout);
    assert!(run.stdout.contains("[a link](https://ex.test/doc/x)"));
    for noise in ["Home", "Footer", "tracking", "<", "{"] {
        assert!(!run.stdout.contains(noise), "{noise}: {}", run.stdout);
    }
}

#[test]
fn obsidian_input_gives_docusaurus_mdx() {
    let work = Work::new("obsidian");
    work.write(
        "note.md",
        "# Note\n\n> [!tip] Hint\n> Use {braces} here.\n\nSee [[Other Page]] and #tag.\n",
    );
    let run = work.run(&["-f", "obsidian", "-t", "docusaurus-mdx", "note.md"], "");
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(run.stdout.contains(":::tip[Hint]"), "{}", run.stdout);
    assert!(run.stdout.contains("\\{braces\\}"), "{}", run.stdout);
}

#[test]
fn includes_and_cross_references_run_before_citeproc() {
    let work = Work::new("include-crossref");
    work.write("sub/part.md", "# Chapter\n\nIncluded text.\n");
    work.write("main.md", "Intro.\n\n!include sub/part.md\n\nEnd.\n");
    let run = work.run(
        &["-f", "markdown+x_include", "-t", "markdown", "main.md"],
        "",
    );
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (0, "Intro.\n\n# Chapter\n\nIncluded text.\n\nEnd.\n")
    );
    work.write(
        "refs.bib",
        "@book{smith2020, author={Smith, Jane}, title={A Book}, year={2020}, publisher={P}}\n",
    );
    work.write(
        "cr.md",
        "![A plot](plot.png){#fig:plot}\n\nSee @fig:plot and [@smith2020].\n",
    );
    let run = work.run(
        &[
            "-f",
            "markdown+x_crossref",
            "--citeproc",
            "--bibliography",
            "refs.bib",
            "-t",
            "plain",
            "cr.md",
        ],
        "",
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(
        run.stdout
            .replace('\u{a0}', " ")
            .contains("See fig. 1 and (Smith 2020)."),
        "{}",
        run.stdout
    );
    assert!(!run.stderr.contains("fig:plot"), "{}", run.stderr);
}

#[test]
fn diagnostics_go_to_standard_error_in_the_selected_form() {
    let work = Work::new("diagnostics");
    let run = work.run(
        &[
            "-f",
            "markdown+x_crossref",
            "-t",
            "plain",
            "--diagnostics=json",
        ],
        "See @fig:none.\n",
    );
    assert_eq!(run.stdout, "See @fig:none.\n");
    let value: serde_json::Value = serde_json::from_str(&run.stderr).expect("JSON diagnostics");
    assert_eq!(value[0]["code"], "W_CROSSREF_UNRESOLVED");
}

#[test]
fn chunk_writes_json_lines_with_heading_paths() {
    let work = Work::new("chunk");
    work.write(
        "guide.md",
        "# Guide\n\nIntro text.\n\n## Install\n\nRun the installer now.\n",
    );
    let run = work.run(&["chunk", "guide.md", "--max-tokens", "50"], "");
    assert_eq!(run.code, 0, "{}", run.stderr);
    let chunks: Vec<serde_json::Value> = run
        .stdout
        .lines()
        .map(|line| serde_json::from_str(line).expect("one JSON object per line"))
        .collect();
    assert_eq!(chunks.len(), 2);
    assert_eq!(
        chunks[1]["heading_path"],
        serde_json::json!(["Guide", "Install"])
    );
    assert!(chunks[1]["token_estimate"].as_u64().is_some_and(|n| n > 0));
    let run = work.run(&["chunk", "--help"], "");
    assert!(run.stdout.starts_with("Usage: weavon chunk"));
}

#[test]
fn diff_writes_criticmarkup_html_and_word_tracked_changes() {
    use weavon_archive::zip::{Archive, ArchiveLimits};

    let work = Work::new("diff");
    work.write("old.md", "# Title\n\nThe quick brown fox.\n\nSame para.\n");
    work.write(
        "new.md",
        "# Title\n\nThe slow brown fox.\n\nSame para.\n\nNew para.\n",
    );
    let run = work.run(&["diff", "old.md", "new.md", "--stats"], "");
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        run.stdout,
        "# Title\n\nThe {~~quick~>slow~~} brown fox.\n\nSame para.\n\n{++New para.++}\n"
    );
    assert!(run.stderr.contains("1 added, 0 removed, 1 modified"));
    let run = work.run(
        &["diff", "old.md", "new.md", "-t", "html", "--author", "Ann"],
        "",
    );
    assert!(
        run.stdout
            .contains("<del class=\"deletion\" data-author=\"Ann\">quick</del>")
    );
    assert!(run.stdout.contains("<ins"), "{}", run.stdout);
    let run = work.run(&["diff", "old.md", "new.md", "-o", "page.html", "-s"], "");
    assert_eq!(run.code, 0);
    let page = String::from_utf8(work.read("page.html")).expect("UTF-8");
    assert!(page.starts_with("<!DOCTYPE html>") && page.contains("<ins"));
    let run = work.run(&["diff", "old.md", "new.md", "-o", "redline.docx"], "");
    assert_eq!(run.code, 0, "{}", run.stderr);
    let data = work.read("redline.docx");
    let mut archive = Archive::open(&data, ArchiveLimits::default()).expect("DOCX output");
    let body = archive
        .read("word/document.xml")
        .expect("read the document")
        .expect("the document part");
    let body = String::from_utf8(body).expect("UTF-8 XML");
    assert!(body.contains("<w:ins "), "no insertion");
    assert!(body.contains("<w:del "), "no deletion");
    assert!(body.contains("<w:delText"), "no deleted text");
    let run = work.run(&["diff", "old.md", "new.md", "-o", "red.md"], "");
    assert_eq!(run.code, 0);
    assert!(String::from_utf8_lossy(&work.read("red.md")).contains("{~~quick~>slow~~}"));
    let run = work.run(&["diff", "old.md"], "");
    assert_eq!(run.code, 6);
}

#[test]
fn lint_reports_human_and_sarif_findings() {
    let work = Work::new("lint");
    work.write(
        "bad.md",
        "---\nversion: 3.10\n---\n\n# A\n\n### C\n\n![](x.png)\n",
    );
    let run = work.run(&["lint", "bad.md"], "");
    assert_eq!(run.code, 1);
    for code in [
        "warning[W001]",
        "warning[W002]",
        "warning[W010]",
        // The finding has the exact span of the heading `### C`.
        "--> bad.md:7:1",
    ] {
        assert!(run.stdout.contains(code), "{code}: {}", run.stdout);
    }
    let run = work.run(&["lint", "bad.md", "--diagnostics=sarif"], "");
    assert_eq!(run.code, 1);
    let sarif: serde_json::Value = serde_json::from_str(&run.stdout).expect("SARIF JSON");
    assert_eq!(sarif["version"], "2.1.0");
    let rules: Vec<&str> = sarif["runs"][0]["results"]
        .as_array()
        .expect("results")
        .iter()
        .filter_map(|result| result["ruleId"].as_str())
        .collect();
    for code in ["W001", "W002", "W010"] {
        assert!(rules.contains(&code), "{code}: {rules:?}");
    }
    let run = work.run(&["lint", "bad.md", "--fail-on=never"], "");
    assert_eq!(run.code, 0);
    let run = work.run(
        &["lint", "--disable", "W001,W002,W006,W010"],
        "# A\n\n## B\n",
    );
    assert_eq!((run.code, run.stdout.as_str()), (0, ""));
}

#[test]
fn fmt_checks_and_writes_files() {
    let work = Work::new("fmt");
    work.write("messy.md", "Title\n=====\n\n* a\n* b\n");
    work.write("clean.md", "# Clean\n\n- a\n");
    let run = work.run(&["fmt", "--check", "messy.md", "clean.md"], "");
    assert_eq!(
        (run.code, run.stdout.as_str()),
        (1, "would reformat messy.md\n")
    );
    let run = work.run(&["fmt"], "Title\n=====\n");
    assert_eq!((run.code, run.stdout.as_str()), (0, "# Title\n"));
    let run = work.run(&["fmt", "-w", "messy.md", "clean.md"], "");
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(work.read("messy.md"), b"# Title\n\n- a\n- b\n");
    let run = work.run(&["fmt", "--check", "messy.md", "clean.md"], "");
    assert_eq!((run.code, run.stdout.as_str()), (0, ""));
}

#[test]
fn inspect_and_doctor_describe_the_document_and_the_environment() {
    let work = Work::new("inspect");
    work.write(
        "guide.md",
        "---\ntitle: G\n---\n\n# Guide\n\n## Install\n\n[x](y)\n",
    );
    let run = work.run(&["inspect", "guide.md"], "");
    assert_eq!(run.code, 0, "{}", run.stderr);
    for line in [
        "format: markdown\n",
        "mode: native\n",
        "config: none\n",
        "metadata: title\n",
        "headings 2",
        "links 1",
        "  # Guide\n    ## Install\n",
    ] {
        assert!(run.stdout.contains(line), "{line}: {}", run.stdout);
    }
    let run = work.run(
        &["inspect", "--json"],
        "<html><body><h1>X</h1></body></html>\n",
    );
    let value: serde_json::Value = serde_json::from_str(&run.stdout).expect("JSON");
    assert_eq!(value["format"], "html");
    assert_eq!(value["sniffed"]["confidence"], "high");
    let run = work.run(&["inspect", "--extensions", "guide.md"], "");
    assert!(run.stdout.starts_with("extensions: ") && !run.stdout.contains("format:"));
    let run = work.run(&["inspect", "--ast", "guide.md"], "");
    assert!(run.stdout.contains("ast:\n  Header\n"), "{}", run.stdout);

    let run = work.run(&["doctor"], "");
    assert_eq!(run.code, 0);
    for line in [
        "weavon ",
        "mode: native",
        "lua: ",
        "highlight syntaxes: ",
        "pdf engines:\n  embedded: built-in (pure Rust)\n",
    ] {
        assert!(run.stdout.contains(line), "{line}: {}", run.stdout);
    }
    let run = work.run(&["doctor", "--json"], "");
    let value: serde_json::Value = serde_json::from_str(&run.stdout).expect("JSON");
    assert!(
        value["highlight_syntaxes"]
            .as_u64()
            .is_some_and(|n| n > 100)
    );
    assert!(value["pdf_engines"].get("typst").is_some());
    assert_eq!(value["pdf_engines"]["embedded"], "built-in (pure Rust)");
}

#[test]
fn math_svg_writes_inline_svg_math_in_native_mode_only() {
    let work = Work::new("math-svg");
    let input = "Inline $x^2$ and\n\n$$\\frac{a}{b}$$\n";
    let run = work.run(&["-t", "html", "-s", "--math-svg", "-M", "title=T"], input);
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(run.stdout.matches("<svg ").count(), 2, "{}", run.stdout);
    assert!(
        run.stdout.contains("class=\"math inline\""),
        "{}",
        run.stdout
    );
    assert!(
        run.stdout.contains("class=\"math display\""),
        "{}",
        run.stdout
    );
    assert!(!run.stdout.contains("<script"), "{}", run.stdout);
    assert!(!run.stdout.contains("<math"), "{}", run.stdout);
    // `--math-svg` has priority over a Pandoc math option.
    let run = work.run(&["-t", "html", "--mathjax", "--math-svg"], input);
    assert!(run.stdout.contains("<svg ") && !run.stdout.contains("\\("));
    // The method name of a defaults file and of `--math-method`.
    work.write("svg.yaml", "html-math-method:\n  method: mathsvg\n");
    for args in [
        &["-t", "html", "-d", "svg.yaml"][..],
        &["-t", "html", "--math-method=mathsvg"],
    ] {
        let run = work.run(args, input);
        assert_eq!(run.code, 0, "{args:?}: {}", run.stderr);
        assert!(run.stdout.contains("<svg "), "{args:?}: {}", run.stdout);
    }
    // Invalid TeX stays TeX, with the warning of the other math methods.
    let run = work.run(&["-t", "html", "--math-svg"], "$x^$\n");
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        run.stdout,
        "<p><span class=\"math inline\">$x^$</span></p>\n"
    );
    assert!(
        run.stderr.contains("Could not convert TeX math x^"),
        "{}",
        run.stderr
    );

    for run in compat_runs(&work, &["-t", "html", "--math-svg"], input) {
        assert_eq!(
            (run.code, run.stderr.as_str()),
            (
                6,
                "Unknown option --math-svg.\nTry pandoc --help for more information.\n"
            )
        );
    }
    for run in compat_runs(&work, &["-t", "html", "--math-method=mathsvg"], input) {
        assert_eq!(run.code, 6);
        assert!(
            run.stderr.starts_with("Unknown math-method 'mathsvg'."),
            "{}",
            run.stderr
        );
    }
    for run in compat_runs(&work, &["-t", "html", "-d", "svg.yaml"], input) {
        assert_ne!(run.code, 0);
        assert!(
            run.stderr
                .contains("html-math-method: Unknown HTML math method {\"method\":\"mathsvg\"}"),
            "{}",
            run.stderr
        );
    }
    let help = compat_runs(&work, &["--help"], "");
    assert!(help.iter().all(|run| !run.stdout.contains("math-svg")));
    assert!(work.run(&["--help-all"], "").stdout.contains("--math-svg"));
}

#[test]
fn the_batch_summary_counts_the_files_that_did_not_start() {
    let work = Work::new("batch-groups");
    let document = r#"{"pandoc-api-version":[1,23,1],"meta":{},"blocks":[]}"#;
    work.write("docs/a.md", document);
    work.write("docs/b.md", "not JSON");
    work.write("docs/c.md", document);
    let args = [
        "build",
        "docs",
        "-f",
        "json",
        "--output-dir",
        "out",
        "-j",
        "1",
    ];
    let run = work.run(&args, "");
    assert_eq!(run.code, 1);
    assert!(
        run.stderr
            .contains("Converted 1/3 files (1 failed, 1 not started) in "),
        "{}",
        run.stderr
    );
    assert!(
        run.stderr.contains("hint: add --keep-going"),
        "{}",
        run.stderr
    );
    let mut args = args.to_vec();
    args.push("--keep-going");
    let run = work.run(&args, "");
    assert!(
        run.stderr.contains("Converted 2/3 files (1 failed) in "),
        "{}",
        run.stderr
    );
    assert!(!run.stderr.contains("hint:"), "{}", run.stderr);
}

#[test]
fn the_book_summary_counts_the_targets_that_did_not_start() {
    let work = Work::new("book-groups");
    work.write("ch.md", "# A book\n\nOne chapter.\n");
    work.write("page.html", "$if(title)$\n$body$\n");
    work.write(
        "weavon.yaml",
        "title: My book\nchapters:\n  - ch.md\ntargets:\n  - format: html\n    output-file: index.html\n    template: page.html\n  - format: epub\n    output-file: my.epub\n  - format: docx\n    output-file: my.docx\n",
    );
    let args = [
        "build",
        "--config",
        "weavon.yaml",
        "--target",
        "all",
        "--output-dir",
        "out",
        "-j",
        "1",
        "--no-cache",
        "--diagnostics",
        "json",
    ];
    let run = work.run(&args, "");
    assert_eq!(run.code, 1);
    assert!(
        run.stderr
            .contains("Built 0/3 targets (1 failed, 2 not started) into out in "),
        "{}",
        run.stderr
    );
    assert!(
        run.stderr
            .contains("hint: add --keep-going to build the other targets after a failure"),
        "{}",
        run.stderr
    );
    assert!(
        run.stdout
            .contains(r#""succeeded":0,"total":3,"failed":1,"#),
        "{}",
        run.stdout
    );
    assert!(!work.path("out/my.epub").exists());
    let mut args = args.to_vec();
    args.push("--keep-going");
    let run = work.run(&args, "");
    assert_eq!(run.code, 1);
    assert!(
        run.stderr
            .contains("Built 2/3 targets (1 failed) into out in "),
        "{}",
        run.stderr
    );
    assert!(!run.stderr.contains("hint:"), "{}", run.stderr);
    assert!(work.path("out/my.epub").is_file() && work.path("out/my.docx").is_file());
}

#[test]
fn batch_conversion_mirrors_the_tree_and_writes_llms_txt() {
    let work = Work::new("batch");
    work.write("docs/a.md", "# A\n\nAlpha.\n");
    work.write("docs/sub/b.md", "# B\n\nBeta.\n");
    work.write("docs/data.json", "{}");
    let run = work.run(
        &["docs", "--output-dir", "out", "-j", "2", "--emit-llms-txt"],
        "",
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(
        run.stderr.contains("Converted 2/2 files (0 failed) in "),
        "{}",
        run.stderr
    );
    assert_eq!(
        String::from_utf8(work.read("out/a.html"))
            .expect("UTF-8")
            .replace("\r\n", "\n"),
        "<h1 id=\"a\">A</h1>\n<p>Alpha.</p>\n"
    );
    assert!(work.path("out/sub/b.html").is_file());
    assert!(!work.path("out/data.html").exists());
    let index = String::from_utf8(work.read("out/llms.txt")).expect("UTF-8");
    assert!(
        index.contains("- [A](a.html)") && index.contains("- [B](sub/b.html)"),
        "{index}"
    );
    let full = String::from_utf8(work.read("out/llms-full.txt")).expect("UTF-8");
    assert!(full.contains("Alpha.") && full.contains("Beta."), "{full}");

    let run = work.run(
        &["build", "docs/**/*.md", "--output-dir", "out2", "-t", "gfm"],
        "",
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        String::from_utf8(work.read("out2/sub/b.md"))
            .expect("UTF-8")
            .replace("\r\n", "\n"),
        "# B\n\nBeta.\n"
    );

    work.write("bad/a.md", "# A\n");
    work.write("bad/b.md", "# B\n");
    let run = work.run(
        &[
            "build",
            "bad",
            "-f",
            "json",
            "--output-dir",
            "out3",
            "--keep-going",
            "-j",
            "1",
        ],
        "",
    );
    assert_eq!(run.code, 1);
    assert!(
        run.stderr.contains("Converted 0/2 files (2 failed)"),
        "{}",
        run.stderr
    );
    // `weavon build docs` defaults `--output-dir` to `dist`.
    let run = work.run(&["build", "docs"], "");
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(work.path("dist/a.html").is_file());
}

#[test]
fn compat_mode_converts_like_before() {
    let work = Work::new("compat-convert");
    work.write("weavon.yaml", "to: plain\n");
    for run in compat_runs(&work, &["-t", "html"], "# Hi\n") {
        assert_eq!(
            (run.code, run.stdout.as_str()),
            (0, "<h1 id=\"hi\">Hi</h1>\n")
        );
    }
    // compat mode does not read the project file.
    for run in compat_runs(&work, &[], "# Hi\n") {
        assert_eq!(run.stdout, "<h1 id=\"hi\">Hi</h1>\n");
    }
}

#[test]
fn version_comes_before_subcommands() {
    let work = Work::new("version");
    let run = work.run(&["lint", "--version"], "");
    assert_eq!(run.code, 0);
    assert!(run.stdout.starts_with("weavon "), "{}", run.stdout);
    let path = Path::new(WEAVON);
    assert!(path.is_file());
}

#[cfg(unix)]
#[test]
fn the_batch_walk_does_not_follow_folder_links() {
    let work = Work::new("batch-links");
    work.write("docs/a.md", "# A\n");
    work.write("docs/sub1/b.md", "# B\n");
    work.write("docs/sub2/c.md", "# C\n");
    work.write("real.md", "# Linked\n");
    std::os::unix::fs::symlink("..", work.path("docs/sub1/up")).expect("link");
    std::os::unix::fs::symlink("..", work.path("docs/sub2/up")).expect("link");
    std::os::unix::fs::symlink(work.path("real.md"), work.path("docs/linked.md")).expect("link");
    let code = run_with_timeout(&work, &["build", "docs", "--output-dir", "out"], 60);
    assert_eq!(code, Some(0), "the batch did not end");
    for name in ["a.html", "sub1/b.html", "sub2/c.html", "linked.html"] {
        assert!(work.path("out").join(name).is_file(), "{name}");
    }
    assert!(!work.path("out/sub1/up").exists());
}

#[test]
fn batch_outputs_keep_folders_and_collisions_stop_the_batch() {
    let work = Work::new("batch-collisions");
    work.write("docs/sub1/x.md", "# One\n");
    work.write("docs/sub2/x.md", "# Two\n");
    let run = work.run(
        &[
            "build",
            "docs/sub1/x.md",
            "docs/sub2/x.md",
            "--output-dir",
            "out",
        ],
        "",
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(
        String::from_utf8(work.read("out/sub1/x.html"))
            .expect("UTF-8")
            .replace("\r\n", "\n"),
        "<h1 id=\"one\">One</h1>\n"
    );
    assert_eq!(
        String::from_utf8(work.read("out/sub2/x.html"))
            .expect("UTF-8")
            .replace("\r\n", "\n"),
        "<h1 id=\"two\">Two</h1>\n"
    );
    let run = work.run(&["build", "docs/sub1/x.md", "--output-dir", "single"], "");
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(work.path("single/x.html").is_file());

    work.write("mixed/x.md", "# Md\n");
    work.write("mixed/x.rst", "Rst\n===\n");
    for args in [
        &["build", "mixed", "--output-dir", "out2"][..],
        &["build", "mixed/x.md", "mixed/x.rst", "--output-dir", "out2"],
    ] {
        let run = work.run(args, "");
        assert_eq!(run.code, 6, "{args:?}: {}", run.stderr);
        assert!(
            run.stderr.contains("x.md") && run.stderr.contains("x.rst"),
            "{}",
            run.stderr
        );
        assert!(!work.path("out2").exists(), "a worker started");
    }
}

#[test]
fn llms_txt_works_with_extension_changes() {
    let work = Work::new("batch-llms");
    work.write("docs/x.md", "# Title\n\nSome \"quoted\" text...\n");
    let run = work.run(
        &[
            "build",
            "docs",
            "-f",
            "markdown+smart",
            "--emit-llms-txt",
            "--output-dir",
            "out",
        ],
        "",
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(
        run.stderr.contains("Converted 1/1 files (0 failed)"),
        "{}",
        run.stderr
    );
    assert!(work.path("out/x.html").is_file());
    let full = String::from_utf8(work.read("out/llms-full.txt")).expect("UTF-8");
    assert!(
        full.contains("“quoted”") && full.contains("text…"),
        "{full}"
    );
    let index = String::from_utf8(work.read("out/llms.txt")).expect("UTF-8");
    assert!(index.contains("- [Title](x.html)"), "{index}");
}

#[test]
fn preserve_yaml_types_keeps_number_text() {
    let work = Work::new("yaml-types");
    work.write("t.md", "---\nversion: 3.10\n---\n\nText.\n");
    work.write("tpl.txt", "v: $version$\n");
    work.write("meta.yaml", "release: 0123\n");
    let args = ["t.md", "-t", "plain", "-s", "--template", "tpl.txt"];
    let run = work.run(&args, "");
    assert_eq!(run.stdout, "v: 3.1\n", "{}", run.stderr);
    let mut preserved = args.to_vec();
    preserved.push("--preserve-yaml-types");
    let run = work.run(&preserved, "");
    assert_eq!(run.stdout, "v: 3.10\n", "{}", run.stderr);
    work.write("tpl2.txt", "r: $release$\n");
    let run = work.run(
        &[
            "--preserve-yaml-types",
            "--metadata-file",
            "meta.yaml",
            "-t",
            "plain",
            "-s",
            "--template",
            "tpl2.txt",
            "t.md",
        ],
        "",
    );
    assert_eq!(run.stdout, "r: 0123\n", "{}", run.stderr);
    for run in compat_runs(&work, &args, "") {
        assert_eq!(run.stdout, "v: 3.1\n", "{}", run.stderr);
    }
}

#[test]
fn native_help_and_lists_show_the_native_features() {
    let work = Work::new("native-help");
    let native = work.run(&["--help"], "");
    assert_eq!(native.code, 0);
    for word in ["Commands:", "  build ", "weavon --help-all"] {
        assert!(native.stdout.contains(word), "{word}");
    }
    let native_all = work.run(&["--help-all"], "");
    assert_eq!(native_all.code, 0);
    for word in ["--config=PATH", "--include-root"] {
        assert!(native_all.stdout.contains(word), "{word}");
    }
    assert!(!native_all.stdout.contains("--trust-config"));
    let inputs = work.run(&["--list-input-formats"], "");
    assert!(inputs.stdout.lines().any(|line| line == "obsidian"));
    let outputs = work.run(&["--list-output-formats"], "");
    assert!(outputs.stdout.lines().any(|line| line == "docusaurus-mdx"));
    let extensions = work.run(&["--list-extensions=markdown"], "");
    assert!(extensions.stdout.lines().any(|line| line == "-x_include"));
    for args in [
        &["--help"][..],
        &["--list-input-formats"],
        &["--list-output-formats"],
        &["--list-extensions=markdown"],
    ] {
        for run in compat_runs(&work, args, "") {
            assert_eq!(run.code, 0);
            assert!(!run.stdout.contains("Subcommands:"));
            assert!(
                !run.stdout.lines().any(|line| line == "obsidian"
                    || line == "llm-markdown"
                    || line == "-x_include")
            );
        }
    }
}

#[cfg(unix)]
#[test]
fn fmt_write_replaces_the_file_and_refuses_links() {
    let work = Work::new("fmt-write");
    work.write("real.md", "* a\n* b\n");
    std::os::unix::fs::symlink(work.path("real.md"), work.path("link.md")).expect("link");
    let run = work.run(&["fmt", "-w", "link.md"], "");
    assert_ne!(run.code, 0);
    assert!(run.stderr.contains("symbolic link"), "{}", run.stderr);
    assert_eq!(work.read("real.md"), b"* a\n* b\n");
    let run = work.run(&["fmt", "-w", "real.md"], "");
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(work.read("real.md"), b"- a\n- b\n");
    let names: Vec<String> = std::fs::read_dir(&work.0)
        .expect("the folder")
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.file_name().to_string_lossy().into_owned())
        .collect();
    assert!(
        !names.iter().any(|name| name.ends_with(".tmp")),
        "{names:?}"
    );
}

#[test]
fn resolve_citations_reads_the_lockfile_offline() {
    let work = Work::new("citations-lock");
    work.write("refs.lock.json", LOCKFILE);
    let run = work.run(
        &[
            "--resolve-citations=lockfile",
            "--citations-lockfile=refs.lock.json",
            "--citeproc",
            "-t",
            "plain",
        ],
        "See [@doi:10.1000/test].\n",
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(run.stdout.contains("(Lovelace 1843)"), "{}", run.stdout);
    assert!(
        run.stdout.contains("Notes on the Analytical Engine"),
        "{}",
        run.stdout
    );
    let missing = work.run(
        &[
            "--resolve-citations=lockfile",
            "--citations-lockfile",
            "refs.lock.json",
            "--citeproc",
        ],
        "See [@doi:10.1000/other].\n",
    );
    assert_ne!(missing.code, 0);
    assert!(
        missing.stderr.contains("E_CITATION_UNLOCKED"),
        "{}",
        missing.stderr
    );
    assert!(
        missing
            .stderr
            .contains("@doi:10.1000/other is not in the lockfile refs.lock.json"),
        "{}",
        missing.stderr
    );
    // The default lockfile name.
    work.write("weavon-citations.lock.json", LOCKFILE);
    let run = work.run(
        &["--resolve-citations=lockfile", "--citeproc", "-t", "plain"],
        "@doi:10.1000/test says so.\n",
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(run.stdout.contains("Lovelace (1843)"), "{}", run.stdout);
    let bad = work.run(&["--resolve-citations=always"], "");
    assert_eq!(bad.code, 6, "{}", bad.stderr);
}

#[test]
fn resolve_citations_reads_the_named_lockfile_under_sandbox() {
    let work = Work::new("citations-sandbox");
    work.write("refs.lock.json", LOCKFILE);
    let run = work.run(
        &[
            "--sandbox",
            "--resolve-citations=lockfile",
            "--citations-lockfile=refs.lock.json",
            "--citeproc",
            "-t",
            "plain",
        ],
        "See [@doi:10.1000/test].\n",
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(run.stdout.contains("(Lovelace 1843)"), "{}", run.stdout);
    // The default lockfile name is named by `--resolve-citations` too.
    work.write("weavon-citations.lock.json", LOCKFILE);
    let run = work.run(
        &[
            "--sandbox",
            "--resolve-citations=lockfile",
            "--citeproc",
            "-t",
            "plain",
        ],
        "See [@doi:10.1000/test].\n",
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(run.stdout.contains("(Lovelace 1843)"), "{}", run.stdout);
    // `--sandbox` still refuses the network in `update` mode.
    let update = work.run(
        &[
            "--sandbox",
            "--resolve-citations=update",
            "--citations-lockfile=refs.lock.json",
        ],
        "See [@doi:10.1000/other].\n",
    );
    assert_ne!(update.code, 0);
    assert!(
        update.stderr.contains("E_CITATION_NETWORK"),
        "{}",
        update.stderr
    );
    assert_eq!(work.read("refs.lock.json"), LOCKFILE.as_bytes());
}

#[cfg(feature = "server")]
#[test]
fn server_help_names_the_native_routes_only_in_native_mode() {
    const PANDOC_SERVER_HELP: &str = "Usage: pandoc [OPTION...]\n  -p NUMBER  --port=NUMBER     port number\n  -t NUMBER  --timeout=NUMBER  timeout (seconds)\n  -h         --help            help message\n  -v         --version         version info\n\n";
    let work = Work::new("server-help");
    for run in compat_runs(&work, &["server", "--help"], "") {
        assert_eq!((run.code, run.stdout.as_str()), (0, PANDOC_SERVER_HELP));
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let run = work.run_with(&["--help"], "", |command| {
            command.arg0("pandoc-server");
        });
        assert_eq!((run.code, run.stdout.as_str()), (0, PANDOC_SERVER_HELP));
    }
    let native = work.run(&["server", "--help"], "");
    assert_eq!(native.code, 0);
    assert!(
        native
            .stdout
            .starts_with("Usage: weavon server [OPTIONS]\n"),
        "{}",
        native.stdout
    );
    assert!(
        !native.stdout.contains("pandoc [OPTION"),
        "{}",
        native.stdout
    );
    for text in [
        "--host ADDR",
        "--bind",
        "127.0.0.1",
        "/healthz",
        "/metrics",
        "/v1/convert",
        "--compat=pandoc",
    ] {
        assert!(native.stdout.contains(text), "{text}");
    }
    // Compat mode keeps the Pandoc options, so `--host` is unknown there.
    for run in compat_runs(&work, &["server", "--host", "0.0.0.0"], "") {
        assert_eq!(
            (run.code, run.stderr.as_str()),
            (
                6,
                "Unknown option: --host\nTry --help for more information.\n"
            )
        );
    }
}

#[cfg(feature = "server")]
#[test]
fn native_server_listens_on_loopback_unless_host_is_given() {
    use std::io::{BufRead, BufReader};

    let first_line = |args: &[&str]| {
        let mut child = Command::new(WEAVON)
            .args(args)
            .env_remove("WEAVON_COMPAT")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .expect("the server starts");
        let mut line = String::new();
        let stderr = child.stderr.take().expect("stderr");
        BufReader::new(stderr)
            .read_line(&mut line)
            .expect("the server writes its address");
        let _ = child.kill();
        let _ = child.wait();
        line
    };
    let line = first_line(&["server", "--port", "0"]);
    assert!(line.starts_with("Starting server on 127.0.0.1:"), "{line}");
    let line = first_line(&["server", "--port=0", "--host", "0.0.0.0"]);
    assert!(line.starts_with("Starting server on 0.0.0.0:"), "{line}");
    let line = first_line(&["server", "--port=0", "--bind=127.0.0.1"]);
    assert!(line.starts_with("Starting server on 127.0.0.1:"), "{line}");
    let line = first_line(&["--compat=pandoc-3.14", "server", "--port=0"]);
    assert!(line.starts_with("Starting server on port "), "{line}");
}

/// Regression: `-t chunkedhtml -o DIR` wrote the ZIP archive to the file
/// `DIR`. <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact --> makes the folder `DIR` with the files, and writes a
/// ZIP archive only for an output path with the extension `.zip`.
#[test]
fn chunkedhtml_output_without_zip_extension_is_a_folder() {
    let work = Work::new("chunkedhtml-folder");
    work.write("in.md", "# A\n\ntext\n\n# B\n\nmore\n");
    for mode in ["--compat=pandoc-3.14", "--compat=native"] {
        let dir = format!("site{}", mode.len());
        let run = work.run(
            &[
                mode,
                "in.md",
                "-t",
                "chunkedhtml",
                "-o",
                &format!("out/{dir}"),
            ],
            "",
        );
        assert_eq!(run.code, 0, "{mode}: {}", run.stderr);
        for name in ["index.html", "sitemap.json", "1-a.html", "2-b.html"] {
            assert!(
                work.path(&format!("out/{dir}/{name}")).is_file(),
                "{mode}: missing {name}"
            );
        }
        // An existing path is an error, as in Pandoc, and stays unchanged.
        let again = work.run(
            &[
                mode,
                "in.md",
                "-t",
                "chunkedhtml",
                "-o",
                &format!("out/{dir}"),
            ],
            "",
        );
        assert_eq!(again.code, 1, "{mode}: {}", again.stderr);
        assert!(
            again.stderr.contains(&format!(
                "out/{dir}: createDirectory: already exists (File exists)"
            )),
            "{mode}: {}",
            again.stderr
        );
        assert!(!work.read(&format!("out/{dir}/2-b.html")).is_empty());
    }
    let run = work.run(&["in.md", "-t", "chunkedhtml", "-o", "site.ZIP"], "");
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(work.read("site.ZIP").starts_with(b"PK\x03\x04"));
}

/// Regression: the CriticMarkup diff of a table had no separator row, so a
/// Markdown reader read the rows as text.
#[test]
fn diff_of_a_table_is_a_pipe_table() {
    let work = Work::new("diff-table");
    work.write("old.md", "| H |\n|---|\n| old |\n");
    work.write("new.md", "| H |\n|---|\n| new |\n");
    let run = work.run(&["diff", "old.md", "new.md"], "");
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert_eq!(run.stdout, "| H |\n|---|\n| {~~old~>new~~} |\n");
    let native = work.run(&["-f", "markdown", "-t", "native"], &run.stdout);
    assert!(native.stdout.starts_with("[ Table"), "{}", native.stdout);
}

/// Regression: `weavon chunk` took `--max-tokens=0` and an overlap that is
/// not smaller than the chunk.
#[test]
fn chunk_rejects_a_zero_limit_and_a_large_overlap() {
    let work = Work::new("chunk-options");
    for args in [
        &["chunk", "--max-tokens=0"][..],
        &["chunk", "--max-tokens=10", "--overlap=10"],
        &["chunk", "--max-tokens=10", "--overlap=20"],
    ] {
        let run = work.run(args, "Some text.\n");
        assert_eq!(run.code, 6, "{args:?}: {}", run.stderr);
        assert!(run.stdout.is_empty(), "{args:?}: {}", run.stdout);
        assert!(
            run.stderr.contains("weavon chunk: --"),
            "{args:?}: {}",
            run.stderr
        );
    }
    for args in [
        &["chunk", "--max-tokens=10", "--overlap=4"][..],
        // The default overlap (64) does not make a small limit an error.
        &["chunk", "--max-tokens=10"],
    ] {
        let run = work.run(args, "Some text.\n");
        assert_eq!(run.code, 0, "{args:?}: {}", run.stderr);
    }
}

#[test]
fn extract_of_chunks_rejects_a_zero_limit_and_a_large_overlap() {
    let work = Work::new("extract-chunk-options");
    for (args, message) in [
        (
            &["extract", "-", "--format", "chunks", "--max-tokens=0"][..],
            "weavon extract: --max-tokens must be 1 or more.",
        ),
        (
            &[
                "extract",
                "-",
                "--format=chunks",
                "--max-tokens=10",
                "--overlap=10",
            ],
            "weavon extract: --overlap (10) must be less than --max-tokens (10).",
        ),
        (
            &[
                "extract",
                "-",
                "--overlap=20",
                "--max-tokens=10",
                "-t",
                "chunks",
            ],
            "weavon extract: --overlap (20) must be less than --max-tokens (10).",
        ),
    ] {
        let run = work.run(args, "Some text.\n");
        assert_eq!(run.code, 6, "{args:?}: {}", run.stderr);
        assert!(run.stdout.is_empty(), "{args:?}: {}", run.stdout);
        assert!(run.stderr.contains(message), "{args:?}: {}", run.stderr);
    }
    for args in [
        &[
            "extract",
            "-",
            "--format=chunks",
            "--max-tokens=10",
            "--overlap=4",
        ][..],
        &["extract", "-", "--format=chunks", "--max-tokens=10"],
        &["extract", "-", "--format=markdown", "--max-tokens=0"],
    ] {
        let run = work.run(args, "Some text.\n");
        assert_eq!(run.code, 0, "{args:?}: {}", run.stderr);
    }
}

#[test]
fn machine_diagnostics_keep_standard_error_one_document() {
    let work = Work::new("machine-diagnostics");
    let json = |run: &Run| -> serde_json::Value {
        serde_json::from_str(&run.stderr)
            .unwrap_or_else(|error| unreachable!("{error}: {:?}", run.stderr))
    };
    // A fatal YAML error, a missing file and a bad option are one JSON array.
    let run = work.run(&["--diagnostics=json", "-t", "html"], "---\nx: [\n---");
    assert_ne!(run.code, 0);
    let value = json(&run);
    assert_eq!(value[0]["severity"], "error", "{value}");
    assert!(
        value[0]["message"]
            .as_str()
            .is_some_and(|text| text.contains("YAML")),
        "{value}"
    );
    let run = work.run(&["--diagnostics=json", "missing.md", "-t", "html"], "");
    assert_eq!(run.code, 1);
    assert_eq!(json(&run)[0]["code"], "E_IO");
    let run = work.run(&["--diagnostics", "json", "--nosuch"], "");
    assert_eq!(run.code, 6);
    assert_eq!(json(&run)[0]["code"], "E_OPTION");
    // A warning of the log goes into the array, not before it as text.
    let run = work.run(
        &["--diagnostics=json", "-t", "html"],
        "[x]: a\n[x]: b\n\n[x]\n",
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(!run.stderr.contains("[WARNING]"), "{}", run.stderr);
    let value = json(&run);
    assert_eq!(value[0]["code"], "W_DUPLICATE_LINK_REFERENCE", "{value}");
    // `--fail-if-warnings` adds its error to the same array.
    let run = work.run(
        &["--diagnostics=json", "--fail-if-warnings", "-t", "html"],
        "[x]: a\n[x]: b\n\n[x]\n",
    );
    assert_ne!(run.code, 0);
    let value = json(&run);
    assert_eq!(value[0]["code"], "W_DUPLICATE_LINK_REFERENCE", "{value}");
    assert_eq!(value[1]["code"], "E_FAIL_ON_WARNING", "{value}");
    // SARIF holds the fatal error as one result of one log.
    let run = work.run(&["--diagnostics=sarif", "-f", "bogus"], "x");
    assert_eq!(run.code, 21);
    let value = json(&run);
    assert_eq!(value["version"], "2.1.0");
    let results = &value["runs"][0]["results"];
    assert_eq!(results[0]["ruleId"], "E_UNKNOWN_READER", "{value}");
    assert_eq!(results[0]["level"], "error");
    // Human diagnostics keep the text form.
    let run = work.run(&["-t", "html"], "[x]: a\n[x]: b\n\n[x]\n");
    assert_eq!(
        run.stderr,
        "[WARNING] Duplicate link reference '[x]' at line 2 column 1\n"
    );
}

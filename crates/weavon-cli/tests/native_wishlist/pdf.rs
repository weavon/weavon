use super::*;

#[test]
fn the_embedded_pdf_engine_needs_no_program_and_works_in_the_sandbox() {
    let work = Work::new("embedded-pdf");
    work.write(
        "input.md",
        "---\ntitle: Report\n---\n\n# Intro\n\nHello PDF.\n",
    );
    let args = [
        "input.md",
        "-o",
        "out.pdf",
        "--pdf-engine=embedded",
        "--sandbox",
    ];
    let output = run_without_path(&work, &args);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let pdf = work.read("out.pdf");
    assert_pdf(&pdf);
    let extracted = pdf_extracted_text(&pdf);
    assert!(extracted.contains("Hello PDF."), "{extracted}");
    let output = run_without_path(&work, &["input.md", "-t", "pdf", "--pdf-engine=embedded"]);
    assert!(output.status.success());
    assert_pdf(&output.stdout);
    // The engine writes from the tree, so it takes no intermediate writer.
    let run = work.run(
        &[
            "input.md",
            "-t",
            "html",
            "-o",
            "x.pdf",
            "--pdf-engine=embedded",
        ],
        "",
    );
    assert_ne!(run.code, 0);
    assert!(
        run.stderr
            .contains("pdf-engine embedded is not compatible with output format html"),
        "{}",
        run.stderr
    );
    assert!(!work.path("x.pdf").exists());
}

#[test]
fn the_embedded_pdf_engine_embeds_a_data_uri_image_in_the_sandbox() {
    let work = Work::new("embedded-pdf-image");
    work.write(
        "input.md",
        &format!("# Figure\n\n![A red and blue square](data:image/png;base64,{PNG_BASE64})\n"),
    );
    let args = [
        "input.md",
        "-o",
        "out.pdf",
        "--pdf-engine=embedded",
        "--sandbox",
    ];
    let output = run_without_path(&work, &args);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let pdf = work.read("out.pdf");
    assert_pdf(&pdf);
    let text = String::from_utf8_lossy(&pdf);
    assert!(text.contains("/Subtype /Image"), "no image XObject");
    assert!(text.contains("/Width 2 /Height 2"), "wrong image size");
    // The image is a `Figure` element with alternative text.
    assert!(
        text.contains("/S /Figure") && text.contains("/Alt "),
        "no tagged figure"
    );
}

#[test]
fn compat_mode_rejects_the_embedded_pdf_engine_with_the_pandoc_error() {
    let work = Work::new("compat-embedded");
    work.write("input.md", "Hello.\n");
    let args = ["input.md", "-o", "out.pdf", "--pdf-engine=embedded"];
    for run in compat_runs(&work, &args, "") {
        assert_eq!((run.code, run.stderr.as_str()), (6, PANDOC_BAD_ENGINE));
    }
    assert!(!work.path("out.pdf").exists());
    let help = compat_runs(&work, &["--help"], "");
    for run in &help {
        assert_eq!(run.stdout, help[0].stdout);
        assert!(!run.stdout.contains("embedded"));
    }
    let native = work.run(&["--help-all"], "");
    let (_, pandoc_options) = help[0].stdout.split_once('\n').expect("a usage line");
    assert!(native.stdout.ends_with(pandoc_options));
    assert!(native.stdout.contains("--pdf-preset"));
}

#[test]
fn native_mode_reads_pdf_input_and_compat_mode_rejects_it() {
    let work = Work::new("pdf-input");
    work.write(
        "paper.md",
        "# Title\n\nHello *world* paragraph.\n\n- one\n- two\n",
    );
    work.write("other.md", "# Title\n\nHello there.\n");
    for (input, output) in [("paper.md", "paper.pdf"), ("other.md", "other.pdf")] {
        let made = run_without_path(&work, &[input, "-o", output, "--pdf-engine=embedded"]);
        assert!(made.status.success(), "{made:?}");
    }
    let expected = "# Title\n\nHello *world* paragraph.\n\n- one\n- two\n";
    // The `.pdf` extension, `-f pdf` and the `%PDF-` signature on standard
    // input each select the PDF reader in native mode.
    for args in [
        &["paper.pdf", "-t", "markdown"][..],
        &["-f", "pdf", "paper.pdf", "-t", "markdown"],
    ] {
        let run = work.run(args, "");
        assert_eq!(
            (run.code, run.stdout.as_str()),
            (0, expected),
            "{}",
            run.stderr
        );
    }
    let sniffed = Command::new(WEAVON)
        .args(["-t", "markdown"])
        .current_dir(&work.0)
        .env_clear()
        .env("HOME", work.0.join(".home"))
        .stdin(std::fs::File::open(work.path("paper.pdf")).expect("the PDF opens"))
        .output()
        .expect("weavon runs");
    assert_eq!(
        String::from_utf8_lossy(&sniffed.stdout).replace("\r\n", "\n"),
        expected
    );
    let chunk = work.run(&["chunk", "paper.pdf"], "");
    assert_eq!(chunk.code, 0, "{}", chunk.stderr);
    assert!(
        chunk.stdout.contains(r#""heading_path":["Title"]"#),
        "{}",
        chunk.stdout
    );
    let inspect = work.run(&["inspect", "paper.pdf"], "");
    assert!(
        inspect.stdout.starts_with("format: pdf\n"),
        "{}",
        inspect.stdout
    );
    let diff = work.run(&["diff", "paper.pdf", "other.pdf"], "");
    assert!(
        diff.stdout.contains("{~~_world_ paragraph.~>there.~~}"),
        "{}",
        diff.stdout
    );
    let native_list = work.run(&["--list-input-formats"], "");
    assert!(native_list.stdout.lines().any(|line| line == "pdf"));

    // Compat mode keeps the <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> error for each way to name PDF input.
    for args in [
        &["paper.pdf", "-t", "markdown"][..],
        &["-f", "pdf", "paper.pdf"],
        &["-f", "PDF+smart", "paper.pdf"],
    ] {
        for run in compat_runs(&work, args, "") {
            assert_eq!(
                (run.code, run.stderr.as_str()),
                (21, PANDOC_PDF_INPUT),
                "{args:?}"
            );
            assert!(run.stdout.is_empty());
        }
    }
    for run in compat_runs(&work, &["--list-input-formats"], "") {
        assert!(!run.stdout.lines().any(|line| line == "pdf"));
        assert!(run.stdout.lines().any(|line| line == "markdown"));
    }
}

#[test]
fn diff_writes_a_pdf_redline_with_the_embedded_engine() {
    let work = Work::new("diff-pdf");
    work.write("old.md", "# Title\n\nThe quick brown fox.\n");
    work.write("new.md", "# Title\n\nThe slow brown fox.\n");
    let output = run_without_path(&work, &["diff", "old.md", "new.md", "-o", "redline.pdf"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    let pdf = work.read("redline.pdf");
    assert_pdf(&pdf);
    let text = pdf_extracted_text(&pdf);
    assert!(text.contains("quick") && text.contains("slow"), "{text}");
    let output = run_without_path(&work, &["diff", "old.md", "new.md", "-t", "pdf"]);
    assert!(output.status.success());
    assert_pdf(&output.stdout);
}

#[test]
fn native_docx_and_pdf_flags_work_and_compat_mode_rejects_them() {
    use weavon_archive::zip::{Archive, ArchiveLimits};

    let work = Work::new("docx-pdf-flags");

    // 1. Compat mode (--compat=pandoc-<!-- fact:pandoc_version_num -->3.15<!-- /fact -->, WEAVON_COMPAT=pandoc-<!-- fact:pandoc_version_num -->3.15<!-- /fact -->, argv[0]="pandoc")
    //    must reject all 4 flags with Pandoc's exact unknown-option error (exit code 6).
    for option in [
        "--docx-live-fields",
        "--pdf-preset=article",
        "--pdf-standard=a-2u",
        "--pdf-fallback=fragment",
    ] {
        let name = option.split('=').next().unwrap_or(option);
        for run in compat_runs(&work, &[option], "") {
            assert_eq!(
                (run.code, run.stderr.as_str()),
                (
                    6,
                    format!("Unknown option {name}.\nTry pandoc --help for more information.\n")
                        .as_str()
                ),
                "{option}"
            );
        }
    }

    // 2. Native mode accepts all 4 flags and injects them into document metadata.
    let run = work.run(
        &[
            "--docx-live-fields",
            "--pdf-preset=article",
            "--pdf-standard=a-2u,ua-1",
            "--pdf-fallback=fragment",
            "-t",
            "json",
        ],
        "# Heading\n\nHello.\n",
    );
    assert_eq!(run.code, 0, "{}", run.stderr);
    let json: serde_json::Value = serde_json::from_str(&run.stdout).expect("valid JSON");
    assert_eq!(json["meta"]["docx-live-fields"]["t"], "MetaBool");
    assert_eq!(json["meta"]["docx-live-fields"]["c"], true);
    assert_eq!(json["meta"]["pdf-preset"]["c"], "article");
    assert_eq!(json["meta"]["pdf-standard"]["c"], "a-2u,ua-1");
    assert_eq!(json["meta"]["pdf-fallback"]["c"], "fragment");

    // 3. --docx-live-fields emits live Word Zotero citation fields in DOCX output.
    let docx_run = work.run(
        &["--docx-live-fields", "-t", "docx", "-o", "live.docx"],
        "See [@smith2020].\n",
    );
    assert_eq!(docx_run.code, 0, "{}", docx_run.stderr);
    let docx_bytes = work.read("live.docx");
    let mut docx_zip = Archive::open(&docx_bytes, ArchiveLimits::default()).expect("open docx");
    let doc_xml = String::from_utf8(
        docx_zip
            .read("word/document.xml")
            .expect("read document.xml")
            .expect("document.xml present"),
    )
    .expect("utf8");
    assert!(
        doc_xml.contains("ADDIN ZOTERO_ITEM CSL_CITATION"),
        "expected live Word citation field in DOCX: {doc_xml}"
    );

    // 4. Embedded PDF succeeds with supported PDF native flags (including --pdf-standard=none).
    let pdf_run = work.run(
        &[
            "--pdf-engine=embedded",
            "--pdf-preset=report",
            "--pdf-standard=a-2u",
            "--pdf-fallback=off",
            "-o",
            "out.pdf",
        ],
        "# Report\n\nBody text.\n",
    );
    assert_eq!(pdf_run.code, 0, "{}", pdf_run.stderr);
    assert!(work.read("out.pdf").starts_with(b"%PDF-1.7"));

    let pdf_none = work.run(
        &[
            "--pdf-engine=embedded",
            "--pdf-standard=none",
            "-o",
            "out-none.pdf",
        ],
        "# Plain PDF\n\nBody.\n",
    );
    assert_eq!(pdf_none.code, 0, "{}", pdf_none.stderr);
    assert!(work.read("out-none.pdf").starts_with(b"%PDF-1.7"));

    // 5. Invalid and unsupported values fail cleanly with exit code 6.
    for bad in [
        "--pdf-preset=tabloid",
        "--pdf-standard=bogus",
        "--pdf-standard=x-4",
        "--pdf-standard=a-1b",
        "--pdf-standard=a-4",
        "--pdf-standard=ua-2",
        "--pdf-standard=none,a-2u",
        "--pdf-fallback=always",
    ] {
        let fail = work.run(&[bad, "-t", "plain"], "hi\n");
        assert_eq!(fail.code, 6, "{bad}: {}", fail.stderr);
        if bad.starts_with("--pdf-standard=") && !bad.contains(',') {
            assert!(
                fail.stderr.contains("none, pdfa-2b, pdfa-2u, pdfua-1"),
                "{bad}: {}",
                fail.stderr
            );
        }
    }

    // 5b. Native --help-all lists all 4 flags; compat --help omits them completely.
    let native_help = work.run(&["--help-all"], "");
    assert_eq!(native_help.code, 0);
    let compat_helps = compat_runs(&work, &["--help"], "");
    for flag in [
        "--pdf-preset",
        "--pdf-standard",
        "--pdf-fallback",
        "--docx-live-fields",
    ] {
        assert!(
            native_help.stdout.contains(flag),
            "native --help missing {flag}"
        );
        for compat_help in &compat_helps {
            assert_eq!(compat_help.code, 0);
            assert!(
                !compat_help.stdout.contains(flag),
                "compat --help leaked {flag}"
            );
        }
    }

    // 5c. Untrusted document metadata `pdf-fallback` warns; CLI `--pdf-fallback` is trusted.
    let untrusted_fb = work.run(
        &[
            "--pdf-engine=embedded",
            "--diagnostics=json",
            "-o",
            "untrusted-fb.pdf",
        ],
        "---\npdf-fallback: fragment\n---\n\nHello.\n",
    );
    assert_eq!(untrusted_fb.code, 0, "{}", untrusted_fb.stderr);
    assert!(
        untrusted_fb.stderr.contains("W_PDF_FALLBACK_UNTRUSTED"),
        "expected untrusted fallback diagnostic: {}",
        untrusted_fb.stderr
    );
    let trusted_fb = work.run(
        &[
            "--pdf-engine=embedded",
            "--pdf-fallback=off",
            "--diagnostics=json",
            "-o",
            "trusted-fb.pdf",
        ],
        "---\npdf-fallback: fragment\n---\n\nHello.\n",
    );
    assert_eq!(trusted_fb.code, 0, "{}", trusted_fb.stderr);
    assert!(
        !trusted_fb.stderr.contains("W_PDF_FALLBACK_UNTRUSTED"),
        "CLI --pdf-fallback must be trusted: {}",
        trusted_fb.stderr
    );

    // 6. weavon.yaml top-level keys work without unknown-key warnings and CLI overrides them.
    work.write(
        "weavon.yaml",
        "docx-live-fields: true\npdf-preset: book\npdf-standard: a-2b\npdf-fallback: document\n",
    );
    work.write("doc.md", "Hello.\n");
    let cfg_run = work.run(&["doc.md", "-t", "json"], "");
    assert_eq!(cfg_run.code, 0, "{}", cfg_run.stderr);
    assert!(
        !cfg_run.stderr.contains("unknown key"),
        "{}",
        cfg_run.stderr
    );
    let cfg_json: serde_json::Value = serde_json::from_str(&cfg_run.stdout).expect("valid JSON");
    assert_eq!(cfg_json["meta"]["docx-live-fields"]["c"], true);
    assert_eq!(cfg_json["meta"]["pdf-preset"]["c"], "book");
    assert_eq!(cfg_json["meta"]["pdf-standard"]["c"], "a-2b");
    assert_eq!(cfg_json["meta"]["pdf-fallback"]["c"], "document");

    let override_run = work.run(&["doc.md", "--pdf-preset=slides", "-t", "json"], "");
    assert_eq!(override_run.code, 0, "{}", override_run.stderr);
    let override_json: serde_json::Value =
        serde_json::from_str(&override_run.stdout).expect("valid JSON");
    assert_eq!(override_json["meta"]["pdf-preset"]["c"], "slides");
}

#[test]
fn project_file_toc_numbering_and_pdf_engine_reach_the_conversion() {
    let work = Work::new("config-wiring");
    work.write(
        "weavon.yaml",
        "to: html\nstandalone: true\ntoc: true\nnumber-sections: true\n\
         profiles:\n  pdf:\n    to: pdf\n    pdf-engine: embedded\n  tex:\n    pdf-engine: lualatex\n",
    );
    work.write("doc.md", "# One\n\n## Two\n\nText.\n");
    let run = work.run(&["doc.md"], "");
    assert_eq!(run.code, 0, "{}", run.stderr);
    assert!(run.stdout.contains("id=\"TOC\""), "{}", run.stdout);
    assert!(
        run.stdout.contains("class=\"header-section-number\""),
        "{}",
        run.stdout
    );
    let print = work.run(&["doc.md", "--profile", "pdf", "--print-config"], "");
    assert_eq!(print.code, 0, "{}", print.stderr);
    for text in [
        "toc: true  # ",
        "number-sections: true  # ",
        "pdf-engine: embedded  # profile pdf in ",
    ] {
        assert!(print.stdout.contains(text), "{text}: {}", print.stdout);
    }
    let print = work.run(&["doc.md", "--toc=false", "--print-config"], "");
    assert!(
        print.stdout.contains("toc: false  # command line"),
        "{}",
        print.stdout
    );
    // The starter `pdf` profile makes a PDF with no TeX and no trust.
    let output = run_without_path(&work, &["doc.md", "--profile", "pdf", "-o", "doc.pdf"]);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_pdf(&work.read("doc.pdf"));
    let run = work.run(&["doc.md", "--profile", "tex", "--print-config"], "");
    assert!(!run.stdout.contains("pdf-engine"), "{}", run.stdout);
    assert!(
        run.stderr
            .contains("weavon.yaml: 'pdf-engine' needs trust and was skipped"),
        "{}",
        run.stderr
    );
    let run = work.run(
        &[
            "doc.md",
            "--profile",
            "tex",
            "--print-config",
            "--config",
            "weavon.yaml",
        ],
        "",
    );
    assert!(
        run.stdout.contains("pdf-engine: lualatex  # "),
        "{}",
        run.stdout
    );
}

#[test]
fn a_missing_pdflatex_gets_the_embedded_engine_hint_only_in_native_mode() {
    let work = Work::new("pdflatex-hint");
    work.write("doc.md", "# Hi\n");
    const PANDOC: &str =
        "'pdflatex' not found. Please select a different --pdf-engine or install 'pdflatex'\n";
    // Native mode defaults to embedded PDF; explicit `--pdf-engine=pdflatex` gets the hint.
    let native_default = run_without_path(&work, &["doc.md", "-o", "doc_embedded.pdf"]);
    assert_eq!(native_default.status.code(), Some(0));
    let native = run_without_path(&work, &["doc.md", "-o", "doc.pdf", "--pdf-engine=pdflatex"]);
    assert_eq!(native.status.code(), Some(47));
    assert_eq!(
        String::from_utf8_lossy(&native.stderr),
        format!(
            "{PANDOC}Use --pdf-engine=embedded to make the PDF with the built-in engine, which needs no TeX.\n"
        )
    );
    let compat = run_without_path(&work, &["--compat=pandoc-3.14", "doc.md", "-o", "doc.pdf"]);
    assert_eq!(compat.status.code(), Some(47));
    assert_eq!(String::from_utf8_lossy(&compat.stderr), PANDOC);
}

#[test]
fn a_trusted_book_uses_the_source_date_for_each_pdf_build() {
    let work = Work::new("book-source-date");
    work.write("weavon.yaml", "chapters:\n  - ch.md\ntargets:\n  - pdf\n");
    work.write("ch.md", "# Time\n\nBook.\n");
    let build = |epoch: &str, options: &[&str]| {
        let mut args = vec![
            "build",
            "--target",
            "all",
            "--offline",
            "--output-dir",
            "out",
        ];
        args.extend_from_slice(options);
        let run = work.run_with(&args, "", |command| {
            command.env("SOURCE_DATE_EPOCH", epoch);
        });
        assert_eq!(run.code, 0, "{run:?}");
        work.read("out/ch.pdf")
    };
    let trusted = ["--config", "weavon.yaml"];
    let has_date =
        |pdf: &[u8]| String::from_utf8_lossy(pdf).contains("/CreationDate (D:20231114221320Z)");
    let pdf = build("1700000000", &trusted);
    assert!(has_date(&pdf));
    let json = build(
        " 1700000000 ",
        &["--config", "weavon.yaml", "--diagnostics=json"],
    );
    assert!(pdf == json, "the diagnostic format changed the PDF bytes");
    assert!(!has_date(&build("1700000001", &trusted)));
    assert!(!has_date(&build("invalid", &trusted)));
    assert!(!has_date(&build("1700000000", &[])));
}

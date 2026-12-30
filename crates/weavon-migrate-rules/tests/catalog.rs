//! Exercise each migration rule with a hit and a near miss.
use weavon_migrate_rules::{
    doctor::*,
    filter_scan::*,
    rules::{Id::*, *},
    *,
};

fn fuel() -> Fuel {
    Fuel::new(16 << 20, 32 << 20, 64)
}

#[test]
fn every_rule_has_a_positive_and_a_negative_control() -> Result<()> {
    use Script::*;
    enum Input {
        Args,
        Yaml,
        Json,
        Shell,
        Code(Script),
    }
    use Input::*;
    let fixtures = [
        (M01, Args, "-S", "-s"),
        (M02, Args, "--normalize", "--normalize-x"),
        (M03, Args, "--latex-engine=xelatex", "--pdf-engine=xelatex"),
        (M04, Args, "-R", "-r markdown"),
        (M05, Args, "--chapters", "--top-level-division=chapter"),
        (
            M06,
            Args,
            "--reference-odt=style.odt",
            "--reference-doc=style.odt",
        ),
        (M07, Args, "-Fpandoc-citeproc", "-Fmy-pandoc-citeproc"),
        (
            M08,
            Args,
            "--bibliography=books.bib",
            "--bibliography=books.bib --citeproc",
        ),
        (M09, Yaml, "csl: ~/.csl/style.csl", "csl: styles/style.csl"),
        (
            M10,
            Args,
            "--bibliography=foo.RIS",
            "--bibliography=foo.bib",
        ),
        (M11, Code(LuaFilter), "return el.headers", "return el.head"),
        (
            M12,
            Args,
            "-t markdown",
            "-t markdown --markdown-headings=atx",
        ),
        (
            M13,
            Code(LuaFilter),
            "pandoc.InlineMath(x)",
            "pandoc.Math('InlineMath',x)",
        ),
        (M14, Args, "-t html", "-t html --wrap=none"),
        (
            M15,
            Code(LuaFilter),
            "function Doc(d)",
            "function Pandoc(d)",
        ),
        (M16, Yaml, "self-contained: true", "embed-resources: true"),
        (M17, Args, "--atx-headers", "--markdown-headings=atx"),
        (M18, Args, "--strip-empty-paragraphs", "--strip-comments"),
        (
            M19,
            Code(LuaFilter),
            "return pandoc.Null()",
            "-- return pandoc.Null()",
        ),
        (
            M20,
            Code(LuaFilter),
            "if p.content[1].t == 'Image' then",
            "function Figure(p) return p end",
        ),
        (M21, Args, "--epub-chapter-level=2", "--split-level=2"),
        (
            M22,
            Code(LuaWriter),
            "function Doc(d) end",
            "function Writer(d) end",
        ),
        (
            M23,
            Shell,
            "pandoc --version | grep texmath",
            "pandoc --version",
        ),
        (M24, Args, "-N", "--number-offset=0"),
        (
            M25,
            Code(Stylesheet),
            "tr.odd { color: red }",
            "/* tr.odd */ tr:nth-child(odd) {}",
        ),
        (
            M26,
            Args,
            "--highlight-style=tango",
            "--syntax-highlighting=tango",
        ),
        (M27, Args, "-thtml", "-thtml --mathml"),
        (M28, Args, "--mathjax", "--math-method=mathjax"),
        (M29, Yaml, "html-math-method: plain", "math-method: plain"),
        (M30, Args, "-5", "-t html"),
        (
            M31,
            Json,
            r#"{"to":"pdf","to":"html"}"#,
            r#"{"to":"pdf","metadata":{"to":"html"}}"#,
        ),
        (
            M32,
            Code(External),
            "Table(caption, aligns, widths, headers, rows)",
            "Table(attr, caption, colspecs, head, bodies, foot)",
        ),
    ];
    let ctx = Context {
        source: Source::parse("2.9.2.1")?,
        first_heading: Some(2),
        ..Context::default()
    };
    assert_eq!(fixtures.len(), RULES.len());
    for ((id, input, yes, no), r) in fixtures.into_iter().zip(&RULES) {
        assert_eq!(id, r.id);
        for (text, expected) in [(yes, true), (no, false)] {
            let f = &mut fuel();
            let report = match input {
                Args => argv("argv", &text.split_whitespace().collect::<Vec<_>>(), ctx, f)?,
                Yaml => defaults("a.yaml", text, ctx, f)?,
                Json => defaults("a.json", text, ctx, f)?,
                Shell => script("build.sh", text, ctx, f)?,
                Code(kind) => scan("filter", text.as_bytes(), kind, ctx.source, f)?,
            };
            assert_eq!(
                report.findings.iter().any(|x| x.rule == id),
                expected,
                "{id:?} {text} {report:?}"
            );
        }
    }
    Ok(())
}

#[test]
fn warning_and_removed_option_compatibility() {
    for path in [
        "pandoc-citeproc",
        "/usr/bin/pandoc-citeproc",
        "pandoc-citeproc.py",
        "pandoc-citeproc.exe",
        "./pandoc-citeproc.bak",
        r"bin\pandoc-citeproc.rb",
    ] {
        assert!(warns_citeproc(path), "{path}")
    }
    for path in [
        "PANDOC-CITEPROC",
        "pandoc-citeproc.tar.gz",
        "my-pandoc-citeproc",
        "pandoc-citeproc/foo",
        "pandoc-citeproc.py.bak",
        "",
    ] {
        assert!(!warns_citeproc(path), "{path}")
    }
    assert_eq!(
        removed_option_hint("--chapters"),
        Some("--chapters has been removed. Use --top-level-division=chapter instead.")
    );
    assert_eq!(removed_option_hint("--smart"), removed_option_hint("-S"));
    for key in [
        "--atx-headers",
        "--strip-empty-paragraphs",
        "--html5",
        "--smartest",
        "-s",
    ] {
        assert_eq!(removed_option_hint(key), None)
    }
}

#[test]
fn versions_and_job_evidence() -> Result<()> {
    for bad in ["3.10", "3.1.", "3.1.x", "1.19", "3", "2.-1"] {
        assert_eq!(
            Source::parse(bad),
            Err(Error::Usage(UsageError::InvalidSource))
        )
    }
    for (version, alerts, heading) in [
        ("3.1", true, true),
        ("3.1.9", true, true),
        ("3.1.10", false, true),
        ("3.1.12.1", false, false),
    ] {
        let ctx = Context {
            source: Source::parse(version)?,
            first_heading: Some(2),
            ..Context::default()
        };
        let r = argv("a", &["-f", "gfm", "-N", "--smart"], ctx, &mut fuel())?;
        assert_eq!(r.findings.iter().any(|f| f.rule == M20), alerts);
        assert_eq!(r.findings.iter().any(|f| f.rule == M24), heading);
        assert_eq!(r.findings[0].conditional, version == "3.1");
        assert!(r.findings.iter().any(|f| f.rule == M01));
    }
    let ctx = Context {
        source: Source::parse("2.10")?,
        ..Context::default()
    };
    for arg in ["--natbib", "--biblatex", "--citeproc", "-Fpandoc-citeproc"] {
        assert!(
            !argv("x", &[arg, "--bibliography=r.bib"], ctx, &mut fuel())?
                .findings
                .iter()
                .any(|f| f.rule == M08)
        )
    }
    assert_eq!(
        argv(
            "x",
            &["--bibliography=r.bib"],
            Context {
                metadata_only: true,
                ..ctx
            },
            &mut fuel()
        )?
        .exit_code(),
        0
    );
    assert_eq!(
        argv("x", &["-t", "html"], Context::default(), &mut fuel())?.exit_code(),
        0
    );
    assert_eq!(
        argv(
            "x",
            &["--metadata", "--smart", "--", "--chapters"],
            ctx,
            &mut fuel()
        )?
        .exit_code(),
        0
    );
    assert_eq!(
        script("Makefile", "weavon -t html", ctx, &mut fuel())?.exit_code(),
        0
    );
    Ok(())
}

#[test]
fn physical_spans_and_canonical_report() -> Result<()> {
    let f = &mut fuel();
    let text = "# pandoc --normalize\r\n\techo 'pandoc --smart'\r\n\t@$(PANDOC) a.md \\\r\n\t'é' '--chapters' -- --normalize\r\ncat <<'END'\npandoc --smart\nEND\n";
    let report = script("Makefile", text, Context::default(), f)?;
    assert_eq!(report.exit_code(), 1);
    assert_eq!(report.findings.len(), 1);
    let hit = &report.findings[0];
    assert_eq!((hit.rule, hit.line, hit.column), (M05, 4, 6));
    let json = report.json(f)?;
    assert_eq!(json, report.json(f)?);
    let parsed = weavon_base::json::JsonValue::parse(&json, f).unwrap();
    assert_eq!(parsed.canonical(f).unwrap(), json);
    assert_eq!(
        report.human(f)?,
        "Makefile:4:6 [M05] --top-level-division=chapter\n"
    );
    assert_eq!(
        script(
            "a.sh",
            "pandoc --latex-engine=$ENGINE",
            Context::default(),
            f
        )?
        .exit_code(),
        2
    );
    assert_eq!(
        report.json(&mut Fuel::new(0, 1000, 1)),
        Err(Error::Budget(BudgetError::BytesExhausted))
    );
    Ok(())
}

#[test]
fn yaml_lists_and_json_only_duplicates() -> Result<()> {
    let f = &mut fuel();
    for text in [
        "filters:\n  - a.py\n  - 'pandoc-citeproc' # note\n  - b.rb",
        "filters: [a.py, pandoc-citeproc, b.rb]",
    ] {
        let r = defaults("a.yaml", text, Context::default(), f)?;
        assert_eq!(r.findings.len(), 1);
        assert_eq!(r.findings[0].replacement.as_deref(), Some("citeproc"));
    }
    let r = defaults(
        "a.yaml",
        "to: html\nto: docx\nmetadata:\n  smart: true",
        Context::default(),
        f,
    )?;
    assert_eq!(r.exit_code(), 0);
    let r = defaults(
        "a.json",
        "{\n \"to\":\"html\",\n \"to\":\"pdf\"}",
        Context::default(),
        f,
    )?;
    assert_eq!(r.findings[0].line, 3);
    Ok(())
}

#[test]
fn filter_languages_and_boundaries() -> Result<()> {
    for (name, text) in [
        ("a.py", "# import panflute\nfrom pandocfilters import Table"),
        ("a.js", "/* Table(a,b,c,d,e) */\nrequire('pandocfilters')"),
        (
            "a.cjs",
            "// import panflute\nnode['pandoc-api-version'] = [1,22,2,1]",
        ),
        ("a.mjs", "// example\nHeader(level, inlines)"),
        ("a.rb", "# commented\nAttr(name, classes)"),
        ("a.sh", "#!/bin/sh\npandoc-citeproc -f json"),
        ("a", "#!/usr/bin/python\nimport panflute"),
    ] {
        let r = scan_filter(name, text.as_bytes(), &mut fuel())?;
        assert_eq!(r.findings.len(), 1, "{name}");
        assert_eq!((r.findings[0].rule, r.findings[0].line), (M32, 2));
    }
    let mut bytes = vec![b' '; MAX_BYTES];
    assert_eq!(scan_filter("a.py", &bytes, &mut fuel())?.exit_code(), 0);
    bytes.push(b' ');
    assert_eq!(
        scan_filter("a.py", &bytes, &mut fuel()),
        Err(Error::TooLarge)
    );
    assert_eq!(
        scan_filter("a.py", b"panflute", &mut Fuel::new(1024, 1, 1)),
        Err(Error::Budget(BudgetError::StepsExhausted))
    );
    assert_eq!(
        scan_filter("a.py", b"panflute", &mut Fuel::new(0, 1024, 1)),
        Err(Error::Budget(BudgetError::BytesExhausted))
    );
    assert_eq!(
        scan_filter("../a.py", b"", &mut fuel()),
        Err(Error::InvalidInput)
    );
    assert_eq!(
        scan_filter("a.py", &[255], &mut fuel()),
        Err(Error::InvalidInput)
    );
    Ok(())
}

#[test]
fn references_are_local_and_scanned_only_on_demand() -> Result<()> {
    let f = &mut fuel();
    let ctx = Context::default();
    let r = defaults(
        "chapter.yaml",
        "filters: [before.lua, legacy.py, ../outside.js, citeproc, after.rb]",
        ctx,
        f,
    )?;
    assert_eq!(
        r.references
            .iter()
            .map(|r| r.path.as_str())
            .collect::<Vec<_>>(),
        ["before.lua", "legacy.py", "after.rb"]
    );
    let src=b"def go():\n    return Table(\n        caption, [left, right], widths,\n        head, rows,\n    )\n";
    let report = r.references[1].scan(src, r.source, f)?;
    assert_eq!(report.findings.len(), 1);
    assert_eq!(
        (report.findings[0].line, report.findings[0].column),
        (2, 12)
    );
    assert_eq!(report.findings[0].rule, M32);
    let s = "PANDOC := /bin/echo\n\t$(PANDOC) --smart\nPANDOC = /bin/pandoc\n\t$(PANDOC) -F 'filters/do it.cjs' --chapters\n";
    let r = script("Makefile", s, ctx, f)?;
    assert_eq!(r.references[0].path, "filters/do it.cjs");
    assert_eq!(r.findings.len(), 1);
    assert_eq!(r.findings[0].line, 4);
    Ok(())
}

#[test]
fn filter_near_misses_and_api_versions() -> Result<()> {
    let f = &mut fuel();
    for clean in [
        "print('panflute')",
        "print('Table(a,b,c,d,e)')",
        "api_version = [1, 220]",
        "api_version = '1.220'",
        "my_pandocfilters = 1",
        "Header(level,attr,content)",
        "Table(a,b,c,d,e,f)",
        "Attr(name,classes,pairs)",
        "'''import panflute\nTable(a,b,c,d,e)'''",
    ] {
        assert_eq!(
            scan_filter("legacy.py", clean.as_bytes(), f)?.exit_code(),
            0,
            "{clean}"
        );
    }
    for legacy in [
        "PANDOC_API_VERSION = (1, 22, 2, 1)",
        "api_version = '1.22.2.1'",
        "doc['pandoc-api-version'] = [1,22]",
        "if tag == 'Header':\n    text = el['c'][1]",
        "subprocess.run(['pandoc-citeproc'])",
    ] {
        assert_eq!(
            scan_filter("legacy.py", legacy.as_bytes(), f)?.exit_code(),
            1,
            "{legacy}"
        );
    }
    Ok(())
}

#[test]
fn bounded_failures_are_not_clean_reports() -> Result<()> {
    let ctx = Context::default();
    for result in [
        script("a.sh", "pandoc --smart", ctx, &mut Fuel::new(0, 1000, 1)),
        defaults("a.yml", "smart: true", ctx, &mut Fuel::new(0, 1000, 1)),
        argv("a", &["--smart"], ctx, &mut Fuel::new(0, 1000, 1)),
    ] {
        assert_eq!(result, Err(Error::Budget(BudgetError::BytesExhausted)))
    }
    let text = "import panflute\n".repeat(MAX_FINDINGS + 1);
    assert_eq!(
        scan_filter("a.py", text.as_bytes(), &mut fuel()),
        Err(Error::TooManyFindings)
    );
    assert_eq!(Error::TooManyFindings.exit_code(), 2);
    Ok(())
}

#[test]
fn named_filter_entries_and_json_ast_shapes() -> Result<()> {
    let f = &mut fuel();
    let r = defaults(
        "docs.yaml",
        "filters:\n  - type: json\n    path: fix.py\n  - type: lua\n    path: notes.lua",
        Context::default(),
        f,
    )?;
    assert_eq!(r.references.len(), 2);
    assert_eq!(r.references[0].kind, Script::External);
    assert_eq!(r.references[1].kind, Script::LuaFilter);
    let legacy = br#"node = {"t":"Table","c":[[], [1,2], [], [], []]}"#;
    let modern = br#"node = {"t":"Table","c":[[], [1,2], [], [], [], []]}"#;
    assert_eq!(r.references[0].scan(legacy, r.source, f)?.exit_code(), 1);
    assert_eq!(r.references[0].scan(modern, r.source, f)?.exit_code(), 0);
    Ok(())
}

#[test]
fn bundled_flags_shell_constructs_citeproc_yaml_and_filter_accuracy() -> Result<()> {
    let f = &mut fuel();
    let ctx = Context::default();

    for (args, expected) in [
        (&["-sS", "a.md"][..], M01),
        (&["-sR", "a.md"], M04),
        (&["-s5", "a.md"], M30),
        (&["-sF", "pandoc-citeproc", "a.md"], M07),
    ] {
        let r = argv("argv", args, ctx, f)?;
        assert_eq!(r.exit_code(), 1, "{args:?}: {r:?}");
        assert!(
            r.findings.iter().any(|hit| hit.rule == expected),
            "{args:?}: {r:?}"
        );
    }

    for src in [
        "out=$(pandoc --smart doc.md -t html)\n",
        "out=`pandoc --smart doc.md -t html`\n",
        "cat <<< \"hi\"\npandoc --smart doc.md\n",
        "echo \"a<<b\"\npandoc --smart doc.md\n",
    ] {
        let r = script("build.sh", src, ctx, f)?;
        assert_eq!(r.exit_code(), 1, "{src}: {r:?}");
        assert!(r.complete, "{src}: {r:?}");
        assert!(r.findings.iter().any(|hit| hit.rule == M01), "{src}: {r:?}");
    }

    let yaml = "filters:\n  - type: citeproc\n  - type: lua\n    path: clean.lua\n";
    let r = defaults("job.yaml", yaml, ctx, f)?;
    assert_eq!(r.exit_code(), 0, "{r:?}");
    assert!(r.complete, "{r:?}");
    assert_eq!(r.references.len(), 1, "{r:?}");
    assert_eq!(r.references[0].path, "clean.lua");
    assert_eq!(r.references[0].kind, Script::LuaFilter);

    for path in ["/usr/bin/pandoc-citeproc", "pandoc-citeproc.exe"] {
        let r = argv("argv", &["-F", path, "a.md"], ctx, f)?;
        assert_eq!(r.exit_code(), 1, "{path}: {r:?}");
        assert!(r.complete, "{path}: {r:?}");
        assert!(r.references.is_empty(), "{path}: {r:?}");
        assert!(
            r.findings.iter().any(|hit| hit.rule == M07),
            "{path}: {r:?}"
        );
    }

    let quoted = argv("argv", &["--reference-docx", "my ref.docx", "a.md"], ctx, f)?;
    assert_eq!(
        quoted.findings[0].replacement.as_deref(),
        Some("--reference-doc='my ref.docx'")
    );

    let py_clean = b"def ok():\n    return Table(a, b, c, d, e, f)\n\ndef unrelated(x):\n    if len(x) == 5:\n        return x\n";
    assert_eq!(scan_filter("clean.py", py_clean, f)?.exit_code(), 0);

    let lua_long = b"local s = [[pandoc.Null()]]\nlocal t = [=[pandoc.Null()]=]\n";
    assert_eq!(scan_filter("clean.lua", lua_long, f)?.exit_code(), 0);

    let lua_spaced = b"function Doc (d)\n  return pandoc.Table(\n    cap,\n    aligns,\n    widths,\n    headers,\n    rows\n  )\nend\n";
    let r = scan_filter("legacy.lua", lua_spaced, f)?;
    assert!(r.findings.iter().any(|hit| hit.rule == M15), "{r:?}");
    assert!(r.findings.iter().any(|hit| hit.rule == M11), "{r:?}");
    Ok(())
}

#[test]
fn shell_keywords_wrappers_redirects_workflows_and_unrecognized_pandoc() -> Result<()> {
    let f = &mut fuel();
    let ctx = Context::default();

    for src in [
        "else pandoc --smart a.md\n",
        "elif pandoc --smart a.md; then :; fi\n",
        "build() { pandoc --smart a.md; }\n",
        "! pandoc --smart a.md\n",
        "while pandoc --smart a.md; do :; done\n",
        "until pandoc --smart a.md; do :; done\n",
        "time pandoc --smart a.md\n",
        "time -p pandoc --smart a.md\n",
        "timeout 10 pandoc --smart a.md\n",
        "timeout -s TERM 10s pandoc --smart a.md\n",
        "sudo pandoc --smart a.md\n",
        "sudo -u root FOO=1 pandoc --smart a.md\n",
        "xargs pandoc --smart\n",
        "xargs -0 -n 1 pandoc --smart\n",
        "nohup pandoc --smart a.md\n",
        "nice -n 10 pandoc --smart a.md\n",
        ">log pandoc --smart a.md\n",
        "> log pandoc --smart a.md\n",
        "2>&1 pandoc --smart a.md\n",
        "1>>out pandoc --smart a.md\n",
        "<in pandoc --smart a.md\n",
        "&>log pandoc --smart a.md\n",
    ] {
        let r = script("build.sh", src, ctx, f)?;
        assert_eq!(r.exit_code(), 1, "{src}: {r:?}");
        assert!(r.complete, "{src}: {r:?}");
        assert!(r.findings.iter().any(|hit| hit.rule == M01), "{src}: {r:?}");
    }

    for unknown in [
        "mywrapper pandoc --smart a.md\n",
        "docker run img pandoc --smart a.md\n",
        "sh -c 'pandoc --smart a.md'\n",
        "env -S 'pandoc --smart a.md'\n",
    ] {
        let r = script("build.sh", unknown, ctx, f)?;
        assert!(!r.complete, "{unknown}: {r:?}");
        assert_eq!(r.exit_code(), 2, "{unknown}: {r:?}");
    }

    for wf in [
        "- run: pandoc --smart a.md\n",
        "jobs:\n  build:\n    steps:\n      - name: Build\n        run: pandoc --smart a.md\n",
        "defaults:\n  run:\n    shell: bash\njobs:\n  build:\n    steps:\n      - run: |\n          echo hi\n          pandoc --smart a.md\n",
        "build:\n  script:\n    - pandoc --smart a.md\n",
    ] {
        let r = defaults("wf.yml", wf, ctx, f)?;
        assert_eq!(r.exit_code(), 1, "{wf}: {r:?}");
        assert!(r.complete, "{wf}: {r:?}");
        assert!(r.findings.iter().any(|hit| hit.rule == M01), "{wf}: {r:?}");
    }

    let unrecognized_wf = defaults("wf.yml", "custom_cmd: pandoc --smart a.md\n", ctx, f)?;
    assert!(!unrecognized_wf.complete, "{unrecognized_wf:?}");
    assert_eq!(unrecognized_wf.exit_code(), 2);
    Ok(())
}

#[test]
fn yaml_scalar_quoting_and_escape_decoding_preserve_exact_values() -> Result<()> {
    let f = &mut fuel();
    let ctx = Context::default();

    for (raw_yaml, expected_value) in [
        ("\"- a.docx\"", "- a.docx"),
        ("\"null\"", "null"),
        ("\"Null\"", "Null"),
        ("\"~\"", "~"),
        ("\"true\"", "true"),
        ("\"false\"", "false"),
        ("\"yes\"", "yes"),
        ("\"no\"", "no"),
        ("\"on\"", "on"),
        ("\"off\"", "off"),
        ("\"!x.docx\"", "!x.docx"),
        ("\"@x.docx\"", "@x.docx"),
        ("\"%x.docx\"", "%x.docx"),
        ("\"&x.docx\"", "&x.docx"),
        ("\"*x.docx\"", "*x.docx"),
        ("\"? x.docx\"", "? x.docx"),
        ("\": x.docx\"", ": x.docx"),
        ("\"123\"", "123"),
        ("\"3.14\"", "3.14"),
        ("\"0x10\"", "0x10"),
        ("\"2026-01-01\"", "2026-01-01"),
        ("\"a\\\\b\"", "a\\b"),
        ("\"a\\\"b\"", "a\"b"),
        ("\"a\\tb\"", "a\tb"),
        ("'it''s.docx'", "it's.docx"),
        ("\" a.docx\"", " a.docx"),
        ("\"a.docx \"", "a.docx "),
        ("\"a: b.docx\"", "a: b.docx"),
        ("\"a # b.docx\"", "a # b.docx"),
        ("\".inf\"", ".inf"),
    ] {
        let yaml_in = format!("reference-docx: {raw_yaml}\n");
        let r = defaults("d.yaml", &yaml_in, ctx, f)?;
        assert_eq!(r.findings.len(), 1, "{raw_yaml}: {r:?}");
        let repl = r.findings[0]
            .replacement
            .as_deref()
            .unwrap_or_else(|| panic!("missing replacement for {raw_yaml}"));
        assert!(repl.starts_with("reference-doc: "), "{raw_yaml} -> {repl}");
        let re_in = format!("reference-docx: {}\n", &repl["reference-doc: ".len()..]);
        let r2 = defaults("d.yaml", &re_in, ctx, f)?;
        assert_eq!(
            r2.findings[0].replacement.as_deref(),
            Some(repl),
            "{raw_yaml}"
        );
        let quoted_part = &repl["reference-doc: ".len()..];
        assert!(
            quoted_part.starts_with('"') && quoted_part.ends_with('"'),
            "{raw_yaml} ({expected_value}) should be quoted, got {repl}"
        );
    }

    let shift = defaults("d.yaml", "base-header-level: 3\n", ctx, f)?;
    assert_eq!(
        shift.findings[0].replacement.as_deref(),
        Some("shift-heading-level-by: 2")
    );
    let split = defaults("d.yaml", "epub-chapter-level: 2\n", ctx, f)?;
    assert_eq!(
        split.findings[0].replacement.as_deref(),
        Some("split-level: 2")
    );

    for (raw_yaml, expected_escaped) in [
        ("\"a\\x9fb.docx\"", "\"a\\x9fb.docx\""),
        ("\"a\\x80b.docx\"", "\"a\\x80b.docx\""),
        ("\"a\\x85b.docx\"", "\"a\\Nb.docx\""),
        ("\"a\\x01b.docx\"", "\"a\\x01b.docx\""),
        ("\"a\\x7fb.docx\"", "\"a\\x7fb.docx\""),
        ("\"a\\u2028b.docx\"", "\"a\\Lb.docx\""),
        ("\"a\\ufeffb.docx\"", "\"a\\ufeffb.docx\""),
        ("\"a\\uffffb.docx\"", "\"a\\uffffb.docx\""),
    ] {
        let yaml_in = format!("reference-docx: {raw_yaml}\n");
        let r = defaults("d.yaml", &yaml_in, ctx, f)?;
        assert_eq!(r.findings.len(), 1, "{raw_yaml}: {r:?}");
        let repl = r.findings[0]
            .replacement
            .as_deref()
            .unwrap_or_else(|| panic!("missing replacement for {raw_yaml}"));
        assert_eq!(
            repl,
            format!("reference-doc: {expected_escaped}"),
            "{raw_yaml}"
        );
        assert!(
            !repl.chars().any(char::is_control),
            "raw control char leaked for {raw_yaml}: {repl:?}"
        );
        let re_in = format!("reference-docx: {}\n", &repl["reference-doc: ".len()..]);
        let r2 = defaults("d.yaml", &re_in, ctx, f)?;
        assert_eq!(
            r2.findings[0].replacement.as_deref(),
            Some(repl),
            "{raw_yaml}"
        );
    }
    Ok(())
}

#[test]
fn ci_compose_yaml_and_shell_indirection_never_report_false_clean() -> Result<()> {
    let f = &mut fuel();
    let ctx = Context::default();

    for ci in [
        "version: 2.1\njobs:\n  build:\n    steps:\n      - run: pandoc --smart a.md\n",
        "version: 2.1\njobs:\n  build:\n    steps:\n      - run:\n          name: Docs\n          command: pandoc --smart a.md\n",
        "version: \"3\"\nservices:\n  docs:\n    command: pandoc --smart a.md\n",
        "version: \"3\"\nservices:\n  docs:\n    command: [\"pandoc\", \"--smart\", \"a.md\"]\n",
        "variables:\n  FOO: bar\nbuild:\n  script:\n    - pandoc --smart a.md\n",
        "variables:\n  FOO: bar\n.base: &base\n  script:\n    - pandoc --smart a.md\n",
        "variables:\n  FOO: bar\nsteps:\n  - script: pandoc --smart a.md\n",
        "version: '3'\ntasks:\n  build:\n    cmds:\n      - pandoc --smart a.md\n",
    ] {
        let r = defaults("ci.yml", ci, ctx, f)?;
        assert_eq!(r.exit_code(), 1, "{ci}: {r:?}");
        assert!(r.complete, "{ci}: {r:?}");
        assert!(r.findings.iter().any(|hit| hit.rule == M01), "{ci}: {r:?}");
    }

    let unrecognized_with_vars = defaults(
        "gitlab.yml",
        "variables:\n  FOO: bar\nbuild:\n  custom_step: pandoc --smart a.md\n",
        ctx,
        f,
    )?;
    assert_eq!(
        unrecognized_with_vars.exit_code(),
        2,
        "{unrecognized_with_vars:?}"
    );
    assert!(!unrecognized_with_vars.complete);

    let genuine_defaults = defaults(
        "defaults.yaml",
        "from: markdown\nto: pdf\ntemplate: templates/pandoc/paper.tex\nmetadata:\n  title: Using pandoc\n  run: \"don't fail\"\n",
        ctx,
        f,
    )?;
    assert_eq!(genuine_defaults.exit_code(), 0, "{genuine_defaults:?}");
    assert!(genuine_defaults.complete);

    for indirect in [
        "docker run --rm pandoc/core:3.1 --smart a.md\n",
        "docker run pandoc/latex --smart a.md\n",
        "P=pandoc\n$P --smart a.md\n",
        "alias p=pandoc\np --smart a.md\n",
        "bash <<EOF\npandoc --smart a.md\nEOF\n",
    ] {
        let r = script("build.sh", indirect, ctx, f)?;
        assert_eq!(r.exit_code(), 2, "{indirect}: {r:?}");
        assert!(!r.complete, "{indirect}: {r:?}");
    }

    let clean_heredoc = script("build.sh", "sh <<'EOF'\necho hi\nEOF\n", ctx, f)?;
    assert_eq!(clean_heredoc.exit_code(), 0, "{clean_heredoc:?}");
    assert!(clean_heredoc.complete);
    Ok(())
}

#[test]
fn defaults_column_zero_lists_variables_command_lists_and_shell_edge_cases() -> Result<()> {
    let f = &mut fuel();
    let ctx = Context::default();

    for clean_defaults in [
        "to: html\ncss:\n- styles/pandoc/a.css\n",
        "to: latex\nvariables:\n  classoption: pandoc\n",
        "to: latex\nvariables:\n  header-includes:\n    - \\sbox\\pandoc@box{x}\n",
        "to: html\noutput-file: build/pandoc/x.html\n",
        "css:\n- styles/pandoc/a.css\n",
        "output-file: build/pandoc/x.html\n",
        "log-file: build/pandoc/log.json\n",
        "identifier-prefix: pandoc-\n",
        "syntax-definitions:\n- syntax/pandoc/custom.xml\n",
        "request-headers:\n- [\"X-Tool\", \"pandoc\"]\n",
        "epub-cover-image: images/pandoc/cover.png\n",
    ] {
        let r = defaults("defaults.yaml", clean_defaults, ctx, f)?;
        assert_eq!(r.exit_code(), 0, "{clean_defaults}: {r:?}");
        assert!(r.complete, "{clean_defaults}: {r:?}");
        assert!(r.findings.is_empty(), "{clean_defaults}: {r:?}");
    }

    for flow_list_ci in [
        "variables:\n  FOO: bar\nbuild:\n  script: [\"pandoc --smart a.md\"]\n",
        "build:\n  before_script: [\"echo hi\", \"pandoc --smart a.md\"]\n",
        "tasks:\n  build:\n    cmds: [\"pandoc --smart a.md\"]\n",
        "version: \"3\"\nservices:\n  docs:\n    command: [\"pandoc\",\n      \"--smart\",\n      \"a.md\"]\n",
        "containers:\n  - name: docs\n    command: [\"pandoc\"]\n    args: [\"--smart\", \"a.md\"]\n",
        "containers:\n  - command: [\"pandoc\"]\n    args: [\"--smart\", \"a.md\"]\n",
    ] {
        let r = defaults("ci.yml", flow_list_ci, ctx, f)?;
        assert_eq!(r.exit_code(), 1, "{flow_list_ci}: {r:?}");
        assert!(r.complete, "{flow_list_ci}: {r:?}");
        assert!(
            r.findings.iter().any(|hit| hit.rule == M01),
            "{flow_list_ci}: {r:?}"
        );
    }

    let filter_job = defaults(
        "gitlab.yml",
        "filter:\n  custom_step: pandoc --smart a.md\n",
        ctx,
        f,
    )?;
    assert_eq!(filter_job.exit_code(), 2, "{filter_job:?}");
    assert!(!filter_job.complete);

    let tagged = defaults("d.yaml", "reference-docx: !!str a.docx\n", ctx, f)?;
    assert_eq!(tagged.exit_code(), 2, "{tagged:?}");
    assert!(!tagged.complete);
    assert_eq!(tagged.findings.len(), 1);
    assert_eq!(tagged.findings[0].replacement, None);

    let u3000 = defaults("d.yaml", "reference-docx: \"\u{3000}a.docx\"\n", ctx, f)?;
    assert_eq!(u3000.exit_code(), 1, "{u3000:?}");
    assert!(u3000.complete);
    assert_eq!(
        u3000.findings[0].replacement.as_deref(),
        Some("reference-doc: \"\u{3000}a.docx\"")
    );

    for indirect in [
        "export P=pandoc\n$P --smart a.md\n",
        "f() {\n  local P=pandoc\n  $P --smart a.md\n}\n",
        "readonly P=pandoc\n$P --smart a.md\n",
        "declare P=pandoc\n$P --smart a.md\n",
        "declare -x P=pandoc\n$P --smart a.md\n",
        "P=\"$HOME/bin/pandoc\"\n$P --smart a.md\n",
        "P=\"${P:-pandoc}\"\n$P --smart a.md\n",
        "P=$(command -v pandoc)\n$P --smart a.md\n",
        "bash <<EOF && echo ok\npandoc --smart a.md\nEOF\n",
        "bash <<EOF | cat\npandoc --smart a.md\nEOF\n",
        "bash <<EOF; echo ok\npandoc --smart a.md\nEOF\n",
        "ssh host <<EOF\npandoc --smart a.md\nEOF\n",
    ] {
        let r = script("build.sh", indirect, ctx, f)?;
        assert_eq!(r.exit_code(), 2, "{indirect}: {r:?}");
        assert!(!r.complete, "{indirect}: {r:?}");
    }

    for benign in [
        "cat <<'END' && echo ok\npandoc --smart a.md\nEND\n",
        "cat <<'END' && bash -c 'echo hi'\npandoc --smart a.md\nEND\n",
        "export DOCS_DIR=/var/www/pandoc/out\necho \"$DOCS_DIR\"\n",
        "export MSG=\"built with pandoc\"\necho \"$MSG\"\n",
        "if command -v pandoc >/dev/null; then pandoc -t html a.md; fi\n",
    ] {
        let r = script("build.sh", benign, ctx, f)?;
        assert_eq!(r.exit_code(), 0, "{benign}: {r:?}");
        assert!(r.complete, "{benign}: {r:?}");
        assert!(r.findings.is_empty(), "{benign}: {r:?}");
    }

    let subst = script(
        "build.sh",
        "out=$(pandoc --smart a.md)\necho \"$out\"\n",
        ctx,
        f,
    )?;
    assert_eq!(subst.exit_code(), 1, "{subst:?}");
    assert!(subst.complete);
    assert!(subst.findings.iter().any(|hit| hit.rule == M01));
    Ok(())
}

#[test]
fn defaults_variable_paths_in_inert_keys_stay_clean() -> Result<()> {
    let f = &mut fuel();
    let ctx = Context::default();
    for clean in [
        "to: html\noutput-file: ${.}/x.html\n",
        "to: html\nlog-file: ${.}/build.log\n",
        "to: epub\nepub-cover-image: ${.}/x.png\n",
        "to: html\nidentifier-prefix: ${.}x\n",
        "to: html\ncitation-abbreviations: ${.}/abbr.json\n",
        "to: html\ndefault-image-extension: ${.}png\n",
        "to: html\nchunk-template: ${.}/%s.html\n",
    ] {
        let r = defaults("defaults.yaml", clean, ctx, f)?;
        assert_eq!(r.exit_code(), 0, "{clean}: {r:?}");
        assert!(r.complete && r.findings.is_empty(), "{clean}: {r:?}");
    }
    let dynamic_epub_css = defaults("defaults.yaml", "epub-stylesheet: ${.}/s.css\n", ctx, f)?;
    assert_eq!(dynamic_epub_css.exit_code(), 2, "{dynamic_epub_css:?}");
    assert!(!dynamic_epub_css.complete);
    Ok(())
}

#[test]
fn heredoc_piped_to_shell_marks_scan_incomplete() -> Result<()> {
    let f = &mut fuel();
    let ctx = Context::default();
    for hidden in [
        "cat <<EOF | bash\npandoc --smart a.md\nEOF\n",
        "cat <<EOF | sudo bash\npandoc --smart a.md\nEOF\n",
        "cat <<EOF | bash -s\npandoc --smart a.md\nEOF\n",
        "cat <<EOF | tee x | bash\npandoc --smart a.md\nEOF\n",
        "cat <<EOF | ssh host bash\npandoc --smart a.md\nEOF\n",
        "cat <<EOF | docker run -i x bash\npandoc --smart a.md\nEOF\n",
    ] {
        let r = script("build.sh", hidden, ctx, f)?;
        assert_eq!(r.exit_code(), 2, "{hidden}: {r:?}");
        assert!(!r.complete, "{hidden}: {r:?}");
    }
    let gha = defaults(
        "ci.yml",
        "steps:\n  - run: |\n      cat <<EOF | bash\n      pandoc --smart a.md\n      EOF\n",
        ctx,
        f,
    )?;
    assert_eq!(gha.exit_code(), 2, "{gha:?}");
    assert!(!gha.complete);
    for benign in [
        "cat <<EOF | grep x\npandoc --smart a.md\nEOF\n",
        "cat <<EOF || bash y.sh\npandoc --smart a.md\nEOF\n",
    ] {
        let r = script("build.sh", benign, ctx, f)?;
        assert_eq!(r.exit_code(), 0, "{benign}: {r:?}");
        assert!(r.complete && r.findings.is_empty(), "{benign}: {r:?}");
    }
    Ok(())
}

#[test]
fn declared_pandoc_path_reaches_subst_exec_and_yaml_lists() -> Result<()> {
    let f = &mut fuel();
    let ctx = Context::default();
    for hidden_script in [
        "export P=/usr/bin/pandoc\nout=$($P --smart a.md)\n",
        "declare P=/usr/bin/pandoc\nout=$($P --smart a.md)\n",
        "readonly P=/usr/bin/pandoc\nfind . -exec $P --smart {} \\;\n",
        "f() {\n  local P=/usr/bin/pandoc\n  find . -exec $P --smart {} \\;\n}\n",
        "export P=pandoc\nout=$($P --smart a.md)\n",
        "export P=pandoc\nfind . -exec $P --smart {} \\;\n",
        "P=\"$HOME/bin/pandoc\"\nout=$($P --smart a.md)\n",
    ] {
        let r = script("build.sh", hidden_script, ctx, f)?;
        assert_eq!(r.exit_code(), 2, "{hidden_script}: {r:?}");
        assert!(!r.complete, "{hidden_script}: {r:?}");
    }
    for benign_script in [
        "export QUARTO_PANDOC=$PREFIX/bin/pandoc\n",
        "export DOCS_DIR=/var/www/pandoc/out\nout=$(echo \"$DOCS_DIR\")\n",
    ] {
        let r = script("build.sh", benign_script, ctx, f)?;
        assert_eq!(r.exit_code(), 0, "{benign_script}: {r:?}");
        assert!(
            r.complete && r.findings.is_empty(),
            "{benign_script}: {r:?}"
        );
    }
    for hidden_yaml in [
        "build:\n  script:\n    - export PANDOC_BIN=/usr/bin/pandoc\n    - $PANDOC_BIN --smart a.md\n",
        "build:\n  script:\n    - export PANDOC_BIN=pandoc\n    - $PANDOC_BIN --smart a.md\n",
        "build:\n  before_script:\n    - export PANDOC_BIN=/usr/bin/pandoc\n  script:\n    - $PANDOC_BIN --smart a.md\n",
    ] {
        let r = defaults("ci.yml", hidden_yaml, ctx, f)?;
        assert_eq!(r.exit_code(), 2, "{hidden_yaml}: {r:?}");
        assert!(!r.complete, "{hidden_yaml}: {r:?}");
    }
    let benign_yaml = defaults(
        "ci.yml",
        "build:\n  script:\n    - export DOCS_DIR=/var/www/pandoc/out\n    - echo \"$DOCS_DIR\"\n",
        ctx,
        f,
    )?;
    assert_eq!(benign_yaml.exit_code(), 0, "{benign_yaml:?}");
    assert!(benign_yaml.complete && benign_yaml.findings.is_empty());
    Ok(())
}

#[test]
fn multiline_flow_list_with_comment_detects_findings() -> Result<()> {
    let f = &mut fuel();
    let ctx = Context::default();
    for flow in [
        "build:\n  script: [ # build\n    \"pandoc --smart a.md\"\n  ]\n",
        "build:\n  script: [\"echo a\", # one\n    \"pandoc --smart a.md\"\n  ]\n",
        "build:\n  script: [ # comment with ]\n    \"pandoc --smart a.md\"\n  ]\n",
        "d:\n  command: [ # tool\n    \"pandoc\", \"--smart\", \"a.md\"\n  ]\n",
        "d:\n  command: [\"pandoc\", # tool\n    \"--smart\", \"a.md\"]\n",
    ] {
        let r = defaults("ci.yml", flow, ctx, f)?;
        assert_eq!(r.exit_code(), 1, "{flow}: {r:?}");
        assert!(r.complete, "{flow}: {r:?}");
        assert!(
            r.findings.iter().any(|hit| hit.rule == M01),
            "{flow}: {r:?}"
        );
    }
    Ok(())
}

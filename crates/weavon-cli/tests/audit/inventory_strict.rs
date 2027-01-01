use super::inventory::{DOCX_CONTENT_TYPES, DOCX_ROOT_RELS, find_inventory, write_zip};
use super::{Work, json, text};

#[cfg(feature = "lua")]
#[test]
fn standalone_metadata_is_isolated_from_body_and_checked_per_field() {
    let work = Work::new("meta-isolation");
    work.write(
        "title.md",
        "---\ntitle: Annual Report\n---\n\nAnnual Report\n",
    );
    work.write(
        "drop_body.lua",
        "function Pandoc(d) d.blocks={} return d end\n",
    );
    let dropped_body = work.run(&[
        "title.md",
        "-s",
        "-t",
        "html",
        "--lua-filter",
        "drop_body.lua",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(
        dropped_body.status.code(),
        Some(1),
        "{}",
        text(&dropped_body.stderr)
    );
    let dropped_body_report = json(&dropped_body.stderr);
    assert_eq!(
        find_inventory(&dropped_body_report, "body", None).expect("body")["state"],
        "lost",
        "{dropped_body_report}"
    );

    for fmt in ["html", "markdown"] {
        let intact = work.run(&[
            "title.md",
            "-s",
            "-t",
            fmt,
            "--loss-report=json",
            "--fail-on",
            "any",
        ]);
        assert_eq!(
            intact.status.code(),
            Some(0),
            "{fmt}: {}",
            text(&intact.stderr)
        );
        let report = json(&intact.stderr);
        assert_eq!(
            find_inventory(&report, "body", None).expect("body")["state"],
            "kept"
        );
        assert_eq!(
            find_inventory(&report, "metadata", None).expect("metadata")["state"],
            "kept"
        );
    }

    work.write(
        "author.md",
        "---\ntitle: Annual Report\nauthor: Annual Report\n---\n\nBody.\n",
    );
    work.write(
        "drop_author.lua",
        "function Meta(m) m.author=nil return m end\n",
    );
    let dropped_author = work.run(&[
        "author.md",
        "-s",
        "-t",
        "html",
        "--lua-filter",
        "drop_author.lua",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(
        dropped_author.status.code(),
        Some(1),
        "{}",
        text(&dropped_author.stderr)
    );
    let dropped_author_report = json(&dropped_author.stderr);
    assert_eq!(
        find_inventory(&dropped_author_report, "metadata", None).expect("metadata")["state"],
        "lost",
        "{dropped_author_report}"
    );
    let author_intact = work.run(&[
        "author.md",
        "-s",
        "-t",
        "html",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(
        author_intact.status.code(),
        Some(0),
        "{}",
        text(&author_intact.stderr)
    );

    work.write(
        "kw.md",
        "---\ntitle: Sales\nkeywords: [Government, Internal]\n---\n\nBody.\n",
    );
    work.write(
        "drop_kw.lua",
        "function Meta(m) m.keywords=nil return m end\n",
    );
    let dropped_kw = work.run(&[
        "kw.md",
        "-s",
        "-t",
        "html",
        "--lua-filter",
        "drop_kw.lua",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(
        dropped_kw.status.code(),
        Some(1),
        "{}",
        text(&dropped_kw.stderr)
    );
    assert_eq!(
        find_inventory(&json(&dropped_kw.stderr), "metadata", None).expect("metadata")["state"],
        "lost"
    );
    for fmt in ["html", "markdown"] {
        let kw_intact = work.run(&[
            "kw.md",
            "-s",
            "-t",
            fmt,
            "--loss-report=json",
            "--fail-on",
            "any",
        ]);
        assert_eq!(
            kw_intact.status.code(),
            Some(0),
            "{fmt}: {}",
            text(&kw_intact.stderr)
        );
    }

    work.write(
        "plain_writer.lua",
        "function Template() return '$body$' end\nfunction Writer(d, o) return 'Annual Report' end\n",
    );
    let unisolated = work.run(&[
        "title.md",
        "-s",
        "-t",
        "./plain_writer.lua",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(
        unisolated.status.code(),
        Some(1),
        "{}",
        text(&unisolated.stderr)
    );
    let unisolated_report = json(&unisolated.stderr);
    assert_eq!(
        find_inventory(&unisolated_report, "metadata", None).expect("metadata")["state"],
        "not_checked",
        "{unisolated_report}"
    );
    let rst_unisolated = work.run(&[
        "title.md",
        "-s",
        "-t",
        "rst",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(
        rst_unisolated.status.code(),
        Some(1),
        "{}",
        text(&rst_unisolated.stderr)
    );
    let rst_report = json(&rst_unisolated.stderr);
    assert_eq!(
        find_inventory(&rst_report, "metadata", None).expect("metadata")["state"],
        "not_checked",
        "{rst_report}"
    );
}

#[cfg(feature = "lua")]
#[test]
fn intact_algebra_passes_and_operator_mutation_fails_across_math_formats() {
    let work = Work::new("math-operators");
    work.write("math.md", "See $2x+3y$.\n");
    for (args, use_stderr) in [
        (
            vec![
                "math.md",
                "-t",
                "html",
                "--loss-report=json",
                "--fail-on",
                "dropped",
            ],
            true,
        ),
        (
            vec![
                "audit",
                "math.md",
                "-t",
                "html",
                "--format",
                "json",
                "--fail-on",
                "dropped",
            ],
            false,
        ),
        (
            vec![
                "check",
                "audit",
                "math.md",
                "-t",
                "html",
                "--format",
                "json",
                "--fail-on",
                "dropped",
            ],
            false,
        ),
        (
            vec![
                "check",
                "math.md",
                "--checks",
                "audit",
                "-t",
                "html",
                "--format",
                "json",
                "--fail-on",
                "dropped",
            ],
            false,
        ),
    ] {
        let out = work.run(&args);
        assert_eq!(
            out.status.code(),
            Some(0),
            "{args:?}: {}",
            text(&out.stderr)
        );
        let report = json(if use_stderr { &out.stderr } else { &out.stdout });
        assert_eq!(
            find_inventory(&report, "math", None).expect("math")["state"],
            "kept",
            "{args:?}: {report}"
        );
    }

    for (name, md) in [
        ("m2x.md", "See $2x$.\n"),
        ("mxy.md", "See $xy$.\n"),
        ("msp.md", "See $2 x + 3 y$.\n"),
        ("mx1.md", "See $x + 1$.\n"),
    ] {
        work.write(name, md);
        let out = work.run(&[name, "-t", "html", "--loss-report=json", "--fail-on", "any"]);
        assert_eq!(out.status.code(), Some(0), "{name}: {}", text(&out.stderr));
    }

    for fmt in ["markdown", "latex", "docx"] {
        let out = work.run(&[
            "math.md",
            "-t",
            fmt,
            "--loss-report=json",
            "--fail-on",
            "any",
        ]);
        assert_eq!(out.status.code(), Some(0), "{fmt}: {}", text(&out.stderr));
        assert_eq!(
            find_inventory(&json(&out.stderr), "math", None).expect("math")["state"],
            "kept"
        );
    }

    work.write(
        "plain_mml_ok.lua",
        "function Writer(d, o) return '<p>See <math xmlns=\"http://www.w3.org/1998/Math/MathML\"><mrow><mn>2</mn><mi>x</mi><mo>+</mo><mn>3</mn><mi>y</mi></mrow></math>.</p>' end\n",
    );
    let mml_ok = work.run(&[
        "math.md",
        "-t",
        "./plain_mml_ok.lua",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(mml_ok.status.code(), Some(0), "{}", text(&mml_ok.stderr));

    work.write("op.md", "Math $x+y$.\n");
    work.write(
        "change_op.lua",
        "function Math(el) el.text='x-y' return el end\n",
    );
    let mutated = work.run(&[
        "op.md",
        "-t",
        "html",
        "--lua-filter",
        "change_op.lua",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(mutated.status.code(), Some(1), "{}", text(&mutated.stderr));
    let mutated_report = json(&mutated.stderr);
    assert_eq!(
        find_inventory(&mutated_report, "math", None).expect("math")["state"],
        "lost",
        "{mutated_report}"
    );
    assert!(
        mutated_report["events"]
            .as_array()
            .expect("events")
            .iter()
            .any(|e| e["code"] == "source-math-lost"),
        "{mutated_report}"
    );

    work.write(
        "plain_mml_mut.lua",
        "function Writer(d, o) return '<p>Math <math xmlns=\"http://www.w3.org/1998/Math/MathML\"><mrow><mi>x</mi><mo>\u{2212}</mo><mi>y</mi></mrow></math>.</p>' end\n",
    );
    let mml_mut = work.run(&[
        "op.md",
        "-t",
        "./plain_mml_mut.lua",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(mml_mut.status.code(), Some(1), "{}", text(&mml_mut.stderr));
}

#[cfg(feature = "lua")]
#[test]
fn custom_writer_urls_require_exact_boundary_and_multiplicity() {
    let work = Work::new("custom-url-multiset");
    work.write("one.md", "[Terms](https://example.org/terms)\n");
    work.write(
        "old.lua",
        "function Writer(d, o) return 'Terms https://example.org/terms-old' end\n",
    );
    work.write(
        "two.md",
        "[Terms](https://example.org/terms) [Terms](https://example.org/terms)\n",
    );
    work.write(
        "once.lua",
        "function Writer(d, o) return 'Terms Terms https://example.org/terms' end\n",
    );
    work.write(
        "twice.lua",
        "function Writer(d, o) return 'Terms Terms https://example.org/terms https://example.org/terms' end\n",
    );

    for (src, writer, expected_rc, expected_state) in [
        ("one.md", "./old.lua", 1, "lost"),
        ("two.md", "./once.lua", 1, "lost"),
        ("two.md", "./twice.lua", 0, "kept"),
    ] {
        for (args, use_stderr) in [
            (
                vec![src, "-t", writer, "--loss-report=json", "--fail-on", "any"],
                true,
            ),
            (
                vec![
                    "audit",
                    src,
                    "-t",
                    writer,
                    "--format",
                    "json",
                    "--fail-on",
                    "any",
                ],
                false,
            ),
            (
                vec![
                    "check",
                    "audit",
                    src,
                    "-t",
                    writer,
                    "--format",
                    "json",
                    "--fail-on",
                    "any",
                ],
                false,
            ),
            (
                vec![
                    "check",
                    src,
                    "--checks",
                    "audit",
                    "-t",
                    writer,
                    "--format",
                    "json",
                    "--fail-on",
                    "any",
                ],
                false,
            ),
        ] {
            let out = work.run(&args);
            assert_eq!(
                out.status.code(),
                Some(expected_rc),
                "{args:?}: {}",
                text(&out.stderr)
            );
            let report = json(if use_stderr { &out.stderr } else { &out.stdout });
            assert_eq!(
                find_inventory(&report, "links", None).expect("links")["state"],
                expected_state,
                "{args:?}: {report}"
            );
        }
    }
}

#[cfg(feature = "lua")]
#[test]
fn meaningful_signs_currency_symbols_and_symbol_only_body_are_verified() {
    let work = Work::new("signs-and-symbols");
    work.write("minus.md", "Balance: \u{2212}500\n");
    work.write(
        "drop_minus.lua",
        "function Str(s) if s.text=='\u{2212}500' then s.text='500' end return s end\n",
    );
    let drop_minus = work.run(&[
        "minus.md",
        "-t",
        "html",
        "--lua-filter",
        "drop_minus.lua",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(
        drop_minus.status.code(),
        Some(1),
        "{}",
        text(&drop_minus.stderr)
    );
    assert_eq!(
        find_inventory(&json(&drop_minus.stderr), "body", None).expect("body")["state"],
        "lost"
    );
    let ok_minus = work.run(&[
        "minus.md",
        "-t",
        "html",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(
        ok_minus.status.code(),
        Some(0),
        "{}",
        text(&ok_minus.stderr)
    );

    work.write("price.md", "Price $500\n");
    work.write(
        "drop_dollar.lua",
        "function Str(s) if s.text=='$500' then s.text='500' end return s end\n",
    );
    let drop_dollar = work.run(&[
        "price.md",
        "-t",
        "html",
        "--lua-filter",
        "drop_dollar.lua",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(
        drop_dollar.status.code(),
        Some(1),
        "{}",
        text(&drop_dollar.stderr)
    );
    let ok_dollar = work.run(&[
        "price.md",
        "-t",
        "html",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(
        ok_dollar.status.code(),
        Some(0),
        "{}",
        text(&ok_dollar.stderr)
    );

    work.write("warn.md", "Keep\n\n\u{26a0}\u{fe0f}\n");
    work.write(
        "drop_b2.lua",
        "function Pandoc(d) d.blocks:remove(2) return d end\n",
    );
    let drop_warn = work.run(&[
        "warn.md",
        "-t",
        "html",
        "--lua-filter",
        "drop_b2.lua",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(
        drop_warn.status.code(),
        Some(1),
        "{}",
        text(&drop_warn.stderr)
    );
    let ok_warn = work.run(&[
        "warn.md",
        "-t",
        "html",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(ok_warn.status.code(), Some(0), "{}", text(&ok_warn.stderr));

    work.write("punct.md", "?!\n");
    work.write("stub.lua", "function Writer(d, o) return 'stub' end\n");
    work.write("empty.lua", "function Writer(d, o) return '' end\n");
    for (args, use_stderr) in [
        (
            vec![
                "punct.md",
                "-t",
                "./stub.lua",
                "--loss-report=json",
                "--fail-on",
                "any",
            ],
            true,
        ),
        (
            vec![
                "audit",
                "punct.md",
                "-t",
                "./stub.lua",
                "--format",
                "json",
                "--fail-on",
                "any",
            ],
            false,
        ),
        (
            vec![
                "check",
                "audit",
                "punct.md",
                "-t",
                "./stub.lua",
                "--format",
                "json",
                "--fail-on",
                "any",
            ],
            false,
        ),
        (
            vec![
                "check",
                "punct.md",
                "--checks",
                "audit",
                "-t",
                "./stub.lua",
                "--format",
                "json",
                "--fail-on",
                "any",
            ],
            false,
        ),
        (
            vec![
                "punct.md",
                "-t",
                "./empty.lua",
                "--loss-report=json",
                "--fail-on",
                "any",
            ],
            true,
        ),
    ] {
        let out = work.run(&args);
        assert_eq!(
            out.status.code(),
            Some(1),
            "{args:?}: {}",
            text(&out.stderr)
        );
        let raw = if use_stderr { &out.stderr } else { &out.stdout };
        let first_line = text(raw)
            .lines()
            .next()
            .unwrap_or_default()
            .as_bytes()
            .to_vec();
        let report = json(&first_line);
        assert_eq!(
            find_inventory(&report, "body", None).expect("body")["state"],
            "lost",
            "{args:?}: {report}"
        );
    }
    let ok_punct = work.run(&[
        "punct.md",
        "-t",
        "html",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(
        ok_punct.status.code(),
        Some(0),
        "{}",
        text(&ok_punct.stderr)
    );
}

#[cfg(feature = "lua")]
#[test]
fn tracked_changes_and_comments_match_role_author_date_tuples() {
    let work = Work::new("annotation-tuples");
    let doc_rels = br#"<?xml version="1.0" encoding="UTF-8"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">
  <Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments" Target="comments.xml"/>
</Relationships>"#;
    let document = br#"<?xml version="1.0" encoding="UTF-8"?>
<q:document xmlns:q="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <q:body>
    <q:p>
      <q:commentRangeStart q:id="1"/>
      <q:r><q:t>Contract</q:t></q:r>
      <q:ins q:id="1" q:author="Alice" q:date="2020-01-02T00:00:00Z"><q:r><q:t> Approved</q:t></q:r></q:ins>
      <q:del q:id="2" q:author="Alice" q:date="2020-01-02T00:00:00Z"><q:r><q:delText> Denied</q:delText></q:r></q:del>
      <q:commentRangeEnd q:id="1"/>
      <q:r><q:commentReference q:id="1"/></q:r>
    </q:p>
  </q:body>
</q:document>"#;
    let comments = br#"<?xml version="1.0" encoding="UTF-8"?>
<q:comments xmlns:q="http://schemas.openxmlformats.org/wordprocessingml/2006/main">
  <q:comment q:id="1" q:author="Alice" q:date="2020-01-02T00:00:00Z">
    <q:p><q:r><q:t>Check clause</q:t></q:r></q:p>
  </q:comment>
</q:comments>"#;
    write_zip(
        &work,
        "revisionsame.docx",
        &[
            ("[Content_Types].xml", DOCX_CONTENT_TYPES),
            ("_rels/.rels", DOCX_ROOT_RELS),
            ("word/_rels/document.xml.rels", doc_rels),
            ("word/document.xml", document),
            ("word/comments.xml", comments),
        ],
    );

    for fmt in ["html", "markdown", "docx"] {
        let intact = work.run(&[
            "revisionsame.docx",
            "-t",
            fmt,
            "--track-changes=all",
            "--loss-report=json",
            "--fail-on",
            "any",
        ]);
        assert_eq!(
            intact.status.code(),
            Some(0),
            "{fmt}: {}",
            text(&intact.stderr)
        );
        let report = json(&intact.stderr);
        assert_eq!(
            find_inventory(&report, "tracked-changes", None).expect("tracked-changes")["state"],
            "kept",
            "{fmt}: {report}"
        );
        assert_eq!(
            find_inventory(&report, "comments", None).expect("comments")["state"],
            "kept",
            "{fmt}: {report}"
        );
    }

    work.write(
        "strip_del_attrs.lua",
        "function Span(s) if s.classes:includes('deletion') then s.attributes.author=nil s.attributes.date=nil end return s end\n",
    );
    let stripped = work.run(&[
        "revisionsame.docx",
        "-t",
        "html",
        "--track-changes=all",
        "--lua-filter",
        "strip_del_attrs.lua",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(
        stripped.status.code(),
        Some(1),
        "{}",
        text(&stripped.stderr)
    );
    let stripped_report = json(&stripped.stderr);
    assert_eq!(
        find_inventory(&stripped_report, "tracked-changes", None).expect("tracked-changes")["state"],
        "lost",
        "{stripped_report}"
    );

    work.write(
        "swap_comment_attrs.lua",
        "function Span(s) if s.classes:includes('comment-start') then local a=s.attributes.author s.attributes.author=s.attributes.date s.attributes.date=a end return s end\n",
    );
    let swapped = work.run(&[
        "revisionsame.docx",
        "-t",
        "html",
        "--track-changes=all",
        "--lua-filter",
        "swap_comment_attrs.lua",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(swapped.status.code(), Some(1), "{}", text(&swapped.stderr));
    let swapped_report = json(&swapped.stderr);
    assert_eq!(
        find_inventory(&swapped_report, "comments", None).expect("comments")["state"],
        "lost",
        "{swapped_report}"
    );
}

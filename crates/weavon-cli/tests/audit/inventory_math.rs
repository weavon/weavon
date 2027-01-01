use super::inventory::find_inventory;
use super::{TINY_PNG, Work, json, text};

#[cfg(feature = "lua")]
#[test]
fn html_nested_math_span_counts_once_as_source_and_output() {
    let work = Work::new("math-nested-span");
    work.write(
        "nested_inline.html",
        "<p>See <span class=\"math inline\"><math xmlns=\"http://www.w3.org/1998/Math/MathML\"><mrow><mi>x</mi><mo>+</mo><mi>y</mi></mrow></math></span>.</p>\n",
    );
    work.write(
        "nested_display.html",
        "<div class=\"math display\"><math xmlns=\"http://www.w3.org/1998/Math/MathML\" display=\"block\"><mrow><mi>a</mi><mo>=</mo><mi>b</mi></mrow></math></div>\n",
    );

    for (src, targets) in [
        ("nested_inline.html", ["html", "markdown", "latex"]),
        ("nested_display.html", ["html", "markdown", "latex"]),
    ] {
        for fmt in targets {
            let out = work.run(&[
                src,
                "-f",
                "html",
                "-t",
                fmt,
                "--loss-report=json",
                "--fail-on",
                "any",
            ]);
            assert_eq!(
                out.status.code(),
                Some(0),
                "{src} -> {fmt}: {}",
                text(&out.stderr)
            );
            let report = json(&out.stderr);
            let math = find_inventory(&report, "math", None).expect("math item");
            assert_eq!(math["state"], "kept", "{src} -> {fmt}: {report}");
            assert_eq!(math["count"], 1, "{src} -> {fmt}: {report}");
        }
    }

    work.write("two.md", "First $x+y$ and second $x+y$.\n");
    work.write(
        "one_nested.lua",
        "function Writer(d, o) return '<p>First and second <span class=\"math inline\"><math xmlns=\"http://www.w3.org/1998/Math/MathML\"><mrow><mi>x</mi><mo>+</mo><mi>y</mi><mo>+</mo><mi>x</mi><mo>+</mo><mi>y</mi></mrow></math></span>.</p>' end\n",
    );
    let collapsed = work.run(&[
        "two.md",
        "-t",
        "./one_nested.lua",
        "--loss-report=json",
        "--fail-on",
        "dropped",
    ]);
    assert_eq!(
        collapsed.status.code(),
        Some(1),
        "{}",
        text(&collapsed.stderr)
    );
    assert_eq!(
        find_inventory(&json(&collapsed.stderr), "math", None).expect("math")["state"],
        "lost"
    );

    work.write(
        "two_nested.lua",
        "function Writer(d, o) return '<p>First <span class=\"math inline\"><math xmlns=\"http://www.w3.org/1998/Math/MathML\"><mrow><mi>x</mi><mo>+</mo><mi>y</mi></mrow></math></span> and second <span class=\"math display\"><math xmlns=\"http://www.w3.org/1998/Math/MathML\"><mrow><mi>x</mi><mo>+</mo><mi>y</mi></mrow></math></span>.</p>' end\n",
    );
    let preserved = work.run(&[
        "two.md",
        "-t",
        "./two_nested.lua",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(
        preserved.status.code(),
        Some(0),
        "{}",
        text(&preserved.stderr)
    );
    assert_eq!(
        find_inventory(&json(&preserved.stderr), "math", None).expect("math")["state"],
        "kept"
    );
}

#[cfg(feature = "lua")]
#[test]
fn html_math_svg_passes_intact_and_catches_mutation_double_count_or_dropped_image() {
    let work = Work::new("math-svg-inventory");
    work.write("eq.md", "See $2x+3y$ and $$E = mc^2$$.\n");

    let intact = work.run(&[
        "eq.md",
        "-t",
        "html",
        "--math-svg",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(intact.status.code(), Some(0), "{}", text(&intact.stderr));
    let report = json(&intact.stderr);
    let math = find_inventory(&report, "math", None).expect("math item");
    assert_eq!(math["state"], "kept", "{report}");
    assert_eq!(math["count"], 2, "{report}");

    work.write("op.md", "Math $x+y$.\n");
    work.write(
        "change_op.lua",
        "function Math(el) el.text='x-y' return el end\n",
    );
    let mutated = work.run(&[
        "op.md",
        "-t",
        "html",
        "--math-svg",
        "--lua-filter",
        "change_op.lua",
        "--loss-report=json",
        "--fail-on",
        "any",
    ]);
    assert_eq!(mutated.status.code(), Some(1), "{}", text(&mutated.stderr));
    assert_eq!(
        find_inventory(&json(&mutated.stderr), "math", None).expect("math")["state"],
        "lost"
    );

    std::fs::write(work.0.join("pic.png"), TINY_PNG).expect("png written");
    work.write("img_and_math.md", "![Chart](pic.png)\n\nMath $x+y$.\n");
    work.write("drop_img.lua", "function Image(el) return {} end\n");
    let dropped_img = work.run(&[
        "img_and_math.md",
        "-t",
        "html",
        "--math-svg",
        "--lua-filter",
        "drop_img.lua",
        "--loss-report=json",
        "--fail-on",
        "dropped",
    ]);
    assert_eq!(
        dropped_img.status.code(),
        Some(1),
        "{}",
        text(&dropped_img.stderr)
    );
    assert_eq!(
        find_inventory(&json(&dropped_img.stderr), "images", None).expect("images")["state"],
        "lost"
    );

    work.write("two.md", "A $x+y$ and B $x+y$.\n");
    work.write(
        "nested_svg.lua",
        "function Writer(d, o) return '<p>A and B <span class=\"math inline\"><svg xmlns=\"http://www.w3.org/2000/svg\" class=\"math inline\" role=\"img\" aria-label=\"x+y+x+y\"><title>x+y+x+y</title></svg></span>.</p>' end\n",
    );
    let nested_svg = work.run(&[
        "two.md",
        "-t",
        "./nested_svg.lua",
        "--loss-report=json",
        "--fail-on",
        "dropped",
    ]);
    assert_eq!(
        nested_svg.status.code(),
        Some(1),
        "{}",
        text(&nested_svg.stderr)
    );
    assert_eq!(
        find_inventory(&json(&nested_svg.stderr), "math", None).expect("math")["state"],
        "lost"
    );
}

#[cfg(feature = "lua")]
#[test]
fn pdf_math_detects_superscript_subscript_equations_without_prose_or_footnote_false_positives() {
    let work = Work::new("pdf-math-inventory");
    work.write(
        "inline_eq.md",
        "Energy $E = mc^2$, relation $x_1 \\le y_2$, and term $mc^2$.\n",
    );
    let inline_ok = work.run(&[
        "inline_eq.md",
        "-o",
        "inline_eq.pdf",
        "--loss-report=json",
        "--fail-on",
        "dropped",
    ]);
    assert_eq!(
        inline_ok.status.code(),
        Some(0),
        "{}",
        text(&inline_ok.stderr)
    );
    let inline_report = json(&inline_ok.stderr);
    assert_eq!(
        find_inventory(&inline_report, "math", None).expect("math")["state"],
        "kept",
        "{inline_report}"
    );

    work.write(
        "display_eq.md",
        "Intro.\n\n$$E = mc^2$$\n\n$$x_1 \\le y_2$$\n",
    );
    let display_ok = work.run(&[
        "display_eq.md",
        "-o",
        "display_eq.pdf",
        "--loss-report=json",
        "--fail-on",
        "dropped",
    ]);
    assert_eq!(
        display_ok.status.code(),
        Some(0),
        "{}",
        text(&display_ok.stderr)
    );
    let display_report = json(&display_ok.stderr);
    assert_eq!(
        find_inventory(&display_report, "math", None).expect("math")["state"],
        "kept",
        "{display_report}"
    );

    work.write(
        "unicode_src.md",
        "Formulas $E = mc^2$ and $x_1 \\le y_2$ and $10^0 + 2^3 + 4^4 + 5^5 + 6^6 + 7^7 + 8^8 + 9^9$ and $a_0 + b_3 + c_4 + d_5 + e_6 + f_7 + g_8 + h_9$.\n",
    );
    work.write(
        "as_unicode.lua",
        "local reps = {'E = mc\u{00b2}', 'x\u{2081} \u{2264} y\u{2082}', '10\u{2070} + 2\u{00b3} + 4\u{2074} + 5\u{2075} + 6\u{2076} + 7\u{2077} + 8\u{2078} + 9\u{2079}', 'a\u{2080} + b\u{2083} + c\u{2084} + d\u{2085} + e\u{2086} + f\u{2087} + g\u{2088} + h\u{2089}'}\nlocal idx = 0\nfunction Math(el) idx = idx + 1 return pandoc.Str(reps[idx]) end\n",
    );
    let unicode_ok = work.run(&[
        "unicode_src.md",
        "-o",
        "unicode_eq.pdf",
        "--lua-filter",
        "as_unicode.lua",
        "--loss-report=json",
        "--fail-on",
        "dropped",
    ]);
    assert_eq!(
        unicode_ok.status.code(),
        Some(0),
        "{}",
        text(&unicode_ok.stderr)
    );
    assert_eq!(
        find_inventory(&json(&unicode_ok.stderr), "math", None).expect("math")["state"],
        "kept"
    );

    work.write(
        "mutate_op.lua",
        "function Math(el) el.text='x_1 \\\\ge y_2' return el end\n",
    );
    work.write("rel.md", "Order $x_1 \\le y_2$.\n");
    let mutated_op = work.run(&[
        "rel.md",
        "-o",
        "mutated_op.pdf",
        "--lua-filter",
        "mutate_op.lua",
        "--loss-report=json",
        "--fail-on",
        "dropped",
    ]);
    assert_eq!(
        mutated_op.status.code(),
        Some(1),
        "{}",
        text(&mutated_op.stderr)
    );
    assert_eq!(
        find_inventory(&json(&mutated_op.stderr), "math", None).expect("math")["state"],
        "lost"
    );

    work.write("drop_math.lua", "function Math(el) return {} end\n");
    for (name, md) in [
        ("drop_prose_x", "Expected results.\n\nSee $x$.\n"),
        ("drop_prose_2x", "Expected 2 results.\n\nSee $2x$.\n"),
        (
            "drop_prose_sum",
            "Expected yield of 1 + 2.\n\nSee $x + y$.\n",
        ),
        (
            "drop_prose_mc2",
            "The model covers 2 items.\n\nSee $mc^2$.\n",
        ),
        (
            "drop_fn_ref",
            "Claim about m and c.[^1]\n\nSee $mc^2$.\n\n[^1]: Note two.\n",
        ),
        (
            "drop_lit_fn_punct",
            "Claim about mc.\u{00b2}\n\nSee $mc^2$.\n",
        ),
        (
            "drop_lit_fn_word",
            "Results\u{00b2} for m and c.\n\nSee $mc^2$.\n",
        ),
        (
            "drop_ordinal",
            "See 2^nd^ edition about mc.\n\nSee $mc^2$.\n",
        ),
    ] {
        let md_file = format!("{name}.md");
        let pdf_file = format!("{name}.pdf");
        work.write(&md_file, md);
        let dropped = work.run(&[
            &md_file,
            "-o",
            &pdf_file,
            "--lua-filter",
            "drop_math.lua",
            "--loss-report=json",
            "--fail-on",
            "dropped",
        ]);
        assert_eq!(
            dropped.status.code(),
            Some(1),
            "{name}: {}",
            text(&dropped.stderr)
        );
        assert_eq!(
            find_inventory(&json(&dropped.stderr), "math", None).expect("math")["state"],
            "lost",
            "{name}: {}",
            text(&dropped.stderr)
        );
    }

    work.write(
        "fn_only.md",
        "Claim about mc.\u{00b2}\n\nResults\u{00b2} for m and c.\n\nSee 2^nd^ edition.\n",
    );
    let fn_pdf_run = work.run(&["fn_only.md", "-o", "fn_only.pdf"]);
    assert!(fn_pdf_run.status.success(), "{}", text(&fn_pdf_run.stderr));
    let fn_pdf = std::fs::read(work.0.join("fn_only.pdf")).expect("fn_only.pdf");
    let ctx = weavon::Context::pure();
    let (items, _) = weavon::audit::inspect_conversion(
        &[weavon::audit::SourceInput {
            name: "eq.md",
            format: "markdown",
            bytes: b"See $mc^2$.\n",
        }],
        &weavon::audit::OutputArtifact {
            format: "pdf",
            bytes: &fn_pdf,
            replayed_package: false,
            layout_verified: false,
        },
        &weavon::ReaderOptions::default(),
        &[],
        &ctx,
    )
    .expect("inspect_conversion succeeds");
    let math_item = items.iter().find(|i| i.kind == "math").expect("math item");
    assert_eq!(math_item.state, weavon::audit::InventoryState::Lost);
}

#[cfg(feature = "lua")]
#[test]
fn ordered_math_verification_catches_order_case_grouping_fraction_symbol_and_swap_mutations() {
    let work = Work::new("math-ordered-mutations");

    let mutations: &[(&str, &str, &str)] = &[
        ("rev_sub", "See $x-y$.\n", "y-x"),
        ("swap_coeff", "See $2x+3y$.\n", "3x+2y"),
        ("inv_frac", "See $\\frac{a}{b}$.\n", "\\\\frac{b}{a}"),
        ("flat_frac", "See $\\frac{a}{b}$.\n", "ab"),
        (
            "greek_sub",
            "See $\\alpha + \\beta$.\n",
            "\\\\gamma + \\\\beta",
        ),
        ("case_fold", "See $E = mc^2$.\n", "e = mc^2"),
        ("drop_parens", "See $(x+y)z$.\n", "x+yz"),
    ];

    for &(name, src, repl) in mutations {
        let md_file = format!("{name}.md");
        let lua_file = format!("{name}.lua");
        work.write(&md_file, src);
        work.write(
            &lua_file,
            &format!("function Math(m) m.text='{repl}' return m end\n"),
        );
        for (label, extra_args) in [
            ("html", &["-t", "html"][..]),
            ("mathml", &["-t", "html", "--mathml"][..]),
            ("svg", &["-t", "html", "--math-svg"][..]),
            ("markdown", &["-t", "markdown"][..]),
            ("latex", &["-t", "latex"][..]),
            ("docx", &["-t", "docx"][..]),
        ] {
            let mut args = vec![md_file.as_str()];
            args.extend_from_slice(extra_args);
            args.extend_from_slice(&[
                "--lua-filter",
                lua_file.as_str(),
                "--loss-report=json",
                "--fail-on",
                "dropped",
            ]);
            let out = work.run(&args);
            assert_eq!(
                out.status.code(),
                Some(1),
                "{name}/{label} should fail: {}",
                text(&out.stderr)
            );
            let raw = text(&out.stderr);
            let json_line = raw
                .lines()
                .find(|line| line.starts_with('{'))
                .unwrap_or(&raw);
            let report = json(json_line.as_bytes());
            assert_eq!(
                find_inventory(&report, "math", None).expect("math")["state"],
                "lost",
                "{name}/{label}: {report}"
            );
        }

        let pdf_file = format!("{name}.pdf");
        let pdf_out = work.run(&[
            &md_file,
            "-o",
            &pdf_file,
            "--lua-filter",
            &lua_file,
            "--loss-report=json",
            "--fail-on",
            "dropped",
        ]);
        assert_eq!(
            pdf_out.status.code(),
            Some(1),
            "{name}/pdf should fail: {}",
            text(&pdf_out.stderr)
        );
        assert_eq!(
            find_inventory(&json(&pdf_out.stderr), "math", None).expect("math")["state"],
            "lost",
            "{name}/pdf"
        );
    }

    work.write("frac_intact.md", "See $\\frac{a}{b}$ and $(x+y)z$.\n");
    for (label, extra_args) in [
        ("html", &["-t", "html"][..]),
        ("svg", &["-t", "html", "--math-svg"][..]),
        ("markdown", &["-t", "markdown"][..]),
        ("latex", &["-t", "latex"][..]),
        ("docx", &["-t", "docx"][..]),
        ("pdf", &["-o", "frac_intact.pdf"][..]),
    ] {
        let mut args = vec!["frac_intact.md"];
        args.extend_from_slice(extra_args);
        args.extend_from_slice(&["--loss-report=json", "--fail-on", "dropped"]);
        let out = work.run(&args);
        assert_eq!(
            out.status.code(),
            Some(0),
            "intact/{label}: {}",
            text(&out.stderr)
        );
        assert_eq!(
            find_inventory(&json(&out.stderr), "math", None).expect("math")["state"],
            "kept",
            "intact/{label}"
        );
    }

    work.write("swap_para.md", "First $x-y$.\n\nSecond $a+b$.\n");
    work.write(
        "swap_exprs.lua",
        "local i=0\nfunction Math(m) i=i+1 m.text=(i==1 and 'a+b' or 'x-y') return m end\n",
    );
    for (label, extra_args) in [
        ("html", &["-t", "html"][..]),
        ("svg", &["-t", "html", "--math-svg"][..]),
        ("markdown", &["-t", "markdown"][..]),
        ("latex", &["-t", "latex"][..]),
        ("docx", &["-t", "docx"][..]),
        ("pdf", &["-o", "swap_para.pdf"][..]),
    ] {
        let mut args = vec!["swap_para.md"];
        args.extend_from_slice(extra_args);
        args.extend_from_slice(&[
            "--lua-filter",
            "swap_exprs.lua",
            "--loss-report=json",
            "--fail-on",
            "dropped",
        ]);
        let out = work.run(&args);
        assert_eq!(
            out.status.code(),
            Some(1),
            "swap_para/{label} should fail: {}",
            text(&out.stderr)
        );
        assert_eq!(
            find_inventory(&json(&out.stderr), "math", None).expect("math")["state"],
            "lost",
            "swap_para/{label}"
        );
    }
}

#[cfg(feature = "lua")]
#[test]
fn pdf_math_catches_dropped_greek_and_accepts_stacked_and_long_base_scripts() {
    let work = Work::new("pdf-greek-and-scripts");
    work.write("drop.lua", "function Math(m) return {} end\n");

    for (name, md) in [
        ("alpha", "Before $\\alpha$ after.\n"),
        ("beta", "Before $\\beta$ after.\n"),
        ("pi", "Before $\\pi$ after.\n"),
        ("theta", "Before $\\theta$ after.\n"),
        ("sum", "Before $\\sum$ after.\n"),
    ] {
        let md_file = format!("{name}.md");
        let pdf_file = format!("{name}.pdf");
        work.write(&md_file, md);
        let out = work.run(&[
            &md_file,
            "-o",
            &pdf_file,
            "--lua-filter",
            "drop.lua",
            "--loss-report=json",
            "--fail-on",
            "dropped",
        ]);
        assert_eq!(
            out.status.code(),
            Some(1),
            "drop {name}: {}",
            text(&out.stderr)
        );
        assert_eq!(
            find_inventory(&json(&out.stderr), "math", None).expect("math")["state"],
            "lost",
            "drop {name}"
        );
    }

    work.write("two_alpha.md", "First $\\alpha$ and second $\\alpha$.\n");
    work.write(
        "drop_second.lua",
        "local i=0\nfunction Math(m) i=i+1 if i==2 then return {} end return m end\n",
    );
    let drop_second = work.run(&[
        "two_alpha.md",
        "-o",
        "two_alpha.pdf",
        "--lua-filter",
        "drop_second.lua",
        "--loss-report=json",
        "--fail-on",
        "dropped",
    ]);
    assert_eq!(
        drop_second.status.code(),
        Some(1),
        "{}",
        text(&drop_second.stderr)
    );
    assert_eq!(
        find_inventory(&json(&drop_second.stderr), "math", None).expect("math")["state"],
        "lost"
    );

    for (name, md) in [
        ("stacked_sub_sup", "See $a_2^3$.\n"),
        ("stacked_sup_sub", "See $a^3_2$.\n"),
        ("long_base", "See $abcde^2$.\n"),
    ] {
        let md_file = format!("{name}.md");
        let pdf_file = format!("{name}.pdf");
        work.write(&md_file, md);
        let out = work.run(&[
            &md_file,
            "-o",
            &pdf_file,
            "--loss-report=json",
            "--fail-on",
            "dropped",
        ]);
        assert_eq!(
            out.status.code(),
            Some(0),
            "intact {name}: {}",
            text(&out.stderr)
        );
        assert_eq!(
            find_inventory(&json(&out.stderr), "math", None).expect("math")["state"],
            "kept",
            "intact {name}"
        );
    }

    work.write(
        "as_unicode_scripts.lua",
        "function Math(m) if m.text=='a_2^3' then return pandoc.Str('a\u{2082}\u{00b3}') end return pandoc.Str('abcde\u{00b2}') end\n",
    );
    for (name, md) in [
        ("uni_sub_sup", "See $a_2^3$.\n"),
        ("uni_long_base", "See $abcde^2$.\n"),
    ] {
        let md_file = format!("{name}.md");
        let pdf_file = format!("{name}.pdf");
        work.write(&md_file, md);
        let out = work.run(&[
            &md_file,
            "-o",
            &pdf_file,
            "--lua-filter",
            "as_unicode_scripts.lua",
            "--loss-report=json",
            "--fail-on",
            "dropped",
        ]);
        assert_eq!(out.status.code(), Some(0), "{name}: {}", text(&out.stderr));
        assert_eq!(
            find_inventory(&json(&out.stderr), "math", None).expect("math")["state"],
            "kept",
            "{name}"
        );
    }
}

#[cfg(feature = "lua")]
#[test]
fn svg_and_mathml_verify_both_visible_content_and_accessible_labels() {
    let work = Work::new("math-visible-vs-label");
    work.write("sum.md", "See $x+y$.\n");

    work.write(
        "svg_visible_mut.lua",
        "function Writer(d,o) return [[<p>See <svg class=\"math inline\" xmlns=\"http://www.w3.org/2000/svg\" aria-label=\"x+y\"><title>x+y</title><text x=\"1\" y=\"15\">x\u{2212}y</text></svg>.</p>]] end\n",
    );
    work.write(
        "svg_label_mut.lua",
        "function Writer(d,o) return [[<p>See <svg class=\"math inline\" xmlns=\"http://www.w3.org/2000/svg\" aria-label=\"x-y\"><title>x+y</title><text x=\"1\" y=\"15\">x+y</text></svg>.</p>]] end\n",
    );
    work.write(
        "svg_title_mut.lua",
        "function Writer(d,o) return [[<p>See <svg class=\"math inline\" xmlns=\"http://www.w3.org/2000/svg\" aria-label=\"x+y\"><title>x-y</title><text x=\"1\" y=\"15\">x+y</text></svg>.</p>]] end\n",
    );
    work.write(
        "mml_visible_mut.lua",
        "function Writer(d,o) return [[<p>See <math xmlns=\"http://www.w3.org/1998/Math/MathML\"><semantics><mrow><mi>x</mi><mo>\u{2212}</mo><mi>y</mi></mrow><annotation encoding=\"application/x-tex\">x+y</annotation></semantics></math>.</p>]] end\n",
    );
    work.write(
        "mml_ann_mut.lua",
        "function Writer(d,o) return [[<p>See <math xmlns=\"http://www.w3.org/1998/Math/MathML\"><semantics><mrow><mi>x</mi><mo>+</mo><mi>y</mi></mrow><annotation encoding=\"application/x-tex\">x-y</annotation></semantics></math>.</p>]] end\n",
    );

    for writer in [
        "./svg_visible_mut.lua",
        "./svg_label_mut.lua",
        "./svg_title_mut.lua",
        "./mml_visible_mut.lua",
        "./mml_ann_mut.lua",
    ] {
        let out = work.run(&[
            "sum.md",
            "-t",
            writer,
            "--loss-report=json",
            "--fail-on",
            "any",
        ]);
        assert_eq!(
            out.status.code(),
            Some(1),
            "{writer} should fail: {}",
            text(&out.stderr)
        );
        let report = json(&out.stderr);
        assert_eq!(
            find_inventory(&report, "math", None).expect("math")["state"],
            "lost",
            "{writer}: {report}"
        );
        assert!(
            report["events"]
                .as_array()
                .expect("events")
                .iter()
                .any(|e| e["code"] == "source-math-lost"),
            "{writer}: {report}"
        );
    }

    let ctx = weavon::Context::pure();
    let (items, _) = weavon::audit::inspect_conversion(
        &[weavon::audit::SourceInput {
            name: "u.md",
            format: "markdown",
            bytes: b"See $\\unknowncmd$.\n",
        }],
        &weavon::audit::OutputArtifact {
            format: "html",
            bytes:
                b"<p>See <math xmlns=\"http://www.w3.org/1998/Math/MathML\"><mi>?</mi></math>.</p>",
            replayed_package: false,
            layout_verified: false,
        },
        &weavon::ReaderOptions::default(),
        &[],
        &ctx,
    )
    .expect("inspect_conversion succeeds");
    assert_eq!(
        items.iter().find(|i| i.kind == "math").expect("math").state,
        weavon::audit::InventoryState::NotChecked
    );
}

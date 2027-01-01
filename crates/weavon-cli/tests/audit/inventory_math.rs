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

use super::Work;

#[test]
fn html_and_raw_html_preserve_document_order_in_lists_notes_figures_and_tables() {
    let work = Work::new("document-order");
    let cases = [
        (
            "terms",
            "<dl><dt>One</dt><dd><style>@page{size:A4}</style>First</dd><dt>Two<style>@page{size:A5}</style></dt><dd>Last</dd></dl>",
            "/MediaBox [0 0 419.",
        ),
        (
            "notes-forward",
            "<p>Body<a href=\"#a\" role=\"doc-noteref\">1</a><a href=\"#b\" role=\"doc-noteref\">2</a></p><section role=\"doc-endnotes\"><ol><li id=\"a\"><style>@page{size:A4}</style>A</li><li id=\"b\"><style>@page{size:A5}</style>B</li></ol></section>",
            "/MediaBox [0 0 419.",
        ),
        (
            "notes-reversed",
            "<p>Body<a href=\"#b\" role=\"doc-noteref\">2</a><a href=\"#a\" role=\"doc-noteref\">1</a></p><section role=\"doc-endnotes\"><ol><li id=\"a\"><style>@page{size:A4}</style>A</li><li id=\"b\"><style>@page{size:A5}</style>B</li></ol></section>",
            "/MediaBox [0 0 419.",
        ),
        (
            "notes-after-mid-body",
            "<p>Body<a href=\"#a\" role=\"doc-noteref\">1</a></p><p><style>@page{size:A4}</style>Mid</p><section role=\"doc-endnotes\"><ol><li id=\"a\"><style>@page{size:A5}</style>A</li></ol></section>",
            "/MediaBox [0 0 419.",
        ),
        (
            "figure-trailing-caption",
            "<figure><p>Body<style>@page{size:A4}</style></p><figcaption>Text<style>@page{size:A5}</style></figcaption></figure>",
            "/MediaBox [0 0 419.",
        ),
        (
            "figure-leading-caption",
            "<figure><figcaption>Cap<style>@page{size:A4}</style></figcaption><p>Body<style>@page{size:A5}</style></p></figure>",
            "/MediaBox [0 0 419.",
        ),
        (
            "figure-middle-caption-wins",
            "<figure><p>One<style>@page{size:A4}</style></p><figcaption>Cap<style>@page{size:A5}</style></figcaption><p>Two</p></figure>",
            "/MediaBox [0 0 419.",
        ),
        (
            "figure-middle-caption-overridden",
            "<figure><p>One<style>@page{size:A4}</style></p><figcaption>Cap<style>@page{size:A3}</style></figcaption><p>Two<style>@page{size:A5}</style></p></figure>",
            "/MediaBox [0 0 419.",
        ),
        (
            "figure-nested-in-div-before-after",
            "<div><p>Before<style>@page{size:A3}</style></p><figure><p>Body<style>@page{size:A4}</style></p><figcaption>Cap<style>@page{size:A5}</style></figcaption></figure><p>After<style>@page{size:letter}</style></p></div>",
            "/MediaBox [0 0 612 ",
        ),
        (
            "table-trailing-caption",
            "<table><tr><td>Body<style>@page{size:A4}</style></td></tr><caption>Cap<style>@page{size:A5}</style></caption></table>",
            "/MediaBox [0 0 419.",
        ),
        (
            "table-tfoot-before-tbody",
            "<table><tfoot><tr><td>Foot<style>@page{size:A4}</style></td></tr></tfoot><tbody><tr><td>Body<style>@page{size:A5}</style></td></tr></tbody></table>",
            "/MediaBox [0 0 419.",
        ),
        (
            "template-spanning-figure-caption",
            "<figure><p>Body<template></p><figcaption><style>@page{size:A4}</style>Cap</figcaption><p></template><style>@page{size:A5}</style>Tail</p></figure>",
            "/MediaBox [0 0 419.",
        ),
        (
            "template-closing-before-style-in-next-block",
            "<p><template>Hidden<style>@page{size:A4}</style></p><p></template><style>@page{size:A5}</style>Visible</p>",
            "/MediaBox [0 0 419.",
        ),
    ];

    for (name, html, expected_box) in cases {
        let input = format!("{name}.html");
        work.write(&input, html);
        for fmt in ["html", "html+raw_html"] {
            let out_name = format!("{name}-{}.pdf", fmt.replace('+', "_"));
            let out = work.run(&["-f", fmt, &input, "-t", "pdf", "-o", &out_name]);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success(), "{name} ({fmt}): {stderr}");
            let pdf = std::fs::read(work.path(&out_name)).expect("read output pdf");
            assert!(
                String::from_utf8_lossy(&pdf).contains(expected_box),
                "{name} ({fmt}): expected {expected_box}"
            );
        }
    }

    let dup_note_pad = " ".repeat(600_000);
    work.write(
        "dup-note.html",
        format!(
            "<p>One<a href=\"#a\" role=\"doc-noteref\">1</a> Two<a href=\"#a\" role=\"doc-noteref\">1</a></p><section role=\"doc-endnotes\"><ol><li id=\"a\"><style>{dup_note_pad}@page{{size:A5}}</style>A</li></ol></section>"
        ),
    );
    for fmt in ["html", "html+raw_html"] {
        let out_name = format!("dup-note-{}.pdf", fmt.replace('+', "_"));
        let out = work.run(&[
            "-f",
            fmt,
            "dup-note.html",
            "--diagnostics=json",
            "-t",
            "pdf",
            "-o",
            &out_name,
        ]);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "dup-note ({fmt}): {stderr}");
        assert!(
            !stderr.contains("style sheet byte"),
            "dup-note ({fmt}) must collect repeated endnote style once: {stderr}"
        );
        let pdf = std::fs::read(work.path(&out_name)).expect("read dup-note pdf");
        assert!(
            String::from_utf8_lossy(&pdf).contains("/MediaBox [0 0 419."),
            "dup-note ({fmt}): expected A5 MediaBox"
        );
    }

    let full_comment = format!("/*{}*/", "x".repeat((1 << 20) - 4));
    work.write(
        "fig-cap-budget.html",
        format!(
            "<figure><p>Body<style>{full_comment}</style></p><figcaption>Cap<style>@page{{size:A5}}</style></figcaption></figure>"
        ),
    );
    for fmt in ["html", "html+raw_html"] {
        let out_name = format!("fig-cap-budget-{}.pdf", fmt.replace('+', "_"));
        let out = work.run(&[
            "-f",
            fmt,
            "fig-cap-budget.html",
            "--diagnostics=json",
            "-t",
            "pdf",
            "-o",
            &out_name,
        ]);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "fig-cap-budget ({fmt}): {stderr}");
        assert!(
            stderr.contains("W_PDF_CSS_IGNORED") && stderr.contains("style sheet byte"),
            "fig-cap-budget ({fmt}): expected style sheet byte warning: {stderr}"
        );
        let pdf = std::fs::read(work.path(&out_name)).expect("read fig-cap-budget pdf");
        assert!(
            String::from_utf8_lossy(&pdf).contains("/MediaBox [0 0 612 "),
            "fig-cap-budget ({fmt}): trailing figcaption A5 after 1 MiB body CSS must be dropped"
        );
    }

    std::fs::create_dir_all(work.path(".git")).expect("create .git marker");
    work.write(
        "book-fig.html",
        "<figure><p>Body<style>@page{size:A4}</style></p><figcaption>Cap<style>@page{size:A5}</style></figcaption></figure>",
    );
    work.write(
        "book-fig.yaml",
        "from: html+raw_html\nchapters:\n  - book-fig.html\ntargets:\n  - pdf\n",
    );
    for mode in ["cold", "warm", "off"] {
        let out_dir = format!("book-fig-{mode}");
        let mut args = vec![
            "build",
            "--config",
            "book-fig.yaml",
            "--cache-dir",
            "book-fig-cache",
            "--output-dir",
            &out_dir,
        ];
        if mode == "off" {
            args.push("--no-cache");
        }
        let out = work.run(&args);
        assert!(
            out.status.success(),
            "book-fig ({mode}): {}",
            String::from_utf8_lossy(&out.stderr)
        );
        let pdf =
            std::fs::read(work.path(&format!("{out_dir}/book-fig.pdf"))).expect("read book pdf");
        assert!(
            String::from_utf8_lossy(&pdf).contains("/MediaBox [0 0 419."),
            "book-fig ({mode}): expected A5 MediaBox"
        );
    }
}

#[test]
fn json_to_pdf_visits_short_captions_notes_and_definition_lists_in_order() {
    let work = Work::new("json-order");
    let cases = [
        (
            "figure-short-only",
            r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Figure","c":[["",[],[]],[[{"t":"RawInline","c":["html","<style>@page{size:A4}</style>"]}],[]],[{"t":"Para","c":[{"t":"Str","c":"Body"}]}]]}]}"#,
            "/MediaBox [0 0 595.",
        ),
        (
            "figure-short-before-long",
            r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Figure","c":[["",[],[]],[[{"t":"RawInline","c":["html","<style>@page{size:A4}</style>"]}],[{"t":"Plain","c":[{"t":"RawInline","c":["html","<style>@page{size:A5}</style>"]}]}]],[{"t":"Para","c":[{"t":"Str","c":"Body"}]}]]}]}"#,
            "/MediaBox [0 0 419.",
        ),
        (
            "table-short-only",
            r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Table","c":[["",[],[]],[[{"t":"RawInline","c":["html","<style>@page{size:A4}</style>"]}],[]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Plain","c":[{"t":"Str","c":"Cell"}]}]]]]]]],[["",[],[]],[]]]}]}"#,
            "/MediaBox [0 0 595.",
        ),
        (
            "note-before-template",
            r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"Doc"},{"t":"Note","c":[{"t":"RawBlock","c":["html","<style>@page{size:A4}</style>"]}]},{"t":"RawInline","c":["html","<template>"]}]},{"t":"RawBlock","c":["html","</template>"]},{"t":"Para","c":[{"t":"Str","c":"End"}]}]}"#,
            "/MediaBox [0 0 595.",
        ),
        (
            "notes-in-order",
            r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"Para","c":[{"t":"Str","c":"Doc"},{"t":"Note","c":[{"t":"RawBlock","c":["html","<style>@page{size:A4}</style>"]}]},{"t":"Note","c":[{"t":"RawBlock","c":["html","<style>@page{size:A5}</style>"]}]}]}]}"#,
            "/MediaBox [0 0 419.",
        ),
        (
            "def-list-in-order",
            r#"{"pandoc-api-version":[1,24],"meta":{},"blocks":[{"t":"DefinitionList","c":[[[{"t":"Str","c":"One"}],[[{"t":"RawBlock","c":["html","<style>@page{size:A4}</style>"]}]]],[[{"t":"Str","c":"Two"},{"t":"RawInline","c":["html","<style>@page{size:A5}</style>"]}],[[{"t":"Para","c":[{"t":"Str","c":"Last"}]}]]]]}]}"#,
            "/MediaBox [0 0 419.",
        ),
    ];

    for (name, json, expected_box) in cases {
        let input = format!("{name}.json");
        let output = format!("{name}.pdf");
        work.write(&input, json);
        let out = work.run(&["-f", "json", &input, "-t", "pdf", "-o", &output]);
        let stderr = String::from_utf8_lossy(&out.stderr);
        assert!(out.status.success(), "{name}: {stderr}");
        let pdf = std::fs::read(work.path(&output)).expect("read output pdf");
        assert!(
            String::from_utf8_lossy(&pdf).contains(expected_box),
            "{name}: expected {expected_box}"
        );
    }
}

#[test]
fn lua_filter_edits_on_raw_html_styles_take_effect_inside_reordered_containers() {
    let work = Work::new("lua-raw-style-edits");
    work.write(
        "fig.html",
        "<figure><p>Body<style>@page{size:A4}</style></p><figcaption>Cap<style>@page{size:A5}</style></figcaption></figure>",
    );
    work.write(
        "drop-a5.lua",
        "function RawInline(el)\n  if el.text:find('A5', 1, true) then return {} end\nend\n",
    );
    work.write(
        "override-a3.lua",
        "function Pandoc(doc)\n  table.insert(doc.blocks, pandoc.RawBlock('html', '<style>@page{size:A3}</style>'))\n  return doc\nend\n",
    );

    let dropped = work.run(&[
        "-f",
        "html+raw_html",
        "fig.html",
        "--lua-filter",
        "drop-a5.lua",
        "-t",
        "pdf",
        "-o",
        "dropped.pdf",
    ]);
    assert!(
        dropped.status.success(),
        "drop-a5: {}",
        String::from_utf8_lossy(&dropped.stderr)
    );
    let dropped_pdf = std::fs::read(work.path("dropped.pdf")).expect("read dropped.pdf");
    assert!(
        String::from_utf8_lossy(&dropped_pdf).contains("/MediaBox [0 0 595."),
        "removing figcaption A5 in Lua must leave body A4 active"
    );

    let added = work.run(&[
        "-f",
        "html+raw_html",
        "fig.html",
        "--lua-filter",
        "override-a3.lua",
        "-t",
        "pdf",
        "-o",
        "added.pdf",
    ]);
    assert!(
        added.status.success(),
        "override-a3: {}",
        String::from_utf8_lossy(&added.stderr)
    );
    let added_pdf = std::fs::read(work.path("added.pdf")).expect("read added.pdf");
    assert!(
        String::from_utf8_lossy(&added_pdf).contains("/MediaBox [0 0 841."),
        "appending A3 RawBlock in Lua must override earlier figure styles"
    );
}

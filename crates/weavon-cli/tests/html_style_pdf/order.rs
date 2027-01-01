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
        (
            "unreferenced-endnote-matching-late-style",
            "<section role=\"doc-endnotes\"><ol><li id=\"x\"><style>@page{size:A5}</style>x</li></ol></section><p>Body<style>@page{size:A4}</style></p><p>Body<style>@page{size:A5}</style></p>",
            "/MediaBox [0 0 419.",
        ),
        (
            "unreferenced-endnote-orphan",
            "<p>Body<style>@page{size:A4}</style></p><section role=\"doc-endnotes\"><ol><li id=\"x\"><style>@page{size:A5}</style>x</li></ol></section>",
            "/MediaBox [0 0 595.",
        ),
        (
            "unreferenced-endnote-partial",
            "<p>Body<a href=\"#a\" role=\"doc-noteref\">1</a></p><section role=\"doc-endnotes\"><ol><li id=\"a\"><style>@page{size:A4}</style>A</li><li id=\"b\"><style>@page{size:A5}</style>B</li></ol></section>",
            "/MediaBox [0 0 595.",
        ),
        (
            "unreferenced-endnote-nested-ref",
            "<p>Body<a href=\"#a\" role=\"doc-noteref\">1</a></p><section role=\"doc-endnotes\"><ol><li id=\"a\"><style>@page{size:A4}</style>A<a href=\"#b\" role=\"doc-noteref\">2</a></li><li id=\"b\"><style>@page{size:A5}</style>B</li></ol></section>",
            "/MediaBox [0 0 595.",
        ),
        (
            "unreferenced-endnote-matching-early-style",
            "<p>Body<style>@page{size:A5}</style></p><p>Body<style>@page{size:A4}</style></p><section role=\"doc-endnotes\"><ol><li id=\"x\"><style>@page{size:A5}</style>x</li></ol></section>",
            "/MediaBox [0 0 595.",
        ),
        (
            "notes-before-body",
            "<section role=\"doc-endnotes\"><ol><li id=\"a\"><style>@page{size:A4}</style>A</li><li id=\"b\"><style>@page{size:A5}</style>B</li></ol></section><p>Body<a href=\"#b\" role=\"doc-noteref\">2</a><a href=\"#a\" role=\"doc-noteref\">1</a></p>",
            "/MediaBox [0 0 419.",
        ),
        (
            "notes-separate-sections",
            "<p>Body<a href=\"#b\" role=\"doc-noteref\">2</a><a href=\"#a\" role=\"doc-noteref\">1</a></p><section role=\"doc-endnotes\"><ol><li id=\"a\"><style>@page{size:A4}</style>A</li></ol></section><p>Mid<style>@page{size:A3}</style></p><section role=\"doc-endnotes\"><ol><li id=\"b\"><style>@page{size:A5}</style>B</li></ol></section>",
            "/MediaBox [0 0 419.",
        ),
        (
            "notes-shadowed-id",
            "<p>Body<a href=\"#a\" role=\"doc-noteref\">1</a></p><section role=\"doc-endnotes\"><ol><li id=\"a\"><style>@page{size:A5}</style>Old</li><li id=\"a\"><style>@page{size:A4}</style>New</li></ol></section>",
            "/MediaBox [0 0 595.",
        ),
        (
            "figure-nested-trailing-captions",
            "<figure><figure><p>Inner<style>@page{size:A3}</style></p><figcaption>InnerCap<style>@page{size:A4}</style></figcaption></figure><figcaption>OuterCap<style>@page{size:A5}</style></figcaption></figure>",
            "/MediaBox [0 0 419.",
        ),
        (
            "figure-nested-leading-then-trailing",
            "<figure><figcaption>OuterCap<style>@page{size:A3}</style></figcaption><figure><p>Inner<style>@page{size:A4}</style></p><figcaption>InnerCap<style>@page{size:A5}</style></figcaption></figure></figure>",
            "/MediaBox [0 0 419.",
        ),
        (
            "figure-with-noteref-trailing-caption",
            "<figure><p>Body<a href=\"#a\" role=\"doc-noteref\">1</a><style>@page{size:A4}</style></p><figcaption>Cap<style>@page{size:A5}</style></figcaption></figure><section role=\"doc-endnotes\"><ol><li id=\"a\">Note text</li></ol></section>",
            "/MediaBox [0 0 419.",
        ),
        (
            "figure-inside-endnote",
            "<p>Body<a href=\"#a\" role=\"doc-noteref\">1</a></p><section role=\"doc-endnotes\"><ol><li id=\"a\"><figure><p>Inner<style>@page{size:A4}</style></p><figcaption>Cap<style>@page{size:A5}</style></figcaption></figure></li></ol></section>",
            "/MediaBox [0 0 419.",
        ),
    ];

    let mut mismatches = Vec::new();
    for (name, html, expected_box) in cases {
        let input = format!("{name}.html");
        work.write(&input, html);
        for fmt in ["html", "html+raw_html"] {
            let out_name = format!("{name}-{}.pdf", fmt.replace('+', "_"));
            let out = work.run(&["-f", fmt, &input, "-t", "pdf", "-o", &out_name]);
            let stderr = String::from_utf8_lossy(&out.stderr);
            assert!(out.status.success(), "{name} ({fmt}): {stderr}");
            let pdf = std::fs::read(work.path(&out_name)).expect("read output pdf");
            if !String::from_utf8_lossy(&pdf).contains(expected_box) {
                mismatches.push(format!("{name} ({fmt}): expected {expected_box}"));
            }
        }
    }
    assert!(
        mismatches.is_empty(),
        "HTML style order mismatches:\n{}",
        mismatches.join("\n")
    );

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

    work.write(
        "mutate-body-a3.lua",
        "function RawInline(el)\n  if el.text:find('A4', 1, true) then el.text = el.text:gsub('A4', 'A3') return el end\nend\n",
    );
    let fig_last = work.run(&[
        "-f",
        "html+raw_html",
        "fig.html",
        "--lua-filter",
        "mutate-body-a3.lua",
        "-t",
        "pdf",
        "-o",
        "fig-last.pdf",
    ]);
    assert!(
        fig_last.status.success(),
        "fig-last: {}",
        String::from_utf8_lossy(&fig_last.stderr)
    );
    let fig_last_pdf = std::fs::read(work.path("fig-last.pdf")).expect("read fig-last.pdf");
    assert!(
        String::from_utf8_lossy(&fig_last_pdf).contains("/MediaBox [0 0 419."),
        "mutating figure body A4 to A3 in Lua must still let trailing figcaption A5 win"
    );

    work.write(
        "mutate-cap-a3.lua",
        "function RawInline(el)\n  if el.text:find('A5', 1, true) then el.text = el.text:gsub('A5', 'A3') return el end\nend\n",
    );
    let fig_first = work.run(&[
        "-f",
        "html+raw_html",
        "fig.html",
        "--lua-filter",
        "mutate-cap-a3.lua",
        "-t",
        "pdf",
        "-o",
        "fig-first.pdf",
    ]);
    assert!(
        fig_first.status.success(),
        "fig-first: {}",
        String::from_utf8_lossy(&fig_first.stderr)
    );
    let fig_first_pdf = std::fs::read(work.path("fig-first.pdf")).expect("read fig-first.pdf");
    assert!(
        String::from_utf8_lossy(&fig_first_pdf).contains("/MediaBox [0 0 841."),
        "mutating trailing figcaption A5 to A3 in Lua must apply A3"
    );
}

#[test]
fn lua_filter_reorders_duplicates_and_mutations_match_json_order() {
    let work = Work::new("lua-raw-style-order");
    let lua_cases = [
        (
            "reverse",
            "<p>Body</p><style>@page{size:A4}</style><style>@page{size:A5}</style>",
            "function Pandoc(d) d.blocks[2], d.blocks[3] = d.blocks[3], d.blocks[2] return d end",
            "/MediaBox [0 0 595.",
        ),
        (
            "swap-text",
            "<p>Body</p><style>@page{size:A4}</style><style>@page{size:A5}</style>",
            "function RawBlock(e) if e.text:find('A4', 1, true) then e.text = e.text:gsub('A4', 'A5') else e.text = e.text:gsub('A5', 'A4') end return e end",
            "/MediaBox [0 0 595.",
        ),
        (
            "del-first",
            "<p>Body</p><style>@page{size:A5}</style><style>@page{size:A4}</style><style>@page{size:A5}</style>",
            "function Pandoc(d) table.remove(d.blocks, 2) return d end",
            "/MediaBox [0 0 419.",
        ),
        (
            "mid-dup",
            "<p>Body</p><style>@page{size:A4}</style><style>@page{size:A5}</style>",
            "function Pandoc(d) table.insert(d.blocks, 3, d.blocks[2]) return d end",
            "/MediaBox [0 0 419.",
        ),
        (
            "reverse-with-figure",
            "<figure><p>Body<style>@page{size:A3}</style></p><figcaption>Cap<style>@page{size:letter}</style></figcaption></figure><style>@page{size:A4}</style><style>@page{size:A5}</style>",
            "function Pandoc(d) d.blocks[2], d.blocks[3] = d.blocks[3], d.blocks[2] return d end",
            "/MediaBox [0 0 595.",
        ),
        (
            "mutate-endnote-style",
            "<p>Body<a href=\"#a\" role=\"doc-noteref\">1</a></p><p><style>@page{size:A4}</style>Mid</p><section role=\"doc-endnotes\"><ol><li id=\"a\"><style>@page{size:A5}</style>Note</li></ol></section>",
            "function RawBlock(e) if e.text:find('A5', 1, true) then e.text = e.text:gsub('A5', 'A3') return e end end",
            "/MediaBox [0 0 841.",
        ),
        (
            "del-first-figure-before-natural-figure",
            "<figure><p>Body<style>@page{size:A4}</style></p><figcaption>Cap<style>@page{size:A5}</style></figcaption></figure><figure><figcaption>Cap<style>@page{size:A3}</style></figcaption><p>Body<style>@page{size:A4}</style></p></figure>",
            "function Pandoc(d) table.remove(d.blocks, 1) return d end",
            "/MediaBox [0 0 595.",
        ),
        (
            "swap-reordered-and-natural-figures",
            "<figure><p>Body<style>@page{size:A4}</style></p><figcaption>Cap<style>@page{size:A5}</style></figcaption></figure><figure><figcaption>Cap<style>@page{size:A3}</style></figcaption><p>Body<style>@page{size:A4}</style></p></figure>",
            "function Pandoc(d) d.blocks[1], d.blocks[2] = d.blocks[2], d.blocks[1] return d end",
            "/MediaBox [0 0 419.",
        ),
        (
            "del-first-tfoot-table-before-natural-table",
            "<table><tfoot><tr><td>Cell<style>@page{size:A4}</style></td></tr></tfoot><tbody><tr><td>Cell<style>@page{size:A5}</style></td></tr></tbody></table><table><tbody><tr><td>Cell<style>@page{size:A3}</style></td></tr></tbody><tfoot><tr><td>Cell<style>@page{size:A4}</style></td></tr></tfoot></table>",
            "function Pandoc(d) table.remove(d.blocks, 1) return d end",
            "/MediaBox [0 0 595.",
        ),
    ];

    let mut mismatches = Vec::new();
    for (name, html, lua_src, expected_box) in lua_cases {
        let html_file = format!("lua-{name}.html");
        let lua_file = format!("lua-{name}.lua");
        let pdf_file = format!("lua-{name}.pdf");
        let json_file = format!("lua-{name}.json");
        let json_pdf_file = format!("lua-{name}-json.pdf");
        work.write(&html_file, html);
        work.write(&lua_file, lua_src);

        let direct = work.run(&[
            "-f",
            "html+raw_html",
            &html_file,
            "--lua-filter",
            &lua_file,
            "-t",
            "pdf",
            "-o",
            &pdf_file,
        ]);
        assert!(
            direct.status.success(),
            "lua {name} direct: {}",
            String::from_utf8_lossy(&direct.stderr)
        );
        let direct_pdf = std::fs::read(work.path(&pdf_file)).expect("read direct lua pdf");
        if !String::from_utf8_lossy(&direct_pdf).contains(expected_box) {
            mismatches.push(format!("lua {name} direct: expected {expected_box}"));
        }

        if !matches!(
            name,
            "mutate-endnote-style" | "swap-reordered-and-natural-figures"
        ) {
            let to_json = work.run(&[
                "-f",
                "html+raw_html",
                &html_file,
                "--lua-filter",
                &lua_file,
                "-t",
                "json",
                "-o",
                &json_file,
            ]);
            assert!(
                to_json.status.success(),
                "lua {name} json: {}",
                String::from_utf8_lossy(&to_json.stderr)
            );
            let from_json =
                work.run(&["-f", "json", &json_file, "-t", "pdf", "-o", &json_pdf_file]);
            assert!(
                from_json.status.success(),
                "lua {name} json->pdf: {}",
                String::from_utf8_lossy(&from_json.stderr)
            );
            let json_pdf = std::fs::read(work.path(&json_pdf_file)).expect("read json lua pdf");
            if !String::from_utf8_lossy(&json_pdf).contains(expected_box) {
                mismatches.push(format!("lua {name} json->pdf: expected {expected_box}"));
            }
        }
    }
    assert!(
        mismatches.is_empty(),
        "Lua filter style order mismatches:\n{}",
        mismatches.join("\n")
    );
}

#[test]
fn repeated_context_reuse_keeps_html_style_state_isolated_across_modes_and_errors() {
    use weavon::pipeline::{PipelineOptions, convert_bytes_with_html_styles};
    use weavon::{CompatMode, Context, WriterOptions};

    let mut ctx = Context::pure().with_compat(CompatMode::Native);
    let plain_opts = WriterOptions::default();
    let fig = b"<figure><p>Body<style>@page{size:A4}</style></p><figcaption>Text<style>@page{size:A5}</style></figcaption></figure>";
    let over = format!(
        "<style>{}</style><style>@page{{size:A5}}</style><p>Hi</p>",
        "x".repeat(1 << 20)
    );
    for fmt in ["html", "html+raw_html"] {
        let mut base = PipelineOptions::new(CompatMode::Native, "plain");
        base.from = Some(fmt.into());
        for cycle in 0..30 {
            let mut opt = base.clone();
            let input: &[u8] = match cycle % 6 {
                0 => fig,
                1 | 5 => b"<p>plain</p>",
                2 => b"\xff",
                3 => over.as_bytes(),
                _ => {
                    opt.to = "no-such-writer".into();
                    fig
                }
            };
            let res = convert_bytes_with_html_styles(input, Some("doc.html"), &opt, &mut ctx);
            assert!(
                ctx.html_head_styles().is_empty() && !ctx.html_head_styles_truncated(),
                "{fmt} cycle {cycle}: context retained stale html_head_styles"
            );
            assert_eq!(res.is_err(), matches!(cycle % 6, 2 | 4));
            if let Ok((out, styles, truncated)) = res {
                let pdf = ctx
                    .with_html_head_styles(styles, truncated, |ctx| {
                        weavon_pdf::write_embedded_pdf_from_writer_options(
                            &out.document,
                            &plain_opts,
                            ctx,
                        )
                    })
                    .expect("write embedded pdf");
                assert!(
                    ctx.html_head_styles().is_empty() && !ctx.html_head_styles_truncated(),
                    "{fmt} cycle {cycle}: with_html_head_styles leaked state"
                );
                let pdf_text = String::from_utf8_lossy(&pdf);
                match cycle % 6 {
                    0 => assert!(
                        pdf_text.contains("/MediaBox [0 0 419."),
                        "{fmt} cycle {cycle}: expected A5 for trailing figcaption"
                    ),
                    3 => assert!(
                        pdf_text.contains("/MediaBox [0 0 612 "),
                        "{fmt} cycle {cycle}: expected Letter after 1 MiB CSS cap"
                    ),
                    _ => assert!(
                        pdf_text.contains("/MediaBox [0 0 612 "),
                        "{fmt} cycle {cycle}: expected Letter for plain HTML"
                    ),
                }
            }
        }
    }
}

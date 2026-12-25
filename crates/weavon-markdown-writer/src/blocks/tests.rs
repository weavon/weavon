use weavon_ast::{Block, Inline, Pandoc};
use weavon_core::{Context, Output, WriterOptions, default_extensions};

fn definition(term: &str, text: &str) -> Block {
    Block::DefinitionList(vec![(
        vec![Inline::Str(term.into())],
        vec![vec![Block::Plain(vec![Inline::Str(text.into())])]],
    )])
}

#[test]
fn adjacent_definition_lists_get_a_separator() {
    // `pandoc -f native -t markdown` gives this text for the two lists.
    let doc = Pandoc {
        meta: Default::default(),
        blocks: vec![definition("a", "b"), definition("c", "d")],
    };
    let mut options = WriterOptions::default();
    options.extensions = default_extensions("markdown");
    let writer = crate::writer("markdown");
    let output = writer.map(|w| w.write(&doc, &options, &mut Context::pure()));
    let Some(Ok(Output::Text(text))) = output else {
        unreachable!("the markdown writer gives text")
    };
    assert_eq!(text, "a\n: b\n\n<!-- -->\n\nc\n: d\n");
}

fn write_with(format: &str, input: &str, reference_links: bool) -> String {
    let doc = weavon_ast::json::from_json(input).unwrap_or_default();
    let mut options = WriterOptions::default();
    let (base, changes) = format.split_once('-').unwrap_or((format, ""));
    options.extensions = default_extensions(base);
    for name in changes.split('-').filter(|n| !n.is_empty()) {
        if let Some(extension) = weavon_core::Extension::from_name(name) {
            options.extensions.disable(extension);
        }
    }
    options.reference_links = reference_links;
    let result = crate::writer(base).map(|w| w.write(&doc, &options, &mut Context::pure()));
    let Some(Ok(Output::Text(text))) = result else {
        unreachable!("the writer gives text for {format}")
    };
    crate::without_final_line(text).into_string()
}

#[test]
fn a_table_with_no_form_keeps_its_caption() {
    // `pandoc -f json -t commonmark-raw_html` and `-t plain-grid_tables`.
    let input = r#"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[{"t":"Table","c":[
            ["",[],[]],[null,[{"t":"Plain","c":[{"t":"Str","c":"c"}]}]],
            [[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],
            [[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,
            [{"t":"BulletList","c":[[{"t":"Plain","c":[{"t":"Str","c":"x"}]}]]}]]]]]]],
            [["",[],[]],[]]]}]}"#;
    assert_eq!(
        write_with("commonmark-raw_html", input, false),
        "[TABLE]\n\nc"
    );
    assert_eq!(
        write_with("plain-grid_tables", input, false),
        "[TABLE]\n\n: c"
    );
}

#[test]
fn adjacent_reference_links_keep_their_text() {
    // `pandoc -f json -t markdown --reference-links`.
    let link = |text: &str, url: &str| {
        format!(r#"{{"t":"Link","c":[["",[],[]],[{{"t":"Str","c":"{text}"}}],["{url}",""]]}}"#)
    };
    let input = format!(
        r#"{{"pandoc-api-version":[1,23,1,2],"meta":{{}},"blocks":[{{"t":"Para","c":[{},{}]}}]}}"#,
        link("x", "u"),
        link("y", "v")
    );
    assert_eq!(
        write_with("markdown", &input, true),
        "[x][][y]\n\n  [x]: u\n  [y]: v"
    );
    assert_eq!(
        write_with("markdown-shortcut_reference_links", &input, true),
        "[x][][y][]\n\n  [x]: u\n  [y]: v"
    );
}

#[test]
fn absurd_sizes_do_not_exhaust_memory() {
    // Found by the fuzz target: a column width of 4e30 made a run of
    // dashes larger than the address space.
    let input = r#"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[
            {"t":"Header","c":[9007199254740993,["",[],[]],[{"t":"Str","c":"h"}]]},
            {"t":"OrderedList","c":[[9007199254740993,{"t":"LowerAlpha"},{"t":"Period"}],[[]]]},
            {"t":"Table","c":[["",[],[]],[null,[]],[[{"t":"AlignLeft"},{"t":"ColWidth","c":4e30}]],
             [["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,
             [{"t":"Para","c":[{"t":"Str","c":"c"}]},{"t":"Para","c":[{"t":"Str","c":"d"}]}]]]]]]],
             [["",[],[]],[]]]}]}"#;
    let doc = weavon_ast::json::from_json(input).unwrap_or_default();
    assert_eq!(doc.blocks.len(), 3);
    for format in ["markdown", "gfm", "plain"] {
        let mut options = WriterOptions::default();
        options.extensions = default_extensions(format);
        options.columns = i64::MAX;
        options.tab_stop = i64::MAX;
        let result = crate::writer(format).map(|w| w.write(&doc, &options, &mut Context::pure()));
        let Some(Ok(Output::Text(text))) = result else {
            unreachable!("the writer gives text for {format}")
        };
        assert!(text.len() < 10 * crate::MAX_RUN * 10, "{format}");
    }
}

#[test]
fn section_notes_wait_for_the_next_heading() {
    // `pandoc -f native -t markdown --reference-location=section`.
    let input = r#"{"pandoc-api-version":[1,23,1,2],"meta":{},"blocks":[
            {"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Note","c":[{"t":"Para","c":[{"t":"Str","c":"n"}]}]}]},
            {"t":"Para","c":[{"t":"Str","c":"b"}]},
            {"t":"Header","c":[1,["h",[],[]],[{"t":"Str","c":"H"}]]},
            {"t":"Para","c":[{"t":"Str","c":"c"}]}]}"#;
    let doc = weavon_ast::json::from_json(input).unwrap_or_default();
    let mut options = WriterOptions::default();
    options.extensions = default_extensions("markdown");
    options.reference_location = weavon_core::ReferenceLocation::EndOfSection;
    let result = crate::writer("markdown").map(|w| w.write(&doc, &options, &mut Context::pure()));
    let Some(Ok(Output::Text(text))) = result else {
        unreachable!("the markdown writer gives text")
    };
    assert_eq!(text, "a[^1]\n\nb\n\n[^1]: n\n\n# H\n\nc\n");
}

/// Writes a JSON document in a format with its default extensions.
fn write_json(format: &str, blocks: &str) -> String {
    let input = format!(r#"{{"pandoc-api-version":[1,23,1,2],"meta":{{}},"blocks":{blocks}}}"#);
    let doc = weavon_ast::json::from_json(&input).unwrap_or_default();
    let mut options = WriterOptions::default();
    options.extensions = default_extensions(format);
    let result = crate::writer(format).map(|w| w.write(&doc, &options, &mut Context::pure()));
    let Some(Ok(Output::Text(text))) = result else {
        unreachable!("the writer gives text for {format}")
    };
    crate::without_final_line(text).into_string()
}

#[test]
fn a_fence_info_is_a_known_language_or_the_first_class() {
    let blocks = r#"[{"t":"CodeBlock","c":[["",["emoji","c"],[]],"x"]},{"t":"CodeBlock","c":[["",["foo"],[]],"y"]}]"#;
    assert_eq!(write_json("gfm", blocks), "``` c\nx\n```\n\n```foo\ny\n```");
    assert_eq!(
        write_json("markdown", blocks),
        "``` {.emoji .c}\nx\n```\n\n``` foo\ny\n```"
    );
}

#[test]
fn spaces_in_a_heading_stay() {
    let blocks = r#"[{"t":"Header","c":[2,["",[],[]],[{"t":"Str","c":"a"},{"t":"Space"},{"t":"Space"},{"t":"Str","c":"b"},{"t":"Space"}]]},{"t":"Header","c":[2,["",[],[]],[{"t":"Str","c":":::"},{"t":"Space"},{"t":"Str","c":"b"}]]}]"#;
    assert_eq!(write_json("gfm", blocks), "## a  b \n\n## ::: b");
    assert_eq!(write_json("markdown", blocks), "## a  b \n\n## \\::: b");
}

#[test]
fn styled_spaces_give_the_delimiters() {
    let blocks = r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Strikeout","c":[{"t":"Space"},{"t":"Space"}]},{"t":"Str","c":"b"}]}]"#;
    assert_eq!(write_json("gfm", blocks), "a ~~~~b");
    assert_eq!(write_json("markdown", blocks), "a ~~~~b");
}

#[test]
fn example_lists_use_their_start_number() {
    let blocks = r##"[{"t":"OrderedList","c":[[3,{"t":"Example"},{"t":"Period"}],[[{"t":"Plain","c":[{"t":"Str","c":"a"}]}],[{"t":"Plain","c":[{"t":"Str","c":"b"}]}]]]},{"t":"Para","c":[{"t":"Str","c":"x"}]},{"t":"OrderedList","c":[[1,{"t":"Example"},{"t":"Period"}],[[{"t":"Plain","c":[{"t":"Str","c":"c"}]}]]]},{"t":"OrderedList","c":[[7,{"t":"Example"},{"t":"TwoParens"}],[[{"t":"Para","c":[{"t":"Str","c":"d"}]}]]]}]"##;
    assert_eq!(
        write_json("markdown", blocks),
        "3.  a\n4.  b\n\nx\n\n1.  c\n\n<!-- -->\n\n(7) d"
    );
}

#[test]
fn adjacent_raw_blocks_have_no_blank_line() {
    let blocks = r##"[{"t":"RawBlock","c":["tex","a"]},{"t":"Para","c":[{"t":"Str","c":"b"}]},{"t":"RawBlock","c":["html","<i>"]},{"t":"RawBlock","c":["html","<j>"]},{"t":"Para","c":[{"t":"Str","c":"c"}]}]"##;
    assert_eq!(write_json("markdown", blocks), "a\n\nb\n\n<i>\n<j>\n\nc");
}

#[test]
fn a_fence_follows_the_marker_after_one_space() {
    let blocks = r##"[{"t":"OrderedList","c":[[1,{"t":"Decimal"},{"t":"Period"}],[[{"t":"CodeBlock","c":[["",["py"],[]],"x"]}],[{"t":"Plain","c":[{"t":"Str","c":"b"}]}]]]},{"t":"OrderedList","c":[[1,{"t":"Decimal"},{"t":"Period"}],[[{"t":"CodeBlock","c":[["",[],[]],"x"]}]]]},{"t":"OrderedList","c":[[1,{"t":"Decimal"},{"t":"Period"}],[[{"t":"RawBlock","c":["rst","x"]}]]]},{"t":"OrderedList","c":[[1,{"t":"Decimal"},{"t":"Period"}],[[{"t":"Plain","c":[{"t":"Str","c":"a"}]}],[{"t":"CodeBlock","c":[["",["py"],[]],"x"]}]]]}]"##;
    assert_eq!(
        write_json("markdown", blocks),
        "1. ``` py\n   x\n   ```\n\n2.  b\n\n<!-- -->\n\n1.     x\n\n<!-- -->\n\n1.  ```{=rst}\n    x\n    ```\n\n<!-- -->\n\n1.  a\n\n2. ``` py\n   x\n   ```"
    );
}

#[test]
fn alphabetic_numbers_wrap_after_z() {
    let blocks = r##"[{"t":"OrderedList","c":[[26,{"t":"LowerAlpha"},{"t":"Period"}],[[{"t":"Plain","c":[{"t":"Str","c":"a"}]}],[{"t":"Plain","c":[{"t":"Str","c":"b"}]}]]]}]"##;
    assert_eq!(write_json("markdown", blocks), "z.  a\na.  b");
}

#[test]
fn a_line_break_in_a_commonmark_heading() {
    let blocks = r##"[{"t":"Header","c":[4,["",[],[]],[{"t":"Str","c":"a"},{"t":"LineBreak"},{"t":"Str","c":"b"}]]},{"t":"Header","c":[1,["",[],[]],[{"t":"Str","c":"c"},{"t":"LineBreak"},{"t":"Str","c":"dd"}]]}]"##;
    assert_eq!(write_json("gfm", blocks), "#### a b\n\nc\\\ndd\n==");
}
/// Writes JSON blocks in a format with extension changes, with the
/// reference options of a command line.
fn write_spec(format: &str, args: &[&str], blocks: &str) -> String {
    let input = format!(r#"{{"pandoc-api-version":[1,23,1,2],"meta":{{}},"blocks":{blocks}}}"#);
    let doc = weavon_ast::json::from_json(&input).unwrap_or_default();
    let spec = weavon_core::FormatSpec::parse(format);
    let mut options = WriterOptions::default();
    options.extensions = spec.extensions().unwrap_or_else(|_| unreachable!());
    for arg in args {
        match *arg {
            "--reference-links" => options.reference_links = true,
            "--reference-location=block" => {
                options.reference_location = weavon_core::ReferenceLocation::EndOfBlock;
            }
            _ => unreachable!("{arg}"),
        }
    }
    let result = crate::writer(&spec.name).map(|w| w.write(&doc, &options, &mut Context::pure()));
    let Some(Ok(Output::Text(text))) = result else {
        unreachable!("the writer gives text for {format}")
    };
    crate::without_final_line(text).into_string()
}

/// The paragraphs of a link case: each one a list of (text, URL).
type Paragraphs<'a> = &'a [&'a [(&'a str, &'a str)]];

/// JSON blocks: one paragraph of links for each list of (text, URL).
fn link_paragraphs(paragraphs: Paragraphs<'_>) -> String {
    let paragraphs: Vec<String> = paragraphs
        .iter()
        .map(|links| {
            let links: Vec<String> = links
                .iter()
                .map(|(text, url)| {
                    format!(
                        r#"{{"t":"Link","c":[["",[],[]],[{{"t":"Str","c":{}}}],[{},""]]}}"#,
                        serde_json::to_string(text).unwrap_or_default(),
                        serde_json::to_string(url).unwrap_or_default()
                    )
                })
                .collect();
            format!(
                r#"{{"t":"Para","c":[{}]}}"#,
                links.join(r#",{"t":"Space"},"#)
            )
        })
        .collect();
    format!("[{}]", paragraphs.join(","))
}

/// `pandoc -f json -t markdown --reference-links` (<!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->): labels
/// that differ only in white space are one label, and a target that
/// had the numbered label `N` in an earlier block gets `xN`.
#[test]
fn reference_labels_follow_pandoc_across_blocks() {
    let block = ["--reference-links", "--reference-location=block"];
    let cases: [(&[&str], Paragraphs<'_>, &str); 6] = [
        (
            &["--reference-links"],
            &[&[("A B", "a"), ("A  B", "b"), ("a b", "c")]],
            "[A B][] [A  B][1] [a b][2]\n\n  [A B]: a\n  [1]: b\n  [2]: c",
        ),
        (
            &["--reference-links"],
            &[&[("A\u{a0}B", "a"), ("A B", "b"), ("A\tB", "a")]],
            "[A\u{a0}B][] [A B][1] [A\tB]\n\n  [A\u{a0}B]: a\n  [1]: b",
        ),
        (
            &block,
            &[&[("x", "a"), ("x", "b")], &[("x", "b")]],
            "[x][] [x][1]\n\n  [x]: a\n  [1]: b\n\n[x][x1]\n\n  [x1]: b",
        ),
        (
            &block,
            &[
                &[("x", "a"), ("x", "b")],
                &[("x", "a"), ("x", "b"), ("x", "c")],
            ],
            "[x][] [x][1]\n\n  [x]: a\n  [1]: b\n\n[x][] [x][x1] [x][2]\n\n  [x]: a\n  [x1]: b\n  [2]: c",
        ),
        (
            &block,
            &[&[("x", "a")], &[("x", "b")], &[("x", "a")], &[("x", "c")]],
            "[x]\n\n  [x]: a\n\n[x][1]\n\n  [1]: b\n\n[x]\n\n  [x]: a\n\n[x][2]\n\n  [2]: c",
        ),
        (
            &block,
            &[&[("1", "q"), ("x", "a"), ("x", "b")], &[("x", "b")]],
            "[1][] [x][] [x][2]\n\n  [1]: q\n  [x]: a\n  [2]: b\n\n[x][x2]\n\n  [x2]: b",
        ),
    ];
    for (args, paragraphs, expected) in cases {
        let json = link_paragraphs(paragraphs);
        let text = write_spec("markdown", args, &json);
        assert_eq!(text.trim_end(), expected, "{json}");
    }
}

/// `pandoc -t commonmark --syntax-definition=tiny.xml` for
/// `![x](p){#i} y`: the HTML form of the image needs no file read.
#[test]
fn the_html_form_works_with_syntax_definitions() {
    const TINY: &str = r#"<language name="Tiny" extensions="*.tiny"><highlighting>
<contexts><context name="Normal" attribute="Normal Text"/></contexts>
<itemDatas><itemData name="Normal Text" defStyleNum="dsNormal"/></itemDatas>
</highlighting></language>"#;
    let blocks = r#"[{"t":"Para","c":[{"t":"Image","c":[["i",[],[]],[{"t":"Str","c":"x"}],["p",""]]},{"t":"Space"},{"t":"Str","c":"y"}]}]"#;
    let input = format!(r#"{{"pandoc-api-version":[1,23,1,2],"meta":{{}},"blocks":{blocks}}}"#);
    let doc = weavon_ast::json::from_json(&input).unwrap_or_default();
    let mut options = WriterOptions::default();
    options.extensions = weavon_core::default_extensions("commonmark");
    options.syntax_definitions = vec![weavon_core::LoadedFile {
        path: "/dev/stdin".into(),
        bytes: TINY.as_bytes().into(),
    }];
    let result = crate::writer("commonmark").map(|w| w.write(&doc, &options, &mut Context::pure()));
    let Some(Ok(Output::Text(text))) = result else {
        panic!("no text: {result:?}");
    };
    assert_eq!(text, "<img src=\"p\" id=\"i\" alt=\"x\" /> y\n");
}

/// The cases below are what `pandoc -f json -t FORMAT ARGS` gave (<!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->).
/// `tools/json_cases_probe.py` runs them again.
type Case = (
    &'static str,
    &'static [&'static str],
    &'static str,
    &'static str,
);

fn check(cases: &[Case]) {
    for (format, args, blocks, expected) in cases {
        assert_eq!(
            write_spec(format, args, blocks),
            *expected,
            "{format} {args:?} {blocks}"
        );
    }
}

#[test]
fn plain_figures_end_with_a_blank_line() {
    check(&[
        (
            "plain",
            &[][..],
            r#"[{"t":"Figure","c":[["f",[],[]],[null,[{"t":"Plain","c":[{"t":"Str","c":"Cap"}]}]],[{"t":"Plain","c":[{"t":"Image","c":[["",[],[]],[{"t":"Str","c":"alt"}],["p",""]]}]}]]},{"t":"Para","c":[{"t":"Str","c":"Next"}]}]"#,
            "[alt]\n\nNext",
        ),
        (
            "plain",
            &[][..],
            r#"[{"t":"Figure","c":[["",[],[]],[null,[{"t":"Plain","c":[{"t":"Str","c":"Cap"}]}]],[{"t":"Plain","c":[{"t":"Image","c":[["",[],[]],[{"t":"Str","c":"alt"}],["p","fig:T"]]}]}]]},{"t":"Para","c":[{"t":"Str","c":"Next"}]}]"#,
            "[Cap]\n\nNext",
        ),
        (
            "plain",
            &[][..],
            r#"[{"t":"Figure","c":[["",["c"],[]],[null,[{"t":"Plain","c":[{"t":"Str","c":"Cap"}]}]],[{"t":"Plain","c":[{"t":"Image","c":[["",[],[]],[{"t":"Str","c":"alt"}],["p",""]]}]}]]},{"t":"Para","c":[{"t":"Str","c":"Next"}]}]"#,
            "[alt]\n\nNext",
        ),
        (
            "plain",
            &[][..],
            r#"[{"t":"Figure","c":[["",[],[]],[null,[{"t":"Plain","c":[{"t":"Str","c":"Cap"}]}]],[{"t":"Plain","c":[{"t":"Image","c":[["",["w"],[]],[{"t":"Str","c":"alt"}],["p",""]]}]}]]},{"t":"Para","c":[{"t":"Str","c":"Next"}]}]"#,
            "[alt]\n\nNext",
        ),
        (
            "plain",
            &[][..],
            r#"[{"t":"BulletList","c":[[{"t":"Figure","c":[["",[],[]],[null,[{"t":"Plain","c":[{"t":"Str","c":"Cap"}]}]],[{"t":"Plain","c":[{"t":"Image","c":[["",[],[]],[{"t":"Str","c":"alt"}],["p",""]]}]}]]}],[{"t":"Plain","c":[{"t":"Str","c":"b"}]}]]}]"#,
            "- [Cap]\n\n- b",
        ),
        (
            "plain",
            &[][..],
            r#"[{"t":"Figure","c":[["",[],[]],[null,[]],[{"t":"Plain","c":[{"t":"Image","c":[["",[],[]],[{"t":"Str","c":"alt"}],["p",""]]}]}]]},{"t":"Para","c":[{"t":"Str","c":"Next"}]}]"#,
            "[]\n\nNext",
        ),
        (
            "plain-implicit_figures",
            &[][..],
            r#"[{"t":"Figure","c":[["",[],[]],[null,[{"t":"Plain","c":[{"t":"Str","c":"Cap"}]}]],[{"t":"Plain","c":[{"t":"Image","c":[["",[],[]],[{"t":"Str","c":"alt"}],["p",""]]}]}]]},{"t":"Para","c":[{"t":"Str","c":"Next"}]}]"#,
            "[alt]\n\nCap\n\nNext",
        ),
        (
            "plain-implicit_figures",
            &[][..],
            r#"[{"t":"Figure","c":[["",[],[]],[null,[{"t":"Para","c":[{"t":"Str","c":"C1"}]},{"t":"Para","c":[{"t":"Str","c":"C2"}]}]],[{"t":"Para","c":[{"t":"Str","c":"x"}]},{"t":"Para","c":[{"t":"Str","c":"y"}]}]]},{"t":"Para","c":[{"t":"Str","c":"Next"}]}]"#,
            "x\n\ny\n\nC1\n\nC2\n\nNext",
        ),
        (
            "plain-implicit_figures",
            &[][..],
            r#"[{"t":"BulletList","c":[[{"t":"Figure","c":[["",[],[]],[null,[{"t":"Plain","c":[{"t":"Str","c":"Cap"}]}]],[{"t":"Plain","c":[{"t":"Image","c":[["",[],[]],[{"t":"Str","c":"alt"}],["p",""]]}]}]]}],[{"t":"Plain","c":[{"t":"Str","c":"b"}]}]]}]"#,
            "- [alt]\n  Cap\n\n- b",
        ),
    ]);
}

#[test]
fn reference_links_reuse_the_labels_of_pandoc() {
    check(&[
        (
            "markdown",
            &["--reference-links"][..],
            r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a"}],["u",""]]},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"b"}],["u",""]]}]}]"#,
            "[a][] [b][a]\n\n  [a]: u",
        ),
        (
            "gfm",
            &["--reference-links"][..],
            r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a"}],["u",""]]},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"b"}],["u",""]]}]}]"#,
            "[a][] [b][a]\n\n  [a]: u",
        ),
        (
            "plain",
            &["--reference-links"][..],
            r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a"}],["u",""]]},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"b"}],["u",""]]}]}]"#,
            "a b\n\n  [a]: u",
        ),
        (
            "markdown",
            &["--reference-links"][..],
            r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a"}],["u",""]]},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"A"}],["u",""]]}]}]"#,
            "[a][] [A]\n\n  [a]: u",
        ),
        (
            "markdown",
            &["--reference-links"][..],
            r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a"}],["u",""]]},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"b"}],["u","T"]]}]}]"#,
            "[a][] [b]\n\n  [a]: u\n  [b]: u \"T\"",
        ),
        (
            "markdown",
            &["--reference-links"][..],
            r#"[{"t":"Para","c":[{"t":"Link","c":[["",["c"],[]],[{"t":"Str","c":"a"}],["u",""]]},{"t":"Space"},{"t":"Link","c":[["",["c"],[]],[{"t":"Str","c":"b"}],["u",""]]}]}]"#,
            "[a][] [b][a]\n\n  [a]: u {.c}",
        ),
        (
            "gfm",
            &["--reference-links"][..],
            r#"[{"t":"Para","c":[{"t":"Link","c":[["",["c"],[]],[{"t":"Str","c":"a"}],["u",""]]},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"b"}],["u",""]]}]}]"#,
            "[a][] [b]\n\n  [a]: u\n  [b]: u",
        ),
        (
            "markdown",
            &["--reference-links"][..],
            r#"[{"t":"Para","c":[{"t":"Image","c":[["",[],[]],[{"t":"Str","c":"a"}],["u",""]]},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"b"}],["u",""]]}]}]"#,
            "![a] [b][a]\n\n  [a]: u",
        ),
        (
            "markdown",
            &["--reference-links"][..],
            r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a"}],["u",""]]},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a"}],["v",""]]},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"b"}],["v",""]]}]}]"#,
            "[a][] [a][1] [b][1]\n\n  [a]: u\n  [1]: v",
        ),
        (
            "markdown",
            &["--reference-links"][..],
            r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"b"}],["u",""]]},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a"}],["u",""]]},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"b"}],["v",""]]}]}]"#,
            "[b][] [a][b] [b][1]\n\n  [b]: u\n  [1]: v",
        ),
        (
            "markdown",
            &["--reference-links"][..],
            r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a"}],["u",""]]},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"A"}],["v",""]]}]}]"#,
            "[a][] [A][1]\n\n  [a]: u\n  [1]: v",
        ),
        (
            "markdown",
            &["--reference-links"][..],
            r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"2"}],["q",""]]},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a"}],["u",""]]},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a"}],["v",""]]},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a"}],["w",""]]},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"1"}],["v",""]]},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"1"}],["r",""]]}]}]"#,
            "[2][] [a][] [a][1] [a][3] [1][] [1]\n\n  [2]: q\n  [a]: u\n  [1]: v\n  [3]: w\n  [1]: r",
        ),
        (
            "markdown",
            &["--reference-links"][..],
            r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"[a]"}],["u",""]]},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a]"}],["v",""]]},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"[x]"}],["w",""]]}]}]"#,
            "[\\[a\\]][1] [a\\]][2] [\\[x\\]][3]\n\n  [1]: u\n  [2]: v\n  [3]: w",
        ),
        (
            "plain",
            &["--reference-links"][..],
            r#"[{"t":"Para","c":[{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"[a]"}],["u",""]]},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Image","c":[["",[],[]],[{"t":"Str","c":"i"}],["p",""]]}],["v",""]]}]}]"#,
            "[a] [i]\n\n  [[a]]: u\n  [i]: p\n  [1]: v",
        ),
        (
            "markdown",
            &["--reference-links", "--reference-location=block"][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"P1"},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a"}],["u",""]]}]},{"t":"Para","c":[{"t":"Str","c":"P2"},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"b"}],["u",""]]}]}]"#,
            "P1 [a]\n\n  [a]: u\n\nP2 [b]\n\n  [b]: u",
        ),
        (
            "markdown",
            &["--reference-links", "--reference-location=block"][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"P1"},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a"}],["u",""]]}]},{"t":"Para","c":[{"t":"Str","c":"P2"},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a"}],["u",""]]}]}]"#,
            "P1 [a]\n\n  [a]: u\n\nP2 [a]\n\n  [a]: u",
        ),
        (
            "markdown",
            &["--reference-links", "--reference-location=block"][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"P1"},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a"}],["u",""]]}]},{"t":"Para","c":[{"t":"Str","c":"P2"},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"A"}],["u",""]]}]}]"#,
            "P1 [a]\n\n  [a]: u\n\nP2 [A]\n\n  [A]: u",
        ),
        (
            "markdown",
            &["--reference-links", "--reference-location=block"][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"P1"},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a"}],["u",""]]}]},{"t":"Para","c":[{"t":"Str","c":"P2"},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a"}],["v",""]]}]}]"#,
            "P1 [a]\n\n  [a]: u\n\nP2 [a][1]\n\n  [1]: v",
        ),
        (
            "markdown",
            &["--reference-links", "--reference-location=block"][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"P1"},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a"}],["u",""]]}]},{"t":"Para","c":[{"t":"Str","c":"P2"},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"a"}],["u",""]]},{"t":"Space"},{"t":"Link","c":[["",[],[]],[{"t":"Str","c":"A"}],["u",""]]}]}]"#,
            "P1 [a]\n\n  [a]: u\n\nP2 [a][] [A]\n\n  [a]: u",
        ),
    ]);
}

#[test]
fn math_before_a_digit_takes_a_comment() {
    check(&[
        (
            "markdown",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Str","c":"2"}]}]"#,
            "a$x$`<!-- -->`{=html}2",
        ),
        (
            "markdown",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"DisplayMath"},"x"]},{"t":"Str","c":"2"}]}]"#,
            "a$$x$$`<!-- -->`{=html}2",
        ),
        (
            "markdown",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Str","c":""},{"t":"Str","c":"a"}]}]"#,
            "a$x$`<!-- -->`{=html}a",
        ),
        (
            "markdown",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Str","c":"a"}]}]"#,
            "a$x$a",
        ),
        (
            "markdown",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Space"},{"t":"Str","c":"2"}]}]"#,
            "a$x$ 2",
        ),
        (
            "markdown-raw_attribute",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Str","c":"2"}]}]"#,
            "a$x$<!-- -->2",
        ),
        (
            "markdown-raw_attribute",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"DisplayMath"},"x"]},{"t":"Str","c":"2"}]}]"#,
            "a$$x$$<!-- -->2",
        ),
        (
            "markdown-raw_attribute",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Str","c":""},{"t":"Str","c":"a"}]}]"#,
            "a$x$<!-- -->a",
        ),
        (
            "markdown-raw_attribute",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Str","c":"a"}]}]"#,
            "a$x$a",
        ),
        (
            "markdown-raw_attribute",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Space"},{"t":"Str","c":"2"}]}]"#,
            "a$x$ 2",
        ),
        (
            "markdown-raw_html-raw_attribute",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Str","c":"2"}]}]"#,
            "a$x$2",
        ),
        (
            "markdown-raw_html-raw_attribute",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"DisplayMath"},"x"]},{"t":"Str","c":"2"}]}]"#,
            "a$$x$$2",
        ),
        (
            "markdown-raw_html-raw_attribute",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Str","c":""},{"t":"Str","c":"a"}]}]"#,
            "a$x$a",
        ),
        (
            "markdown-raw_html-raw_attribute",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Str","c":"a"}]}]"#,
            "a$x$a",
        ),
        (
            "markdown-raw_html-raw_attribute",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Space"},{"t":"Str","c":"2"}]}]"#,
            "a$x$ 2",
        ),
        (
            "gfm",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Str","c":"2"}]}]"#,
            "a$`x`$<!-- -->2",
        ),
        (
            "gfm",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"DisplayMath"},"x"]},{"t":"Str","c":"2"}]}]"#,
            "a\n``` math\nx\n```\n<!-- -->2",
        ),
        (
            "gfm",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Str","c":""},{"t":"Str","c":"a"}]}]"#,
            "a$`x`$<!-- -->a",
        ),
        (
            "gfm",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Str","c":"a"}]}]"#,
            "a$`x`$a",
        ),
        (
            "gfm",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Space"},{"t":"Str","c":"2"}]}]"#,
            "a$`x`$ 2",
        ),
        (
            "gfm-raw_html",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Str","c":"2"}]}]"#,
            "a$`x`$2",
        ),
        (
            "gfm-raw_html",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"DisplayMath"},"x"]},{"t":"Str","c":"2"}]}]"#,
            "a\n``` math\nx\n```\n2",
        ),
        (
            "gfm-raw_html",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Str","c":""},{"t":"Str","c":"a"}]}]"#,
            "a$`x`$a",
        ),
        (
            "gfm-raw_html",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Str","c":"a"}]}]"#,
            "a$`x`$a",
        ),
        (
            "gfm-raw_html",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Space"},{"t":"Str","c":"2"}]}]"#,
            "a$`x`$ 2",
        ),
        (
            "plain",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Str","c":"2"}]}]"#,
            "ax2",
        ),
        (
            "plain",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"DisplayMath"},"x"]},{"t":"Str","c":"2"}]}]"#,
            "a\nx\n2",
        ),
        (
            "plain",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Str","c":""},{"t":"Str","c":"a"}]}]"#,
            "axa",
        ),
        (
            "plain",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Str","c":"a"}]}]"#,
            "axa",
        ),
        (
            "plain",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Space"},{"t":"Str","c":"2"}]}]"#,
            "ax 2",
        ),
        (
            "plain+raw_html",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Str","c":"2"}]}]"#,
            "ax<!-- -->2",
        ),
        (
            "plain+raw_html",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"DisplayMath"},"x"]},{"t":"Str","c":"2"}]}]"#,
            "a\nx\n<!-- -->2",
        ),
        (
            "plain+raw_html",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Str","c":""},{"t":"Str","c":"a"}]}]"#,
            "ax<!-- -->a",
        ),
        (
            "plain+raw_html",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Str","c":"a"}]}]"#,
            "axa",
        ),
        (
            "plain+raw_html",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Space"},{"t":"Str","c":"2"}]}]"#,
            "ax 2",
        ),
        (
            "plain+raw_attribute",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Str","c":"2"}]}]"#,
            "ax`<!-- -->`{=html}2",
        ),
        (
            "plain+raw_attribute",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"DisplayMath"},"x"]},{"t":"Str","c":"2"}]}]"#,
            "a\nx\n`<!-- -->`{=html}2",
        ),
        (
            "plain+raw_attribute",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Str","c":""},{"t":"Str","c":"a"}]}]"#,
            "ax`<!-- -->`{=html}a",
        ),
        (
            "plain+raw_attribute",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Str","c":"a"}]}]"#,
            "axa",
        ),
        (
            "plain+raw_attribute",
            &[][..],
            r#"[{"t":"Para","c":[{"t":"Str","c":"a"},{"t":"Math","c":[{"t":"InlineMath"},"x"]},{"t":"Space"},{"t":"Str","c":"2"}]}]"#,
            "ax 2",
        ),
    ]);
}

#[test]
fn caption_blocks_become_lines() {
    check(&[
        (
            "markdown",
            &[][..],
            r##"[{"t":"Table","c":[["",[],[]],[null,[{"t":"Para","c":[{"t":"Str","c":"a"}]},{"t":"CodeBlock","c":[["",["py"],[]],"c\nd"]},{"t":"Para","c":[{"t":"Str","c":"b"}]}]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Plain","c":[{"t":"Str","c":"x"}]}]]]]]]],[["",[],[]],[]]]},{"t":"Para","c":[{"t":"Str","c":"after"}]}]"##,
            "  ---\n  x\n  ---\n\n  : a\\\n  `c\n  d`{.py}\\\n  b\n\nafter",
        ),
        (
            "plain",
            &[][..],
            r##"[{"t":"Table","c":[["",[],[]],[null,[{"t":"Para","c":[{"t":"Str","c":"a"}]},{"t":"CodeBlock","c":[["",["py"],[]],"c\nd"]},{"t":"Para","c":[{"t":"Str","c":"b"}]}]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Plain","c":[{"t":"Str","c":"x"}]}]]]]]]],[["",[],[]],[]]]},{"t":"Para","c":[{"t":"Str","c":"after"}]}]"##,
            "  ---\n  x\n  ---\n\n  : a\n  c\n  d\n  b\n\nafter",
        ),
        (
            "markdown",
            &[][..],
            r##"[{"t":"Figure","c":[["",[],[]],[null,[{"t":"Para","c":[{"t":"Str","c":"a"}]},{"t":"CodeBlock","c":[["",["py"],[]],"c\nd"]},{"t":"Para","c":[{"t":"Str","c":"b"}]}]],[{"t":"Plain","c":[{"t":"Image","c":[["",[],[]],[{"t":"Str","c":"a b"}],["p",""]]}]}]]},{"t":"Para","c":[{"t":"Str","c":"after"}]}]"##,
            "![a\\\n`c\nd`{.py}\\\nb](p){alt=\"a b\"}\n\nafter",
        ),
        (
            "markdown",
            &[][..],
            r##"[{"t":"Table","c":[["",[],[]],[null,[{"t":"Para","c":[{"t":"Str","c":"a"}]},{"t":"HorizontalRule"},{"t":"Para","c":[{"t":"Str","c":"b"}]}]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Plain","c":[{"t":"Str","c":"x"}]}]]]]]]],[["",[],[]],[]]]},{"t":"Para","c":[{"t":"Str","c":"after"}]}]"##,
            "  ---\n  x\n  ---\n\n  : a\\\n  \\\n  b\n\nafter",
        ),
        (
            "plain",
            &[][..],
            r##"[{"t":"Table","c":[["",[],[]],[null,[{"t":"Para","c":[{"t":"Str","c":"a"}]},{"t":"HorizontalRule"},{"t":"Para","c":[{"t":"Str","c":"b"}]}]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Plain","c":[{"t":"Str","c":"x"}]}]]]]]]],[["",[],[]],[]]]},{"t":"Para","c":[{"t":"Str","c":"after"}]}]"##,
            "  ---\n  x\n  ---\n\n  : a\n  b\n\nafter",
        ),
        (
            "markdown",
            &[][..],
            r##"[{"t":"Figure","c":[["",[],[]],[null,[{"t":"Para","c":[{"t":"Str","c":"a"}]},{"t":"HorizontalRule"},{"t":"Para","c":[{"t":"Str","c":"b"}]}]],[{"t":"Plain","c":[{"t":"Image","c":[["",[],[]],[{"t":"Str","c":"a b"}],["p",""]]}]}]]},{"t":"Para","c":[{"t":"Str","c":"after"}]}]"##,
            "![a\\\n\\\nb](p){alt=\"a b\"}\n\nafter",
        ),
        (
            "markdown",
            &[][..],
            r##"[{"t":"Table","c":[["",[],[]],[null,[{"t":"HorizontalRule"}]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Plain","c":[{"t":"Str","c":"x"}]}]]]]]]],[["",[],[]],[]]]},{"t":"Para","c":[{"t":"Str","c":"after"}]}]"##,
            "  ---\n  x\n  ---\n\nafter",
        ),
        (
            "plain",
            &[][..],
            r##"[{"t":"Table","c":[["",[],[]],[null,[{"t":"HorizontalRule"}]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Plain","c":[{"t":"Str","c":"x"}]}]]]]]]],[["",[],[]],[]]]},{"t":"Para","c":[{"t":"Str","c":"after"}]}]"##,
            "  ---\n  x\n  ---\n\nafter",
        ),
        (
            "markdown",
            &[][..],
            r##"[{"t":"Figure","c":[["",[],[]],[null,[{"t":"HorizontalRule"}]],[{"t":"Plain","c":[{"t":"Image","c":[["",[],[]],[{"t":"Str","c":"a b"}],["p",""]]}]}]]},{"t":"Para","c":[{"t":"Str","c":"after"}]}]"##,
            "![](p){alt=\"a b\"}\n\nafter",
        ),
        (
            "markdown",
            &[][..],
            r##"[{"t":"Table","c":[["",[],[]],[null,[{"t":"BlockQuote","c":[{"t":"Para","c":[{"t":"Str","c":"q1"}]},{"t":"Para","c":[{"t":"Str","c":"q2"}]}]},{"t":"Para","c":[{"t":"Str","c":"b"}]}]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Plain","c":[{"t":"Str","c":"x"}]}]]]]]]],[["",[],[]],[]]]},{"t":"Para","c":[{"t":"Str","c":"after"}]}]"##,
            "  ---\n  x\n  ---\n\n  : q1\\\n  q2\\\n  b\n\nafter",
        ),
        (
            "plain",
            &[][..],
            r##"[{"t":"Table","c":[["",[],[]],[null,[{"t":"BlockQuote","c":[{"t":"Para","c":[{"t":"Str","c":"q1"}]},{"t":"Para","c":[{"t":"Str","c":"q2"}]}]},{"t":"Para","c":[{"t":"Str","c":"b"}]}]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Plain","c":[{"t":"Str","c":"x"}]}]]]]]]],[["",[],[]],[]]]},{"t":"Para","c":[{"t":"Str","c":"after"}]}]"##,
            "  ---\n  x\n  ---\n\n  : q1\n  q2\n  b\n\nafter",
        ),
        (
            "markdown",
            &[][..],
            r##"[{"t":"Figure","c":[["",[],[]],[null,[{"t":"BlockQuote","c":[{"t":"Para","c":[{"t":"Str","c":"q1"}]},{"t":"Para","c":[{"t":"Str","c":"q2"}]}]},{"t":"Para","c":[{"t":"Str","c":"b"}]}]],[{"t":"Plain","c":[{"t":"Image","c":[["",[],[]],[{"t":"Str","c":"a b"}],["p",""]]}]}]]},{"t":"Para","c":[{"t":"Str","c":"after"}]}]"##,
            "![q1\\\nq2\\\nb](p){alt=\"a b\"}\n\nafter",
        ),
        (
            "markdown",
            &[][..],
            r##"[{"t":"Table","c":[["",[],[]],[null,[{"t":"BulletList","c":[[{"t":"Plain","c":[{"t":"Str","c":"a"}]}],[{"t":"Para","c":[{"t":"Str","c":"a2"}]},{"t":"Para","c":[{"t":"Str","c":"a3"}]}]]},{"t":"Para","c":[{"t":"Str","c":"b"}]}]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Plain","c":[{"t":"Str","c":"x"}]}]]]]]]],[["",[],[]],[]]]},{"t":"Para","c":[{"t":"Str","c":"after"}]}]"##,
            "  ---\n  x\n  ---\n\n  : aa2\\\n  a3\\\n  b\n\nafter",
        ),
        (
            "plain",
            &[][..],
            r##"[{"t":"Table","c":[["",[],[]],[null,[{"t":"BulletList","c":[[{"t":"Plain","c":[{"t":"Str","c":"a"}]}],[{"t":"Para","c":[{"t":"Str","c":"a2"}]},{"t":"Para","c":[{"t":"Str","c":"a3"}]}]]},{"t":"Para","c":[{"t":"Str","c":"b"}]}]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Plain","c":[{"t":"Str","c":"x"}]}]]]]]]],[["",[],[]],[]]]},{"t":"Para","c":[{"t":"Str","c":"after"}]}]"##,
            "  ---\n  x\n  ---\n\n  : aa2\n  a3\n  b\n\nafter",
        ),
        (
            "markdown",
            &[][..],
            r##"[{"t":"Figure","c":[["",[],[]],[null,[{"t":"BulletList","c":[[{"t":"Plain","c":[{"t":"Str","c":"a"}]}],[{"t":"Para","c":[{"t":"Str","c":"a2"}]},{"t":"Para","c":[{"t":"Str","c":"a3"}]}]]},{"t":"Para","c":[{"t":"Str","c":"b"}]}]],[{"t":"Plain","c":[{"t":"Image","c":[["",[],[]],[{"t":"Str","c":"a b"}],["p",""]]}]}]]},{"t":"Para","c":[{"t":"Str","c":"after"}]}]"##,
            "![aa2\\\na3\\\nb](p){alt=\"a b\"}\n\nafter",
        ),
        (
            "markdown",
            &[][..],
            r##"[{"t":"Table","c":[["",[],[]],[null,[{"t":"DefinitionList","c":[[[{"t":"Str","c":"t"}],[[{"t":"Plain","c":[{"t":"Str","c":"d"}]}],[{"t":"Para","c":[{"t":"Str","c":"e"}]}]]],[[{"t":"Str","c":"u"}],[[{"t":"Plain","c":[{"t":"Str","c":"f"}]}]]]]}]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Plain","c":[{"t":"Str","c":"x"}]}]]]]]]],[["",[],[]],[]]]},{"t":"Para","c":[{"t":"Str","c":"after"}]}]"##,
            "  ---\n  x\n  ---\n\n  : t: deu: f\n\nafter",
        ),
        (
            "plain",
            &[][..],
            r##"[{"t":"Table","c":[["",[],[]],[null,[{"t":"DefinitionList","c":[[[{"t":"Str","c":"t"}],[[{"t":"Plain","c":[{"t":"Str","c":"d"}]}],[{"t":"Para","c":[{"t":"Str","c":"e"}]}]]],[[{"t":"Str","c":"u"}],[[{"t":"Plain","c":[{"t":"Str","c":"f"}]}]]]]}]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Plain","c":[{"t":"Str","c":"x"}]}]]]]]]],[["",[],[]],[]]]},{"t":"Para","c":[{"t":"Str","c":"after"}]}]"##,
            "  ---\n  x\n  ---\n\n  : t: deu: f\n\nafter",
        ),
        (
            "markdown",
            &[][..],
            r##"[{"t":"Figure","c":[["",[],[]],[null,[{"t":"DefinitionList","c":[[[{"t":"Str","c":"t"}],[[{"t":"Plain","c":[{"t":"Str","c":"d"}]}],[{"t":"Para","c":[{"t":"Str","c":"e"}]}]]],[[{"t":"Str","c":"u"}],[[{"t":"Plain","c":[{"t":"Str","c":"f"}]}]]]]}]],[{"t":"Plain","c":[{"t":"Image","c":[["",[],[]],[{"t":"Str","c":"a b"}],["p",""]]}]}]]},{"t":"Para","c":[{"t":"Str","c":"after"}]}]"##,
            "![t: deu: f](p){alt=\"a b\"}\n\nafter",
        ),
        (
            "markdown",
            &[][..],
            r##"[{"t":"Table","c":[["",[],[]],[null,[{"t":"LineBlock","c":[[{"t":"Str","c":"l1"}],[{"t":"Str","c":"l2"}]]},{"t":"Para","c":[{"t":"Str","c":"b"}]}]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Plain","c":[{"t":"Str","c":"x"}]}]]]]]]],[["",[],[]],[]]]},{"t":"Para","c":[{"t":"Str","c":"after"}]}]"##,
            "  ---\n  x\n  ---\n\n  : l1\\\n  l2\\\n  b\n\nafter",
        ),
        (
            "plain",
            &[][..],
            r##"[{"t":"Table","c":[["",[],[]],[null,[{"t":"LineBlock","c":[[{"t":"Str","c":"l1"}],[{"t":"Str","c":"l2"}]]},{"t":"Para","c":[{"t":"Str","c":"b"}]}]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Plain","c":[{"t":"Str","c":"x"}]}]]]]]]],[["",[],[]],[]]]},{"t":"Para","c":[{"t":"Str","c":"after"}]}]"##,
            "  ---\n  x\n  ---\n\n  : l1\n  l2\n  b\n\nafter",
        ),
        (
            "markdown",
            &[][..],
            r##"[{"t":"Figure","c":[["",[],[]],[null,[{"t":"LineBlock","c":[[{"t":"Str","c":"l1"}],[{"t":"Str","c":"l2"}]]},{"t":"Para","c":[{"t":"Str","c":"b"}]}]],[{"t":"Plain","c":[{"t":"Image","c":[["",[],[]],[{"t":"Str","c":"a b"}],["p",""]]}]}]]},{"t":"Para","c":[{"t":"Str","c":"after"}]}]"##,
            "![l1\\\nl2\\\nb](p){alt=\"a b\"}\n\nafter",
        ),
        (
            "markdown",
            &[][..],
            r##"[{"t":"Table","c":[["",[],[]],[null,[{"t":"RawBlock","c":["html","<b>"]},{"t":"Para","c":[{"t":"Str","c":"b"}]}]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Plain","c":[{"t":"Str","c":"x"}]}]]]]]]],[["",[],[]],[]]]},{"t":"Para","c":[{"t":"Str","c":"after"}]}]"##,
            "  ---\n  x\n  ---\n\n  : `<b>`{=html}\\\n  b\n\nafter",
        ),
        (
            "plain",
            &[][..],
            r##"[{"t":"Table","c":[["",[],[]],[null,[{"t":"RawBlock","c":["html","<b>"]},{"t":"Para","c":[{"t":"Str","c":"b"}]}]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Plain","c":[{"t":"Str","c":"x"}]}]]]]]]],[["",[],[]],[]]]},{"t":"Para","c":[{"t":"Str","c":"after"}]}]"##,
            "  ---\n  x\n  ---\n\n  : \n  b\n\nafter",
        ),
        (
            "markdown",
            &[][..],
            r##"[{"t":"Figure","c":[["",[],[]],[null,[{"t":"RawBlock","c":["html","<b>"]},{"t":"Para","c":[{"t":"Str","c":"b"}]}]],[{"t":"Plain","c":[{"t":"Image","c":[["",[],[]],[{"t":"Str","c":"a b"}],["p",""]]}]}]]},{"t":"Para","c":[{"t":"Str","c":"after"}]}]"##,
            "![`<b>`{=html}\\\nb](p){alt=\"a b\"}\n\nafter",
        ),
        (
            "markdown",
            &[][..],
            r##"[{"t":"Table","c":[["",[],[]],[null,[{"t":"Para","c":[{"t":"Str","c":"1."}]},{"t":"Para","c":[{"t":"Str","c":"#"}]}]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Plain","c":[{"t":"Str","c":"x"}]}]]]]]]],[["",[],[]],[]]]},{"t":"Para","c":[{"t":"Str","c":"after"}]}]"##,
            "  ---\n  x\n  ---\n\n  : 1.\\\n  \\#\n\nafter",
        ),
        (
            "plain",
            &[][..],
            r##"[{"t":"Table","c":[["",[],[]],[null,[{"t":"Para","c":[{"t":"Str","c":"1."}]},{"t":"Para","c":[{"t":"Str","c":"#"}]}]],[[{"t":"AlignDefault"},{"t":"ColWidthDefault"}]],[["",[],[]],[]],[[["",[],[]],0,[],[[["",[],[]],[[["",[],[]],{"t":"AlignDefault"},1,1,[{"t":"Plain","c":[{"t":"Str","c":"x"}]}]]]]]]],[["",[],[]],[]]]},{"t":"Para","c":[{"t":"Str","c":"after"}]}]"##,
            "  ---\n  x\n  ---\n\n  : 1.\n  #\n\nafter",
        ),
        (
            "markdown",
            &[][..],
            r##"[{"t":"Figure","c":[["",[],[]],[null,[{"t":"Para","c":[{"t":"Str","c":"1."}]},{"t":"Para","c":[{"t":"Str","c":"#"}]}]],[{"t":"Plain","c":[{"t":"Image","c":[["",[],[]],[{"t":"Str","c":"a b"}],["p",""]]}]}]]},{"t":"Para","c":[{"t":"Str","c":"after"}]}]"##,
            "![1.\\\n\\#](p){alt=\"a b\"}\n\nafter",
        ),
    ]);
}

fn dropped(format: &str, blocks: Vec<Block>) -> Vec<String> {
    let doc = Pandoc {
        meta: Default::default(),
        blocks,
    };
    let mut options = WriterOptions::default();
    let (base, changes) = format.split_once('-').unwrap_or((format, ""));
    options.extensions = default_extensions(base);
    for name in changes.split('-').filter(|n| !n.is_empty()) {
        if let Some(extension) = weavon_core::Extension::from_name(name) {
            options.extensions.disable(extension);
        }
    }
    let mut context = Context::pure();
    let written = crate::writer(base).map(|w| w.write(&doc, &options, &mut context));
    assert!(matches!(written, Some(Ok(_))), "{format}");
    context.log().iter().map(|m| m.text().to_string()).collect()
}

fn raw(format: &str, text: &str) -> Block {
    Block::raw_block(weavon_ast::Format::new(format), text.into())
}

fn para(text: &str) -> Block {
    Block::Para(vec![Inline::Str(text.into())])
}

/// `pandoc -f native -t plain --verbose` shows a dropped raw block with an
/// added line end when another block that is not raw and not `Plain`
/// follows it.
#[test]
fn a_dropped_raw_block_shows_the_line_end_before_a_block() {
    let shown = |text: &str| format!(r#"Not rendering RawBlock (Format "html") "{text}""#);
    let rst = r#"Not rendering RawBlock (Format "rst") "<p>x</p>\n""#;
    for next in [
        para("b"),
        Block::HorizontalRule,
        Block::BlockQuote(vec![para("b")]),
        Block::code_block(Default::default(), "c".into()),
        Block::BulletList(vec![vec![para("b")]]),
    ] {
        for format in ["plain", "gfm", "commonmark", "markdown_strict"] {
            let log = dropped(format, vec![raw("rst", "<p>x</p>"), next.clone()]);
            assert_eq!(log, [rst], "{format} {next:?}");
        }
    }
    for (blocks, text) in [
        (vec![raw("html", "x"), Block::Plain(vec![])], "x"),
        (vec![raw("html", "x"), raw("tex", "y")], "x"),
        (vec![raw("html", ""), para("b")], ""),
        (vec![raw("html", "x\n"), para("b")], r"x\n"),
        (vec![para("b"), raw("html", "x")], "x"),
        (vec![raw("html", " "), para("b")], r" \n"),
    ] {
        let log = dropped("plain", blocks.clone());
        assert_eq!(log.first(), Some(&shown(text)), "{blocks:?}");
    }
    let log = dropped("plain", vec![raw("rst", "x"), raw("html", "y"), para("b")]);
    assert_eq!(
        log,
        [
            r#"Not rendering RawBlock (Format "rst") "x""#.to_owned(),
            shown(r"y\n"),
        ]
    );
}

/// `pandoc -f native -t plain --verbose` reports the dropped HTML comment
/// between math and a digit.
#[test]
fn a_dropped_math_separator_is_reported() {
    let math = |kind| {
        vec![Block::Para(vec![
            Inline::Math(kind, "x".into()),
            Inline::Str("5".into()),
        ])]
    };
    let shown = r#"Not rendering RawInline (Format "html") "<!-- -->""#;
    for format in ["plain", "gfm-raw_html", "markdown-raw_html-raw_attribute"] {
        for kind in [
            weavon_ast::MathType::InlineMath,
            weavon_ast::MathType::DisplayMath,
        ] {
            assert_eq!(dropped(format, math(kind)), [shown], "{format}");
        }
    }
    assert!(dropped("gfm", math(weavon_ast::MathType::InlineMath)).is_empty());
}

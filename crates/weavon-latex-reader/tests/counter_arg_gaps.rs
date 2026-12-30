//! Counter and braced argument gap parity tests for `weavon-latex-reader`.

#![allow(
    clippy::expect_used,
    clippy::panic,
    reason = "a broken fixture stops the test"
)]

use weavon_ast::{
    Attr, Block, Format, Inline, ListAttributes, ListNumberDelim, ListNumberStyle, Pandoc, Target,
};
use weavon_core::{CompatMode, Context, FormatSpec, Reader, ReaderOptions, Sources};

fn read_latex(mode: CompatMode, from: &str, input: &str) -> Result<Pandoc, (i32, String)> {
    let Reader::Text(reader) = weavon_latex_reader::reader("latex").expect("latex reader") else {
        panic!("expected text reader");
    };
    let mut context = Context::pure().with_compat(mode);
    let mut options = ReaderOptions::default();
    options.extensions = FormatSpec::parse(from).extensions().expect("extensions");
    options.native_features = mode.is_native();
    reader
        .read(&Sources::from_text(input), &options, &mut context)
        .map_err(|err| (err.exit_code(), format!("{err}\n")))
}

fn plain_span(text: &str) -> Inline {
    Inline::span(Attr::default(), vec![Inline::Str(text.into())])
}

#[test]
fn counter_and_group_arg_gaps_match_pandoc() {
    let space_doc = concat!(
        "\\documentclass{article}\n",
        "\\newenvironment{b}{\\setcounter {figure} {0}}{\\addtocounter {figure} {1}}\n",
        "\\begin{document}\n",
        "Before.\n",
        "\\begin{b}\n",
        "Text.\n",
        "\\end{b}\n",
        "After.\n",
        "\\end{document}\n",
    );
    let expected_space_blocks = vec![
        Block::Para(vec![Inline::Str("Before.".into())]),
        Block::Para(vec![
            plain_span("0"),
            Inline::SoftBreak,
            Inline::Str("Text.".into()),
        ]),
        Block::Para(vec![Inline::Str("After.".into())]),
    ];
    for mode in [CompatMode::Pandoc, CompatMode::Native] {
        let doc = read_latex(mode, "latex", space_doc).expect("space.tex parses");
        assert_eq!(doc.blocks, expected_space_blocks, "mode={mode:?}");
    }

    for input in [
        "\\addtocounter {figure} {1}\n",
        "\\addtocounter\t{figure}\t{1}\n",
        "\\addtocounter\n{figure}\n{1}\n",
        "\\addtocounter %c\n{figure} %c\n{1}\n",
        "\\newcommand{\\inc}{\\addtocounter {figure} {1}}\n\\inc\n",
        "\\newcommand{\\inc}{}\\renewcommand{\\inc}{\\addtocounter {figure} {1}}\n\\inc\n",
        "\\stepcounter {figure}\n",
        "\\refstepcounter {figure}\n",
    ] {
        let doc = read_latex(CompatMode::Pandoc, "latex", input).expect(input);
        assert!(
            doc.blocks.is_empty(),
            "input={input:?} got={:?}",
            doc.blocks
        );
    }

    let doc = read_latex(
        CompatMode::Pandoc,
        "latex",
        "\\newenvironment{b}{}{}\\renewenvironment{b}{\\setcounter {figure} {0}}{\\addtocounter {figure} {1}}\n\\begin{b}X\\end{b}\n",
    )
    .expect("renewenvironment parses");
    assert_eq!(
        doc.blocks,
        vec![Block::Para(vec![plain_span("0"), Inline::Str("X".into())])]
    );

    let doc = read_latex(
        CompatMode::Pandoc,
        "latex",
        "\\begin{enumerate}\n\\setcounter %c\n{enumi} %c\n{3}\n\\item a\n\\end{enumerate}\n",
    )
    .expect("enumerate setcounter parses");
    assert_eq!(
        doc.blocks,
        vec![Block::ordered_list(
            ListAttributes {
                start: 4,
                style: ListNumberStyle::DefaultStyle,
                delim: ListNumberDelim::DefaultDelim,
            },
            vec![vec![Block::Para(vec![Inline::Str("a".into())])]],
        )]
    );

    assert_eq!(
        read_latex(CompatMode::Pandoc, "latex", "\\newcounter {foo} [bar]\n")
            .expect("newcounter parses")
            .blocks,
        vec![Block::Para(vec![Inline::Str("[bar]".into())])]
    );
    assert_eq!(
        read_latex(
            CompatMode::Pandoc,
            "latex",
            "\\setlength {\\parindent} {0pt}\n",
        )
        .expect("setlength parses")
        .blocks,
        vec![Block::Para(vec![plain_span("0pt")])]
    );
    assert_eq!(
        read_latex(
            CompatMode::Pandoc,
            "latex",
            "\\addtolength {\\parindent} {1pt}\n",
        )
        .expect("addtolength parses")
        .blocks,
        vec![Block::Para(vec![plain_span("1pt")])]
    );

    for (input, expected_raw) in [
        (
            "\\addtocounter {figure} {1}\n",
            "\\addtocounter{figure} {1}",
        ),
        (
            "\\addtocounter\n{figure}\n{1}\n",
            "\\addtocounter\n{figure}\n{1}",
        ),
        (
            "\\addtocounter %c\n{figure} %c\n{1}\n",
            "\\addtocounter%c\n{figure} %c\n{1}",
        ),
        (
            "\\addtocounter*{figure} {1}\n",
            "\\addtocounter{figure} {1}",
        ),
    ] {
        let doc = read_latex(CompatMode::Pandoc, "latex+raw_tex", input).expect(input);
        assert_eq!(
            doc.blocks,
            vec![Block::raw_block(Format::new("latex"), expected_raw.into())],
            "input={input:?}"
        );
    }

    for (input, expected_err) in [
        (
            "\\addtocounter{figure}\n%c\n{1}\n",
            "Error at (line 2, column 3):\nunexpected \n\n%c\n  ^\n",
        ),
        (
            "\\addtocounter{figure}%c\n%d\n{1}\n",
            "Error at (line 2, column 3):\nunexpected \n\n%d\n  ^\n",
        ),
        (
            "\\addtocounter{figure}\n\n{1}\n",
            "Error at (line 3, column 1):\nunexpected ()\n{1}\n^\n",
        ),
        (
            "\\addtocounter{figure} 1\n",
            "Error at (line 1, column 23):\nunexpected 1\n\\addtocounter{figure} 1\n                      ^\n",
        ),
        (
            "\\hyperref{a}\n%c\n{b}{c}{d}\n",
            "Error at (line 2, column 3):\nunexpected \n\n%c\n  ^\n",
        ),
        (
            "\\parbox{1cm}\n%c\n{x}\n",
            "Error at (line 2, column 3):\nunexpected \n\n%c\n  ^\n",
        ),
        (
            "\\resizebox\n%c\n{1cm}{2cm}{x}\n",
            "Error at (line 2, column 3):\nunexpected \n\n%c\n  ^\n",
        ),
        (
            "\\citetext\n%c\n{\\cite{k_gap}}\n",
            "Error at (line 2, column 3):\nunexpected \n\n%c\n  ^\n",
        ),
    ] {
        assert_eq!(
            read_latex(CompatMode::Pandoc, "latex", input),
            Err((64, expected_err.to_owned())),
            "input={input:?}"
        );
    }

    let expected_link = vec![Block::Para(vec![Inline::link(
        Attr::default(),
        vec![Inline::Str("d".into())],
        Target::new("a", ""),
    )])];
    for input in [
        "\\hyperref{a}\n{b}\n{c}\n{d}\n",
        "\\hyperref{a}%c\n{b}%c\n{c}%c\n{d}\n",
    ] {
        let doc = read_latex(CompatMode::Pandoc, "latex", input).expect(input);
        assert_eq!(doc.blocks, expected_link, "input={input:?}");
    }

    for (input, expected_raw) in [
        (
            "\\citetext\n{\\cite{k_gap}}\n",
            "\\citetext\n{\\cite{k_gap}}",
        ),
        (
            "\\citetext%c\n{\\cite{k_gap}}\n",
            "\\citetext%c\n{\\cite{k_gap}}",
        ),
    ] {
        let doc = read_latex(CompatMode::Pandoc, "latex", input).expect(input);
        let [Block::Para(inlines)] = doc.blocks.as_slice() else {
            panic!("expected Para for {input:?}: {:?}", doc.blocks);
        };
        let [Inline::Cite(cite)] = inlines.as_slice() else {
            panic!("expected Cite for {input:?}: {inlines:?}");
        };
        assert_eq!(cite.0.len(), 1);
        assert_eq!(cite.0[0].id, "k_gap");
        assert_eq!(
            cite.1,
            vec![Inline::raw_inline(
                Format::new("latex"),
                expected_raw.into()
            )]
        );
    }
}

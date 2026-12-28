//! Checks `.Fo` functions and the SYNOPSIS section of the mdoc reader. The expected results are
//! those of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

use weavon_ast::{Block, Inline};
use weavon_core::{CompatMode, Context, Sources};

use super::{parse, read};

/// Writes a code as `<Class text>`, a line block as `L line / line` and a paragraph as `P text`.
fn short(blocks: &[Block]) -> Vec<String> {
    let line = |items: &[Inline]| items.iter().map(short_inline).collect::<String>();
    blocks
        .iter()
        .map(|block| match block {
            Block::Para(items) => format!("P {}", line(items)),
            Block::Plain(items) => format!("p {}", line(items)),
            Block::Header(header) => format!("H{} {}", header.0, line(&header.2)),
            Block::CodeBlock(code) => format!("C {}", code.1),
            Block::LineBlock(lines) => {
                let lines = lines.iter().map(|items| line(items)).collect::<Vec<_>>();
                format!("L {}", lines.join(" / "))
            }
            Block::BulletList(items) => {
                let items = items.iter().map(|item| short(item).join(" "));
                format!("U[{}]", items.collect::<Vec<_>>().join("; "))
            }
            Block::DefinitionList(items) => {
                let items = items
                    .iter()
                    .map(|(term, body)| format!("{} = {}", line(term), short(&body[0]).join(" ")));
                format!("T[{}]", items.collect::<Vec<_>>().join("; "))
            }
            Block::Table(table) => {
                let cells = table.bodies[0].body[0].cells.iter();
                let cells = cells.map(|cell| short(&cell.content).join(" "));
                format!("G[{}]", cells.collect::<Vec<_>>().join(" | "))
            }
            other => format!("{other:?}"),
        })
        .collect()
}

fn short_inline(item: &Inline) -> String {
    match item {
        Inline::Str(text) => text.to_string(),
        Inline::Space => " ".into(),
        Inline::LineBreak => "\\".into(),
        Inline::Code(code) => format!("<{} {}>", code.0.classes.join("."), code.1),
        Inline::RawInline(raw) => format!("<raw {}>", raw.1),
        other => format!("{other:?}"),
    }
}

fn native() -> Context {
    Context::pure().with_compat(CompatMode::Native)
}

#[test]
fn mdoc_fo_block_gives_a_function() {
    for (input, expected) in [
        (
            ".Fo f\n.Fa a\n.Fa b\n.Fc\n",
            "P <Fn f>(<variable a>, <variable b>)",
        ),
        (".Fo f\n.Fc\n", "P <Fn f>()"),
        (
            ".Fo f\n.Fa \"int a\"\n.Fc ;\nx\n",
            "P <Fn f>(<variable int a>) ; x",
        ),
        (
            ".Fo f\n.Fa a b\n.Fa\n.Fa c ,\n.Fc .\n",
            "P <Fn f>(<variable a b>, , <variable c>,) .",
        ),
        (
            ".Ft int\n.Fo open\n.Fa a\n.Fc\n",
            "P <variable int> <Fn open>(<variable a>)",
        ),
        (
            ".Ft int Fo open\n.Fa a\n.Fc\n",
            "P <variable int> <Fn open>(<variable a>)",
        ),
        (
            ".Op Ar x Fo open\n.Fa a\n.Fc ;\n",
            "P [<variable x> <Fn open>(<variable a>)];",
        ),
        (
            "call\n.Fo f\n.\n.Fa a\n.Fc Ns ,\nthen\n",
            "P call <Fn f>(<variable a>), then",
        ),
        (
            ".Fo Ar\n.Fa a\n.Fc Ar b\n",
            "P <Fn Ar>(<variable a>) <variable b>",
        ),
        (".Pq Fo f\n.Fa b\n.Fc .\n", "P (<Fn f>(<variable b>))."),
        (".Oo Fo f\n.Fa b\n.Fc\n.Oc\n", "P [<Fn f>(<variable b>)]"),
        (
            ".Bl -bullet\n.It\n.Fo f\n.Fa b\n.Fc\n.El\n",
            "U[P <Fn f>(<variable b>)]",
        ),
        (
            ".Bl -tag\n.It Fo f\n.Fa b\n.Fc\nx\n.El\n",
            "T[<Fn f>(<variable b>) = P x]",
        ),
        (
            ".Bl -column a b\n.It Fo f\n.Fa b\n.Fc\n.Ta x\n.El\n",
            "G[p <Fn f>(<variable b>) | p x]",
        ),
        (".Bd -literal\n.Fo f\n.Fa a\n.Fc\n.Ed\n", "C f(a)\n"),
        ("a\n.Fc\n", "P a"),
    ] {
        let doc = parse("mdoc", &format!(".Sh D\n{input}"));
        assert_eq!(short(&doc.blocks), ["H1 D", expected], "{input:?}");
    }
}

#[test]
fn mdoc_enclosure_ends_before_the_delimiters_that_its_last_macro_does_not_read() {
    for (input, expected) in [
        (".Pq Ar x .\n", "P (<variable x>.)"),
        (".Pq y Ar x .\n", "P (y <variable x>.)"),
        (".Pq y z .\n", "P (y z)."),
        (".Pq Op Ar x .\n", "P ([<variable x>.])"),
        (".Pq Op x .\n", "P ([x])."),
        (".Pq Oo Ar x Oc .\n", "P ([<variable x>])."),
        (".Pq y Oo x Oc .\n", "P (y [x])."),
        (".Pq Fo f\n.Fc Ar x .\n", "P (<Fn f>() <variable x>.)"),
        (
            ".Pq Ar x Oo Fo f\n.Fc\n.Oc .\n",
            "P (<variable x> [<Fn f>()]).",
        ),
    ] {
        let doc = parse("mdoc", &format!(".Sh D\n{input}"));
        assert_eq!(short(&doc.blocks), ["H1 D", expected], "{input:?}");
    }
}

#[test]
fn mdoc_ns_at_the_start_of_a_line_has_no_effect() {
    for (input, expected) in [
        (".Sh D\nfoo\n.Ns Ar y\n", ["H1 D", "P foo <variable y>"]),
        (
            ".Sh D\n.Ar x\n.Ns Ar y\n.Ar z\n",
            ["H1 D", "P <variable x> <variable y> <variable z>"],
        ),
        (
            ".Sh D\n.Ar x Ns\n.Ar y\n",
            ["H1 D", "P <variable x><variable y>"],
        ),
        (
            ".Sh SYNOPSIS\n.Nm x\n.Ns Ar y\n",
            ["H1 SYNOPSIS", "L <Nm x> <variable y>"],
        ),
    ] {
        let doc = parse("mdoc", input);
        assert_eq!(short(&doc.blocks), expected, "{input:?}");
    }
}

#[test]
fn mdoc_fo_block_errors_give_the_token_of_pandoc_3_15() {
    for (input, expected) in [
        (
            ".Fo f g\n.Fc\n",
            "(line 2, column 7):\nunexpected Lit \"g\" (line 2, column 7)\n.Fo f g\n      ^",
        ),
        (
            ".Fo f ,\n.Fc\n",
            "(line 2, column 7):\nunexpected Delim Close \",\" (line 2, column 7)\n.Fo f ,\n      ^",
        ),
        (
            ".Fo \"f\" \"g h\"\n.Fc\n",
            "(line 2, column 9):\nunexpected Lit \"g h\" (line 2, column 9)\n.Fo \"f\" \"g h\"\n        ^",
        ),
        (
            ".Fo f\nhello\n.Fc\n",
            "(line 3, column 1):\nunexpected Str \"hello\" (line 3, column 1)\nhello\n^",
        ),
        (
            ".Fo f\n\n.Fc\n",
            "(line 3, column 1):\nunexpected Blank (line 3, column 1)\n\n^",
        ),
        (
            ".Fo f\n.Ar x\n.Fc\n",
            "(line 3, column 2):\nunexpected Macro \"Ar\" (line 3, column 2)\n.Ar x\n ^",
        ),
        (
            ".Fo f\n.Fa a\n",
            "(line 4, column 1):\nunexpected Blank (line 4, column 1)\n\n^",
        ),
        (
            ".Fo f\n.Fa a Ar b\n.Fc\n",
            "(line 3, column 7):\nunexpected Macro \"Ar\" (line 3, column 7)\nexpecting end of input\n.Fa a Ar b\n      ^",
        ),
    ] {
        let text = Sources::from_text(format!(".Sh D\n{input}"));
        let error = read("mdoc", &text, &mut Context::pure()).unwrap_err();
        assert_eq!(error.exit_code(), 64, "{input:?}");
        assert_eq!(
            error.to_string(),
            format!("Error at {expected}"),
            "{input:?}"
        );
    }
    let no_name = Sources::from_text(".Sh D\n.Fo\n.Fa a\n.Fc\n");
    assert!(read("mdoc", &no_name, &mut Context::pure()).is_err());
}

#[test]
fn mdoc_native_mode_ends_a_fo_block_at_other_text() {
    for (input, expected) in [
        (".Fo f\n.Fa a\nhello\n.Fc\n", "P <Fn f>(<variable a>) hello"),
        (".Fo f\n.Ar x\n.Fc\n", "P <Fn f>() <variable x>"),
        (".Fo f\n.Fa a\n", "P <Fn f>(<variable a>)"),
        (
            ".Fo f g\n.Fa a\n.Fc\n",
            "P <Fn f>(<variable g>, <variable a>)",
        ),
    ] {
        let text = Sources::from_text(format!(".Sh D\n{input}"));
        let doc = read("mdoc", &text, &mut native()).unwrap();
        assert_eq!(short(&doc.blocks), ["H1 D", expected], "{input:?}");
    }
    let no_name = Sources::from_text(".Sh D\n.Fo\n.Fc\nx\n");
    assert!(read("mdoc", &no_name, &mut native()).is_ok());
}

#[test]
fn mdoc_synopsis_groups_lines_as_pandoc_3_15() {
    for (input, expected) in [
        (
            ".Nm\n.Op Fl a\n.Ar x\n",
            vec!["L <Nm > [<Fl -a>] <variable x>"],
        ),
        (".Nm a\n.Nm b\n.Pp\nx\n", vec!["L <Nm a> / <Nm b>", "P x"]),
        (".Nm\n.br\n.Bk\n.Op a\n.Ek\n", vec!["L <Nm >\\[a]"]),
        (
            ".In a.h\n.In b.h\n.Ft int\n.Fn f a b\n.Ft void\n.Fn g\n",
            vec![
                "L <In <a.h>> / <In <b.h>>",
                "L <variable int> / <Fn f>(<variable a>, <variable b>);",
                "L <variable void> / <Fn g>();",
            ],
        ),
        (
            ".In a.h\n.Ft int\n.Fo f\n.Fa a\n.Fc\n.Ft void\n.Fo g\n.Fa b\n.Fc\n",
            vec![
                "L <In <a.h>>",
                "L <variable int> / <Fn f>(<variable a>);",
                "L <variable void> / <Fn g>(<variable b>);",
            ],
        ),
        (
            ".Ft int\n.Fn f , .\n",
            vec!["L <variable int> / <Fn f>(),.;"],
        ),
        (
            ".Ft int\ntext\n.Fn f\n",
            vec!["L <variable int> text", "P <Fn f>()"],
        ),
        (".Fn f\n.Fn g\n", vec!["P <Fn f>() <Fn g>()"]),
        (".Nm x\n.\nfoo\n", vec!["L <Nm x> foo"]),
        (
            ".Fd #define A Ar x\n.Fd #define B\n.Vt int x ;\n",
            vec![
                "L <Fd #define A Ar x> / <Fd #define B>",
                "L <variable int x>;",
            ],
        ),
        ("text\n.Nm\n", vec!["P text <Nm >"]),
        (".Ss One\n.Nm a\n", vec!["H2 One", "L <Nm a>"]),
        (
            ".Ss One\n.Ss Two\n.Nm a\n.Op x\n",
            vec!["H2 One", "H2 Two", "L <Nm a> [x]"],
        ),
    ] {
        let doc = parse("mdoc", &format!(".Sh SYNOPSIS\n{input}"));
        let blocks = short(&doc.blocks);
        assert_eq!(blocks[0], "H1 SYNOPSIS");
        assert_eq!(blocks[1..], expected, "{input:?}");
    }
}

#[test]
fn mdoc_synopsis_refuses_a_later_subsection() {
    for (input, line, expecting) in [
        (
            ".Nm\n.Ss b\n",
            3,
            "synopsis inlines, end of input or text lines or inline macros",
        ),
        (
            ".Nm\n.Pp\n.Ss b\n",
            4,
            "end of input or text lines or inline macros",
        ),
        (
            ".Ss a\n.Pp\n.Ss b\n",
            4,
            "end of input or text lines or inline macros",
        ),
        (
            ".Ss a\nx\n.Ss b\n",
            4,
            "text lines or inline macros or end of input",
        ),
    ] {
        let text = Sources::from_text(format!(".Sh SYNOPSIS\n{input}"));
        let error = read("mdoc", &text, &mut Context::pure()).unwrap_err();
        assert_eq!(
            error.to_string(),
            format!(
                "Error at (line {line}, column 2):\nunexpected Macro \"Ss\" (line {line}, column 2)\nexpecting {expecting}\n.Ss b\n ^"
            )
        );
    }
}

#[test]
fn mdoc_spacing_mode_applies_to_functions_and_synopsis_lines() {
    for (input, expected) in [
        (
            ".Sh SYNOPSIS\n.Nm foo\nx\n.Sm off\n.Ar a\ny\n",
            "L <Nm foo>x<variable a>y",
        ),
        (
            ".Sh SYNOPSIS\n.Nm foo\n.Sm off\n.Ar a\n.Sm off\n.Ar b\n.Sm on\n.Ar c\n",
            "L <Nm foo> <variable a><raw Sm off><variable b> <variable c>",
        ),
        (
            ".Sh D\nfoo\n.Sm off\n.Sm off\n.Ar a\n.Ar b\n",
            "P foo<raw Sm off><variable a><variable b>",
        ),
        (
            ".Sh D\n.Sm off\n.Fo f\n.Fa a\n.Fa b\n.Fc\n.Ar x\n",
            "P <Fn f>(<variable a>, <variable b>)<variable x>",
        ),
        (".Sh D\n.Sm off\n.No a b\n.No c\n", "P abc"),
        (
            ".Sh D\n.Pq Ar x Oo Ar y\n.Ar z\n.Oc .\n",
            "P (<variable x> [<variable y> <variable z>]).",
        ),
    ] {
        let blocks = parse("mdoc", input);
        assert_eq!(short(&blocks.blocks[1..]), [expected], "{input:?}");
    }
}

//! Checks the space around blocks and items that write nothing. The expected
//! texts are the output of <!-- fact:pandoc_version -->Pandoc 3.14<!-- /fact -->.

use weavon_ast::{Attr, Block, Format, Inline, ListAttributes, Meta, Pandoc, Target};
use weavon_core::{Context, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn str(text: &str) -> Inline {
    Inline::Str(text.into())
}

fn raw() -> Block {
    Block::raw_block(Format::new("x"), "b".into())
}

#[test]
fn a_part_without_content_adds_no_gap() -> TestResult {
    let empty_link = Inline::link(Attr::default(), vec![], Target::new("", ""));
    let cases = [
        (
            "t2t",
            vec![Block::BulletList(vec![
                vec![
                    Block::Plain(vec![str("a")]),
                    Block::BulletList(vec![vec![Block::Plain(vec![str("b")])], vec![]]),
                ],
                vec![Block::Plain(vec![str("c")])],
            ])],
            "- a\n  - b\n  -\n- c\n",
        ),
        (
            "t2t",
            vec![Block::Para(vec![
                str("a"),
                Inline::Note(vec![
                    Block::Para(vec![str("b"), Inline::Space]),
                    Block::Para(vec![str("c")]),
                ]),
            ])],
            "a(b \n\nc)\n",
        ),
        (
            "vimdoc",
            vec![
                Block::BlockQuote(vec![
                    Block::Para(vec![Inline::Emph(vec![])]),
                    Block::Para(vec![empty_link]),
                ]),
                Block::Para(vec![str("a")]),
            ],
            "a\n",
        ),
        (
            "haddock",
            vec![
                Block::OrderedList(Box::new((
                    ListAttributes::default(),
                    vec![
                        vec![Block::Para(vec![Inline::Emph(vec![str("a/b")])]), raw()],
                        vec![Block::Plain(vec![str("c")])],
                    ],
                ))),
                Block::Div(Box::new((Attr::default(), vec![]))),
                Block::Para(vec![str("d")]),
            ],
            "1.  /a\\/b/\n\n2.  c\n\nd\n",
        ),
        (
            "muse",
            vec![Block::BlockQuote(vec![
                Block::Para(vec![Inline::Strong(vec![str("a")])]),
                raw(),
            ])],
            "<quote>\n**a**\n\n<literal style=\"x\">\nb\n</literal>\n</quote>\n",
        ),
    ];
    for (format, blocks, expected) in cases {
        let writer = weavon_light::writer(format).ok_or("Missing writer.")?;
        let doc = Pandoc {
            meta: Meta::default(),
            blocks,
        };
        let output = writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?;
        let text = String::from_utf8(output.into_bytes())?;
        assert_eq!(text.trim_end(), expected.trim_end(), "{format}");
    }
    Ok(())
}

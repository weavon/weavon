//! Checks how the Typst writer writes a definition with no body.

use weavon_ast::{Block, Inline, Meta, Pandoc};
use weavon_core::{Context, Output, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(blocks: Vec<Block>) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks,
    };
    let writer = weavon_typst::writer("typst").ok_or("Missing writer.")?;
    let Output::Text(mut text) =
        writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?
    else {
        return Err("Expected text output.".into());
    };
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text.to_string())
}

#[test]
fn typst_writer_writes_no_line_inside_an_empty_definition_like_pandoc() -> TestResult {
    let s = |text: &str| vec![Inline::Str(text.into())];
    let list = |items: Vec<(Vec<Inline>, Vec<Vec<Block>>)>| Block::DefinitionList(items);
    let cases = [
        (vec![list(vec![(s("t"), vec![])])], "/ t: #block[\n]\n"),
        (
            vec![list(vec![(s("t"), vec![vec![]])])],
            "/ t: #block[\n]\n",
        ),
        (
            vec![list(vec![(s("t"), vec![vec![], vec![]])])],
            "/ t: #block[\n]\n",
        ),
        (vec![list(vec![(vec![], vec![])])], "/ : #block[\n]\n"),
        (
            vec![list(vec![
                (s("t"), vec![]),
                (s("u"), vec![vec![Block::Plain(s("a"))]]),
            ])],
            "/ t: #block[\n]\n/ u: a\n",
        ),
        (
            vec![
                Block::Para(s("a")),
                list(vec![(s("t"), vec![])]),
                Block::Para(s("b")),
            ],
            "a\n\n/ t: #block[\n]\n\nb\n",
        ),
        (
            vec![list(vec![(s("t"), vec![vec![Block::Para(s("a"))]])])],
            "/ t: #block[\na\n]\n",
        ),
        (
            vec![list(vec![(s("t"), vec![vec![Block::Plain(s("a"))]])])],
            "/ t: a\n",
        ),
    ];
    for (blocks, expected) in cases {
        assert_eq!(write(blocks)?, expected);
    }
    Ok(())
}

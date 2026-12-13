//! Checks that the Vimdoc writer treats one final line break of a code block
//! as part of the code, so it does not add an empty line before `<`.

use weavon_ast::{Attr, Block, Inline, Meta, Pandoc};
use weavon_core::{Context, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(blocks: Vec<Block>) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks,
    };
    let writer = weavon_light::writer("vimdoc").ok_or("Missing writer.")?;
    let output = writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?;
    let mut text = String::from_utf8(output.into_bytes())?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

fn code(classes: &[&str], text: &str) -> Block {
    let attr = Attr {
        classes: classes.iter().map(|&class| class.into()).collect(),
        ..Attr::default()
    };
    Block::CodeBlock(Box::new((attr, text.into())))
}

#[test]
fn vimdoc_writer_drops_one_final_line_break_of_code_like_pandoc() -> TestResult {
    let cases = [
        (code(&[], "x\n\n"), ">\n    x\n<\n"),
        (code(&[], "x\n\n\n"), ">\n    x\n\n<\n"),
        (code(&[], "\n"), ">\n<\n"),
        (code(&[], "\n\n"), ">\n\n<\n"),
        (code(&["lua"], "x\n\n"), ">lua\n    x\n<\n"),
        (
            Block::BulletList(vec![vec![code(&[], "x\n\n")]]),
            "- >\n      x\n<\n",
        ),
    ];
    for (block, expected) in cases {
        assert_eq!(write(vec![block])?, expected);
    }
    assert_eq!(
        write(vec![
            code(&[], "x\n\n"),
            Block::Para(vec![Inline::Str("b".into())])
        ])?,
        ">\n    x\n<\nb\n"
    );
    Ok(())
}

#[test]
fn vimdoc_writer_keeps_code_without_a_final_line_break() -> TestResult {
    let cases = [
        (code(&[], ""), ">\n<\n"),
        (code(&[], "x"), ">\n    x\n<\n"),
        (code(&[], "x\n"), ">\n    x\n<\n"),
        (code(&[], "\nx"), ">\n\n    x\n<\n"),
        (code(&[], "x\n\ny"), ">\n    x\n\n    y\n<\n"),
    ];
    for (block, expected) in cases {
        assert_eq!(write(vec![block])?, expected);
    }
    Ok(())
}

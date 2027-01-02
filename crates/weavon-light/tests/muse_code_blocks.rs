//! Checks how the Muse writer writes an empty code block.

use weavon_ast::{Attr, Block, Meta, Pandoc};
use weavon_core::{Context, WriterOptions};

include!("../../weavon-native/tests/shared/table.rs");

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(format: &str, blocks: Vec<Block>) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks,
    };
    let writer = weavon_light::writer(format).ok_or("Missing writer.")?;
    let output = writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?;
    let mut text = String::from_utf8(output.into_bytes())?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

fn code(classes: &[&str], text: &str) -> Block {
    let classes = classes.iter().map(|class| (*class).into()).collect();
    Block::CodeBlock(Box::new((Attr::new("", classes, vec![]), text.into())))
}

#[test]
fn muse_writer_writes_no_line_inside_an_empty_code_block_like_pandoc() -> TestResult {
    assert_rows! { write("muse")?:
        vec![code(&[], "")] => "<example>\n</example>\n";
        vec![code(&["haskell"], "")] => "<example>\n</example>\n";
        ast! { Para["a"] code(&[], "") Para["b"] } => "a\n\n<example>\n</example>\n\nb\n";
        ast! { BulletList[[code(&[], "")]] } => " - <example>\n   </example>\n";
        ast! { BlockQuote[code(&[], "")] } => "<quote>\n<example>\n</example>\n</quote>\n";
        vec![code(&[], "\n")] => "<example>\n\n</example>\n";
        vec![code(&[], "x")] => "<example>\nx\n</example>\n";
    }
    assert_rows! { write("t2t")?:
        vec![code(&[], "")] => "```\n\n```\n";
    }
    Ok(())
}

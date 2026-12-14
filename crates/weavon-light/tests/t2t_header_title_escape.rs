//! Checks that the txt2tags writer wraps doubled markup characters in a
//! header title in `%%`, piece by piece, as Pandoc does.

use weavon_ast::{Attr, Block, Inline, MathType, Meta, Pandoc};
use weavon_core::{Context, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(blocks: Vec<Block>) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks,
    };
    let writer = weavon_light::writer("t2t").ok_or("Missing writer.")?;
    let output = writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?;
    let mut text = String::from_utf8(output.into_bytes())?;
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text)
}

fn str(text: &str) -> Inline {
    Inline::Str(text.into())
}

fn header(inlines: Vec<Inline>) -> Vec<Block> {
    vec![Block::header(1, Attr::default(), inlines)]
}

#[test]
fn t2t_writer_escapes_doubled_markup_in_header_like_pandoc() -> TestResult {
    let cases = [
        (vec![str("a--b")], "= a%%--%%b =\n"),
        (vec![str("a---b")], "= a%%--%%-b =\n"),
        (vec![str("``x``")], "= %%``%%x%%``%% =\n"),
        (vec![Inline::Strong(vec![str("a__b")])], "= a%%__%%b =\n"),
        (
            vec![str("a"), Inline::Space, str("//"), Inline::Space, str("b")],
            "= a %%//%% b =\n",
        ),
        (
            vec![Inline::Code(Box::new((Attr::default(), "a**b".into())))],
            "= a%%**%%b =\n",
        ),
        (
            vec![Inline::Math(MathType::InlineMath, "a--b".into())],
            "= a%%--%%b =\n",
        ),
    ];
    for (title, expected) in cases {
        assert_eq!(write(header(title))?, expected);
    }
    Ok(())
}

#[test]
fn t2t_writer_keeps_markup_split_across_header_pieces() -> TestResult {
    assert_eq!(write(header(vec![str("a-"), str("-b")]))?, "= a--b =\n");
    assert_eq!(
        write(header(vec![str("a-"), Inline::Emph(vec![str("-b")])]))?,
        "= a--b =\n"
    );
    assert_eq!(write(header(vec![str("a-b")]))?, "= a-b =\n");
    Ok(())
}

//! Checks that the Vimdoc writer writes a link whose label shows its URL with
//! markup as the label followed by the URL, as Pandoc does.

use weavon_ast::{Attr, Block, Inline, Meta, Pandoc, Target};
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

fn link(label: Vec<Inline>, url: &str) -> Block {
    Block::Para(vec![Inline::Link(Box::new((
        Attr::default(),
        label,
        Target::new(url, ""),
    )))])
}

fn str(text: &str) -> Inline {
    Inline::Str(text.into())
}

#[test]
fn vimdoc_writer_repeats_url_after_marked_up_label_like_pandoc() -> TestResult {
    let url = "http://a.b";
    let cases = [
        (
            vec![Inline::Emph(vec![str(url)])],
            "http://a.b http://a.b\n",
        ),
        (
            vec![Inline::Strong(vec![str(url)])],
            "http://a.b http://a.b\n",
        ),
        (
            vec![Inline::Code(Box::new((Attr::default(), url.into())))],
            "`http://a.b` http://a.b\n",
        ),
        (vec![str("http:"), str("//a.b")], "http://a.b http://a.b\n"),
    ];
    for (label, expected) in cases {
        assert_eq!(write(vec![link(label, url)])?, expected);
    }
    assert_eq!(
        write(vec![link(
            vec![Inline::Emph(vec![str("a@b.c")])],
            "mailto:a@b.c"
        )])?,
        "a@b.c a@b.c\n"
    );
    Ok(())
}

#[test]
fn vimdoc_writer_keeps_bare_url_for_plain_label() -> TestResult {
    assert_eq!(
        write(vec![link(vec![str("http://a.b")], "http://a.b")])?,
        "http://a.b\n"
    );
    assert_eq!(
        write(vec![link(vec![str("a@b.c")], "mailto:a@b.c")])?,
        "a@b.c\n"
    );
    Ok(())
}

//! Checks that the Vimdoc writer writes a link whose label shows its URL with
//! markup as the label followed by the URL, as Pandoc does.

use weavon_ast::{Attr, Block, Inline, Target};

use super::{TestResult, write};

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
        assert_eq!(write("vimdoc", vec![link(label, url)])?, expected);
    }
    assert_eq!(
        write(
            "vimdoc",
            vec![link(vec![Inline::Emph(vec![str("a@b.c")])], "mailto:a@b.c")]
        )?,
        "a@b.c a@b.c\n"
    );
    Ok(())
}

#[test]
fn vimdoc_writer_keeps_bare_url_for_plain_label() -> TestResult {
    assert_eq!(
        write("vimdoc", vec![link(vec![str("http://a.b")], "http://a.b")])?,
        "http://a.b\n"
    );
    assert_eq!(
        write("vimdoc", vec![link(vec![str("a@b.c")], "mailto:a@b.c")])?,
        "a@b.c\n"
    );
    Ok(())
}

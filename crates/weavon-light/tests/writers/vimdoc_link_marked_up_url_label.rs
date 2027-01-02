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
    for (label, expected) in rows! {
        ast! { Emph[str(url)] } => "http://a.b http://a.b\n";
        ast! { Strong[str(url)] } => "http://a.b http://a.b\n";
        vec![Inline::Code(Box::new((Attr::default(), url.into())))] => "`http://a.b` http://a.b\n";
        ast! { "http:" "//a.b" } => "http://a.b http://a.b\n";
    } {
        assert_eq!(write("vimdoc", vec![link(label, url)])?, expected);
    }
    assert_rows! { write("vimdoc")?:
        ast! { Para[Link[Emph["a@b.c"]] -> "mailto:a@b.c"] } => "a@b.c a@b.c\n";
    }
    Ok(())
}

#[test]
fn vimdoc_writer_keeps_bare_url_for_plain_label() -> TestResult {
    assert_rows! { write("vimdoc")?:
        ast! { Para[Link["http://a.b"] -> "http://a.b"] } => "http://a.b\n";
        ast! { Para[Link["a@b.c"] -> "mailto:a@b.c"] } => "a@b.c\n";
    }
    Ok(())
}

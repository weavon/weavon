//! Checks that the ANSI writer writes an inline image without alt text as
//! `[image: ]`, as Pandoc does.

use weavon_ast::{Attr, Block, Caption, Inline, Target};

use super::{TestResult, write_visible};

fn image(alt: Vec<Inline>) -> Inline {
    Inline::image(Attr::default(), alt, Target::new("u", ""))
}

#[test]
fn ansi_writer_writes_empty_image_alt_like_pandoc() -> TestResult {
    assert_eq!(
        write_visible("ansi", vec![Block::Para(vec![image(vec![])])])?,
        "[image: ]"
    );
    assert_eq!(
        write_visible(
            "ansi",
            vec![Block::Para(vec![
                Inline::Str("a".into()),
                Inline::Space,
                image(vec![]),
            ])]
        )?,
        "a [image: ]"
    );
    Ok(())
}

#[test]
fn ansi_writer_keeps_image_alt_and_figure_placeholder() -> TestResult {
    assert_eq!(
        write_visible(
            "ansi",
            vec![Block::Para(vec![image(vec![Inline::Str("x".into())])])]
        )?,
        "[image: x]"
    );
    let figure = Block::figure(
        Attr::default(),
        Caption::default(),
        vec![Block::Plain(vec![image(vec![])])],
    );
    assert_eq!(write_visible("ansi", vec![figure])?, "[image]");
    Ok(())
}

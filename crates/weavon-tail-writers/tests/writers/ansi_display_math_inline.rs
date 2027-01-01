//! Checks that the ANSI writer keeps display math on the line of the text
//! around it, as Pandoc does.

use weavon_ast::{Block, Inline, MathType};

use super::{TestResult, write_visible};

fn str(text: &str) -> Inline {
    Inline::Str(text.into())
}

fn display(tex: &str) -> Inline {
    Inline::Math(MathType::DisplayMath, tex.into())
}

#[test]
fn ansi_writer_keeps_display_math_in_line_like_pandoc() -> TestResult {
    assert_eq!(
        write_visible("ansi", vec![Block::Para(vec![display("a"), str("b")])])?,
        "ab"
    );
    assert_eq!(
        write_visible(
            "ansi",
            vec![Block::Para(vec![
                str("a"),
                Inline::Space,
                display("b"),
                Inline::Space,
                str("c"),
            ])]
        )?,
        "a b c"
    );
    assert_eq!(
        write_visible(
            "ansi",
            vec![Block::BulletList(vec![vec![Block::Plain(vec![
                display("a"),
                str("b"),
            ])]])]
        )?,
        "• ab"
    );
    Ok(())
}

#[test]
fn ansi_writer_keeps_line_break_after_display_math() -> TestResult {
    assert_eq!(
        write_visible("ansi", vec![Block::Para(vec![display("a")])])?,
        "a"
    );
    assert_eq!(
        write_visible(
            "ansi",
            vec![Block::Para(
                vec![display("a"), Inline::LineBreak, str("b"),]
            )]
        )?,
        "a\nb"
    );
    Ok(())
}

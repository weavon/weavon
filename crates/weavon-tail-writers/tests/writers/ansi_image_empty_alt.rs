//! Checks that the ANSI writer writes an inline image without alt text as
//! `[image: ]`, as Pandoc does.

use weavon_ast::{Attr, Block, Caption};

use super::{TestResult, write_visible};

#[test]
fn ansi_writer_writes_empty_image_alt_like_pandoc() -> TestResult {
    assert_rows! { write_visible("ansi")?:
        ast! { Para[Image[] -> "u"] } => "[image: ]";
        ast! { Para["a" _ Image[] -> "u"] } => "a [image: ]";
    }
    Ok(())
}

#[test]
fn ansi_writer_keeps_image_alt_and_figure_placeholder() -> TestResult {
    assert_rows! { write_visible("ansi")?: ast! { Para[Image["x"] -> "u"] } => "[image: x]"; }
    let figure = Block::figure(
        Attr::default(),
        Caption::default(),
        ast! { Plain[Image[] -> "u"] },
    );
    assert_eq!(write_visible("ansi", vec![figure])?, "[image]");
    Ok(())
}

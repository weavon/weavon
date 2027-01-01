//! Checks that the Vimdoc writer writes a header below level one as a padded
//! title without a rule above it, as Pandoc does.

use weavon_ast::{Attr, Block, Inline};

use super::{TestResult, write};

fn header(level: i64, id: &str, title: &str) -> Block {
    let attr = Attr {
        id: id.into(),
        ..Attr::default()
    };
    Block::header(level, attr, vec![Inline::Str(title.into())])
}

#[test]
fn vimdoc_writer_pads_header_below_level_one_like_pandoc() -> TestResult {
    for level in [0, -1, -5] {
        assert_eq!(
            write("vimdoc", vec![header(level, "", "a")])?,
            format!("{:<74}\n", "a")
        );
    }
    assert_eq!(
        write("vimdoc", vec![header(0, "x", "a")])?,
        format!("a{}*x*\n", " ".repeat(70))
    );
    assert_eq!(
        write("vimdoc", vec![header(0, "", "a"), header(1, "", "b")])?,
        format!("{:<74}\n\n{}\n{:<74}\n", "a", "=".repeat(72), "b")
    );
    Ok(())
}

#[test]
fn vimdoc_writer_keeps_header_rules_from_level_one() -> TestResult {
    assert_eq!(
        write("vimdoc", vec![header(1, "", "a")])?,
        format!("{}\n{:<74}\n", "=".repeat(72), "a")
    );
    assert_eq!(
        write("vimdoc", vec![header(2, "", "a")])?,
        format!("{}\n{:<74}\n", "-".repeat(72), "a")
    );
    assert_eq!(
        write("vimdoc", vec![header(4, "", "a")])?,
        format!("{:<74}\n", "a")
    );
    Ok(())
}

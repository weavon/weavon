//! Checks that the Vimdoc writer writes a link to `#id` whose label is the
//! id as the label followed by the target, as Pandoc does.

use super::{TestResult, write};

#[test]
fn vimdoc_writer_repeats_anchor_after_id_label_like_pandoc() -> TestResult {
    assert_rows! { write("vimdoc")?:
        ast! { Para[Link["a"] -> "#a"] } => "a #a\n";
        ast! { Para[Link[Emph["a"]] -> "#a"] } => "a #a\n";
        ast! { Para[Link["a" _ "b"] -> "#a b"] } => "a b #a b\n";
        ast! { Para[Span {"a"} ["s"] Link["a"] -> "#a"] } => "sa #a\n";
    }
    Ok(())
}

#[test]
fn vimdoc_writer_keeps_other_anchor_links() -> TestResult {
    assert_rows! { write("vimdoc")?:
        ast! { Para[Link["b"] -> "#a"] } => "b #a\n";
        ast! { Para[Link[] -> "#a"] } => "#a\n";
    }
    Ok(())
}

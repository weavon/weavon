//! Checks when the Muse writer escapes the start of a line that would read
//! as a rule or a list marker.

use super::{TestResult, write};

#[test]
fn muse_writer_escapes_a_rule_at_the_start_of_a_line_like_pandoc() -> TestResult {
    assert_rows! { write("muse")?:
        ast! { Para["----"] } => "<verbatim></verbatim>----\n";
        ast! { Para["-----"] } => "<verbatim></verbatim>-----\n";
        ast! { Para["----" _ "a"] } => "<verbatim></verbatim>---- a\n";
        ast! { Para["a" LineBreak "----"] } => "a<br>\n<verbatim></verbatim>----\n";
        ast! { Para["----a"] } => "----a\n";
        ast! { Para["---"] } => "---\n";
    }
    Ok(())
}

#[test]
fn muse_writer_escapes_a_list_marker_in_a_nested_block_like_pandoc() -> TestResult {
    assert_rows! { write("muse")?:
        ast! { BulletList[[Plain["-" _ "a"]]] } => " - <verbatim></verbatim>- a\n";
        ast! { BulletList[[Plain["1."]]] } => " - <verbatim></verbatim>1.\n";
        ast! { BulletList[[Plain["12." _ "a"]]] } => " - <verbatim></verbatim>12. a\n";
        ast! { BulletList[[Plain["iv."]]] } => " - <verbatim></verbatim>iv.\n";
        ast! { BulletList[[Plain["M."]]] } => " - <verbatim></verbatim>M.\n";
        ast! { BulletList[[Plain["" "1."]]] } => " - <verbatim></verbatim>1.\n";
        ast! { BulletList[[Plain["a" LineBreak "-" _ "b"]]] }
            => " - a<br>\n   <verbatim></verbatim>- b\n";
        ast! { OrderedList[[Plain["-" _ "a"]]] } => " 1. <verbatim></verbatim>- a\n";
        ast! { DefinitionList[["t"] ([Plain["1."]])] } => " t :: <verbatim></verbatim>1.\n";
        ast! { Para["x" Note[Para["1."]]] } => "x[1]\n\n[1] <verbatim></verbatim>1.\n";
    }
    Ok(())
}

#[test]
fn muse_writer_keeps_other_line_starts_plain() -> TestResult {
    assert_rows! { write("muse")?:
        ast! { Para["1."] } => "1.\n";
        ast! { Para["-" _ "a"] } => "- a\n";
        ast! { BulletList[[Plain["1.a"]]] } => " - 1.a\n";
        ast! { BulletList[[Plain["Ab."]]] } => " - Ab.\n";
        ast! { BulletList[[Plain["1)"]]] } => " - 1)\n";
        ast! { BulletList[[Plain["-a"]]] } => " - -a\n";
        ast! { BulletList[[Plain[Emph["1."]]]] } => " - *1.*\n";
        ast! { BulletList[[Plain["a" SoftBreak "1."]]] } => " - a 1.\n";
        ast! { BulletList[[LineBlock[["1."]]]] } => " - > 1.\n";
    }
    Ok(())
}

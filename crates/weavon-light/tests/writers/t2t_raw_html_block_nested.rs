//! Checks that the txt2tags writer tags a raw HTML block inside a list item
//! or a definition instead of dropping it.

use super::{TestResult, write};

#[test]
fn t2t_writer_tags_raw_html_block_in_list_like_pandoc() -> TestResult {
    assert_rows! { write("t2t")?:
        ast! { BulletList[[RawBlock "html" "x"]] } => "- \"\"\"\nx\n\"\"\"\n";
        ast! { BulletList[[RawBlock "html" "<b>x</b>"]] } => "- \"\"\"\n<b>x</b>\n\"\"\"\n";
        ast! { BulletList[[RawBlock "HTML" "x"]] } => "- \"\"\"\nx\n\"\"\"\n";
        ast! { BulletList[[RawBlock "html" "x\n"]] } => "- \"\"\"\nx\n\n\"\"\"\n";
        ast! { BulletList[[RawBlock "html" "a\nb"]] } => "- \"\"\"\na\nb\n\"\"\"\n";
        ast! { BulletList[[RawBlock "html" "x"] [Plain["b"]]] } => "- \"\"\"\nx\n\"\"\"\n- b\n";
        ast! { BulletList[[Plain["x"] RawBlock "html" "<b>"]] } => "- x\n\"\"\"\n<b>\n\"\"\"\n";
        ast! { BulletList[[RawBlock "html" "x" RawBlock "html" "y"]] }
            => "- \"\"\"\nx\n\"\"\"\n\"\"\"\ny\n\"\"\"\n";
        ast! { BulletList[[Plain["a"] BulletList[[RawBlock "html" "x"]]]] }
            => "- a\n  - \"\"\"\nx\n\"\"\"\n";
        ast! { OrderedList[[RawBlock "html" "x"]] } => "+ \"\"\"\nx\n\"\"\"\n";
        ast! { DefinitionList[["t"] ([RawBlock "html" "x"])] } => ": **t**\n  \"\"\"\nx\n\"\"\"\n";
    }
    Ok(())
}

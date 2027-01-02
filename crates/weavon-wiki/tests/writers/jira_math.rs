//! Checks how the Jira writer writes math and the text around it.

use super::{TestResult, write};

#[test]
fn jira_writer_escapes_a_mark_by_the_str_items_around_it_like_pandoc() -> TestResult {
    assert_rows! { write("jira")?:
        ast! { Para["a" "+" "b"] } => "a+b\n";
        ast! { Para["a" "+" "+" "b"] } => "a\\+\\+b\n";
        ast! { Para["a" "\\" "b"] } => "a\\b\n";
        ast! { Para["a\u{2005}" "+" "\u{2005}b"] } => "a\u{2005}+\u{2005}b\n";
        ast! { Para["a\u{2005}" "+" _ "b"] } => "a\u{2005}\\+ b\n";
        ast! { Para["a" ":" ")"] } => "a:)\n";
        ast! { Para[Math InlineMath "2+2=4"] } => "2\u{2005}+\u{2005}2\u{2004}=\u{2004}4\n";
    }
    Ok(())
}

#[test]
fn jira_writer_keeps_a_mark_between_a_word_and_a_space_like_pandoc() -> TestResult {
    assert_rows! { write("jira")?:
        ast! { Para["a\u{2005}+b"] } => "a\u{2005}+b\n";
        ast! { Para["a+\u{2005}b"] } => "a+\u{2005}b\n";
        ast! { Para["a\u{a0}_b"] } => "a\u{a0}_b\n";
        ast! { Para["a\u{2005}\\b"] } => "a\u{2005}\\b\n";
        ast! { Para["a\u{2005}+-\u{2005}b"] } => "a\u{2005}\\+\\-\u{2005}b\n";
        ast! { Para["a?+b"] } => "a?\\+b\n";
        ast! { Para["+b"] } => "\\+b\n";
        ast! { Para["a+"] } => "a\\+\n";
    }
    Ok(())
}

#[test]
fn jira_writer_ends_a_list_item_after_display_math_like_pandoc() -> TestResult {
    assert_rows! { write("jira")?:
        ast! { BulletList[[Plain["a:" SoftBreak Math DisplayMath "x"]] [Plain["b"]]] }
            => "* a: \n_x_\n\n* b\n";
        ast! { BulletList[[Plain[Math DisplayMath "x"]]] Para["p"] } => "* \n_x_\n\n\np\n";
        ast! { BulletList[[Plain[Math DisplayMath "x"] BulletList[[Plain["n"]]]] [Plain["b"]]] }
            => "* \n_x_\n\n** n\n* b\n";
        ast! { BulletList[[Para[Math DisplayMath "x"] Para["c"]] [Plain["b"]]] }
            => "* \n_x_\n\nc\n* b\n";
    }
    Ok(())
}

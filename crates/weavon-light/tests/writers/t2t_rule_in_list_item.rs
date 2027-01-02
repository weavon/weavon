//! Checks that the txt2tags writer gives a horizontal rule in a list item a
//! line of its own, as Pandoc does.

use weavon_ast::Block;

use super::{TestResult, write};

const RULE: &str = "--------------------";

#[test]
fn t2t_writer_puts_rule_that_opens_item_on_next_line_like_pandoc() -> TestResult {
    let rule = Block::HorizontalRule;
    assert_rows! { write("t2t")?:
        ast! { BulletList[[(rule.clone())]] } => format!("- \n{RULE}\n");
        ast! { BulletList[[(rule.clone())] [Plain["b"]]] } => format!("- \n{RULE}\n- b\n");
        ast! { BulletList[[(rule.clone()) Plain["a"]]] } => format!("- \n{RULE}\na\n");
        ast! { OrderedList[[(rule.clone())]] } => format!("+ \n{RULE}\n");
    }
    Ok(())
}

#[test]
fn t2t_writer_puts_blank_line_before_later_rule_in_item_like_pandoc() -> TestResult {
    let rule = Block::HorizontalRule;
    assert_rows! { write("t2t")?:
        ast! { BulletList[[Plain["a"] (rule.clone())]] } => format!("- a\n\n{RULE}\n");
        ast! { BulletList[[Plain["a"] (rule.clone()) Plain["c"]]] }
            => format!("- a\n\n{RULE}\nc\n");
        ast! { BulletList[[(rule.clone()) (rule.clone())]] } => format!("- \n{RULE}\n\n{RULE}\n");
    }
    Ok(())
}

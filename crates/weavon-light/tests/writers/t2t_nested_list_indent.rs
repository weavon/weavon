//! Checks how the txt2tags writer lays out nested lists and empty items.

use weavon_ast::{Attr, Block};

use super::{TestResult, write};

#[test]
fn t2t_writer_indents_a_nested_list_by_its_depth_like_pandoc() -> TestResult {
    let code = Block::CodeBlock(Box::new((Attr::default(), "x".into())));
    assert_rows! { write("t2t")?:
        ast! { BulletList[[BulletList[[Plain["a"]]]]] } => "-   - a\n";
        ast! { BulletList[[BulletList[[Plain["a"]] [Plain["b"]]]]] } => "-   - a\n  - b\n";
        ast! { BulletList[[BulletList[[BulletList[[Plain["a"]]]]]]] } => "-   -     - a\n";
        ast! { BulletList[[OrderedList[[Plain["a"]] [Plain["b"]]]]] } => "-   + a\n  + b\n";
        ast! { BulletList[[BulletList[[Plain["b"]]] Plain["a"]]] } => "-   - b\na\n";
        ast! { BulletList[[Plain["a"] BulletList[[Para["b"] Para["c"]]]]] } => "- a\n  - b\nc\n";
        ast! { BulletList[[Plain["a"] BulletList[[code]]]] } => "- a\n  - ```\nx\n```\n";
    }
    Ok(())
}

#[test]
fn t2t_writer_keeps_the_space_of_an_empty_item_unless_a_nested_list_ends_there() -> TestResult {
    assert_rows! { write("t2t")?:
        ast! { BulletList[[]] } => "- \n";
        ast! { BulletList[[] [Plain["a"]]] } => "- \n- a\n";
        ast! { BulletList[[BulletList[[]]]] } => "-   -\n";
        ast! { BulletList[[BulletList[[] [Plain["a"]]]]] } => "-   - \n  - a\n";
        ast! { BulletList[[Plain["a"] BulletList[[] []]]] } => "- a\n  - \n  -\n";
        ast! { BulletList[[BulletList[[BulletList[]]]]] } => "-   -\n";
        ast! { BulletList[[BulletList[[Plain[]]]]] } => "-   -\n";
        ast! { BulletList[[BulletList[[] [BulletList[]]]] [Plain["z"]]] } => "-   - \n  -\n- z\n";
        ast! { BulletList[[Div[BulletList[[] []]]] [Plain["z"]]] } => "-   - \n  -\n- z\n";
    }
    Ok(())
}

#[test]
fn t2t_writer_keeps_a_flat_list_at_the_margin() -> TestResult {
    assert_rows! { write("t2t")?:
        ast! { BulletList[[Plain["a"]] [Plain["b"]]] } => "- a\n- b\n";
        ast! { BulletList[[Plain["a"] BulletList[[Plain["b"]]]]] } => "- a\n  - b\n";
    }
    Ok(())
}

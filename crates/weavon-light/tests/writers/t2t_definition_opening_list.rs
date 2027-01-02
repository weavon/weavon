//! Checks that the txt2tags writer indents the first line of a list that
//! opens a definition two more spaces, as Pandoc does.

use weavon_ast::{Block, Inline};

use super::{TestResult, write};

fn definition(term: &str, definitions: Vec<Vec<Block>>) -> (Vec<Inline>, Vec<Vec<Block>>) {
    (vec![Inline::Str(term.into())], definitions)
}

#[test]
fn t2t_writer_indents_first_line_of_opening_list_like_pandoc() -> TestResult {
    assert_rows! { write("t2t")?:
        vec![Block::DefinitionList(vec![definition("t", vec![ast! { BulletList[[Plain["a"]]] }])])]
            => ": **t**\n    - a\n";
        vec![Block::DefinitionList(vec![definition("t",
            vec![ast! { BulletList[[Plain["a"]] [Plain["b"]]] }])])]
            => ": **t**\n    - a\n  - b\n";
        vec![Block::DefinitionList(vec![definition("t",
            vec![ast! { OrderedList[[Plain["a"]] [Plain["b"]]] }])])]
            => ": **t**\n    + a\n  + b\n";
        vec![Block::DefinitionList(vec![definition("t",
            vec![ast! { BulletList[[Plain["a"]]] Para["b"] }])])]
            => ": **t**\n    - a\nb\n";
        vec![Block::DefinitionList(vec![definition("t", vec![ast! { BulletList[[Plain["a"]]] }]),
            definition("u", vec![ast! { Plain["d"] }])])]
            => ": **t**\n    - a\n: **u**\n  d\n";
    }
    Ok(())
}

#[test]
fn t2t_writer_keeps_a_list_after_definition_text() -> TestResult {
    let block = Block::DefinitionList(vec![definition(
        "t",
        vec![ast! { Plain["a"] BulletList[[Plain["b"]]] }],
    )]);
    assert_eq!(write("t2t", vec![block])?, ": **t**\n  a\n  - b\n");
    Ok(())
}

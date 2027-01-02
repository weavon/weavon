//! Checks that the txt2tags writer indents a definition list inside a list
//! item to the depth of the item, as Pandoc does.

use weavon_ast::{Block, Inline};

use super::{TestResult, write};

fn plain(text: &str) -> Block {
    Block::Plain(vec![Inline::Str(text.into())])
}

fn definitions(items: &[(&str, &[&str])]) -> Block {
    Block::DefinitionList(
        items
            .iter()
            .map(|(term, defs)| {
                (
                    vec![Inline::Str((*term).into())],
                    defs.iter().map(|d| vec![plain(d)]).collect(),
                )
            })
            .collect(),
    )
}

#[test]
fn t2t_writer_indents_definition_list_in_item_like_pandoc() -> TestResult {
    let td = || definitions(&[("t", &["d"])]);
    let tl =
        |items| Block::DefinitionList(vec![(ast! { "t" }, vec![vec![Block::BulletList(items)]])]);
    assert_rows! { write("t2t")?:
        ast! { BulletList[[Plain["a"] td()]] } => "- a\n  : **t**\n    d\n";
        ast! { BulletList[[td()]] } => "-   : **t**\n    d\n";
        ast! { BulletList[[Plain["a"] td()] [Plain["b"]]] } => "- a\n  : **t**\n    d\n- b\n";
        ast! { BulletList[[Plain["a"] definitions(&[("t", &["d", "e"]), ("u", &["f"])])]] }
            => "- a\n  : **t**\n    d\n    e\n  : **u**\n    f\n";
        ast! { BulletList[[BulletList[[Plain["a"] td()]]]] } => "-   - a\n    : **t**\n      d\n";
        ast! { OrderedList[[td() Plain["z"]]] } => "+   : **t**\n    d\nz\n";
        ast! { BulletList[[Plain["a"] tl(vec![ast! { Plain["x"] }, ast! { Plain["y"] }])]] }
            => "- a\n  : **t**\n        - x\n    - y\n";
        ast! { BulletList[[BulletList[[Plain["a"] tl(vec![ast! { Plain["x"] }])]]]] }
            => "-   - a\n    : **t**\n            - x\n";
    }
    Ok(())
}

#[test]
fn t2t_writer_keeps_top_level_definition_list() -> TestResult {
    assert_eq!(
        write("t2t", vec![definitions(&[("t", &["d"])])])?,
        ": **t**\n  d\n"
    );
    Ok(())
}

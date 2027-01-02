//! Checks that the Vimdoc writer puts a breaking space before a footnote
//! reference, which merges with a space before it and goes away at the start
//! of a line, as Pandoc does.

use weavon_ast::Block;

use super::{TestResult, write};

fn first_line(blocks: Vec<Block>) -> TestResult<String> {
    let text = write("vimdoc", blocks)?;
    Ok(text.lines().next().unwrap_or_default().to_owned())
}

#[test]
fn vimdoc_writer_drops_or_merges_space_before_note_ref_like_pandoc() -> TestResult {
    assert_rows! { first_line?:
        ast! { Para[Note[Para["a"]]] } => "|footnote1|";
        ast! { Para["x" _ Note[Para["a"]]] } => "x |footnote1|";
        ast! { Para["x" SoftBreak Note[Para["a"]]] } => "x |footnote1|";
        ast! { Para[Emph[Note[Para["a"]]]] } => "|footnote1|";
        ast! { Para[Note[Para["a"]] Note[Para["b"]]] } => "|footnote1| |footnote2|";
        ast! { Plain[Note[Para["a"]]] } => "|footnote1|";
    }
    let text = write("vimdoc", ast! { Para["x" LineBreak Note[Para["a"]]] })?;
    assert!(text.starts_with("x\n|footnote1|\n"), "{text:?}");
    Ok(())
}

#[test]
fn vimdoc_writer_keeps_space_between_text_and_note_ref() -> TestResult {
    assert_rows! { first_line?:
        ast! { Para["x" Note[Para["a"]]] } => "x |footnote1|";
        ast! { Para["(" Note[Para["a"]]] } => "( |footnote1|";
    }
    Ok(())
}

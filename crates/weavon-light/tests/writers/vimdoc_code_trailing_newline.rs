//! Checks that the Vimdoc writer treats one final line break of a code block
//! as part of the code, so it does not add an empty line before `<`.

use weavon_ast::{Attr, Block};

use super::{TestResult, write};

fn code(classes: &[&str], text: &str) -> Block {
    let attr = Attr {
        classes: classes.iter().map(|&class| class.into()).collect(),
        ..Attr::default()
    };
    Block::CodeBlock(Box::new((attr, text.into())))
}

#[test]
fn vimdoc_writer_drops_one_final_line_break_of_code_like_pandoc() -> TestResult {
    assert_rows! { write("vimdoc")?:
        vec![code(&[], "x\n\n")] => ">\n    x\n<\n";
        vec![code(&[], "x\n\n\n")] => ">\n    x\n\n<\n";
        vec![code(&[], "\n")] => ">\n<\n";
        vec![code(&[], "\n\n")] => ">\n\n<\n";
        vec![code(&["lua"], "x\n\n")] => ">lua\n    x\n<\n";
        ast! { BulletList[[code(&[], "x\n\n")]] } => "- >\n      x\n<\n";
        ast! { code(&[], "x\n\n") Para["b"] } => ">\n    x\n<\nb\n";
    }
    Ok(())
}

#[test]
fn vimdoc_writer_keeps_code_without_a_final_line_break() -> TestResult {
    assert_rows! { write("vimdoc")?:
        vec![code(&[], "")] => ">\n<\n";
        vec![code(&[], "x")] => ">\n    x\n<\n";
        vec![code(&[], "x\n")] => ">\n    x\n<\n";
        vec![code(&[], "\nx")] => ">\n\n    x\n<\n";
        vec![code(&[], "x\n\ny")] => ">\n    x\n\n    y\n<\n";
    }
    Ok(())
}

//! The expected values are the output of
//! <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

use weavon_ast::{Attr, Block, Inline};

use super::{TestResult, write};

const END: &str = "\u{1b}[0m\u{1b}]8;;\u{1b}\\\n";

const RED: &str = "\u{1b}[22m\u{1b}[23m\u{1b}[31m\u{1b}[49m\u{1b}[24m\u{1b}[29m";

fn str(text: &str) -> Inline {
    Inline::Str(text.into())
}

fn para(items: Vec<Inline>) -> Block {
    Block::Para(items)
}

fn code(text: &str) -> Block {
    Block::CodeBlock(Box::new((Attr::default(), text.into())))
}

#[test]
fn a_last_paragraph_of_white_space_ends_with_a_line_break_like_pandoc() -> TestResult {
    let rule = format!("a¹\n\n{}────────────────────\n\n", " ".repeat(26));
    for white in [Inline::Space, Inline::SoftBreak] {
        assert_rows! { write("ansi")?:
            ast! { Para["a"] Para[(white.clone())] } => format!("a\n{END}");
        }
        let note = Inline::Note(vec![para(vec![str("b")]), para(vec![white])]);
        assert_rows! { write("ansi")?: ast! { Para["a" note] } => format!("{rule}  1. b\n{END}"); }
    }
    assert_rows! { write("ansi")?:
        ast! { Para["a"] Para["b" LineBreak _] } => format!("a\n\nb\n{END}");
        ast! { Para["a"] LineBlock[["b"] [_]] } => format!("a\n\nb\n{END}");
    }
    let x = format!("{RED}x\u{1b}[0m");
    for text in ["x", "x\n"] {
        assert_rows! { write("ansi")?:
            ast! { Para["a"] code(text) Para[_] } => format!("a\n\n    {x}\n{END}");
        }
    }
    Ok(())
}

#[test]
fn white_space_without_text_before_it_adds_no_line_break() -> TestResult {
    assert_rows! { write("ansi")?:
        vec![para(vec![Inline::Space])] => END;
        ast! { Para[_] Para[_] } => END;
    }
    Ok(())
}

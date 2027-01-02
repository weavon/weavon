//! Checks that the ANSI writer keeps the empty lines inside a code block.
//! The expected values are the output of
//! <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

use weavon_ast::{Attr, Block};

use super::{TestResult, write};

const END: &str = "\u{1b}[0m\u{1b}]8;;\u{1b}\\\n";

const RED: &str = "\u{1b}[22m\u{1b}[23m\u{1b}[31m\u{1b}[49m\u{1b}[24m\u{1b}[29m";

const RESET: &str = "\u{1b}[0m";

fn code(text: &str) -> Block {
    Block::CodeBlock(Box::new((Attr::default(), text.into())))
}

fn red(line: &str) -> String {
    format!("{RED}{line}{RESET}")
}

#[test]
fn a_code_block_keeps_its_empty_lines_like_pandoc() -> TestResult {
    let (a, b, c) = (red("a"), red("b"), red("c"));
    for (text, body) in [
        ("a\n\nb", format!("    {a}\n\n    {b}\n\nd")),
        ("a\n\n\nb", format!("    {a}\n\n\n    {b}\n\nd")),
        ("a\n\n\n\nb", format!("    {a}\n\n\n\n    {b}\n\nd")),
        ("a\n\nb\n\nc", format!("    {a}\n\n    {b}\n\n    {c}\n\nd")),
        ("a\n\nb\n", format!("    {a}\n\n    {b}\n\nd")),
    ] {
        assert_rows! { write("ansi")?: ast! { code(text) Para["d"] } => format!("{body}{END}"); }
    }
    assert_rows! { write("ansi")?:
        ast! { BulletList[[CodeBlock "a\n\nb"] [Plain["c"]]] }
            => format!("• {a}\n\n      {b}\n\n• c{END}");
        ast! { BlockQuote[CodeBlock "a\n\nb"] } => format!("│     {a}\n│\n│     {b}\n{END}");
    }
    Ok(())
}

#[test]
fn a_code_block_without_empty_lines_is_unchanged() -> TestResult {
    let (a, b) = (red("a"), red("b"));
    assert_rows! { write("ansi")?:
        ast! { CodeBlock "a\nb" Para["d"] } => format!("    {a}\n    {b}\n\nd{END}");
        ast! { CodeBlock "a\n \nb" Para["d"] }
            => format!("    {a}\n    {}\n    {b}\n\nd{END}", red(" "));
    }
    Ok(())
}

#[test]
fn a_code_block_keeps_its_first_and_last_empty_lines_like_pandoc() -> TestResult {
    let x = red("x");
    let rule = format!("x¹\n\n{}────────────────────\n\n", " ".repeat(26));
    assert_rows! { write("ansi")?:
        ast! { Para["a"] CodeBlock "\n" } => format!("a\n\n\n{END}");
        ast! { Para["a"] CodeBlock "\n\n" } => format!("a\n\n\n\n{END}");
        ast! { Para["a"] CodeBlock "\n" Para["d"] } => format!("a\n\n\nd{END}");
        ast! { CodeBlock "\nx" Para["d"] } => format!("\n    {x}\n\nd{END}");
        ast! { Para["a"] CodeBlock "x\n\n" } => format!("a\n\n    {x}\n\n{END}");
        ast! { BlockQuote[CodeBlock "x\n\n"] Para["d"] } => format!("│     {x}\n│\nd{END}");
        ast! { Para["x" Note[Para["a"] CodeBlock "\n"]] } => format!("{rule}  1. a\n\n\n{END}");
        ast! { Para["x" Note[CodeBlock "\n"]] } => format!("{rule}  1. \n{END}");
    }
    Ok(())
}

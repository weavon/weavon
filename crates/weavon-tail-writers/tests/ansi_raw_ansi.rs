//! The expected compat values are the output of
//! <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

use weavon_ast::{Block, Format, Inline, Meta, Pandoc};
use weavon_core::{CompatMode, Context, Output, WriterOptions};

include!("../../weavon-native/tests/shared/table.rs");

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

const END: &str = "\u{1b}[0m\u{1b}]8;;\u{1b}\\\n";

fn write(blocks: Vec<Block>, mode: CompatMode) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks,
    };
    let writer = weavon_tail_writers::writer("ansi").ok_or("Missing writer.")?;
    let mut context = Context::pure().with_compat(mode);
    let Output::Text(text) = writer.write(&doc, &WriterOptions::default(), &mut context)? else {
        return Err("Expected text output.".into());
    };
    Ok(format!("{text}\n"))
}

fn str(text: &str) -> Inline {
    Inline::Str(text.into())
}

fn raw_block(text: &str) -> Block {
    Block::RawBlock(Box::new((Format("ansi".into()), text.into())))
}

#[test]
fn compat_mode_leaves_out_raw_ansi_like_pandoc() -> TestResult {
    let compat = CompatMode::Pandoc;
    assert_rows! { write?:
        ast! { Para["a"] RawBlock "ansi" "x" }, compat => format!("a{END}");
        ast! { RawBlock "ansi" "x" Para["a"] }, compat => format!("a{END}");
        ast! { Para["a" RawInline "ansi" "X" "b"] }, compat => format!("ab{END}");
    }
    Ok(())
}

#[test]
fn native_mode_writes_raw_ansi() -> TestResult {
    let native = CompatMode::Native;
    assert_rows! { write?:
        ast! { Para["a"] RawBlock "ansi" "x" }, native => format!("a\n\nx{END}");
        ast! { Para["a" RawInline "ansi" "X" "b"] }, native => format!("aXb{END}");
    }
    Ok(())
}

#[test]
fn native_text_code_and_link_targets_show_controls_as_pictures() -> TestResult {
    use weavon_ast::{Attr, Target};

    let input = "a\x1b]0;pwn\x07\x1b[31m\u{9b}\u{202e}b";
    let safe = "a␛]0;pwn␇␛[31m��b";
    let link = Inline::Link(Box::new((
        Attr::default(),
        vec![str(input)],
        Target::new(input, ""),
    )));
    let blocks = ast! {
        Para[str(input) (link) (Inline::Code(Box::new((Attr::default(), input.into()))))]
        (Block::CodeBlock(Box::new((Attr::default(), input.into()))))
    };
    let result = write(blocks.clone(), CompatMode::Native)?;
    assert_eq!(result.matches(safe).count(), 5, "{result:?}");
    assert!(result.contains(&format!("\x1b]8;;{safe}\x1b\\")));
    assert!(!result.contains("\x1b]0;"));
    assert!(write(blocks, CompatMode::Pandoc)?.contains(input));
    Ok(())
}

#[test]
fn only_complete_sgr_survives_raw_ansi_and_each_block_resets() -> TestResult {
    for raw in ["\x1b[31mred", "\x1b[31mred\x1b[0m"] {
        assert_eq!(
            write(vec![raw_block(raw)], CompatMode::Native)?,
            format!("\x1b[31mred{END}")
        );
    }
    let blocks = ast! {
        Para[RawInline "ansi" "\x1b[38;5;8m" "a" RawInline "ansi" "\x1b[0m" "b"
            RawInline "ansi" "\x1b[1m" "c"]
        RawBlock "ansi" "\x1b[38:5:8mred\x1b]0;pwn\x07\x1b[2J\u{9b}\u{2066}\x1b["
        Para["plain\x1b\x01\x0e\x02"]
    };
    assert_eq!(
        write(blocks, CompatMode::Native)?,
        format!(
            "\x1b[38;5;8ma\x1b[0mb\x1b[1mc\x1b[0m\n\n\x1b[38:5:8mred␛]0;pwn␇␛[2J��␛[\x1b[0m\n\nplain␛␁␎␂{END}"
        )
    );
    Ok(())
}

#[test]
fn uppercasing_a_heading_keeps_sgr_terminators_lowercase() -> TestResult {
    let header = Block::Header(Box::new((
        1,
        Default::default(),
        ast! { RawInline "ansi" "\x1b[31mred" },
    )));
    let text = write(ast! { header Para["plain"] }, CompatMode::Native)?;
    assert!(text.contains("\x1b[31mRED\x1b[0m\n\nplain"), "{text:?}");
    Ok(())
}

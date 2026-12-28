//! The expected compat values are the output of
//! <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

use weavon_ast::{Block, Format, Inline, Meta, Pandoc};
use weavon_core::{CompatMode, Context, Output, WriterOptions};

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

fn raw_inline(text: &str) -> Inline {
    Inline::RawInline(Box::new((Format("ansi".into()), text.into())))
}

#[test]
fn compat_mode_leaves_out_raw_ansi_like_pandoc() -> TestResult {
    let compat = CompatMode::Pandoc;
    assert_eq!(
        write(vec![Block::Para(vec![str("a")]), raw_block("x")], compat)?,
        format!("a{END}")
    );
    assert_eq!(
        write(vec![raw_block("x"), Block::Para(vec![str("a")])], compat)?,
        format!("a{END}")
    );
    assert_eq!(
        write(
            vec![Block::Para(vec![str("a"), raw_inline("X"), str("b")])],
            compat
        )?,
        format!("ab{END}")
    );
    Ok(())
}

#[test]
fn native_mode_writes_raw_ansi() -> TestResult {
    let native = CompatMode::Native;
    assert_eq!(
        write(vec![Block::Para(vec![str("a")]), raw_block("x")], native)?,
        format!("a\n\nx{END}")
    );
    assert_eq!(
        write(
            vec![Block::Para(vec![str("a"), raw_inline("X"), str("b")])],
            native
        )?,
        format!("aXb{END}")
    );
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
    let blocks = vec![
        Block::Para(vec![
            str(input),
            link,
            Inline::Code(Box::new((Attr::default(), input.into()))),
        ]),
        Block::CodeBlock(Box::new((Attr::default(), input.into()))),
    ];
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
    let blocks = vec![
        Block::Para(vec![
            raw_inline("\x1b[38;5;8m"),
            str("a"),
            raw_inline("\x1b[0m"),
            str("b"),
            raw_inline("\x1b[1m"),
            str("c"),
        ]),
        raw_block("\x1b[38:5:8mred\x1b]0;pwn\x07\x1b[2J\u{9b}\u{2066}\x1b["),
        Block::Para(vec![str("plain\x1b\x01\x0e\x02")]),
    ];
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
        vec![raw_inline("\x1b[31mred")],
    )));
    let text = write(
        vec![header, Block::Para(vec![str("plain")])],
        CompatMode::Native,
    )?;
    assert!(text.contains("\x1b[31mRED\x1b[0m\n\nplain"), "{text:?}");
    Ok(())
}

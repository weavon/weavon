//! Checks the time of the writer for commands that nest deeply.

#![allow(
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

use std::time::{Duration, Instant};

use weavon_ast::{Block, Inline, Pandoc};
use weavon_core::{Context, WriterOptions, default_extensions};

type Command = fn(Vec<Inline>) -> Inline;

const COMMANDS: [(Command, &str); 4] = [
    (Inline::Emph, "\\emph{"),
    (Inline::Strong, "\\textbf{"),
    (Inline::Underline, "\\ul{"),
    (Inline::Strikeout, "\\st{"),
];

fn word(text: &str) -> Inline {
    Inline::Str(text.into())
}

/// A note with two paragraphs, which splits each command around it.
fn long_note() -> Inline {
    Inline::Note(vec![
        Block::Para(vec![word("one")]),
        Block::Para(vec![word("two")]),
    ])
}

fn nested(command: Command, depth: usize, inner: Vec<Inline>) -> Inline {
    (0..depth).fold(command(inner), |inline, _| command(vec![inline]))
}

/// Writes `inline` on a thread with a large stack. Gives the output and the
/// shortest time of three runs.
fn write(inline: Inline) -> (String, Duration) {
    std::thread::Builder::new()
        .stack_size(1 << 30)
        .spawn(move || {
            let doc = Pandoc {
                blocks: vec![Block::Para(vec![inline])],
                ..Default::default()
            };
            let mut options = WriterOptions::default();
            options.extensions = default_extensions("latex");
            let mut context = Context::pure();
            context.limits.max_nesting_depth = 40_000;
            let mut output = String::new();
            let mut time = Duration::MAX;
            for _ in 0..3 {
                let start = Instant::now();
                let text = weavon_latex::write_latex(&doc, &options, &mut context).unwrap();
                time = time.min(start.elapsed());
                output = text.to_string();
            }
            (output, time)
        })
        .unwrap()
        .join()
        .unwrap()
}

fn assert_linear(name: &str, depth: usize, input: impl Fn(usize) -> Inline) {
    let (_, small) = write(input(depth / 4));
    let (_, large) = write(input(depth));
    assert!(
        large < small * 9 + Duration::from_millis(300),
        "{name}: {small:?} for {} levels and {large:?} for {depth} levels",
        depth / 4
    );
}

#[test]
fn nested_commands_take_linear_time() {
    for (command, name) in COMMANDS {
        assert_linear(name, 8_000, |depth| nested(command, depth, vec![word("x")]));
    }
}

#[test]
fn nested_commands_around_a_long_note_take_linear_time() {
    for (command, name) in COMMANDS {
        assert_linear(name, 8_000, |depth| {
            nested(command, depth, vec![word("x"), long_note(), word("y")])
        });
    }
}

#[test]
fn a_long_note_splits_each_command_at_each_depth() {
    for (command, start) in COMMANDS {
        for depth in [0, 1, 2, 7] {
            let (output, _) = write(nested(
                command,
                depth,
                vec![word("x"), long_note(), word("y")],
            ));
            let open = start.repeat(depth + 1);
            let close = "}".repeat(depth + 1);
            assert_eq!(
                output.trim_end(),
                format!("{open}x{close}\\footnote{{one\n\n  two}}{open}y{close}"),
                "{start} at depth {depth}"
            );
        }
    }
}

#[test]
fn a_command_in_a_span_or_after_a_command_splits() {
    let inner = nested(Inline::Emph, 1, vec![word("x"), long_note(), word("y")]);
    let split = "\\emph{\\emph{x}}\\footnote{one\n\n  two}\\emph{\\emph{y}}";
    let (output, _) = write(Inline::Strong(vec![Inline::span(
        Default::default(),
        vec![inner.clone()],
    )]));
    assert_eq!(output.trim_end(), format!("\\textbf{{{{{split}}}}}"));
    let (output, _) = write(Inline::Strong(vec![
        nested(Inline::Emph, 1, vec![word("a")]),
        inner,
    ]));
    assert_eq!(
        output.trim_end(),
        "\\textbf{\\emph{\\emph{a}}\\emph{\\emph{x}}}\\footnote{one\n\n  two}\\textbf{\\emph{\\emph{y}}}"
    );
}

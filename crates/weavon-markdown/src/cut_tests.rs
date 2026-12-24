//! Text that ends at a block tag or at raw TeX that is a block, where no
//! block can follow. Pandoc drops the text after the cut.

use std::time::Instant;

use weavon_core::{Context, Error, ReaderOptions, default_extensions};

fn constructs(inline: &str) -> Vec<(&'static str, String)> {
    let dashes = "-".repeat(70);
    let table_row = format!("{inline:<66} b");
    let head = format!("{:<66} b\n{} ---\n", "a", "-".repeat(66));
    vec![
        ("title", format!("% {inline}\n\nz\n")),
        ("author", format!("% t\n% {inline}\n\nz\n")),
        ("date", format!("% t\n% a\n% {inline}\n\nz\n")),
        (
            "pipe table",
            format!("| {inline} | b |\n|---|---|\n| c | d |\n"),
        ),
        ("simple table", format!("{head}{table_row}\n")),
        (
            "multiline table",
            format!("{dashes}\n{head}{table_row}\n\nc\n{dashes}\n"),
        ),
        ("line block", format!("| {inline}\n| b\n")),
        ("term", format!("t {inline}\n:   d\n")),
        ("note", format!("x^[{inline}]\n")),
        ("link", format!("[{inline}](u)\n")),
    ]
}

fn resource_path(input: &str) -> Vec<String> {
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("markdown");
    let mut context = Context::pure();
    let start = context.state.resource_path.len();
    crate::read_markdown(input, "", &options, &mut context).expect("the input is valid");
    context.state.resource_path[start..]
        .iter()
        .map(ToString::to_string)
        .collect()
}

/// Pandoc reads the raw TeX blocks at the cut before it drops the text, so
/// their folders are in the resource path. The expected values are from the
/// oracle, which embeds an image from the folder or cannot find it.
#[test]
fn a_cut_keeps_the_folders_of_the_raw_tex_blocks_at_the_cut() {
    for (inline, found) in [
        (r"\graphicspath{{sub/}}", true),
        (r"a \graphicspath{{sub/}}", true),
        (r"a \graphicspath{{sub/}} b", true),
        (r"a \section{q} \graphicspath{{sub/}}", true),
        (r"\section{q}\newpage \graphicspath{{sub/}}", true),
        (r"\section{q} \def\x{y} \graphicspath{{sub/}}", true),
        (r"\begin{center}a\end{center} \graphicspath{{sub/}}", true),
        (r"\section{q} \foo[a] \graphicspath{{sub/}}", true),
        (r"\section{q} \foo{b}\newpage \graphicspath{{sub/}}", true),
        (r"\section{q} \vspace{1em} \graphicspath{{sub/}}", true),
        (r"\section{q} \begingroup \graphicspath{{sub/}}", true),
        (r"\section{q} \begin{x} b \graphicspath{{sub/}}", true),
        (r"\section{q}{b} \graphicspath{{sub/}}", false),
        (r"\section{q} \noindent \graphicspath{{sub/}}", false),
        (r"\section{q} b \graphicspath{{sub/}}", false),
        (r"\section{q} \textbf{b} \graphicspath{{sub/}}", false),
        (r"\section{q} \foo{b} \graphicspath{{sub/}}", false),
        (r"\section{q} $x$ \graphicspath{{sub/}}", false),
        (r"<div>\graphicspath{{sub/}}", false),
        (r"`\graphicspath{{sub/}}` \section{q}", false),
    ] {
        let expected: &[&str] = if found { &["sub/"] } else { &[] };
        for (construct, input) in constructs(inline) {
            assert_eq!(resource_path(&input), expected, "{construct}: {inline}");
        }
    }
}

fn line_cut_after_the_deadline(
    text: &str,
    deadline_steps: usize,
) -> (Option<usize>, Option<Error>, u64) {
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("markdown");
    let mut parser = crate::block::new_parser(&options, "", 128);
    parser.split_budget = text.len();
    parser.deadline = Some(Instant::now());
    parser.deadline_steps = deadline_steps;
    crate::STEPS.with(|steps| steps.set(0));
    let cut = crate::block::Cold(&mut parser).line_cut(text);
    (
        cut,
        parser.read_error.take(),
        crate::STEPS.with(std::cell::Cell::get),
    )
}

#[test]
fn the_scan_for_a_cut_stops_at_the_deadline() {
    for unit in [r"\a ", r"[\a ", r"<b>\a "] {
        let work = |n: usize| {
            let (cut, error, steps) = line_cut_after_the_deadline(&unit.repeat(n), 0);
            assert_eq!(cut, None, "{unit}");
            assert!(matches!(error, Some(Error::Timeout)), "{unit}: {error:?}");
            steps
        };
        let line = |n: usize| (unit.len() * n) as u64;
        assert!(work(20_000) < line(20_000) + 1_000, "{unit}");
    }
}

#[test]
fn the_scan_of_a_long_command_stops_at_the_deadline() {
    let text = format!("{}{}", r"\section{".repeat(16), "<a ".repeat(20_000));
    let (cut, error, steps) = line_cut_after_the_deadline(&text, 1);
    assert_eq!(cut, None);
    assert!(matches!(error, Some(Error::Timeout)), "{error:?}");
    assert!(steps < 2 * text.len() as u64, "{steps} steps");
}

/// The parser reads the time at each 256th step, and these inputs need fewer
/// steps outside the scan of the commands.
#[test]
fn the_scan_of_raw_tex_blocks_stops_at_the_deadline() {
    let commands = r"\a ".repeat(40_000);
    for (construct, input) in [
        ("paragraph", format!("x\n\n{commands}\n")),
        ("paragraphs", format!("x\n\n{commands}\n\n{commands}\n")),
        ("term", format!("x\n\n{commands}\n:   d\n")),
        ("list item", format!("x\n\n- {commands}\n")),
        ("block quote", format!("x\n\n> {commands}\n")),
        ("div", format!("x\n\n<div>\n\n{commands}\n\n</div>\n")),
        (
            "letters",
            format!("x\n\n\\makeatletter {}\n", r"\a@b ".repeat(40_000)),
        ),
    ] {
        let mut options = ReaderOptions::default();
        options.extensions = default_extensions("markdown");
        let mut parser = crate::block::new_parser(&options, "", 128);
        parser.deadline = Some(Instant::now());
        parser.deadline_steps = 1;
        let result = parser.parse_document(&input, &|| unreachable!());
        assert!(matches!(result, Err(Error::Timeout)), "{construct}");
    }
}

#[test]
fn the_read_of_long_paragraphs_stops_at_the_deadline() {
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("markdown");
    let mut parser = crate::block::new_parser(&options, "", 128);
    parser.deadline = Some(Instant::now());
    parser.deadline_steps = 1;
    crate::STEPS.with(|steps| steps.set(0));
    let input = ("ab ".repeat(40_000) + "\n\n").repeat(3);
    let result = parser.parse_document(&input, &|| unreachable!());
    assert!(matches!(result, Err(Error::Timeout)));
    let steps = crate::STEPS.with(std::cell::Cell::get);
    // The search for the lines reads each byte one time.
    assert!(steps < 3 * input.len() as u64 / 2, "{steps} steps");
}

#[test]
fn the_scan_for_a_cut_grows_linearly() {
    let steps = |cell: &str| {
        let mut options = ReaderOptions::default();
        options.extensions = default_extensions("markdown");
        let mut context = Context::pure();
        crate::STEPS.with(|steps| steps.set(0));
        crate::read_markdown(
            &format!("| h |\n|---|\n| {cell} |\n"),
            "",
            &options,
            &mut context,
        )
        .expect("the input is valid");
        crate::STEPS.with(std::cell::Cell::get)
    };
    for (unit, end) in [
        (r"\a ", ""),
        (r"\section{", ""),
        (r"[\section{", ""),
        (r"[\begin{a} ] ", r"\end{a}"),
        (r"\begin{", ""),
        ("[a](b[c) ", "<div>"),
        ("[", "<div>"),
    ] {
        let small = steps(&(unit.repeat(400) + end)).max(1);
        let large = steps(&(unit.repeat(1600) + end));
        assert!(
            large <= small.saturating_mul(6),
            "{unit}: {small} then {large}"
        );
    }
}

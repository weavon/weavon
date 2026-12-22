//! Text that ends at a block tag or at raw TeX that is a block, where no
//! block can follow. Pandoc drops the text after the cut.

use weavon_core::{Context, ReaderOptions, default_extensions};

/// One text for each construct that drops the text after a cut. The text
/// `@` is the inline text of the construct.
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
        ("term", format!("{inline}\n:   d\n")),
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
        (r"\section{q} \centering \graphicspath{{sub/}}", true),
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

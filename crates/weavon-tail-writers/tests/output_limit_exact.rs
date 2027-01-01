//! Checks that a writer accepts an output as long as the output limit and
//! refuses a longer one.

use weavon_ast::{Attr, Block, ColSpec, Inline, Pandoc, Table, Target};
use weavon_core::{Context, Output, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(format: &str, doc: &Pandoc, max_output_size: u64) -> TestResult<String> {
    let mut context = Context::pure();
    context.limits.max_output_size = max_output_size;
    let writer = weavon_tail_writers::writer(format).ok_or("Missing writer.")?;
    match writer.write(doc, &WriterOptions::default(), &mut context)? {
        Output::Text(text) => Ok(text.to_string()),
        Output::Binary(_) => Err("Expected text output.".into()),
    }
}

fn image(alt: &str) -> Block {
    let alt = vec![Inline::Emph(vec![Inline::Str(alt.into())])];
    Block::Plain(vec![Inline::image(
        Attr::default(),
        alt,
        Target::new("u", ""),
    )])
}

fn code(text: &str) -> Inline {
    Inline::Code(Box::new((Attr::default(), text.into())))
}

fn table(style: &str) -> Block {
    Block::Table(Box::new(Table {
        attr: Attr::new("", vec![], vec![("custom-style".into(), style.into())]),
        col_specs: vec![ColSpec::default()].into(),
        ..Table::default()
    }))
}

#[test]
fn an_output_as_long_as_the_limit_passes() -> TestResult {
    let quotes = "’".repeat(300);
    let alt = "'".repeat(300);
    let ats = "@@".repeat(300);
    let cases = [
        (
            "bbcode",
            image(&quotes),
            format!("[img alt=\"{alt}\"]u[/img]"),
        ),
        (
            "bbcode_fluxbb",
            image(&quotes),
            format!("[img=i{alt}/i]u[/img]"),
        ),
        ("bbcode_phpbb", image(&quotes), "[img]u[/img]".to_owned()),
        (
            "texinfo",
            Block::Para(vec![code(&"@".repeat(300))]),
            format!("@example\n{ats}\n@end example"),
        ),
        (
            "texinfo",
            Block::Plain(vec![Inline::Str("a".into()), code(&"@".repeat(300))]),
            format!("a@code{{{ats}}}"),
        ),
        (
            "icml",
            table(&"&".repeat(300)),
            format!("TableStyle/{}\"", "&amp;".repeat(300)),
        ),
    ];
    for (format, block, expected) in cases {
        let doc = Pandoc {
            blocks: vec![block],
            ..Pandoc::default()
        };
        let output = write(format, &doc, u64::MAX)?;
        assert!(output.contains(&expected), "{format}: {output}");
        let size = output.len() as u64;
        assert_eq!(write(format, &doc, size)?, output, "{format}");
        let Err(error) = write(format, &doc, size - 1) else {
            return Err(format!("{format} passed the output limit.").into());
        };
        assert_eq!(error.to_string(), "The output exceeds the size limit.");
    }
    Ok(())
}

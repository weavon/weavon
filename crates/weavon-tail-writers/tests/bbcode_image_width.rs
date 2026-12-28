//! Checks the width of an image in each BBCode dialect. The expected values
//! are the output of <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

use weavon_ast::{Attr, Block, Inline, Meta, Pandoc, Target};
use weavon_core::{Context, Output, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(format: &str, blocks: Vec<Block>) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks,
    };
    let writer = weavon_tail_writers::writer(format).ok_or("Missing writer.")?;
    let Output::Text(text) = writer.write(&doc, &WriterOptions::default(), &mut Context::pure())?
    else {
        return Err("Expected text output.".into());
    };
    Ok(text.to_string())
}

fn image(widths: &[&str], alt: &str, url: &str, title: &str) -> Inline {
    let attributes = widths
        .iter()
        .map(|width| ("width".into(), (*width).into()))
        .collect();
    let alt = if alt.is_empty() {
        vec![]
    } else {
        vec![Inline::Str(alt.into())]
    };
    Inline::Image(Box::new((
        Attr::new("", vec![], attributes),
        alt,
        Target::new(url, title),
    )))
}

#[test]
fn only_xenforo_writes_a_whole_percent_width_like_pandoc() -> TestResult {
    let blocks = vec![Block::Plain(vec![
        image(&["40%"], "Alt", "a.jpg", "T"),
        Inline::Space,
        image(&["40px"], "", "b.jpg", ""),
        Inline::Space,
        image(&["40%", "5.5%"], "", "c.jpg", ""),
        Inline::Space,
        image(&["40px", "007%"], "", "d.jpg", ""),
    ])];
    let plain = "[img]b.jpg[/img] [img]c.jpg[/img] [img]d.jpg[/img]";
    let cases = [
        (
            "bbcode",
            format!("[img alt=\"Alt\" title=\"T\"]a.jpg[/img] {plain}"),
        ),
        ("bbcode_fluxbb", format!("[img=Alt]a.jpg[/img] {plain}")),
        (
            "bbcode_hubzilla",
            format!("[img alt=\"Alt\" title=\"T\"]a.jpg[/img] {plain}"),
        ),
        ("bbcode_phpbb", format!("[img]a.jpg[/img] {plain}")),
        ("bbcode_steam", String::new()),
        (
            "bbcode_xenforo",
            "[img alt=\"Alt\" title=\"T\" width=40%]a.jpg[/img] [img]b.jpg[/img] \
             [img]c.jpg[/img] [img width=007%]d.jpg[/img]"
                .to_owned(),
        ),
    ];
    for (format, expected) in cases {
        assert_eq!(
            write(format, blocks.clone())?.trim_end(),
            expected,
            "{format}"
        );
    }
    Ok(())
}

//! Checks how the Typst writer writes a link whose text is its target.

use weavon_ast::{Attr, Block, Inline, Meta, Pandoc, Target};
use weavon_core::{CompatMode, Context, Output, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(inlines: Vec<Inline>, mode: CompatMode) -> TestResult<String> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks: vec![Block::Para(inlines)],
    };
    let writer = weavon_typst::writer("typst").ok_or("Missing writer.")?;
    let Output::Text(mut text) = writer.write(
        &doc,
        &WriterOptions::default(),
        &mut Context::pure().with_compat(mode),
    )?
    else {
        return Err("Expected text output.".into());
    };
    if !text.ends_with('\n') {
        text.push('\n');
    }
    Ok(text.to_string())
}

fn link(text: &str, url: &str) -> Inline {
    Inline::link(
        Attr::default(),
        vec![Inline::Str(text.into())],
        Target::new(url, ""),
    )
}

#[test]
fn typst_writer_drops_the_body_of_a_link_to_its_own_text_like_pandoc() -> TestResult {
    let cases = [
        (vec![link("u", "u")], "#link(\"u\")\n"),
        (vec![link("./a.html", "./a.html")], "#link(\"./a.html\")\n"),
        (vec![link("a]b", "a]b")], "#link(\"a]b\")\n"),
        (vec![link("", "")], "#link(\"\")\n"),
        (vec![link("#x", "#x")], "#link(<x>)\n"),
        (vec![link("#a b", "#a b")], "#link(label(\"a b\"))\n"),
        (
            vec![
                Inline::Str("a".into()),
                link("u", "u"),
                Inline::Str("b".into()),
            ],
            "a#link(\"u\")b\n",
        ),
        (
            vec![link("https://x.org", "https://x.org")],
            "#link(\"https://x.org\")\n",
        ),
        (vec![link("x", "u")], "#link(\"u\")[x]\n"),
        (vec![link("x", "#x")], "#link(<x>)[x]\n"),
    ];
    for (inlines, expected) in cases {
        assert_eq!(write(inlines, CompatMode::Pandoc)?, expected);
    }
    Ok(())
}

#[test]
fn typst_writer_keeps_the_body_of_an_internal_link_to_its_own_text_in_native_mode() -> TestResult {
    let cases = [
        (link("#x", "#x"), "#link(<x>)[\\#x]\n"),
        (link("u", "u"), "#link(\"u\")\n"),
    ];
    for (inline, expected) in cases {
        assert_eq!(write(vec![inline], CompatMode::Native)?, expected);
    }
    Ok(())
}

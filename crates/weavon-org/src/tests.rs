use std::io;

use weavon_ast::{Attr, Block, Inline, Pandoc};
use weavon_core::shared::stringify;
use weavon_core::{
    Context, Error, Host, LogMessage, PureHost, Reader, ReaderOptions, Result, Source, Sources,
    Writer, WriterOptions, default_extensions,
};
use weavon_templates::Template;

use crate::{reader, writer};

mod blocks;
mod documents;
mod includes;
mod limits;
mod lists;

fn read(input: &str, context: &mut Context) -> Result<Pandoc> {
    read_sources(&Sources::from_text(input), context)
}

fn read_sources(sources: &Sources, context: &mut Context) -> Result<Pandoc> {
    let Some(Reader::Text(reader)) = reader("org") else {
        return Err(weavon_core::Error::App("Missing Org reader.".into()));
    };
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("org");
    reader.read(sources, &options, context)
}

#[test]
fn citation_keys_keep_marks_only_in_native_mode() -> Result<()> {
    let Some(Reader::Text(org)) = reader("org") else {
        return Err(Error::App("Missing Org reader.".into()));
    };
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("org");
    for (native, key) in [(false, "ह"), (true, "हिन्दी")] {
        options.native_features = native;
        for input in ["[cite:@हिन्दी]", "cite:हिन्दी"] {
            let doc = org.read(&Sources::from_text(input), &options, &mut Context::pure())?;
            let [Block::Para(inlines)] = doc.blocks.as_slice() else {
                panic!("no paragraph in {input}");
            };
            let Some(Inline::Cite(cite)) = inlines.first() else {
                panic!("no citation in {input}");
            };
            assert_eq!(cite.0[0].id, key, "{input}");
        }
    }
    Ok(())
}

fn write(doc: &Pandoc, options: &WriterOptions, context: &mut Context) -> Result<String> {
    let Some(Writer::Text(writer)) = writer("org") else {
        return Err(weavon_core::Error::App("Missing Org writer.".into()));
    };
    assert!(writer.renders_template());
    writer
        .write(doc, options, context)
        .map(weavon_ast::Text::into_string)
}

/// Runs one text writer of `weavon-native` or this crate.
fn run_writer(name: &str, doc: &Pandoc, options: &WriterOptions) -> Result<String> {
    let writer = if name == "native" {
        weavon_native::writer(name)
    } else {
        writer(name)
    };
    let Some(Writer::Text(writer)) = writer else {
        return Err(Error::App(format!("Missing writer {name}.").into()));
    };
    writer
        .write(doc, options, &mut Context::pure())
        .map(weavon_ast::Text::into_string)
}

fn assert_pandoc_blocks(cases: &[(&str, &str)]) -> Result<()> {
    let Some(Reader::Text(native)) = weavon_native::reader("native") else {
        return Err(Error::App("Missing native reader.".into()));
    };
    let Some(Reader::Text(org)) = reader("org") else {
        return Err(Error::App("Missing Org reader.".into()));
    };
    // The command line reads with 72 columns, which sets table column widths.
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("org");
    options.columns = 72;
    for (input, expected) in cases {
        let expected = native.read(
            &Sources::from_text(*expected),
            &ReaderOptions::default(),
            &mut Context::pure(),
        )?;
        let actual = org.read(&Sources::from_text(*input), &options, &mut Context::pure())?;
        assert_eq!(actual.blocks, expected.blocks, "{input:?}");
    }
    Ok(())
}

#[test]
fn reader_preserves_non_ascii_spaces() -> Result<()> {
    assert_pandoc_blocks(&[
        ("3\u{a0}kg\n", "[Para [Str \"3\\160kg\"]]"),
        ("10\u{202f}000\n", "[Para [Str \"10\\8239\\&000\"]]"),
        (
            "\u{3000}見出し\u{3000}\n",
            "[Para [Str \"\\12288見出し\\12288\"]]",
        ),
        ("*3\u{a0}kg*\n", "[Para [Strong [Str \"3\\160kg\"]]]"),
        ("3  \tkg\n", "[Para [Str \"3\",Space,Str \"kg\"]]"),
    ])
}

#[test]
fn a_token_inside_plain_text_starts_only_at_its_boundary() -> Result<()> {
    assert_pandoc_blocks(&[
        (
            "(http://a.b) x.http://c.d 9http://e.f\n",
            "[Para [Str \"(\",Link (\"\",[],[]) [Str \"http://a.b\"] (\"http://a.b\",\"\"),Str \")\",Space,Str \"x.\",Link (\"\",[],[]) [Str \"http://c.d\"] (\"http://c.d\",\"\"),Space,Str \"9http://e.f\"]]",
        ),
        (
            "a--b c...d e-f. g\n",
            "[Para [Str \"a\\8211b\",Space,Str \"c\\8230d\",Space,Str \"e-f.\",Space,Str \"g\"]]",
        ),
        (
            "(src_c{x}) dsrc_c{x} é*b* -*b* a.b/c/\n",
            "[Para [Str \"(\",Code (\"\",[\"c\"],[]) \"x\",Str \")\",Space,Str \"dsrc\",Subscript [Str \"c\"],Str \"{x}\",Space,Str \"\\233*b*\",Space,Str \"-\",Strong [Str \"b\"],Space,Str \"a.b/c/\"]]",
        ),
    ])
}

//! Checks that the ANSI writer uses the selected highlight style.
//! The expected values are the output of
//! <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.

use weavon_ast::{Attr, Block, Meta, Pandoc};
use weavon_core::{Context, HighlightMethod, LoadedFile, LogMessage, Output, WriterOptions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn write(attr: Attr, code: &str, options: &WriterOptions) -> TestResult<(String, Vec<LogMessage>)> {
    let doc = Pandoc {
        meta: Meta::default(),
        blocks: vec![Block::CodeBlock(Box::new((attr, code.into())))],
    };
    let writer = weavon_tail_writers::writer("ansi").ok_or("Missing writer.")?;
    let mut context = Context::pure();
    let Output::Text(text) = writer.write(&doc, options, &mut context)? else {
        return Err("Expected text output.".into());
    };
    let text = text
        .strip_suffix("\u{1b}]8;;\u{1b}\\")
        .ok_or("Missing end of the document.")?
        .replace('\u{1b}', "~");
    Ok((text, context.log().to_vec()))
}

fn class(name: &str) -> Attr {
    Attr {
        classes: vec![name.into()],
        ..Attr::default()
    }
}

#[test]
fn the_selected_style_gives_the_colours() -> TestResult {
    for (style, expected) in [
        (
            "pygments",
            "    ~[0m~[0m~[22;23;24m~[31;22;23;24m<~[0m~[22;23;24m~[32;1;23;24mb~[0m~[22;23;24m~[31;22;23;24m>~[0m~[22;23;24m~[91;1;23;24m&~[0m~[22;23;24m~[0m~[0m",
        ),
        (
            "kate",
            "    ~[0m~[30;107;22;23;24m~[36;107;22;23;24m<~[30;107;22;23;24m~[30;107;1;23;24mb~[30;107;22;23;24m~[36;107;22;23;24m>~[30;107;22;23;24m~[31;107;22;23;4m&~[30;107;22;23;24m~[0m~[0m",
        ),
        (
            "monochrome",
            "    ~[0m~[0m~[22;23;24m~[0m~[22;23;4m<~[0m~[22;23;24m~[0m~[1;23;24mb~[0m~[22;23;24m~[0m~[22;23;4m>~[0m~[22;23;24m~[0m~[1;23;24m&~[0m~[22;23;24m~[0m~[0m",
        ),
    ] {
        let mut options = WriterOptions::default();
        options.highlight_style = Some(style.into());
        let (text, log) = write(class("html"), "<b>&", &options)?;
        assert_eq!(text, expected, "{style}");
        assert!(log.is_empty());
    }
    Ok(())
}

#[test]
fn a_theme_file_gives_the_colours_of_line_numbers_and_tokens() -> TestResult {
    let theme = r##"{"text-color":"#c0c0c0","background-color":"#000080","line-number-color":"#a01010","line-number-background-color":"#f0f0f0","text-styles":{"Keyword":{"text-color":null,"background-color":"#fefe01","bold":false,"italic":true,"underline":true}}}"##;
    let mut options = WriterOptions::default();
    options.highlight_theme = Some(LoadedFile {
        path: "a.theme".into(),
        bytes: theme.as_bytes().into(),
    });
    let attr = Attr {
        classes: vec!["html".into(), "numberLines".into()],
        attributes: vec![("startFrom".into(), "9".into())],
        ..Attr::default()
    };
    let (text, _) = write(attr, "<b>", &options)?;
    assert_eq!(
        text,
        "    ~[0m~[37;44;22;23;24m~[31;107;22;23;24m9~[37;44;22;23;24m\t~[37;44;22;23;24m<~[37;44;22;23;24m~[37;103;22;3;4mb~[37;44;22;23;24m~[37;44;22;23;24m>~[37;44;22;23;24m~[0m~[0m"
    );
    Ok(())
}

#[test]
fn the_idiomatic_method_gives_plain_code_and_a_warning() -> TestResult {
    let mut options = WriterOptions::default();
    options.highlight_method = HighlightMethod::Idiomatic;
    for attr in [class("html"), Attr::default()] {
        let (text, log) = write(attr, "<b>", &options)?;
        assert_eq!(text, "    ~[22m~[23m~[31m~[49m~[24m~[29m<b>~[0m");
        assert_eq!(
            log,
            [LogMessage::CouldNotHighlight(
                "no idiomatic highlighting in ANSI".into()
            )]
        );
    }
    Ok(())
}

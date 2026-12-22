//! Checks the readers and writers of the WebVTT and SubRip formats.

use weavon_ast::{Attr, Block, Inline, Meta, Pandoc, Text};
use weavon_core::{
    CompatMode, Context, Error, LogMessage, Output, Reader, ReaderOptions, Result, Sources, Writer,
    WriterOptions, default_extensions,
};

const WEBVTT: &str = include_str!("fixtures/captions.vtt");
const SUBRIP: &str = include_str!("fixtures/movie.srt");

fn native() -> Context {
    let mut context = Context::pure();
    context.set_compat_mode(CompatMode::Native);
    context
}

fn read_in(name: &str, text: &str, context: &mut Context) -> Result<Pandoc> {
    match weavon_light::reader(name) {
        Some(Reader::Text(reader)) => reader.read(
            &Sources::from_text(text),
            &ReaderOptions::default(),
            context,
        ),
        _ => Err(Error::UnknownReader(name.into())),
    }
}

fn read(name: &str, text: &str) -> Result<Pandoc> {
    read_in(name, text, &mut native())
}

fn write_with(writer: Option<Writer>, doc: &Pandoc) -> Result<String> {
    let writer = writer.ok_or_else(|| Error::UnknownWriter("".into()))?;
    let mut options = WriterOptions::default();
    options.extensions = default_extensions("markdown");
    let output = writer.write(doc, &options, &mut native())?;
    Ok(match output {
        Output::Text(text) => text.to_string(),
        Output::Binary(_) => String::new(),
    })
}

fn write(name: &str, doc: &Pandoc) -> Result<String> {
    write_with(weavon_light::writer(name), doc)
}

fn markdown(doc: &Pandoc) -> Result<String> {
    write_with(weavon_markdown_writer::writer("markdown"), doc)
}

fn paragraphs(blocks: Vec<Block>) -> Pandoc {
    Pandoc {
        meta: Meta::default(),
        blocks,
    }
}

fn str(text: &str) -> Inline {
    Inline::Str(text.into())
}

#[test]
fn webvtt_cues_keep_times_names_settings_and_markup() -> Result<()> {
    let doc = read("webvtt", WEBVTT)?;
    assert_eq!(
        markdown(&doc)?.trim_end(),
        r#"::: {.cue start="00:00:01.000" end="00:00:04.500" cue-id="intro" settings="line:85% align:center"}
[Welcome to the *old* harbor.]{.loud speaker="Ana Moreau"}\
[Thank you & hello.]{speaker="Li"}
:::

::: {.cue start="00:00:05.000" end="00:00:08.250"}
The boat is [Aurora]{.name}, or [Aurore]{lang="fr"}.\
It leaves at **9 [sharp]{.underline}**.
:::

::: {.cue start="01:02:03.004" end="01:02:05.000"}
[漢[kan]{.rt}]{.ruby} 1 \< 2 km
:::"#
        .replace("2 km", "2\u{A0}km")
    );
    let meta = |key: &str| doc.meta.0.get(key).map(weavon_core::shared::stringify_meta);
    assert_eq!(meta("title").as_deref(), Some("Harbor tour"));
    assert_eq!(meta("lang").as_deref(), Some("en"));
    Ok(())
}

#[test]
fn subrip_cues_keep_times_and_markup() -> Result<()> {
    assert_eq!(
        markdown(&read("srt", SUBRIP)?)?.trim_end(),
        r#"::: {.cue start="00:00:01.000" end="00:00:04.500"}
Welcome to the *old* harbor.\
It is 9 **sharp**.
:::

::: {.cue start="00:00:05.000" end="00:00:08.250"}
\- Is 1 \< 2?\
\- Yes, & 2 \> 1.
:::

::: {.cue start="01:02:03.004" end="01:02:05.000"}
1984
:::"#
    );
    Ok(())
}

#[test]
fn a_written_file_gives_the_same_document() -> Result<()> {
    for (name, input) in [("webvtt", WEBVTT), ("srt", SUBRIP)] {
        let doc = read(name, input)?;
        let text = write(name, &doc)?;
        let mut again = read(name, &text)?;
        // The writer has no place for the language of the whole file.
        if let Some(lang) = doc.meta.0.get("lang") {
            again.meta.insert("lang", lang.clone());
        }
        assert_eq!(again, doc, "{name}");
        assert_eq!(write(name, &again)?, text, "{name}");
    }
    Ok(())
}

#[test]
fn webvtt_converts_to_subrip_and_back() -> Result<()> {
    let subrip = write("srt", &read("vtt", WEBVTT)?)?;
    assert!(subrip.starts_with(
        "1\n00:00:01,000 --> 00:00:04,500\n\
         Ana Moreau: Welcome to the <i>old</i> harbor.\nLi: Thank you & hello.\n\n2\n"
    ));
    let webvtt = write("vtt", &read("srt", SUBRIP)?)?;
    assert!(webvtt.contains(
        "00:00:05.000 --> 00:00:08.250\n- Is 1 &lt; 2?\n- Yes, &amp; 2 &gt; 1.\n\n01:02:03.004"
    ));
    Ok(())
}

#[test]
fn paragraphs_become_cues_that_follow_each_other() -> Result<()> {
    let words = vec![str("word"); 20];
    let words: Vec<Inline> = words
        .into_iter()
        .flat_map(|word| [word, Inline::Space])
        .collect();
    let doc = paragraphs(vec![
        Block::header(1, Attr::default(), vec![str("A&B")]),
        Block::Para(words),
        Block::BulletList(vec![vec![Block::Plain(vec![str("item")])]]),
    ]);
    let line = ["word"; 15].join(" ");
    assert_eq!(
        write("webvtt", &doc)?,
        format!(
            "WEBVTT\n\n00:00:00.000 --> 00:00:01.000\nA&amp;B\n\n\
             00:00:01.000 --> 00:00:06.000\n{line}\n\n\
             00:00:06.000 --> 00:00:07.666\nword word word word word\n\n\
             00:00:07.666 --> 00:00:08.666\nitem"
        )
    );
    Ok(())
}

#[test]
fn text_cannot_end_a_cue_or_start_one() -> Result<()> {
    let time = "00:00:01.000 --> 00:00:02.000";
    let text = |text: &str| {
        Block::Para(vec![
            str(text),
            Inline::LineBreak,
            Inline::LineBreak,
            str("b"),
        ])
    };
    let attributes: Vec<(Text, Text)> = vec![
        ("start".into(), "00:00:00.000".into()),
        ("end".into(), "00:00:09.000".into()),
        ("cue-id".into(), format!("x\n\n{time}").into()),
        (
            "settings".into(),
            format!("align:start\n{time} line:-->").into(),
        ),
    ];
    let attr = Attr::new("", vec!["cue".into()], attributes);
    let doc = paragraphs(vec![Block::div(attr, vec![text(time)])]);
    for name in ["webvtt", "srt"] {
        let output = write(name, &doc)?;
        assert_eq!(read(name, &output)?.blocks.len(), 1, "{output}");
        assert_eq!(output.matches("-->").count(), 1, "{output}");
    }
    Ok(())
}

#[test]
fn readers_accept_common_deviations() -> Result<()> {
    let cases = [
        (
            "srt",
            "1\n00:00:01,0 --> 00:00:02,000\na\n2\n00:00:03.000 --> 00:00:04.000\nb\n\n\n00:00:05,000-->00:00:06,000 X1:10 X2:20\nc",
            vec!["a", "b", "c"],
        ),
        (
            "srt",
            "1\n00:00:01,000 --> 00:00:02,000\na\n\nb\n\n",
            vec!["ab"],
        ),
        (
            "webvtt",
            "WEBVTT\r\r00:01.000 --> 00:02.000\ra\r\r00:03.000 --> 00:04.000\rb",
            vec!["a", "b"],
        ),
        (
            "webvtt",
            "WEBVTT\n00:01.000 --> 00:02.000\na\n00:03.000 --> 00:04.000\nb",
            vec!["a", "b"],
        ),
        (
            "srt",
            "1\n00:00:01,000 --> 00:00:02,000\n<x> </b>a</i> <",
            vec!["<x> a <"],
        ),
        (
            "webvtt",
            "WEBVTT\n\n00:01.000 --> 00:02.000\na &b; &#xZZ; <b>c < d",
            vec!["a &b; &#xZZ; c < d"],
        ),
    ];
    for (name, input, expected) in cases {
        let doc = read(name, input)?;
        let texts: Vec<Text> = doc
            .blocks
            .chunks(1)
            .map(weavon_core::shared::stringify_blocks)
            .collect();
        assert_eq!(texts, expected, "{input}");
    }
    Ok(())
}

#[test]
fn a_cue_with_bad_times_is_skipped_with_a_message() -> Result<()> {
    let good = "00:00:01.000 --> 00:00:02.000\nkept\n\n";
    for bad in [
        "00:00:61.000 --> 00:00:62.000",
        "99999999999999999999:00:00.000 --> 00:00:01.000",
        "18446744073709551615:00:00.000 --> 00:00:01.000",
        "00:00:01.0000 --> 00:00:02.000",
        "\u{661}0:00:01.000 --> 00:00:02.000",
        "-1:00:01.000 --> ",
        "-->",
    ] {
        for (name, head) in [("webvtt", "WEBVTT\n\n"), ("srt", "")] {
            let mut context = native();
            let input = format!("{head}1\n{good}2\n{bad}\nlost\n\n3\n{good}");
            let doc = read_in(name, &input, &mut context)?;
            assert_eq!(doc.blocks.len(), 2, "{name} {bad}");
            assert_eq!(
                weavon_core::shared::stringify_blocks(&doc.blocks),
                "keptkept"
            );
            let is_reported = context.log().iter().any(
                |message| matches!(message, LogMessage::SkippedContent(text, _) if text == "lost"),
            );
            assert!(is_reported, "{name} {bad}");
        }
    }
    Ok(())
}

#[test]
fn a_file_without_the_webvtt_signature_is_an_error() {
    for input in ["00:01.000 --> 00:02.000\na", "WEBVTTX\n", " WEBVTT\n"] {
        assert!(matches!(read("webvtt", input), Err(Error::Parse(_))));
    }
    assert_eq!(read("webvtt", ""), Ok(Pandoc::default()));
}

#[test]
fn compat_mode_does_not_know_the_formats() {
    let doc = Pandoc::default();
    for name in ["vtt", "webvtt", "srt", "ics", "icalendar", "vcf", "vcard"] {
        let result = read_in(name, "", &mut Context::pure());
        assert_eq!(result, Err(Error::UnknownReader(name.into())));
    }
    for name in ["vtt", "webvtt", "srt"] {
        let result = weavon_light::writer(name)
            .map(|writer| writer.write(&doc, &WriterOptions::default(), &mut Context::pure()));
        assert_eq!(result, Some(Err(Error::UnknownWriter(name.into()))));
    }
    for name in ["ics", "icalendar", "vcf", "vcard"] {
        assert!(weavon_light::writer(name).is_none());
    }
}

#[test]
fn deep_and_unclosed_tags_stay_in_the_limits() -> Result<()> {
    let time = "00:00:01.000 --> 00:00:02.000\n";
    for (name, head) in [("webvtt", "WEBVTT\n\n"), ("srt", "1\n")] {
        let deep = |depth: usize| format!("{head}{time}{}a", "<b>".repeat(depth));
        assert!(read(name, &deep(64)).is_ok());
        assert!(matches!(read(name, &deep(65)), Err(Error::App(_))));
        let mut context = native();
        context.limits.max_nesting_depth = 8;
        assert!(read_in(name, &deep(8), &mut context).is_ok());
        let deeper = read_in(name, &deep(9), &mut context);
        assert!(matches!(deeper, Err(Error::App(_))));
        for unit in [
            "<", "</b>", "{\\", "&", "<b", "<i></i>", "<v a>", "-->", "\r",
        ] {
            let input = format!("{head}{time}{}", unit.repeat(200_000));
            assert!(read(name, &input).is_ok(), "{name} {unit}");
        }
        let mut context = native();
        context.limits.max_input_size = 10;
        assert!(matches!(
            read_in(name, &deep(1), &mut context),
            Err(Error::App(_))
        ));
    }
    Ok(())
}

#[test]
fn a_damaged_file_gives_a_document_or_an_error() -> Result<()> {
    for (name, input) in [("webvtt", WEBVTT), ("srt", SUBRIP)] {
        for (at, c) in input.char_indices() {
            let (before, after) = input.split_at(at);
            let shorter = format!("{before}{}", &after[c.len_utf8()..]);
            for damaged in [before, &shorter, &format!("{before}<{after}")] {
                if let Ok(doc) = read(name, damaged) {
                    let output = write(name, &doc)?;
                    assert_eq!(read(name, &output)?.blocks.len(), doc.blocks.len());
                }
            }
        }
    }
    Ok(())
}

#[test]
fn the_writers_stop_at_the_output_limit() {
    let doc = paragraphs(vec![Block::Para(vec![str("a")]); 100]);
    let mut context = native();
    context.limits.max_output_size = 1000;
    for name in ["webvtt", "srt"] {
        let result = weavon_light::writer(name)
            .map(|writer| writer.write(&doc, &WriterOptions::default(), &mut context));
        assert!(matches!(result, Some(Err(Error::App(_)))));
    }
}

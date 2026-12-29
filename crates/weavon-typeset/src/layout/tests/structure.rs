use crate::display::{DrawOp, TEST_CANVAS};
use crate::font::Fonts;
use crate::graphics::{Graphic, Graphics};
use crate::layout::{self, DocInfo, NotePlacement, Rendered, Settings};
use crate::tags::{DOCUMENT, Kid};
use weavon_ast::{Attr, Block, Caption, Inline, Pandoc, QuoteType, Target};
use weavon_core::Context;

struct SquareImages;

impl Graphics for SquareImages {
    fn image(&mut self, _: &mut Context, _: &str, _: &str) -> crate::PdfResult<Option<Graphic>> {
        Ok(Some(Graphic {
            index: 0,
            natural: (10.0, 10.0),
            baseline: None,
        }))
    }

    fn data_uri(&mut self, _: &mut Context, _: &str) -> Option<String> {
        None
    }

    fn fragment(&mut self, _: &mut Context, _: &str) -> Result<Graphic, String> {
        Err("no engine".to_owned())
    }
}

fn words(text: &str) -> Vec<Inline> {
    vec![Inline::Str(text.into())]
}

fn header(level: i64, inlines: Vec<Inline>) -> Block {
    Block::header(level, Attr::default(), inlines)
}

fn structure(blocks: Vec<Block>) -> Rendered {
    let doc = Pandoc {
        blocks,
        ..Default::default()
    };
    layout::render(
        &doc,
        &DocInfo::default(),
        &Settings {
            notes: NotePlacement::Footnotes,
            ..Default::default()
        },
        Fonts::core().unwrap(),
        TEST_CANVAS,
        &mut SquareImages,
        &mut Context::pure(),
    )
    .unwrap()
}

fn headings(blocks: Vec<Block>) -> Vec<&'static str> {
    let Rendered { tree, pages, .. } = structure(blocks);
    for (page, owners) in pages.iter().zip(&tree.parents) {
        for (mcid, &owner) in owners.iter().enumerate() {
            let tag = tree.elems[owner].tag;
            let start = format!("{:?}\n", DrawOp::BeginTagged { tag, mcid });
            assert!(page.drawn().text.contains(&start), "{start}");
        }
    }
    let mut found = Vec::new();
    let mut stack = vec![DOCUMENT];
    while let Some(id) = stack.pop() {
        let elem = &tree.elems[id];
        if elem.tag.starts_with('H') && !elem.kids.is_empty() {
            found.push(elem.tag);
        }
        stack.extend(elem.kids.iter().rev().filter_map(|kid| match kid {
            Kid::Elem(id) => Some(id),
            _ => None,
        }));
    }
    found
}

#[test]
fn heading_levels_start_at_one_and_skip_no_level() {
    let cases: [(&[i64], &[&str]); 8] = [
        (&[1, 2, 3, 2, 3, 1], &["H1", "H2", "H3", "H2", "H3", "H1"]),
        (&[1, 2, 3, 4, 5, 6], &["H1", "H2", "H3", "H4", "H5", "H6"]),
        (&[2, 2, 3], &["H1", "H1", "H2"]),
        (&[1, 3, 3, 2, 3], &["H1", "H2", "H2", "H2", "H3"]),
        (&[1, 4, 3, 2, 1], &["H1", "H2", "H2", "H2", "H1"]),
        (&[3, 1, 2], &["H1", "H1", "H2"]),
        (&[6, 5, 6, 1, 6], &["H1", "H1", "H2", "H1", "H2"]),
        (&[1, 1, 1], &["H1", "H1", "H1"]),
    ];
    for (levels, tags) in cases {
        let blocks = levels.iter().map(|&level| header(level, words("Text")));
        assert_eq!(headings(blocks.collect()), tags, "{levels:?}");
    }
}

#[test]
fn a_heading_with_no_content_gives_no_level() {
    let blocks = vec![
        header(1, words("One")),
        header(2, Vec::new()),
        header(3, words("Three")),
    ];
    assert_eq!(headings(blocks), ["H1", "H2"]);
}

#[test]
fn a_heading_in_a_note_counts_at_the_place_of_the_note() {
    let mut title = words("One");
    title.push(Inline::Note(vec![header(3, words("Note"))]));
    let blocks = vec![
        header(1, title),
        header(2, words("Two")),
        header(3, words("Three")),
    ];
    assert_eq!(headings(blocks), ["H1", "H2", "H2", "H3"]);
}

fn image(attributes: &[(&str, &str)], alt: &str, title: &str) -> Inline {
    let attributes = attributes.iter().map(|&(k, v)| (k.into(), v.into()));
    let alt = if alt.is_empty() {
        Vec::new()
    } else {
        words(alt)
    };
    Inline::image(
        Attr::new("", vec![], attributes.collect()),
        alt,
        Target::new("a.png", title),
    )
}

fn figure(caption: Vec<Block>, blocks: Vec<Block>) -> Block {
    let caption = Caption {
        short: None,
        long: caption,
    };
    Block::figure(Attr::default(), caption, blocks)
}

fn figure_texts(blocks: Vec<Block>) -> Vec<Option<String>> {
    let elems = structure(blocks).tree.elems.into_iter();
    elems
        .filter(|elem| elem.tag == "Figure")
        .map(|elem| elem.alt)
        .collect()
}

#[test]
fn an_image_takes_the_nearest_text_that_describes_it() {
    let caption = || vec![Block::Plain(words("Caption")), Block::Para(words("more"))];
    let cases = [
        (image(&[("alt", "Attribute")], "Text", "Title"), "Text"),
        (image(&[("alt", "Attribute")], "", "Title"), "Attribute"),
        (image(&[("alt", " ")], "", "fig:Title"), "Title"),
        (
            image(&[("alt", "\u{200b}")], "\u{200b} \u{feff}", "Title"),
            "Title",
        ),
        (image(&[("alt", "a\u{200b}b")], "", "Title"), "a\u{200b}b"),
        (image(&[], "", ""), "Caption more"),
    ];
    for (image, text) in cases {
        let alone = Block::Plain(vec![image.clone()]);
        let mut in_text = words("See");
        in_text.extend([Inline::Space, image]);
        let blocks = vec![figure(caption(), vec![alone, Block::Para(in_text)])];
        assert_eq!(
            figure_texts(blocks),
            [Some(text.to_owned()), Some(text.to_owned())]
        );
    }
}

#[test]
fn a_caption_describes_only_the_images_of_its_figure() {
    let bare = || Block::Para(vec![image(&[], "", "")]);
    let inner = figure(vec![Block::Plain(words("Inner"))], vec![bare()]);
    let outer = figure(vec![Block::Plain(words("Outer"))], vec![inner, bare()]);
    let invisible = vec![Block::Plain(words("\u{200b}"))];
    let blocks = vec![outer, bare(), figure(invisible, vec![bare()])];
    let text = |text: &str| Some(text.to_owned());
    assert_eq!(
        figure_texts(blocks),
        [text("Inner"), text("Outer"), None, None]
    );
}

#[test]
fn a_long_caption_gives_its_start_as_the_text_of_an_image() {
    for (caption, alt) in [
        ("word ".repeat(400), "word ".repeat(200)),
        ("\u{56fe}".repeat(2000), "\u{56fe}".repeat(1000)),
    ] {
        let bare = Block::Para(vec![image(&[], "", "")]);
        let blocks = vec![figure(vec![Block::Plain(words(&caption))], vec![bare])];
        assert_eq!(figure_texts(blocks), [Some(alt.trim_end().to_owned())]);
    }
}

#[test]
fn a_caption_with_nested_text_gives_the_start_of_its_plain_text() {
    let quoted = Inline::Quoted(QuoteType::DoubleQuote, words("b  c"));
    let note = Inline::Note(vec![Block::Plain(words("note"))]);
    let strong = Inline::Strong(vec![Inline::Str("a".into()), Inline::Space, quoted, note]);
    let caption = vec![
        Block::Plain(vec![Inline::Str("x".into()), strong, Inline::LineBreak]),
        Block::BulletList(vec![vec![Block::Plain(words("d"))]]),
        Block::Para(words(&"e ".repeat(2000))),
    ];
    let bare = Block::Para(vec![image(&[], "", "")]);
    let start = "xa \u{201c}b c\u{201d} d";
    let rest = " e".repeat((1000 - start.chars().count()) / 2);
    assert_eq!(
        figure_texts(vec![figure(caption, vec![bare])]),
        [Some(format!("{start}{rest}"))]
    );
}

const INVISIBLE_TEXTS: [&str; 21] = [
    "\u{200b}",
    "\u{200c}\u{200d}",
    "\u{feff}",
    "\u{ad}",
    "\u{200e}\u{200f}\u{202a}\u{202e}\u{2060}\u{2064}",
    "\u{2066}\u{2067}\u{2068}\u{2069}",
    "\u{206a} \u{206f}",
    "\u{61c}",
    "\u{180e}",
    "\u{34f}",
    "\u{fe0f}",
    "\u{e0061}\u{e007f}",
    "\u{e0100}",
    "\u{fff9}\u{fffb}",
    "\u{13430}",
    "\u{1bca0}",
    "\u{1d173}",
    "\u{3164}",
    "\u{7f}",
    "\u{85}\u{9f}",
    "\u{a0}\u{2003}\u{3000}",
];

#[test]
fn an_image_with_invisible_text_takes_the_next_text_that_describes_it() {
    let invisible = INVISIBLE_TEXTS.into_iter().chain(["\u{7}"]);
    for text in invisible {
        let bare = || Block::Para(vec![image(&[("alt", text)], text, "")]);
        let blocks = vec![
            Block::Para(vec![image(&[("alt", text)], text, "Title")]),
            figure(vec![Block::Plain(words("Caption"))], vec![bare()]),
            figure(vec![Block::Plain(words(text))], vec![bare()]),
        ];
        let expected = [Some("Title".to_owned()), Some("Caption".to_owned()), None];
        assert_eq!(figure_texts(blocks), expected, "{text:?}");
    }
}

fn caption_text(caption: &str) -> Option<String> {
    let bare = Block::Para(vec![image(&[], "", "")]);
    let blocks = vec![figure(vec![Block::Plain(words(caption))], vec![bare])];
    figure_texts(blocks).pop().flatten()
}

#[test]
fn invisible_characters_do_not_use_the_length_of_a_caption() {
    let invisible = |count| "\u{200b}".repeat(count);
    let emoji = "\u{1f468}\u{200d}\u{1f467} \u{2764}\u{fe0f}".to_owned();
    for (caption, text) in [
        (invisible(999) + "Real caption", "Real caption"),
        (invisible(1000) + "Real caption", "Real caption"),
        (
            invisible(5000) + " \u{feff} \u{ad}Real caption",
            "Real caption",
        ),
        (format!("a {}b", "\u{200b} ".repeat(3000)), "a b"),
        (emoji.clone(), &emoji),
    ] {
        let found = caption_text(&caption).unwrap_or_default();
        let shown: String = found.chars().filter(|&c| c != '\u{200b}').collect();
        assert_eq!(shown, text);
        assert!(found.chars().count() < text.chars().count() + 20);
    }
    assert_eq!(
        caption_text(&(invisible(1000) + "Real caption")).as_deref(),
        Some("Real caption")
    );
}

#[test]
fn the_text_of_a_long_caption_ends_with_a_whole_character() {
    let family = "\u{1f468}\u{200d}\u{1f469}\u{200d}\u{1f467}";
    let heart = "\u{2764}\u{fe0f}";
    let flag = "\u{1f1ee}\u{1f1f3}";
    let word = |count| "\u{56fe}".repeat(count);
    for (caption, text) in [
        (word(999) + family, word(999)),
        (word(997) + family + "x", word(997) + family),
        (word(999) + heart + "x", word(999) + heart),
        (word(999) + flag, word(999)),
        (family.repeat(700), family.repeat(333)),
    ] {
        assert_eq!(caption_text(&caption), Some(text));
    }
}

#[test]
fn an_empty_table_keeps_its_caption_below() {
    let mut table = weavon_ast::Table::default();
    table.caption.long.push(Block::Plain(words("Caption")));
    let doc = Pandoc {
        blocks: vec![Block::Table(Box::new(table))],
        ..Default::default()
    };
    let settings = Settings {
        page_numbers: false,
        table_caption_position: weavon_core::CaptionPosition::CaptionBelow,
        ..Settings::default()
    };
    let rendered = layout::render(
        &doc,
        &DocInfo::default(),
        &settings,
        Fonts::core().unwrap(),
        TEST_CANVAS,
        &mut SquareImages,
        &mut Context::pure(),
    )
    .unwrap();
    let text_runs = rendered
        .pages
        .iter()
        .flat_map(|page| page.ops())
        .filter(|op| matches!(op, DrawOp::Text(_)));
    assert_eq!(text_runs.count(), 1);
}

#[test]
fn extreme_table_spans_still_render_the_first_cell() {
    let Block::Table(mut table) =
        super::test_table(vec![vec![vec![Block::Plain(words("First"))]; 3]])
    else {
        unreachable!()
    };
    for cell in &mut table.bodies[0].body[0].cells {
        cell.col_span = i64::MAX;
    }
    let rendered = super::render_with_css(vec![Block::Table(table)], "");
    assert!(
        rendered
            .pages
            .iter()
            .flat_map(|page| page.ops())
            .any(|op| matches!(op, DrawOp::Text(_)))
    );
}

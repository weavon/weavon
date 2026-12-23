//! The structure tree that a screen reader follows.

use crate::display::{DrawOp, TEST_CANVAS};
use crate::font::Fonts;
use crate::graphics::NoGraphics;
use crate::layout::{self, DocInfo, NotePlacement, Rendered, Settings};
use crate::tags::{DOCUMENT, Kid};
use weavon_ast::{Attr, Block, Inline, Pandoc};
use weavon_core::Context;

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
        &mut NoGraphics,
        &mut Context::pure(),
    )
    .unwrap()
}

/// Returns the types of the headings with content, in reading order. The pages
/// must use the same types.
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

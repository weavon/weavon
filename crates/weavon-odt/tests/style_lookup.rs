//! Checks how the ODT reader finds the definition of a style name.

use std::time::{Duration, Instant};
use weavon_ast::{Block, Inline};
use weavon_core::{Context, Error, Reader, ReaderOptions, Result, Sources};

const NAMESPACES: &str = concat!(
    r#"xmlns:office="urn:oasis:names:tc:opendocument:xmlns:office:1.0" "#,
    r#"xmlns:text="urn:oasis:names:tc:opendocument:xmlns:text:1.0" "#,
    r#"xmlns:style="urn:oasis:names:tc:opendocument:xmlns:style:1.0" "#,
    r#"xmlns:fo="urn:oasis:names:tc:opendocument:xmlns:xsl-fo-compatible:1.0""#
);

fn document(named: &str, automatic: &str, body: &str) -> String {
    format!(
        "<office:document {NAMESPACES}><office:styles>{named}</office:styles><office:automatic-styles>{automatic}</office:automatic-styles><office:body><office:text>{body}</office:text></office:body></office:document>"
    )
}

fn read(input: &str) -> Result<Vec<Block>> {
    let Some(Reader::Text(reader)) = weavon_odt::reader("fodt") else {
        return Err(Error::App("Missing Flat ODT reader.".into()));
    };
    let document = reader.read(
        &Sources::from_text(input),
        &ReaderOptions::default(),
        &mut Context::pure(),
    )?;
    Ok(document.blocks)
}

fn text_style(name: &str, properties: &str) -> String {
    format!(
        r#"<style:style style:name="{name}" style:family="text"><style:text-properties {properties}/></style:style>"#
    )
}

#[test]
fn the_last_definition_of_a_text_style_wins() -> Result<()> {
    let bold = r#"fo:font-weight="bold""#;
    let italic = r#"fo:font-style="italic""#;
    let named = [
        text_style("T9", bold),
        text_style("T1", bold),
        text_style("T5", italic),
        text_style("T1", ""),
    ]
    .concat();
    let automatic = [
        text_style("T5", ""),
        text_style("T9", italic),
        text_style("T5", bold),
        text_style("T10", bold),
    ]
    .concat();
    let span = |name| format!(r#"<text:span text:style-name="{name}">x</text:span>"#);
    let x = || vec![Inline::Str("x".into())];
    for (name, expected) in [
        ("T9", Inline::Emph(x())),
        ("T5", Inline::Strong(x())),
        ("T10", Inline::Strong(x())),
        ("T1", Inline::Str("x".into())),
        ("T", Inline::Str("x".into())),
        ("T99", Inline::Str("x".into())),
    ] {
        let body = format!("<text:p>{}</text:p>", span(name));
        assert_eq!(
            read(&document(&named, &automatic, &body))?,
            [Block::Para(vec![expected])],
            "{name}"
        );
    }
    Ok(())
}

#[test]
fn the_last_definition_of_a_parent_style_gives_the_margin() -> Result<()> {
    let paragraph = |name: &str, parent: &str, margin: &str| {
        format!(
            r#"<style:style style:name="{name}" style:family="paragraph" style:parent-style-name="{parent}"><style:paragraph-properties {margin}/></style:style>"#
        )
    };
    let named = [
        paragraph("Indented", "", r#"fo:margin-left="10mm""#),
        paragraph("Flat", "", ""),
        paragraph("Flat", "", r#"fo:margin-left="10mm""#),
        paragraph("Indented", "", r#"fo:margin-left="0mm""#),
    ]
    .concat();
    let automatic = [
        paragraph("P2", "Indented", ""),
        paragraph("P1", "Flat", ""),
        paragraph("P3", "Flat", ""),
        paragraph("P3", "Indented", ""),
    ]
    .concat();
    let para = || Block::Para(vec![Inline::Str("x".into())]);
    for (name, expected) in [
        ("P1", Block::BlockQuote(vec![para()])),
        ("P2", para()),
        ("P3", para()),
        ("Flat", Block::BlockQuote(vec![para()])),
        ("Missing", para()),
    ] {
        let body = format!(r#"<text:p text:style-name="{name}">x</text:p>"#);
        assert_eq!(
            read(&document(&named, &automatic, &body))?,
            [expected],
            "{name}"
        );
    }
    Ok(())
}

#[test]
fn the_last_definition_of_a_list_style_wins() -> Result<()> {
    let bullet = r#"<text:list-level-style-bullet text:level="1"/>"#;
    let number = r#"<text:list-level-style-number text:level="1" style:num-format="1"/>"#;
    let list = |name: &str, level: &str| {
        format!(r#"<text:list-style style:name="{name}">{level}</text:list-style>"#)
    };
    let named = [list("L2", bullet), list("L1", number), list("L2", number)].concat();
    let automatic = list("L1", bullet);
    for (name, ordered) in [("L1", false), ("L2", true)] {
        let body = format!(
            r#"<text:list text:style-name="{name}"><text:list-item><text:p>x</text:p></text:list-item></text:list>"#
        );
        let blocks = read(&document(&named, &automatic, &body))?;
        assert_eq!(
            matches!(blocks.as_slice(), [Block::OrderedList(..)]),
            ordered,
            "{name}: {blocks:?}"
        );
        assert_eq!(
            matches!(blocks.as_slice(), [Block::BulletList(..)]),
            !ordered,
            "{name}: {blocks:?}"
        );
    }
    Ok(())
}

fn list_style(levels: &[(usize, i64)]) -> String {
    let levels: String = levels
        .iter()
        .map(|(level, start)| {
            format!(
                r#"<text:list-level-style-number text:level="{level}" text:start-value="{start}"/>"#
            )
        })
        .collect();
    format!(r#"<text:list-style style:name="L">{levels}</text:list-style>"#)
}

fn starts_by_depth(levels: &[(usize, i64)]) -> Result<Vec<i64>> {
    let body = [
        r#"<text:list text:style-name="L"><text:list-item><text:p>x</text:p>"#,
        &"<text:list><text:list-item><text:p>x</text:p>".repeat(9),
        &"</text:list-item></text:list>".repeat(10),
    ]
    .concat();
    let blocks = read(&document("", &list_style(levels), &body))?;
    let mut starts = Vec::new();
    let mut blocks = blocks.as_slice();
    while let Some(Block::OrderedList(list)) = blocks.last() {
        let (attributes, items) = &**list;
        starts.push(attributes.start);
        blocks = items.first().map_or(&[], Vec::as_slice);
    }
    Ok(starts)
}

#[test]
fn a_list_takes_the_nearest_lower_level_of_its_style() -> Result<()> {
    for (case, levels, expected) in [
        (
            "descending levels with gaps",
            vec![(9, 90), (7, 70), (3, 30)],
            [30, 30, 30, 30, 30, 30, 70, 70, 90, 90],
        ),
        (
            "levels out of order",
            vec![(5, 50), (2, 20), (8, 80), (1, 10)],
            [10, 20, 20, 20, 50, 50, 50, 80, 80, 80],
        ),
        (
            "the last of the equal levels",
            vec![(4, 41), (2, 21), (4, 42), (2, 22), (4, 43), (6, 61)],
            [22, 22, 22, 43, 43, 61, 61, 61, 61, 61],
        ),
        ("one level below each list", vec![(0, 5)], [5; 10]),
        ("one level above each list", vec![(11, 7)], [7; 10]),
        ("no level", vec![], [1; 10]),
    ] {
        assert_eq!(starts_by_depth(&levels)?, expected, "{case}");
    }
    Ok(())
}

#[test]
fn many_descending_list_levels_take_linear_time() -> Result<()> {
    let list = r#"<text:list text:style-name="L"><text:list-item><text:p>x</text:p></text:list-item></text:list>"#;
    let input = |count: usize| {
        let levels: Vec<_> = (1..=count).rev().map(|level| (level, 3)).collect();
        document("", &list_style(&levels), &list.repeat(count / 2))
    };
    let (small, large) = (input(5_000), input(20_000));
    let started = Instant::now();
    let few = read(&small)?;
    let small_time = started.elapsed();
    let started = Instant::now();
    let many = read(&large)?;
    let large_time = started.elapsed();
    assert_eq!((few.len(), many.len()), (2_500, 10_000));
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(
            large_time < small_time * 8 + Duration::from_millis(20),
            "5,000 levels took {small_time:?} and 20,000 took {large_time:?}"
        );
    }
    Ok(())
}

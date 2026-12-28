//! Checks Muse region matching semantics and linear scaling on unmatched close tags.

use std::time::{Duration, Instant};

use weavon_ast::{Block, Inline, Pandoc};
use weavon_core::{Context, Reader, ReaderOptions, Sources, default_extensions};

type TestResult<T = ()> = Result<T, Box<dyn std::error::Error>>;

fn read_muse(input: &str) -> TestResult<Pandoc> {
    let Some(Reader::Text(reader)) = weavon_light::reader("muse") else {
        return Err("Missing Muse reader.".into());
    };
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("muse");
    Ok(reader.read(&Sources::from_text(input), &options, &mut Context::pure())?)
}

#[test]
fn nested_and_interleaved_regions_match_pandoc_rules() -> TestResult {
    let nested_same = read_muse("<quote>\n<quote>\na\n</quote>\n</quote>\n")?;
    assert_eq!(
        nested_same.blocks,
        vec![Block::BlockQuote(vec![Block::BlockQuote(vec![
            Block::Para(vec![Inline::Str("a".into())])
        ])])]
    );

    let interleaved = read_muse("<quote>\n<center>\na\n</quote>\n</center>\n")?;
    assert_eq!(
        interleaved.blocks,
        vec![
            Block::Para(vec![Inline::Str("<quote>".into())]),
            Block::Para(vec![
                Inline::Str("a".into()),
                Inline::SoftBreak,
                Inline::Str("</quote>".into()),
            ]),
        ]
    );

    let outer_preserved = read_muse("<center>\n<quote>\n</center>\n</quote>\n</center>\n")?;
    assert_eq!(
        outer_preserved.blocks,
        vec![Block::BlockQuote(vec![Block::Para(vec![Inline::Str(
            "</center>".into()
        )])])]
    );

    let indented = read_muse("<quote>\n <quote>\na\n </quote>\n</quote>\n")?;
    assert_eq!(
        indented.blocks,
        vec![Block::BlockQuote(vec![Block::BlockQuote(vec![
            Block::Para(vec![Inline::Str("a".into())])
        ])])]
    );

    Ok(())
}

#[test]
fn unmatched_close_tags_scale_linearly() -> TestResult {
    let build = |n: usize| format!("{}{}", "<quote>\n".repeat(n), "</center>\n".repeat(n));
    let small = build(4_000);
    let large = build(16_000);
    assert!(!read_muse(&large)?.blocks.is_empty());

    if std::env::var_os("WEAVON_TIMING").is_some() {
        let mut small_best = Duration::MAX;
        let mut large_best = Duration::MAX;
        for _ in 0..3 {
            let start = Instant::now();
            std::hint::black_box(read_muse(&small)?);
            small_best = small_best.min(start.elapsed());

            let start = Instant::now();
            std::hint::black_box(read_muse(&large)?);
            large_best = large_best.min(start.elapsed());
        }
        assert!(
            large_best < small_best * 9 + Duration::from_millis(150),
            "muse unmatched close tags: {small_best:?} vs {large_best:?}"
        );
    }
    Ok(())
}

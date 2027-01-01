#![cfg(feature = "format-markdown")]

use weavon_ast::{Attr, Format, Inline, MetaValue, OrderedMap, Row, Table};
use weavon_core::{CompatMode, ReaderOptions, default_extensions};

use super::split::{
    MIN_TOKENS, grapheme_suffix_within_tokens, is_pipe_separator_line, split_chars, split_words,
};
use super::tokens::{MAX_GRAPHEME_SCALARS, grapheme_clusters, is_grapheme_extend};
use super::*;

fn read(text: &str) -> Pandoc {
    let mut context = Context::pure();
    let mut options = ReaderOptions::default();
    options.extensions = default_extensions("markdown");
    weavon_markdown::read_markdown(text, "", &options, &mut context).unwrap()
}

fn native() -> Context {
    Context::pure().with_compat(CompatMode::Native)
}

fn words(count: usize, word: &str) -> String {
    vec![word; count].join(" ")
}

#[test]
fn urls_resolve_against_a_base() {
    let base = "https://example.com/docs/guide/page.html?x=1#top";
    let cases = [
        ("img/a.png", "https://example.com/docs/guide/img/a.png"),
        ("/abs/path", "https://example.com/abs/path"),
        ("../up.html#part", "https://example.com/docs/up.html#part"),
        ("./sub/", "https://example.com/docs/guide/sub/"),
        (".", "https://example.com/docs/guide/"),
        ("..", "https://example.com/docs/"),
        ("a//b", "https://example.com/docs/guide/a//b"),
        ("?q=2", "https://example.com/docs/guide/page.html?q=2"),
        ("//cdn.example.org/x.js", "https://cdn.example.org/x.js"),
        ("#fragment", "#fragment"),
        ("mailto:a@example.com", "mailto:a@example.com"),
        ("https://other.org/", "https://other.org/"),
        ("data:image/png;base64,AA", "data:image/png;base64,AA"),
        ("", ""),
    ];
    for (reference, expected) in cases {
        assert_eq!(resolve_url(base, reference), expected, "{reference}");
    }
    assert_eq!(
        resolve_url("https://example.com", "a.png"),
        "https://example.com/a.png"
    );
    assert_eq!(resolve_url("site/docs/", "a.png"), "site/docs/a.png");
    assert_eq!(
        resolve_url("https://example.com/docs/?old", "?new"),
        "https://example.com/docs/?new"
    );
}

#[test]
fn drive_letter_references_resolve_against_the_base_directory() {
    let base = "https://example.com/docs/page.html";
    for reference in ["C:/x", r"d:\x", "C:x"] {
        assert_eq!(
            resolve_url(base, reference),
            format!("https://example.com/docs/{reference}")
        );
    }
}

#[test]
fn the_cleaner_removes_noise_and_keeps_meaning() {
    let mut doc = read(
        "# Title {#top .big}\n\n\
::: wrapper\n\
Text with [a [span]{.x} link](rel/page.html){.btn} and `code`{.rust}.\n\n\
<!-- tracking pixel -->\n\n\
[![Logo](img/logo.png)](img/logo.png)\n\
:::\n\n\
``` {.python .numberLines startFrom=\"3\"}\nprint(1)\n```\n\n\
::: {.callout kind=\"tip\" title=\"Hint\"}\nKeep me.\n:::\n",
    );
    doc.blocks
        .push(Block::raw_block(Format::new("html"), "<script/>".into()));
    clean_ast_for_llm(&mut doc, Some("https://example.com/docs/"));
    assert_eq!(
        doc.blocks[0],
        Block::header(1, Attr::default(), vec![Inline::Str("Title".into())])
    );
    let Block::Para(inlines) = &doc.blocks[1] else {
        panic!("{:?}", doc.blocks[1]);
    };
    assert!(inlines.iter().any(|inline| matches!(
        inline,
        Inline::Link(b)
            if b.0.is_empty()
                && stringify(&b.1) == "a span link"
                && b.2.url == "https://example.com/docs/rel/page.html"
    )));
    assert!(inlines.contains(&Inline::code(Attr::default(), "code".into())));
    assert!(
        !inlines
            .iter()
            .any(|inline| matches!(inline, Inline::Span(..)))
    );
    let Block::Para(image) = &doc.blocks[2] else {
        panic!("{:?}", doc.blocks[2]);
    };
    assert!(matches!(
        image.as_slice(),
        [Inline::Image(b)] if b.2.url == "https://example.com/docs/img/logo.png"
    ));
    assert_eq!(
        doc.blocks[3],
        Block::code_block(
            Attr::new("", vec!["python".into()], vec![]),
            "print(1)".into()
        )
    );
    let callout = Callout::from_block(&doc.blocks[4]).unwrap();
    assert_eq!(callout.title.as_deref(), Some("Hint"));
    assert_eq!(doc.blocks.len(), 5);
}

#[test]
fn the_cleaner_keeps_tracked_changes_and_drops_raw_inlines() {
    let mut doc = Pandoc {
        meta: Meta::default(),
        blocks: vec![Block::Para(vec![
            Inline::span(
                Attr::new(
                    "",
                    vec!["insertion".into()],
                    vec![("author".into(), "A".into())],
                ),
                vec![Inline::Str("new".into())],
            ),
            Inline::raw_inline(Format::new("html"), "<br>".into()),
            Inline::span(Attr::default(), vec![]),
        ])],
    };
    clean_ast_for_llm(&mut doc, None);
    let Block::Para(inlines) = &doc.blocks[0] else {
        panic!();
    };
    assert_eq!(inlines.len(), 1);
    assert!(matches!(&inlines[0], Inline::Span(b) if b.0.has_class("insertion")));
}

#[test]
fn token_estimates_are_deterministic() {
    assert_eq!(estimate_tokens(""), 0);
    assert_eq!(estimate_tokens("a"), 2);
    let text = "The quick brown fox jumps over the lazy dog.";
    assert_eq!(estimate_tokens(text), estimate_tokens(text));
    assert!((9..=14).contains(&estimate_tokens(text)));
    assert!(estimate_tokens(&words(300, "word")) > estimate_tokens(&words(100, "word")));
}

#[test]
fn chunks_follow_headings_and_keep_tables_and_code_whole() {
    let mut text = String::from("---\ntitle: Guide\nauthor: [Ann, Bob]\n---\n\n# Intro\n\n");
    for _ in 0..6 {
        text.push_str(&format!("{}.\n\n", words(40, "alpha")));
    }
    text.push_str("## Data\n\n| key | value |\n|-----|-------|\n");
    for n in 0..12 {
        text.push_str(&format!("| k{n} | v{n} |\n"));
    }
    text.push_str("\n```rust\n");
    for n in 0..20 {
        text.push_str(&format!("let x{n} = {n};\n"));
    }
    text.push_str("```\n");
    let doc = read(&text);
    let options = ChunkOptions {
        max_tokens: 160,
        overlap_tokens: 0,
        ..ChunkOptions::default()
    };
    let chunks = chunk_document(&doc, &options, &mut native()).unwrap();
    assert!(chunks.len() >= 4, "{chunks:#?}");
    for (index, chunk) in chunks.iter().enumerate() {
        assert_eq!(chunk.index, index);
        assert_eq!(
            chunk.metadata.get("title").map(String::as_str),
            Some("Guide")
        );
        assert_eq!(
            chunk.metadata.get("author").map(String::as_str),
            Some("Ann; Bob")
        );
        assert_eq!(chunk.token_estimate, estimate_tokens(&chunk.markdown));
        assert_eq!(chunk.char_count, chunk.markdown.chars().count());
        assert!(chunk.block_start < chunk.block_end);
    }
    assert_eq!(chunks[0].heading_path, ["Intro"]);
    assert!(chunks[0].markdown.starts_with("# Intro"));
    let table: Vec<&DocChunk> = chunks
        .iter()
        .filter(|c| c.markdown.contains("| k0"))
        .collect();
    assert_eq!(table.len(), 1);
    assert!(table[0].markdown.contains("| k11"));
    assert_eq!(table[0].heading_path, ["Intro", "Data"]);
    let code: Vec<&DocChunk> = chunks
        .iter()
        .filter(|c| c.markdown.contains("```"))
        .collect();
    assert_eq!(code.len(), 1);
    assert!(code[0].markdown.contains("let x0") && code[0].markdown.contains("let x19"));
}

#[test]
fn a_block_larger_than_the_limit_splits() {
    let mut text = String::from("```\n");
    for n in 0..80 {
        text.push_str(&format!("line number {n} of the code\n"));
    }
    text.push_str("```\n\n");
    text.push_str(&words(300, "beta"));
    text.push('\n');
    let doc = read(&text);
    let options = ChunkOptions {
        max_tokens: 100,
        overlap_tokens: 0,
        ..ChunkOptions::default()
    };
    let chunks = chunk_document(&doc, &options, &mut native()).unwrap();
    assert!(chunks.len() > 4);
    for chunk in &chunks {
        assert!(chunk.token_estimate <= 110, "{}", chunk.token_estimate);
        if chunk.markdown.contains("line number") {
            assert!(chunk.markdown.starts_with("```") && chunk.markdown.ends_with("```"));
        }
    }
}

#[test]
fn a_large_table_splits_between_rows_with_its_header() {
    let mut table = Table::default();
    let cell = |text: &str| weavon_ast::Cell {
        content: vec![Block::Plain(vec![Inline::Str(text.into())])],
        ..weavon_ast::Cell::default()
    };
    table.col_specs = vec![weavon_ast::ColSpec::default(); 2].into();
    table.head.rows = vec![Row {
        attr: Attr::default(),
        cells: vec![cell("name"), cell("value")],
    }];
    let rows = (0..60)
        .map(|n| Row {
            attr: Attr::default(),
            cells: vec![cell(&format!("item{n}")), cell(&words(3, "data"))],
        })
        .collect();
    table.bodies = vec![weavon_ast::TableBody {
        body: rows,
        ..weavon_ast::TableBody::default()
    }];
    let doc = Pandoc {
        meta: Meta::default(),
        blocks: vec![Block::Table(Box::new(table))],
    };
    let options = ChunkOptions {
        max_tokens: 120,
        overlap_tokens: 0,
        ..ChunkOptions::default()
    };
    let chunks = chunk_document(&doc, &options, &mut native()).unwrap();
    assert!(chunks.len() > 1);
    for chunk in &chunks {
        assert!(chunk.markdown.contains("| name"), "{}", chunk.markdown);
    }
    let all: String = chunks.iter().map(|c| c.markdown.as_str()).collect();
    assert!(all.contains("item0") && all.contains("item59"));
}

#[test]
fn footer_rows_without_a_table_body_keep_the_header_and_line_breaks() {
    for caption in ["", "\n: FooterCaption\n"] {
        let mut input = String::from("| ColA | ColB |\n|---|---|\n");
        for i in 0..12 {
            input.push_str(&format!("| FootItem{i} | Val{i} |\n"));
        }
        input.push_str(caption);
        let mut doc = read(&input);
        let Block::Table(table) = &mut doc.blocks[0] else {
            panic!("expected a table");
        };
        table.foot.rows = table.bodies.remove(0).body;
        let options = ChunkOptions {
            max_tokens: 32,
            overlap_tokens: 0,
            ..ChunkOptions::default()
        };
        let chunks = chunk_document(&doc, &options, &mut native()).unwrap();
        assert!(chunks.len() > 1);
        for chunk in &chunks {
            assert!(chunk.token_estimate <= options.max_tokens);
            if chunk.markdown.contains("FootItem") {
                assert!(
                    chunk.markdown.contains("ColA") && chunk.markdown.contains('\n'),
                    "{}",
                    chunk.markdown
                );
            }
        }
        let text: String = chunks.iter().map(|chunk| chunk.markdown.as_str()).collect();
        assert_eq!(text.matches("FootItem").count(), 12);
        assert_eq!(
            text.matches("FooterCaption").count(),
            usize::from(!caption.is_empty())
        );
    }
}

#[test]
fn split_tables_keep_the_caption_its_note_and_the_footer_once() {
    let mut input = String::from("| Item | Cost |\n|---|---|\n");
    for n in 0..20 {
        input.push_str(&format!("| item{n} | {n} |\n"));
    }
    input.push_str("\n: PriceCaption^[SourceNote]\n");
    let mut doc = read(&input);
    let Block::Table(table) = &mut doc.blocks[0] else {
        panic!("expected a table");
    };
    table.foot.rows.push(Row {
        cells: ["TotalDue", "190"]
            .map(|value| weavon_ast::Cell {
                content: vec![Block::Plain(vec![Inline::Str(value.into())])],
                ..Default::default()
            })
            .into(),
        ..Default::default()
    });
    for max_tokens in [16, 32, 64] {
        let options = ChunkOptions {
            max_tokens,
            overlap_tokens: 0,
            ..ChunkOptions::default()
        };
        let chunks = chunk_document(&doc, &options, &mut native()).unwrap();
        assert!(chunks.len() > 1);
        assert!(
            chunks
                .iter()
                .all(|chunk| chunk.token_estimate <= max_tokens)
        );
        let text: String = chunks.iter().map(|chunk| chunk.markdown.as_str()).collect();
        for mark in ["PriceCaption", "SourceNote", "TotalDue", "190"] {
            assert_eq!(text.matches(mark).count(), 1, "{mark} at {max_tokens}");
        }
        assert!(chunks[0].markdown.contains("PriceCaption"));
        assert!(chunks.last().unwrap().markdown.contains("190"));
        assert_eq!(text.matches("item").count(), 20);
    }
}

#[test]
fn overlap_repeats_the_end_of_the_previous_chunk_in_a_section() {
    let mut text = String::from("# One\n\n");
    for n in 0..8 {
        text.push_str(&format!("Paragraph {n} {}.\n\n", words(30, "gamma")));
    }
    text.push_str("# Two\n\nShort.\n");
    let doc = read(&text);
    let options = ChunkOptions {
        max_tokens: 120,
        overlap_tokens: 50,
        ..ChunkOptions::default()
    };
    let chunks = chunk_document(&doc, &options, &mut native()).unwrap();
    let section_one: Vec<&DocChunk> = chunks
        .iter()
        .filter(|c| c.heading_path == ["One"])
        .collect();
    assert!(section_one.len() >= 2);
    for pair in section_one.windows(2) {
        let tail: Vec<&str> = pair[0].markdown.split_whitespace().rev().take(3).collect();
        for word in tail {
            assert!(pair[1].markdown.contains(word), "{word}");
        }
    }
    let two = chunks.last().unwrap();
    assert_eq!(two.heading_path, ["Two"]);
    assert!(!two.markdown.contains("gamma"));
}

#[test]
fn jsonl_is_valid_json_per_line() {
    let chunk = DocChunk {
        index: 0,
        heading_path: vec!["A \"quoted\" heading".into()],
        markdown: "line\n\tTab \\ back \u{1} ctl é".into(),
        token_estimate: 5,
        char_count: 20,
        block_start: 0,
        block_end: 2,
        metadata: BTreeMap::from([("title".to_owned(), "T".to_owned())]),
    };
    let jsonl = chunks_to_jsonl(&[chunk.clone(), DocChunk { index: 1, ..chunk }]);
    let lines: Vec<&str> = jsonl.lines().collect();
    assert_eq!(lines.len(), 2);
    assert_eq!(
        lines[0],
        "{\"index\":0,\"heading_path\":[\"A \\\"quoted\\\" heading\"],\"markdown\":\"line\\n\\tTab \\\\ back \\u0001 ctl é\",\"token_estimate\":5,\"char_count\":20,\"block_start\":0,\"block_end\":2,\"metadata\":{\"title\":\"T\"}}"
    );
    for line in lines {
        let value = weavon_ast::json::parse_value(line, 16);
        assert!(value.is_ok(), "{line}");
    }
}

#[test]
fn llms_txt_lists_pages_and_the_full_text_holds_them() {
    let entries = [
        LlmsEntry {
            title: "Getting started".into(),
            url: "https://example.com/start.md".into(),
            description: Some("Install and run".into()),
            markdown: "# Start\n\nRun it.\n".into(),
        },
        LlmsEntry {
            title: "API".into(),
            url: "https://example.com/api.md".into(),
            description: None,
            markdown: "Calls.".into(),
        },
    ];
    let (index, full) = render_llms_txt("Example", Some("A test site"), &entries);
    assert_eq!(
        index,
        "# Example\n\n> A test site\n\n## Pages\n\n\
- [Getting started](https://example.com/start.md): Install and run\n\
- [API](https://example.com/api.md)\n"
    );
    assert!(full.starts_with("# Example\n\n> A test site\n"));
    assert!(full.contains(
        "## Getting started\n\nSource: https://example.com/start.md\n\n# Start\n\nRun it.\n"
    ));
    assert!(full.contains("## API\n\nSource: https://example.com/api.md\n\nCalls.\n"));
}

#[test]
fn metadata_maps_are_left_out() {
    let mut meta = Meta::default();
    meta.insert("title", MetaValue::MetaString("T".into()));
    meta.insert("nested", MetaValue::MetaMap(OrderedMap::new()));
    let doc = Pandoc {
        meta,
        blocks: vec![Block::Para(vec![Inline::Str("x".into())])],
    };
    let chunks = chunk_document(&doc, &ChunkOptions::default(), &mut native()).unwrap();
    assert_eq!(chunks.len(), 1);
    assert_eq!(chunks[0].metadata.len(), 1);
    assert_eq!(chunks[0].heading_path, Vec::<String>::new());
}

#[test]
fn jsonl_escapes_only_quotes_backslashes_and_c0_controls() {
    let chunk = DocChunk {
        index: 0,
        heading_path: vec!["q\"b\\/".to_owned()],
        markdown: "\0\u{8}\t\n\u{b}\u{c}\r\u{1f} \u{7f}\u{80}\u{9f}é😀\u{2028}".to_owned(),
        token_estimate: 1,
        char_count: 2,
        block_start: 3,
        block_end: 4,
        metadata: BTreeMap::new(),
    };
    assert_eq!(
        chunks_to_jsonl(&[chunk]),
        r#"{"index":0,"heading_path":["q\"b\\/"],"markdown":"\u0000\b\t\n\u000b\f\r\u001f "#
            .to_owned()
            + "\u{7f}\u{80}\u{9f}é😀\u{2028}"
            + r#"","token_estimate":1,"char_count":2,"block_start":3,"block_end":4,"metadata":{}}"#
            + "\n"
    );
}

#[test]
fn chunking_stops_at_the_output_limit_with_large_metadata() {
    // Each chunk holds a copy of the 200 KB title. With no limit, 5,000
    // chunks need 1 GB.
    let mut meta = Meta::default();
    meta.0.insert(
        "title".into(),
        MetaValue::MetaString("t".repeat(200_000).into()),
    );
    let blocks: Vec<Block> = (0..5_000)
        .map(|index| Block::Para(vec![Inline::Str(format!("w{index}").into())]))
        .collect();
    let options = ChunkOptions {
        max_tokens: 1,
        overlap_tokens: 0,
        ..ChunkOptions::default()
    };
    let mut context = native();
    context.limits.max_output_size = 4 << 20;
    let few = Pandoc {
        meta: meta.clone(),
        blocks: blocks[..5].to_vec(),
    };
    assert_eq!(
        chunk_document(&few, &options, &mut context).unwrap().len(),
        5
    );
    let many = Pandoc { meta, blocks };
    let error = chunk_document(&many, &options, &mut context).unwrap_err();
    assert_eq!(
        error,
        Error::App(format!("The chunks exceed the output limit of {} bytes.", 4 << 20).into())
    );
}

/// Regression: a word or a code line larger than `max_tokens` stayed whole.
#[test]
fn a_word_or_code_line_larger_than_the_limit_splits() {
    let long_word = "x".repeat(400);
    let long_line = format!("let value = \"{}\";", "y".repeat(400));
    let doc = read(&format!("{long_word}\n\n```\n{long_line}\n```\n"));
    let options = ChunkOptions {
        max_tokens: 20,
        overlap_tokens: 0,
        ..ChunkOptions::default()
    };
    let chunks = chunk_document(&doc, &options, &mut native()).unwrap();
    assert!(chunks.len() > 4);
    for chunk in &chunks {
        assert!(
            chunk.token_estimate <= 20,
            "{}: {}",
            chunk.token_estimate,
            chunk.markdown
        );
    }
    let text: String = chunks
        .iter()
        .filter(|chunk| !chunk.markdown.starts_with("```"))
        .map(|chunk| chunk.markdown.as_str())
        .collect();
    assert_eq!(text, long_word);
    assert_eq!(estimate_tokens("a"), MIN_TOKENS);
    for parts in [split_chars(&long_word, 1), split_chars("ab cd", 1)] {
        assert!(
            parts.iter().all(|part| part.chars().count() == 1),
            "{parts:?}"
        );
    }
}

/// Regression: the overlap was lost between the parts of one long paragraph,
/// because each part filled the whole chunk.
#[test]
fn overlap_repeats_the_end_of_the_previous_part_of_one_paragraph() {
    let text: Vec<String> = (0..200).map(|n| format!("w{n}")).collect();
    let doc = read(&format!("{}\n", text.join(" ")));
    let options = ChunkOptions {
        max_tokens: 60,
        overlap_tokens: 15,
        ..ChunkOptions::default()
    };
    let chunks = chunk_document(&doc, &options, &mut native()).unwrap();
    assert!(chunks.len() > 3);
    for pair in chunks.windows(2) {
        assert!(pair[0].token_estimate <= 60 && pair[1].token_estimate <= 60);
        let last = pair[0].markdown.split_whitespace().last().unwrap();
        let next: Vec<&str> = pair[1].markdown.split_whitespace().collect();
        assert!(next.contains(&last), "{last} not in {}", pair[1].markdown);
        assert_ne!(next[0], last, "the overlap has more than one word");
    }
}

#[test]
fn split_code_and_tables_enforce_max_tokens_and_preserve_links_and_image_alt() {
    let mut code = String::from("```typescript\n");
    for i in 0..40 {
        code.push_str(&format!("const item_{i}: number = {i} * 12345;\n"));
    }
    code.push_str("```\n");
    let doc = read(&code);
    let opts = ChunkOptions {
        max_tokens: 40,
        overlap_tokens: 0,
        ..ChunkOptions::default()
    };
    let chunks = chunk_document(&doc, &opts, &mut native()).unwrap();
    assert!(chunks.len() > 2);
    for chunk in &chunks {
        assert!(
            chunk.token_estimate <= 40,
            "code chunk exceeded max_tokens=40: {} -> {}",
            chunk.token_estimate,
            chunk.markdown
        );
    }

    let mut table_md = String::from("| Column One Header | Column Two Header |\n|---|---|\n");
    for i in 0..20 {
        table_md.push_str(&format!(
            "| long description number {i} for alpha | detailed value payload {i} for beta |\n"
        ));
    }
    let table_doc = read(&table_md);
    let table_chunks = chunk_document(&table_doc, &opts, &mut native()).unwrap();
    assert!(table_chunks.len() > 2);
    for chunk in &table_chunks {
        assert!(
            chunk.token_estimate <= 40,
            "table chunk exceeded max_tokens=40: {} -> {}",
            chunk.token_estimate,
            chunk.markdown
        );
    }

    let links_md = format!(
        "{} [Weavon documentation guide](https://weavon.org/docs/guide.html) {}\n",
        words(18, "alpha"),
        words(18, "omega")
    );
    let link_doc = read(&links_md);
    let link_chunks = chunk_document(
        &link_doc,
        &ChunkOptions {
            max_tokens: 30,
            overlap_tokens: 10,
            ..ChunkOptions::default()
        },
        &mut native(),
    )
    .unwrap();
    assert!(
        link_chunks.iter().any(|c| c
            .markdown
            .contains("[Weavon documentation guide](https://weavon.org/docs/guide.html)")),
        "link must not be split mid-syntax: {link_chunks:#?}"
    );
    for chunk in &link_chunks {
        assert!(
            !chunk.markdown.contains("[Weavon documentation]")
                && (!chunk.markdown.contains("[Weavon")
                    || chunk
                        .markdown
                        .contains("](https://weavon.org/docs/guide.html)")),
            "link was split mid-syntax: {}",
            chunk.markdown
        );
    }

    let mut img_doc = read("![Architecture diagram](arch.png)\n");
    let img_chunks = chunk_document(&img_doc, &ChunkOptions::default(), &mut native()).unwrap();
    assert_eq!(img_chunks.len(), 1);
    assert_eq!(img_chunks[0].markdown, "![Architecture diagram](arch.png)");

    clean_ast_for_llm(&mut img_doc, None);
    let llm_writer = formats::writer_with_mode("llm-markdown", CompatMode::Native).unwrap();
    let rendered = llm_writer
        .write(&img_doc, &WriterOptions::default(), &mut native())
        .unwrap();
    assert_eq!(
        String::from_utf8(rendered.into_bytes()).unwrap().trim(),
        "![Architecture diagram](arch.png)"
    );
}

#[test]
fn chunking_keeps_tight_code_fragments_links_under_overlap_table_headers_and_rich_captions() {
    // 1. Tight fenced code fragments stay within max_tokens when feasible.
    let tight_code = format!("```rust\nlet payload = \"{}\";\n```\n", "x".repeat(120));
    let code_chunks = chunk_document(
        &read(&tight_code),
        &ChunkOptions {
            max_tokens: 12,
            overlap_tokens: 0,
            ..ChunkOptions::default()
        },
        &mut native(),
    )
    .unwrap();
    assert!(code_chunks.len() > 2);
    for chunk in &code_chunks {
        assert!(
            chunk.token_estimate <= 12,
            "code fragment exceeded max_tokens=12: {} -> {}",
            chunk.token_estimate,
            chunk.markdown
        );
    }

    // 2. A link that fits max_tokens (30) must not be split even when overlap (15)
    //    leaves a smaller target budget (15 < link tokens <= 30).
    let link = "[Comprehensive Weavon architecture and chunking design guide](https://weavon.org/docs/architecture/chunking/overview.html)";
    let link_tokens = estimate_tokens(link);
    assert!(
        link_tokens > 15 && link_tokens <= 30,
        "link_tokens={link_tokens}"
    );
    let para = format!("{} {link} {}\n", words(15, "alpha"), words(15, "omega"));
    let link_chunks = chunk_document(
        &read(&para),
        &ChunkOptions {
            max_tokens: 30,
            overlap_tokens: 15,
            ..ChunkOptions::default()
        },
        &mut native(),
    )
    .unwrap();
    assert!(
        link_chunks.iter().any(|c| c.markdown.contains(link)),
        "link that fits full chunk budget was split: {link_chunks:#?}"
    );
    for chunk in &link_chunks {
        assert!(
            chunk.token_estimate <= 30,
            "chunk exceeded max_tokens=30: {} -> {}",
            chunk.token_estimate,
            chunk.markdown
        );
    }

    // 3. Splitting a table preserves the table header row rather than emitting
    //    headerless table fragments.
    let table_md = "\
| Metric Name | Measured Result |
|---|---|
| latency p95 | 12 milliseconds |
| throughput  | 450 docs/sec    |
";
    let table_chunks = chunk_document(
        &read(table_md),
        &ChunkOptions {
            max_tokens: 24,
            overlap_tokens: 0,
            ..ChunkOptions::default()
        },
        &mut native(),
    )
    .unwrap();
    assert!(!table_chunks.is_empty());
    assert!(
        table_chunks
            .iter()
            .any(|c| c.markdown.contains("Metric Name") && c.markdown.contains("Measured Result")),
        "table header row was dropped: {table_chunks:#?}"
    );

    // 4. Figure caption deduplication must NOT discard captions containing links
    //    or rich inline markup, even when their plain text matches the alt text.
    let mut rich_fig_doc = Pandoc {
        meta: Meta::default(),
        blocks: vec![Block::figure(
            Attr::default(),
            weavon_ast::Caption {
                short: None,
                long: vec![Block::Plain(vec![Inline::link(
                    Attr::default(),
                    vec![Inline::Str("Logo".into())],
                    weavon_ast::Target::new("https://example.com", ""),
                )])],
            },
            vec![Block::Plain(vec![Inline::image(
                Attr::default(),
                vec![Inline::Str("Logo".into())],
                weavon_ast::Target::new("logo.png", ""),
            )])],
        )],
    };
    clean_ast_for_llm(&mut rich_fig_doc, None);
    assert!(
        matches!(rich_fig_doc.blocks.first(), Some(Block::Figure(_))),
        "figure with link caption should not be unwrapped: {:?}",
        rich_fig_doc.blocks
    );
    let fig_chunks =
        chunk_document(&rich_fig_doc, &ChunkOptions::default(), &mut native()).unwrap();
    assert!(
        fig_chunks[0]
            .markdown
            .contains("[Logo](https://example.com)"),
        "link in figure caption was dropped: {}",
        fig_chunks[0].markdown
    );
}

#[test]
fn huge_single_code_line_splits_efficiently_within_budget() {
    let payload: String = (0..40_000)
        .map(|i| char::from(b'a' + (i % 26) as u8))
        .collect();
    let doc = Pandoc {
        meta: Meta::default(),
        blocks: vec![Block::code_block(
            Attr::new("", vec!["txt".into()], vec![]),
            payload.clone().into(),
        )],
    };
    let started = std::time::Instant::now();
    let chunks = chunk_document(
        &doc,
        &ChunkOptions {
            max_tokens: 32,
            overlap_tokens: 0,
            ..ChunkOptions::default()
        },
        &mut native(),
    )
    .unwrap();
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(
            started.elapsed() < std::time::Duration::from_secs(5),
            "splitting a 40k-char code line took too long: {:?}",
            started.elapsed()
        );
    }
    assert!(chunks.len() > 100);
    let mut reconstructed = String::new();
    for chunk in &chunks {
        assert!(
            chunk.token_estimate <= 32,
            "code chunk exceeded max_tokens=32: {} -> {}",
            chunk.token_estimate,
            chunk.markdown
        );
        let lines: Vec<&str> = chunk.markdown.lines().collect();
        assert_eq!(
            lines.len(),
            3,
            "unexpected fence layout: {}",
            chunk.markdown
        );
        assert!(lines[0].starts_with("```"));
        assert_eq!(lines[2], "```");
        reconstructed.push_str(lines[1]);
    }
    assert_eq!(reconstructed, payload);
}

#[test]
fn oversized_table_row_preserves_header_and_row_structure() {
    let long_desc = (0..30)
        .map(|i| format!("detail{i}"))
        .collect::<Vec<_>>()
        .join(" ");
    let md = format!("| Metric | Description |\n|---|---|\n| latency | {long_desc} |\n");
    let chunks = chunk_document(
        &read(&md),
        &ChunkOptions {
            max_tokens: 28,
            overlap_tokens: 0,
            ..ChunkOptions::default()
        },
        &mut native(),
    )
    .unwrap();
    assert!(
        chunks.len() >= 2,
        "expected oversized table row to split across chunks: {chunks:#?}"
    );
    for chunk in &chunks {
        assert!(
            chunk.token_estimate <= 28,
            "table chunk exceeded max_tokens=28: {} -> {}",
            chunk.token_estimate,
            chunk.markdown
        );
        let lines: Vec<&str> = chunk.markdown.lines().collect();
        assert_eq!(
            lines.len(),
            3,
            "expected structured header + separator + row, got:\n{}",
            chunk.markdown
        );
        assert!(lines[0].contains("Metric") && lines[0].contains("Description"));
        assert!(
            is_pipe_separator_line(lines[1]),
            "missing separator: {}",
            lines[1]
        );
        assert!(
            lines[2].starts_with("| ") && lines[2].ends_with(" |"),
            "malformed table row: {}",
            lines[2]
        );
    }
    let combined = chunks
        .iter()
        .map(|c| c.markdown.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    assert!(combined.contains("latency"));
    assert!(combined.contains("detail0") && combined.contains("detail29"));

    // Even under a tiny budget where header plus row cannot fit together,
    // table newlines must not be flattened into a single line.
    let tiny_chunks = chunk_document(
        &read(&md),
        &ChunkOptions {
            max_tokens: 10,
            overlap_tokens: 0,
            ..ChunkOptions::default()
        },
        &mut native(),
    )
    .unwrap();
    assert!(tiny_chunks.len() > 2);
    for chunk in &tiny_chunks {
        assert!(
            !chunk.markdown.contains("| |---"),
            "table separator was collapsed onto header line: {}",
            chunk.markdown
        );
    }
}

#[test]
fn multilingual_grapheme_safety_for_thai_devanagari_emoji_and_combining_marks() -> Result<()> {
    // 1. Thai spaceless text: no chunk may start with an orphan combining mark.
    let thai = "การประมวลผลภาษาธรรมชาติด้วยปัญญาประดิษฐ์ช่วยให้การแบ่งส่วนเอกสารภาษาไทยที่ไม่มีช่องว่างมีประสิทธิภาพสูงขึ้นอย่างมาก"
        .repeat(14);
    let thai_chunks = chunk_document(
        &read(&thai),
        &ChunkOptions {
            max_tokens: 60,
            overlap_tokens: 10,
            ..ChunkOptions::default()
        },
        &mut native(),
    )?;
    assert!(
        thai_chunks.len() > 15,
        "thai chunks too coarse: {}",
        thai_chunks.len()
    );
    for chunk in &thai_chunks {
        assert!(
            chunk.token_estimate <= 60,
            "thai chunk exceeded max_tokens=60: {}",
            chunk.token_estimate
        );
        for segment in chunk.markdown.split("\n\n") {
            if let Some(first) = segment.chars().next() {
                assert!(
                    !is_grapheme_extend(first) && first != '\u{200D}',
                    "thai chunk started with orphan combining mark U+{:04X}: {segment}",
                    first as u32
                );
            }
        }
    }
    // Consecutive Thai chunks must have non-empty grapheme-safe overlap.
    for pair in thai_chunks.windows(2) {
        let prev_tail = pair[0].markdown.rsplit("\n\n").next().unwrap_or("");
        let next_head = pair[1].markdown.split("\n\n").next().unwrap_or("");
        assert!(
            !next_head.is_empty() && prev_tail.ends_with(next_head),
            "missing Thai overlap between chunks {} and {}: prev_tail={prev_tail:?}, next_head={next_head:?}",
            pair[0].index,
            pair[1].index
        );
    }

    // 2. Devanagari conjuncts: never shear a virama (U+094D) from its following consonant.
    let devanagari = "क्षत्रियज्ञानी".repeat(60);
    let dev_chunks = chunk_document(
        &read(&devanagari),
        &ChunkOptions {
            max_tokens: 20,
            overlap_tokens: 0,
            ..ChunkOptions::default()
        },
        &mut native(),
    )?;
    assert!(dev_chunks.len() > 2);
    let mut dev_reconstructed = String::new();
    for chunk in &dev_chunks {
        assert!(
            !chunk.markdown.ends_with('\u{094D}'),
            "devanagari chunk ended with sheared virama: {}",
            chunk.markdown
        );
        if let Some(first) = chunk.markdown.chars().next() {
            assert!(
                !is_grapheme_extend(first),
                "devanagari chunk started with orphan mark U+{:04X}",
                first as u32
            );
        }
        dev_reconstructed.push_str(&chunk.markdown);
    }
    assert_eq!(dev_reconstructed, devanagari);

    // 3. Emoji ZWJ, flags, and skin tone modifiers in prose, code blocks, and tables.
    for (label, emoji) in [("zwj", "👨‍👩‍👧‍👦"), ("flag", "🇺🇸"), ("skin_tone", "👍🏽")]
    {
        let repeated = emoji.repeat(80);
        let chunks = chunk_document(
            &read(&repeated),
            &ChunkOptions {
                max_tokens: 20,
                overlap_tokens: 0,
                ..ChunkOptions::default()
            },
            &mut native(),
        )?;
        assert!(chunks.len() > 3, "{label} produced too few chunks");
        let mut rebuilt = String::new();
        for chunk in &chunks {
            assert!(
                chunk.token_estimate <= 20,
                "{label} chunk exceeded budget: {}",
                chunk.token_estimate
            );
            assert!(
                !chunk.markdown.starts_with('\u{200D}') && !chunk.markdown.ends_with('\u{200D}'),
                "{label} sheared ZWJ: {:?}",
                chunk.markdown
            );
            assert_eq!(
                chunk.markdown.len() % emoji.len(),
                0,
                "{label} split mid-emoji cluster: {:?}",
                chunk.markdown
            );
            rebuilt.push_str(&chunk.markdown);
        }
        assert_eq!(rebuilt, repeated);
    }

    // Code block with Emoji ZWJ must also cut strictly on grapheme boundaries.
    let zwj_code = format!("```\n{}\n```\n", "👨‍👩‍👧‍👦".repeat(60));
    let code_chunks = chunk_document(
        &read(&zwj_code),
        &ChunkOptions {
            max_tokens: 24,
            overlap_tokens: 0,
            ..ChunkOptions::default()
        },
        &mut native(),
    )?;
    assert!(code_chunks.len() > 3);
    for chunk in &code_chunks {
        assert!(chunk.token_estimate <= 24);
        let body = chunk.markdown.lines().nth(1).unwrap_or("");
        assert!(!body.starts_with('\u{200D}') && !body.ends_with('\u{200D}'));
        assert_eq!(body.len() % "👨‍👩‍👧‍👦".len(), 0);
    }

    // Table cell with Emoji ZWJ must cut strictly on grapheme boundaries.
    let zwj_table = format!("| Col |\n|---|\n| {} |\n", "👨‍👩‍👧‍👦".repeat(40));
    let table_chunks = chunk_document(
        &read(&zwj_table),
        &ChunkOptions {
            max_tokens: 24,
            overlap_tokens: 0,
            ..ChunkOptions::default()
        },
        &mut native(),
    )?;
    assert!(table_chunks.len() > 2);
    for chunk in &table_chunks {
        let row = chunk.markdown.lines().nth(2).unwrap_or("");
        assert!(!row.contains("| \u{200D}") && !row.contains("\u{200D} |"));
    }

    // 4. Arabic harakat, Hebrew niqqud, Vietnamese NFD, and Korean NFD Jamo clusters stay intact.
    assert_eq!(
        grapheme_clusters("مَرْحَبًا").collect::<Vec<_>>(),
        vec!["مَ", "رْ", "حَ", "بً", "ا"]
    );
    assert_eq!(
        grapheme_clusters("שָׁלוֹם").collect::<Vec<_>>(),
        vec!["שָׁ", "ל", "וֹ", "ם"]
    );
    assert_eq!(
        grapheme_clusters("ma\u{0323}\u{0302}t").collect::<Vec<_>>(),
        vec!["m", "a\u{0323}\u{0302}", "t"]
    );
    assert_eq!(
        grapheme_clusters("\u{1112}\u{1161}\u{11AB}\u{1100}\u{116E}\u{11A8}").collect::<Vec<_>>(),
        vec!["\u{1112}\u{1161}\u{11AB}", "\u{1100}\u{116E}\u{11A8}"]
    );
    Ok(())
}

#[test]
fn cjk_japanese_korean_token_estimates_and_spaceless_overlap() -> Result<()> {
    // 1. Chinese 1500-char document under max_tokens=60, overlap=10.
    let zh_body: String = "人工智能技术近年来取得了突破性进展，自然语言处理模型能够理解复杂的多语言文档结构并生成高质量的摘要内容。"
        .repeat(30)
        .chars()
        .take(1500)
        .collect();
    let zh_doc = read(&format!("# zh\n\n{zh_body}\n"));
    let zh_chunks = chunk_document(
        &zh_doc,
        &ChunkOptions {
            max_tokens: 60,
            overlap_tokens: 10,
            ..ChunkOptions::default()
        },
        &mut native(),
    )?;
    assert!(
        zh_chunks.len() >= 25,
        "expected ~30-45 Chinese chunks for 1500 chars at max_tokens=60, got {}",
        zh_chunks.len()
    );
    for chunk in &zh_chunks {
        assert!(
            chunk.token_estimate <= 60,
            "Chinese chunk exceeded max_tokens=60: {}",
            chunk.token_estimate
        );
        assert!(
            chunk.char_count <= 70,
            "Chinese megachunk regression: {} chars in {:?}",
            chunk.char_count,
            chunk.markdown
        );
    }
    for pair in zh_chunks.windows(2) {
        let prev_tail = pair[0].markdown.rsplit("\n\n").next().unwrap_or("");
        let next_head = pair[1].markdown.split("\n\n").next().unwrap_or("");
        assert!(
            !next_head.is_empty() && prev_tail.ends_with(next_head),
            "missing Chinese overlap between chunks {} and {}",
            pair[0].index,
            pair[1].index
        );
    }

    // 2. Japanese spaceless text under max_tokens=60, overlap=10.
    let ja_body = "自然言語処理技術は近年大きく進歩しており、多言語の文書を正確に分割して検索精度を高めることが重要です。"
        .repeat(12);
    let ja_chunks = chunk_document(
        &read(&ja_body),
        &ChunkOptions {
            max_tokens: 60,
            overlap_tokens: 10,
            ..ChunkOptions::default()
        },
        &mut native(),
    )?;
    assert!(ja_chunks.len() >= 10);
    for chunk in &ja_chunks {
        assert!(chunk.token_estimate <= 60);
        assert!(chunk.char_count <= 70);
    }
    for pair in ja_chunks.windows(2) {
        let prev_tail = pair[0].markdown.rsplit("\n\n").next().unwrap_or("");
        let next_head = pair[1].markdown.split("\n\n").next().unwrap_or("");
        assert!(!next_head.is_empty() && prev_tail.ends_with(next_head));
    }

    // 3. Korean prose (NFC and NFD) estimates realistic tokens (~1.25 per syllable).
    let ko_nfc = "한국어 자연어 처리 기술은 문서 검색과 요약 성능을 크게 향상시킵니다. ".repeat(12);
    let ko_chunks = chunk_document(
        &read(&ko_nfc),
        &ChunkOptions {
            max_tokens: 60,
            overlap_tokens: 10,
            ..ChunkOptions::default()
        },
        &mut native(),
    )?;
    assert!(ko_chunks.len() >= 6);
    for chunk in &ko_chunks {
        assert!(chunk.token_estimate <= 60);
        assert!(
            chunk.char_count <= 90,
            "Korean chunk packed too many chars: {}",
            chunk.char_count
        );
    }
    // NFC and NFD Korean must have identical token estimates.
    let nfc_word = "한국어";
    let nfd_word = "\u{1112}\u{1161}\u{11AB}\u{1100}\u{116E}\u{11A8}\u{110B}\u{1165}";
    assert_eq!(estimate_tokens(nfc_word), estimate_tokens(nfd_word));
    Ok(())
}

#[test]
fn zwj_clustering_dos_and_vedic_combining_marks() -> Result<()> {
    // 1. Repeated non-emoji ZWJ must not collapse into a single megacluster.
    let cjk_zwj = "漢\u{200D}".repeat(200);
    let clusters: Vec<_> = grapheme_clusters(&cjk_zwj).collect();
    assert_eq!(clusters.len(), 200);
    assert!(
        estimate_tokens(&cjk_zwj) >= 200,
        "expected >= 200 tokens for 200 CJK+ZWJ units, got {}",
        estimate_tokens(&cjk_zwj)
    );

    // 2. Adversarial long emoji ZWJ chain is capped at MAX_GRAPHEME_SCALARS scalars.
    let emoji_chain = "👨\u{200D}".repeat(200);
    let emoji_clusters: Vec<_> = grapheme_clusters(&emoji_chain).collect();
    assert!(emoji_clusters.len() >= 6);
    for cluster in &emoji_clusters {
        assert!(cluster.chars().count() <= MAX_GRAPHEME_SCALARS);
    }

    // 3. Valid emoji ZWJ and Indic virama+ZWJ conjuncts remain intact.
    assert_eq!(
        grapheme_clusters("👩🏽\u{200D}💻").collect::<Vec<_>>(),
        vec!["👩🏽\u{200D}💻"]
    );
    assert_eq!(
        grapheme_clusters("क\u{094D}\u{200D}ष").collect::<Vec<_>>(),
        vec!["क\u{094D}\u{200D}ष"]
    );

    // 4. Vedic combining marks (0x1CD0..=0x1CFF) attach to their base consonant.
    assert_eq!(
        grapheme_clusters("क\u{1CD0}ख").collect::<Vec<_>>(),
        vec!["क\u{1CD0}", "ख"]
    );
    let vedic_repeated = "क\u{1CD0}".repeat(60);
    let vedic_chunks = chunk_document(
        &read(&vedic_repeated),
        &ChunkOptions {
            max_tokens: 16,
            overlap_tokens: 0,
            ..ChunkOptions::default()
        },
        &mut native(),
    )?;
    for chunk in &vedic_chunks {
        assert!(
            !chunk.markdown.starts_with('\u{1CD0}'),
            "split Vedic mark from its base: {:?}",
            chunk.markdown
        );
    }
    Ok(())
}

#[test]
fn cjk_punctuation_rejoin_has_no_artificial_space_and_overlap_preserves_embedded_links()
-> Result<()> {
    // 1. Rejoining fragments split at CJK punctuation must not insert an ASCII space.
    let cjk_input = format!("{}甲甲甲甲甲甲甲甲。乙", "甲".repeat(12));
    let parts = split_words(&cjk_input, 16, 16);
    assert_eq!(
        parts.len(),
        2,
        "expected rejoin of trailing fragment: {parts:?}"
    );
    assert!(
        parts[1].ends_with("。乙") && !parts[1].contains("。 乙"),
        "artificial ASCII space inserted after CJK punctuation: {parts:?}"
    );
    assert_eq!(parts.concat(), cjk_input);

    // 2. Overlap on a spaceless unit with an embedded Markdown link must never slice inside the link.
    let link = "[说明](https://example.com)";
    let suffix_large = grapheme_suffix_within_tokens(
        "这是一段很长的中文说明文档内容见[说明](https://example.com)。",
        20,
    );
    assert!(
        suffix_large.contains(link),
        "expected intact embedded link in overlap suffix, got {suffix_large:?}"
    );
    let suffix_small = grapheme_suffix_within_tokens(
        "这是一段很长的中文说明文档内容见[说明](https://example.com)。",
        4,
    );
    assert_eq!(suffix_small, "。");
    let suffix_trailing_link = grapheme_suffix_within_tokens(
        "这是一段很长的中文说明文档内容见[说明](https://example.com)",
        4,
    );
    assert_eq!(suffix_trailing_link, "");

    let doc = read(
        "这是一段非常长的中文介绍段落用于触发重叠切片行为详细内容见[说明](https://example.com)。\n\n第二段中文内容也足够长以确保文档产生多个分块并测试重叠片段中的链接完整性。",
    );
    let chunks = chunk_document(
        &doc,
        &ChunkOptions {
            max_tokens: 30,
            overlap_tokens: 10,
            ..ChunkOptions::default()
        },
        &mut native(),
    )?;
    assert!(chunks.len() >= 2);
    for chunk in &chunks {
        let open_brackets = chunk.markdown.matches('[').count();
        let close_links = chunk.markdown.matches("](").count();
        assert_eq!(
            open_brackets, close_links,
            "sliced inside Markdown link in chunk {}: {:?}",
            chunk.index, chunk.markdown
        );
        if chunk.markdown.contains("example.com") {
            assert!(
                chunk.markdown.contains(link),
                "broken embedded link in chunk {}: {:?}",
                chunk.index,
                chunk.markdown
            );
        }
    }
    Ok(())
}

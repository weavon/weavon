//! Tests for the semantic diff.

use super::*;
use crate::{Alignment, ColSpec, Format, ListAttributes};

fn words(text: &str) -> Vec<Inline> {
    let mut inlines = Vec::new();
    for word in text.split(' ') {
        if !inlines.is_empty() {
            inlines.push(Inline::Space);
        }
        inlines.push(Inline::Str(word.into()));
    }
    inlines
}

fn para(text: &str) -> Block {
    Block::Para(words(text))
}

fn plain(text: &str) -> Block {
    Block::Plain(words(text))
}

fn header(level: i64, text: &str) -> Block {
    let id = text.to_lowercase().replace(' ', "-");
    Block::header(level, Attr::new(id, vec![], vec![]), words(text))
}

fn bullets(items: &[&str]) -> Block {
    Block::BulletList(items.iter().map(|item| vec![plain(item)]).collect())
}

fn table(rows: &[[&str; 2]]) -> Block {
    let row = |cells: &[&str; 2]| Row {
        attr: Attr::default(),
        cells: cells
            .iter()
            .map(|text| Cell {
                content: vec![plain(text)],
                ..Cell::default()
            })
            .collect(),
    };
    Block::Table(Box::new(Table {
        col_specs: vec![ColSpec::default(); 2].into(),
        head: TableHead {
            attr: Attr::default(),
            rows: vec![row(&["Fruit", "Count"])],
        },
        bodies: vec![TableBody {
            body: rows.iter().map(row).collect(),
            ..TableBody::default()
        }],
        ..Table::default()
    }))
}

fn doc(blocks: Vec<Block>) -> Pandoc {
    Pandoc {
        meta: Default::default(),
        blocks,
    }
}

fn run(old: Vec<Block>, new: Vec<Block>) -> (String, DiffStats) {
    let result = diff_documents(&doc(old), &doc(new), &DiffOptions::default());
    (render_criticmarkup_diff(&result.document), result.stats)
}

fn stats(unchanged: usize, added: usize, removed: usize, modified: usize) -> DiffStats {
    DiffStats {
        blocks_unchanged: unchanged,
        blocks_added: added,
        blocks_removed: removed,
        blocks_modified: modified,
        ..DiffStats::default()
    }
}

fn mark(class: &str) -> Attr {
    Attr::new("", vec![class.into()], vec![])
}

#[test]
fn identical_documents_have_no_changes() {
    let blocks = vec![
        header(1, "Title"),
        para("Some text here."),
        bullets(&["a", "b"]),
        table(&[["Apple", "1"]]),
        Block::code_block(Attr::default(), "x = 1".into()),
    ];
    let result = diff_documents(
        &doc(blocks.clone()),
        &doc(blocks.clone()),
        &DiffOptions::default(),
    );
    assert_eq!(result.stats, stats(5, 0, 0, 0));
    assert_eq!(result.document, doc(blocks));
}

#[test]
fn word_edits_in_a_paragraph_are_marked() {
    let (text, stats) = run(
        vec![para("The quick brown fox jumps")],
        vec![para("The slow brown fox leaps")],
    );
    assert_eq!(text, "The {~~quick~>slow~~} brown fox {~~jumps~>leaps~~}");
    assert_eq!((stats.blocks_modified, stats.blocks_unchanged), (1, 0));
    assert_eq!((stats.words_added, stats.words_removed), (2, 2));
}

#[test]
fn adjacent_changes_become_one_deletion_and_one_insertion() {
    let result = diff_documents(
        &doc(vec![para("one two three four")]),
        &doc(vec![para("one five six four")]),
        &DiffOptions::default(),
    );
    let Block::Para(inlines) = &result.document.blocks[0] else {
        panic!("not a paragraph");
    };
    assert_eq!(
        inlines,
        &[
            Inline::Str("one".into()),
            Inline::Space,
            Inline::span(mark(DELETION_CLASS), words("two three")),
            Inline::span(mark(INSERTION_CLASS), words("five six")),
            Inline::Space,
            Inline::Str("four".into()),
        ]
    );
    let (text, _) = run(vec![para("a b c")], vec![para("x y z")]);
    assert_eq!(text, "{~~a b c~>x y z~~}");
}

#[test]
fn marks_carry_the_author_and_the_date() {
    let options = DiffOptions {
        author: Some("Ana".into()),
        date: Some("2026-11-30".into()),
        word_level: true,
    };
    let result = diff_documents(
        &doc(vec![para("the old text")]),
        &doc(vec![para("the new text"), para("added block")]),
        &options,
    );
    let expected = Attr::new(
        "",
        vec![INSERTION_CLASS.into()],
        vec![
            ("author".into(), "Ana".into()),
            ("date".into(), "2026-11-30".into()),
        ],
    );
    let Block::Para(inlines) = &result.document.blocks[0] else {
        panic!("not a paragraph");
    };
    // `the`, a space, the deletion, the insertion.
    assert!(matches!(&inlines[3], Inline::Span(b) if b.0 == expected));
    assert!(matches!(&result.document.blocks[1], Block::Div(b) if b.0 == expected));
}

#[test]
fn heading_text_and_level_edits() {
    let (text, stats) = run(
        vec![header(2, "Old intro text")],
        vec![header(2, "New intro text")],
    );
    assert_eq!(text, "## {~~Old~>New~~} intro text");
    assert_eq!(stats.blocks_modified, 1);

    let (text, stats) = run(vec![header(1, "Title")], vec![header(2, "Title")]);
    assert_eq!(text, "{--# Title--}\n\n{++## Title++}");
    assert_eq!(
        stats,
        DiffStats {
            blocks_modified: 1,
            words_added: 1,
            words_removed: 1,
            ..DiffStats::default()
        }
    );
}

#[test]
fn list_items_can_be_inserted_deleted_reordered_and_edited() {
    let (text, stats) = run(
        vec![bullets(&["alpha", "beta"])],
        vec![bullets(&["alpha", "gamma", "beta"])],
    );
    assert_eq!(text, "- alpha\n- {++gamma++}\n- beta");
    assert_eq!(stats.blocks_modified, 1);

    let (text, _) = run(
        vec![bullets(&["alpha", "beta", "gamma"])],
        vec![bullets(&["alpha", "gamma"])],
    );
    assert_eq!(text, "- alpha\n- {--beta--}\n- gamma");

    let (text, _) = run(
        vec![bullets(&["alpha", "beta", "gamma"])],
        vec![bullets(&["gamma", "alpha", "beta"])],
    );
    assert_eq!(text, "- {++gamma++}\n- alpha\n- beta\n- {--gamma--}");

    let (text, _) = run(
        vec![bullets(&["the red apple", "pear"])],
        vec![bullets(&["the green apple", "pear"])],
    );
    assert_eq!(text, "- the {~~red~>green~~} apple\n- pear");

    let ordered = |items: &[&str]| {
        Block::ordered_list(
            ListAttributes::default(),
            items.iter().map(|item| vec![plain(item)]).collect(),
        )
    };
    let (text, _) = run(
        vec![ordered(&["one", "two"])],
        vec![ordered(&["one", "too"])],
    );
    assert_eq!(text, "1. one\n2. {~~two~>too~~}");
}

#[test]
fn table_cell_and_row_edits() {
    let (text, stats) = run(
        vec![table(&[["Apple", "1"], ["Pear", "2"]])],
        vec![table(&[["Apple", "3"], ["Pear", "2"]])],
    );
    assert_eq!(
        text,
        "| Fruit | Count |\n|---|---|\n| Apple | {~~1~>3~~} |\n| Pear | 2 |"
    );
    assert_eq!(stats.blocks_modified, 1);

    let (text, _) = run(
        vec![table(&[["Apple", "1"]])],
        vec![table(&[["Apple", "1"], ["Kiwi", "4"]])],
    );
    assert_eq!(
        text,
        "| Fruit | Count |\n|---|---|\n| Apple | 1 |\n| {++Kiwi++} | {++4++} |"
    );
}

#[test]
fn only_added_and_deleted_rows_get_change_marks() {
    let absent = doc(vec![table(&[])]);
    let full = doc(vec![table(&[["Apple", "1"]])]);
    let mut empty = full.clone();
    let Block::Table(t) = &mut empty.blocks[0] else {
        unreachable!()
    };
    t.bodies[0].body[0].cells.fill(Cell::default());

    for (old, new, expected) in [
        (&absent, &full, mark(INSERTION_CLASS)),
        (&full, &absent, mark(DELETION_CLASS)),
        (&absent, &empty, mark(INSERTION_CLASS)),
        (&empty, &absent, mark(DELETION_CLASS)),
        (&full, &empty, Attr::default()),
        (&empty, &full, Attr::default()),
    ] {
        let result = diff_documents(old, new, &DiffOptions::default());
        let Block::Table(t) = &result.document.blocks[0] else {
            panic!("expected a table");
        };
        let rows = &t.bodies[0].body;
        assert_eq!(rows.len(), 1);
        assert_eq!(rows[0].attr, expected);
        assert_eq!(result.stats.blocks_modified, 1);
    }
}

#[test]
fn a_row_mark_keeps_unrelated_attributes_and_uses_the_diff_author_and_date() {
    let mut old = doc(vec![table(&[["Apple", "1"]])]);
    let Block::Table(t) = &mut old.blocks[0] else {
        unreachable!()
    };
    t.bodies[0].body[0].attr = Attr::new(
        "apple",
        vec!["fruit".into(), INSERTION_CLASS.into()],
        vec![
            ("unit".into(), "kg".into()),
            ("author".into(), "Ben".into()),
        ],
    );
    let options = DiffOptions {
        author: Some("Ana".into()),
        date: Some("2026-11-30".into()),
        ..DiffOptions::default()
    };
    let result = diff_documents(&old, &doc(vec![table(&[])]), &options);
    let Block::Table(t) = &result.document.blocks[0] else {
        panic!("expected a table");
    };
    let attr = &t.bodies[0].body[0].attr;
    assert_eq!(attr.id, "apple");
    assert!(attr.has_class("fruit"));
    assert!(attr.has_class(DELETION_CLASS));
    assert!(!attr.has_class(INSERTION_CLASS));
    assert_eq!(attr.get("unit"), Some("kg"));
    assert_eq!(attr.get("author"), Some("Ana"));
    assert_eq!(attr.get("date"), Some("2026-11-30"));
}

#[test]
fn a_code_block_edit_is_a_deletion_and_an_insertion() {
    let (text, stats) = run(
        vec![Block::code_block(Attr::default(), "let x = 1;".into())],
        vec![Block::code_block(Attr::default(), "let x = 2;".into())],
    );
    assert_eq!(
        text,
        "{--```\nlet x = 1;\n```--}\n\n{++```\nlet x = 2;\n```++}"
    );
    assert_eq!(
        stats,
        DiffStats {
            blocks_modified: 1,
            words_added: 4,
            words_removed: 4,
            ..DiffStats::default()
        }
    );
}

#[test]
fn added_and_removed_blocks_are_wrapped_in_a_div() {
    let (text, stats) = run(
        vec![para("first"), para("second"), para("third")],
        vec![para("first"), para("third"), para("a new end")],
    );
    assert_eq!(text, "first\n\n{--second--}\n\nthird\n\n{++a new end++}");
    assert_eq!(
        stats,
        DiffStats {
            blocks_unchanged: 2,
            blocks_added: 1,
            blocks_removed: 1,
            blocks_modified: 0,
            words_added: 3,
            words_removed: 1,
        }
    );
}

#[test]
fn containers_and_formatting_are_compared_inside() {
    let callout = |text: &str| {
        Block::div(
            Attr::new(
                "",
                vec!["callout".into()],
                vec![("kind".into(), "note".into())],
            ),
            vec![para("Intro."), Block::BlockQuote(vec![para(text)])],
        )
    };
    let result = diff_documents(
        &doc(vec![callout("keep this line")]),
        &doc(vec![callout("keep that line")]),
        &DiffOptions::default(),
    );
    let Block::Div(b) = &result.document.blocks[0] else {
        panic!("not a div");
    };
    assert!(b.0.has_class("callout"));
    assert_eq!(
        render_criticmarkup_diff(&result.document),
        "Intro.\n\n> keep {~~this~>that~~} line"
    );

    let emph = |word: &str| {
        let mut inlines = words("an");
        inlines.push(Inline::Space);
        inlines.push(Inline::Emph(words(&format!("{word} idea"))));
        Block::Para(inlines)
    };
    let (text, _) = run(vec![emph("old")], vec![emph("new")]);
    assert_eq!(text, "an _{~~old~>new~~} idea_");
}

#[test]
fn without_word_level_a_changed_paragraph_is_replaced() {
    let options = DiffOptions {
        word_level: false,
        ..DiffOptions::default()
    };
    let result = diff_documents(
        &doc(vec![para("a red door")]),
        &doc(vec![para("a blue door")]),
        &options,
    );
    assert_eq!(
        render_criticmarkup_diff(&result.document),
        "{--a red door--}\n\n{++a blue door++}"
    );
    assert_eq!(result.stats.blocks_modified, 1);
}

#[test]
fn the_diff_is_deterministic() {
    let old = doc(vec![
        para("a b c"),
        bullets(&["x", "y"]),
        table(&[["A", "1"]]),
    ]);
    let new = doc(vec![
        para("a c d"),
        bullets(&["y", "x"]),
        table(&[["B", "1"]]),
    ]);
    let first = diff_documents(&old, &new, &DiffOptions::default());
    assert_eq!(first, diff_documents(&old, &new, &DiffOptions::default()));
}

#[test]
fn large_inputs_fall_back_within_the_budget() {
    let old: Vec<Block> = (0..3_000)
        .map(|i| para(&format!("Paragraph {i} text")))
        .collect();
    let mut new = old.clone();
    new.reverse();
    let result = diff_documents(
        &doc(old.clone()),
        &doc(new.clone()),
        &DiffOptions::default(),
    );
    let stats = result.stats;
    assert_eq!(
        stats.blocks_unchanged + stats.blocks_removed + stats.blocks_modified,
        old.len()
    );
    assert_eq!(
        stats.blocks_unchanged + stats.blocks_added + stats.blocks_modified,
        new.len()
    );
    assert!(stats.blocks_unchanged < 10);
}

/// Many similar, modified paragraphs: each pair gets a word-level search.
fn large_documents() -> (Pandoc, Pandoc) {
    let text = |index: usize, change: &str| {
        let words: Vec<String> = (0..60).map(|word| format!("w{index}x{word}")).collect();
        format!("{} {change}", words.join(" "))
    };
    let old = (0..3_000).map(|index| para(&text(index, "old"))).collect();
    let new = (0..3_000).map(|index| para(&text(index, "new"))).collect();
    (doc(old), doc(new))
}

#[test]
fn a_check_that_returns_false_stops_a_large_diff() {
    let (old, new) = large_documents();
    let mut calls = 0;
    let started = std::time::Instant::now();
    let result = diff_documents_with_check(&old, &new, &DiffOptions::default(), &mut || {
        calls += 1;
        calls < 2
    });
    assert_eq!(result, Err(DiffCancelled));
    assert_eq!(calls, 2, "the diff stops at the first false");
    if std::env::var_os("WEAVON_TIMING").is_some() {
        assert!(started.elapsed().as_secs_f64() < 2.0);
    }

    let mut never = || false;
    let result = diff_documents_with_check(&old, &new, &DiffOptions::default(), &mut never);
    assert_eq!(result, Err(DiffCancelled));
}

#[test]
fn a_check_that_returns_true_gives_the_normal_result() {
    let old = doc(vec![para("a red door"), para("same")]);
    let new = doc(vec![para("a blue door"), para("same")]);
    let options = DiffOptions::default();
    let checked = diff_documents_with_check(&old, &new, &options, &mut || true).unwrap();
    assert_eq!(checked, diff_documents(&old, &new, &options));
}

#[test]
fn a_table_without_a_header_gets_an_empty_header_and_aligned_separator() {
    let Block::Table(mut table) = table(&[["Apple", "1"]]) else {
        unreachable!()
    };
    table.head.rows.clear();
    table.col_specs[0].align = Alignment::AlignLeft;
    table.col_specs[1].align = Alignment::AlignRight;
    table.caption.long = vec![plain("Fruit")];
    let text = render_criticmarkup_diff(&doc(vec![Block::Table(table)]));
    assert_eq!(text, "|   |   |\n|:---|---:|\n| Apple | 1 |\n\n: Fruit");
}

#[test]
fn raw_block_and_inline_format_case_differences_report_zero_diff() {
    let raw_lower = Block::raw_block(Format::new("html"), "<hr/>".into());
    let raw_upper = Block::raw_block(Format::new("HTML"), "<hr/>".into());
    assert_eq!(raw_lower, raw_upper);
    assert_eq!(
        key(&raw_lower, NoteBodies::Hash),
        key(&raw_upper, NoteBodies::Hash)
    );

    // Direct match (prefix/suffix fast path).
    let result = diff_documents(
        &doc(vec![raw_lower.clone()]),
        &doc(vec![raw_upper.clone()]),
        &DiffOptions::default(),
    );
    assert_eq!(result.stats, stats(1, 0, 0, 0));

    // Interior match after a changed leading block (exercises Myers key hashing).
    let result = diff_documents(
        &doc(vec![para("before"), raw_lower, para("end")]),
        &doc(vec![para("after"), raw_upper, para("end2")]),
        &DiffOptions::default(),
    );
    assert_eq!(result.stats.blocks_unchanged, 1);
    assert_eq!(result.stats.blocks_modified, 2);
    assert_eq!(result.stats.blocks_added, 0);
    assert_eq!(result.stats.blocks_removed, 0);

    // RawInline case-insensitive match inside a changed paragraph.
    let old_para = Block::Para(vec![
        Inline::Str("old".into()),
        Inline::Space,
        Inline::raw_inline(Format::new("html"), "<b>x</b>".into()),
        Inline::Space,
        Inline::Str("tail".into()),
    ]);
    let new_para = Block::Para(vec![
        Inline::Str("new".into()),
        Inline::Space,
        Inline::raw_inline(Format::new("HTML"), "<b>x</b>".into()),
        Inline::Space,
        Inline::Str("tail2".into()),
    ]);
    let (text, diff_stats) = run(vec![old_para], vec![new_para]);
    assert_eq!(text, "{~~old~>new~~} <b>x</b> {~~tail~>tail2~~}");
    assert_eq!(diff_stats.blocks_modified, 1);
    assert_eq!(diff_stats.words_added, 2);
    assert_eq!(diff_stats.words_removed, 2);
}

/// Diffs a changed paragraph under 1,000 and 4,000 levels of `wrap`.
fn assert_linear_in_the_depth(wrap: fn(Block) -> Block) {
    let run = move |depth: usize| {
        let tree = |text: &str| (0..depth).fold(para(text), |block, _| wrap(block));
        let old = doc(vec![tree("a red door")]);
        let new = doc(vec![tree("a blue door")]);
        let started = std::time::Instant::now();
        let result = diff_documents(&old, &new, &DiffOptions::default());
        let elapsed = started.elapsed().as_secs_f64();
        assert_eq!(result.stats.blocks_modified, 1);
        assert_eq!(
            (result.stats.words_added, result.stats.words_removed),
            (1, 1)
        );
        elapsed
    };
    std::thread::Builder::new()
        .stack_size(256 << 20)
        .spawn(move || {
            let (small, large) = (run(1_000), run(4_000));
            if std::env::var_os("WEAVON_TIMING").is_some() {
                assert!(large < small * 9.0 + 0.15, "{small:.3}s then {large:.3}s");
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn deeply_nested_changes_diff_in_time_linear_in_the_depth() {
    assert_linear_in_the_depth(|block| Block::BlockQuote(vec![block]));
}

#[test]
fn an_unchanged_block_beside_each_level_keeps_the_diff_linear_in_the_depth() {
    assert_linear_in_the_depth(|block| Block::BlockQuote(vec![para("same text"), block]));
}

#[test]
fn structural_changes_without_word_edits_keep_both_versions() {
    let title = |id: &str| Block::header(1, Attr::new(id, vec![], vec![]), words("Details"));
    let before = table(&[["Apple", "1"]]);
    let mut after = before.clone();
    if let Block::Table(t) = &mut after {
        t.col_specs[0].align = Alignment::AlignRight;
    }
    for (old, new) in [(title("old"), title("new")), (before, after)] {
        let result = diff_documents(
            &doc(vec![old.clone()]),
            &doc(vec![new.clone()]),
            &DiffOptions::default(),
        );
        assert_eq!(result.stats.blocks_modified, 1);
        let [Block::Div(deleted), Block::Div(inserted)] = result.document.blocks.as_slice() else {
            panic!("expected a deletion and an insertion");
        };
        assert_eq!(deleted.0.classes, [DELETION_CLASS]);
        assert_eq!(inserted.0.classes, [INSERTION_CLASS]);
        assert_eq!(deleted.1, [old]);
        assert_eq!(inserted.1, [new]);
    }
}

#[test]
fn a_null_column_width_is_unchanged_even_inside_a_quote() {
    let Block::Table(mut t) = table(&[["Apple", "1"]]) else {
        unreachable!()
    };
    t.col_specs[0].width = crate::ColWidth::ColWidth(f64::NAN);
    let blocks = vec![Block::BlockQuote(vec![Block::Table(t)])];
    let (_, counts) = run(blocks.clone(), blocks);
    assert_eq!(counts, stats(1, 0, 0, 0));
}

#[test]
fn a_cell_span_change_keeps_the_old_and_new_rows() {
    let old = table(&[["Apple", "1"]]);
    let mut new = old.clone();
    if let Block::Table(t) = &mut new {
        t.bodies[0].body[0].cells[0].row_span = 2;
    }
    let result = diff_documents(&doc(vec![old]), &doc(vec![new]), &DiffOptions::default());
    let [Block::Table(t)] = result.document.blocks.as_slice() else {
        panic!("expected the edits in one table");
    };
    let [before, after] = t.bodies[0].body.as_slice() else {
        panic!("expected two versions of the row");
    };
    assert!(before.attr.has_class(DELETION_CLASS));
    assert!(after.attr.has_class(INSERTION_CLASS));
    assert_eq!(before.cells[0].row_span, 1);
    assert_eq!(after.cells[0].row_span, 2);
}

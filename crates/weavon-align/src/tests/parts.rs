use weavon_ast::{Attr, Block, MetaValue, Pandoc};
use weavon_scene::tree::{MetaPath, PandocCell, Slot, TreePath};
use weavon_scene::*;

use super::*;
use crate::{AnchorAt, Gap, Step, TreeIx, link};

#[test]
fn one_moved_block_does_not_hold_back_the_edited_blocks_of_its_old_section() {
    let src = [
        p("P0 alpha beta gamma"),
        p("P1 delta epsilon zeta"),
        p("P2 eta theta iota"),
        p("Exec summary").sec(2),
    ];
    let filtered = [
        p("Exec summary"),
        p("P0 alpha beta changed"),
        p("P1 delta epsilon changed"),
        p("P2 eta theta changed"),
    ];
    let rows = run(&src, &filtered);
    let got: Vec<(usize, &str, &str)> = rows
        .iter()
        .map(|r| (r.sec, r.kind, r.fmt.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            (0, "Unchanged", "Exec summary"),
            (0, "Edited", "P0 alpha beta gamma"),
            (0, "Edited", "P1 delta epsilon zeta"),
            (0, "Edited", "P2 eta theta iota"),
        ]
    );
}

#[test]
fn a_copy_outside_the_chain_takes_the_nearest_source_copy() {
    let src = [p("Dup"), p("a"), p("b"), p("c"), p("Dup")];
    let filtered = [p("a"), p("b"), p("c"), p("Dup"), p("Dup")];
    let fixture = source(&src);
    let filtered = tree(&filtered);
    let linked = link(&fixture.built.scene, &filtered, 1 << 30);
    let sources: Vec<Option<usize>> = (0..5)
        .map(|t| {
            linked
                .placed(TreeIx::new(t))
                .and_then(|p| p.format.source())
                .map(|s| s.index())
        })
        .collect();
    assert_eq!(sources, [Some(1), Some(2), Some(3), Some(4), Some(4)]);
}

#[test]
fn one_moved_block_does_not_hold_back_the_edited_blocks_of_its_new_section() {
    let src = [
        p("Exec summary"),
        p("P0 alpha beta gamma").sec(1),
        p("P1 delta epsilon zeta").sec(1),
        p("P2 eta theta iota").sec(1),
    ];
    let filtered = [
        p("P0 alpha beta changed"),
        p("P1 delta epsilon changed"),
        p("P2 eta theta changed"),
        p("Exec summary"),
    ];
    let rows = run(&src, &filtered);
    let got: Vec<(usize, &str, &str)> = rows
        .iter()
        .map(|r| (r.sec, r.kind, r.fmt.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            (1, "Edited", "P0 alpha beta gamma"),
            (1, "Edited", "P1 delta epsilon zeta"),
            (1, "Edited", "P2 eta theta iota"),
            (1, "Unchanged", "Exec summary"),
        ]
    );
}

fn sources_of(src: &[S], filtered: &Pandoc) -> Vec<Option<usize>> {
    let fixture = source(src);
    let linked = link(&fixture.built.scene, filtered, 1 << 30);
    (0..linked.nodes().len() as u32)
        .filter(|&t| linked.nodes()[t as usize].is_leaf())
        .map(|t| {
            linked
                .placed(TreeIx::new(t))
                .and_then(|p| p.format.source())
                .map(|s| s.index())
        })
        .collect()
}

#[test]
fn a_copy_at_equal_distance_from_two_source_copies_takes_the_earlier() {
    let src = [p("Dup"), p("x"), p("a"), p("b"), p("Dup")];
    let filtered = tree(&[p("a"), p("Dup"), p("b")]);
    assert_eq!(sources_of(&src, &filtered), [Some(2), Some(0), Some(3)]);
}

#[test]
fn a_paragraph_equally_like_two_sources_takes_the_later() {
    let src = [
        p("Intro heading text"),
        p("river garden copper wone"),
        p("river garden copper wtwo"),
        p("Closing remark text"),
    ];
    let filtered = tree(&[
        p("Intro heading text"),
        p("river garden copper wthree wfour"),
        p("Closing remark text"),
    ]);
    assert_eq!(sources_of(&src, &filtered), [Some(0), Some(2), Some(3)]);
}

#[test]
fn the_edited_leaves_of_nested_transparent_divs_keep_their_source() {
    let src = [
        p("First kept paragraph of the report"),
        p("Second kept paragraph of the report"),
        p("Last one"),
    ];
    let inner = Block::Div(Box::new((
        Attr::default(),
        vec![
            block(&p("First kept paragraph of the memo")),
            block(&p("Second kept paragraph of the memo")),
        ],
    )));
    let outer = Block::Div(Box::new((Attr::default(), vec![inner])));
    let filtered = doc(vec![outer, block(&src[2])]);
    assert_eq!(sources_of(&src, &filtered), [Some(0), Some(1), Some(2)]);
}

#[test]
fn a_paragraph_that_no_leaf_holds_goes_to_its_cell_when_the_cell_has_no_drawn_block() {
    let mut b = builder();
    let body = b.body();
    let grid = Table::new(
        vec![Length::twips(1000); 2],
        vec![weavon_scene::Row::default()],
        vec![Cell::new(0, 0), Cell::new(0, 1)],
        TableFormat::default(),
    )
    .unwrap();
    let (table, stories) = b.table(body, grid).unwrap();
    b.attach(TreePath::top(0), Attach::Table { table }).unwrap();
    let run = text_run(&b, "Name");
    let name = para_of(&mut b, stories[0], vec![run]);
    b.attach(
        TreePath::top(0).child(Slot::Cell { row: 0, col: 0 }, 0),
        pieces(name, 0..1),
    )
    .unwrap();
    let run = text_run(&b, "Only in the source");
    para_of(&mut b, stories[1], vec![run]);
    for col in 0..2 {
        b.attach_cell(TreePath::top(0), PandocCell::new(0, col), col)
            .unwrap();
    }
    b.end_section(word_section()).unwrap();
    let row = weavon_ast::Row {
        attr: Attr::default(),
        cells: vec![
            weavon_ast::Cell {
                content: vec![block(&p("Name"))],
                ..Default::default()
            },
            weavon_ast::Cell::default(),
        ],
    };
    let table_block = Block::Table(Box::new(weavon_ast::Table {
        bodies: vec![weavon_ast::TableBody {
            body: vec![row],
            ..Default::default()
        }],
        ..Default::default()
    }));
    let doc_ = doc(vec![table_block]);
    let built = b.finish(&doc_);
    assert!(built.faults.is_empty(), "{:?}", built.faults);
    let linked = link(&built.scene, &doc_, 1 << 30);
    let ghosts: Vec<Gap> = linked.ghosts().iter().map(|g| g.at).collect();
    assert_eq!(
        ghosts,
        [Gap {
            parent: Some(TreeIx::new(0)),
            slot: Slot::Cell { row: 0, col: 1 },
            index: 0,
        }]
    );
}

const FILLER: [&str; 6] = [
    "The plan of the team is in the report and in the notes of the meeting.",
    "In the first part of the year the work on the site was slow.",
    "The cost of the project is in line with the budget of the board.",
    "A copy of the report is on the shared drive in the folder of the team.",
    "The end of the review is set for the start of the next month.",
    "In the second part of the year the team will test the new tools.",
];

fn in_document(source_text: &str, tree_text: &str) -> Res {
    let mut src: Vec<S> = FILLER.iter().map(|t| p(t)).collect();
    src.push(p(source_text));
    src.push(p("Deleted other paragraph text here"));
    src.push(p("Closing anchor"));
    let mut filtered: Vec<S> = FILLER.iter().map(|t| p(t)).collect();
    filtered.push(p(tree_text));
    filtered.push(p("Closing anchor"));
    run(&src, &filtered).swap_remove(FILLER.len())
}

#[test]
fn function_words_do_not_make_unrelated_paragraphs_equal() {
    let unrelated = [
        ("In summary", "In conclusion"),
        ("The Beginning", "The End"),
        (
            "The company will provide a written notice to the client before the end of the month in accordance with the terms of the agreement and with all rules that apply to the service.",
            "The agency will submit a formal report to the committee at the end of the quarter in response to the request of the chairman and with all data that apply to the project.",
        ),
        (
            "In the winter of the year the rain in the valley was heavier than the average for the region and the water in the river rose to a level that was close to the top of the bank.",
            "In the quarter of the year the cost of the project was higher than the estimate for the budget and the margin on the product fell to a level that was close to the bottom of the range.",
        ),
    ];
    for (a, b) in unrelated {
        let row = in_document(a, b);
        assert_eq!(row.kind, "New", "{a} / {b}");
    }
}

#[test]
fn a_short_insert_does_not_take_a_deleted_callout_through_the_split_rule() {
    let callout = "The committee reviewed the annual budget in summary and approved the report before the end of the fiscal year.";
    let src = [p("A0"), p(callout), p("A1")];
    let filtered = [
        p("A0"),
        p("In summary"),
        p("Unrelated brand new paragraph about cats and dogs"),
        p("A1"),
    ];
    let rows = run(&src, &filtered);
    assert_eq!((rows[1].kind, rows[2].kind), ("New", "New"), "{rows:?}");
}

#[test]
fn a_short_edit_pairs_by_position_alone_and_by_score_among_others() {
    let edits = [
        ("Total sales", "Net total quarterly revenue"),
        ("See Table 1", "Refer to Table 2"),
    ];
    for (a, b) in edits {
        let rows = run(&[p("X"), p(a), p("Y")], &[p("X"), p(b), p("Y")]);
        assert_eq!((rows[1].kind, rows[1].fmt.as_str()), ("Edited", a));
        let row = in_document(a, b);
        assert_eq!(row.kind, "New", "{a} / {b}");
    }
}

#[test]
fn an_unrelated_paragraph_in_an_equal_count_gap_stays_new() {
    let rows = run(
        &[p("X"), p("Weather report for Monday"), p("Y")],
        &[p("X"), p("Quarterly revenue grew"), p("Y")],
    );
    assert_eq!(rows[1].kind, "New", "{rows:?}");

    let adversarial = [
        ("In summary", "In conclusion"),
        ("The Beginning", "The End"),
        (
            "The company will provide a written notice to the client before the end of the month in accordance with the terms of the agreement and with all rules that apply to the service.",
            "The agency will submit a formal report to the committee at the end of the quarter in response to the request of the chairman and with all data that apply to the project.",
        ),
        (
            "In the winter of the year the rain in the valley was heavier than the average for the region and the water in the river rose to a level that was close to the top of the bank.",
            "In the quarter of the year the cost of the project was higher than the estimate for the budget and the margin on the product fell to a level that was close to the bottom of the range.",
        ),
    ];
    for (a, b) in adversarial {
        let rows = run(&[p("X"), p(a), p("Y")], &[p("X"), p(b), p("Y")]);
        assert_eq!(rows[1].kind, "New", "{a} / {b}");
    }

    let mixed = run(
        &[
            p("X"),
            p("Total sales"),
            p("Weather report for Monday"),
            p("Y"),
        ],
        &[
            p("X"),
            p("Net total quarterly revenue"),
            p("Quarterly revenue grew"),
            p("Y"),
        ],
    );
    assert_eq!(
        (mixed[1].kind, mixed[1].fmt.as_str()),
        ("Edited", "Total sales")
    );
    assert_eq!(mixed[2].kind, "New", "{mixed:?}");

    let swapped = run(
        &[
            p("X"),
            p("alpha beta gamma delta"),
            p("one two three four"),
            p("Y"),
        ],
        &[
            p("X"),
            p("one two three five"),
            p("alpha beta gamma epsilon"),
            p("Y"),
        ],
    );
    assert_eq!(
        (swapped[1].kind, swapped[1].fmt.as_str()),
        ("Edited", "one two three four")
    );
    assert_eq!(
        (swapped[2].kind, swapped[2].fmt.as_str()),
        ("Edited", "alpha beta gamma delta")
    );
}

#[test]
fn short_single_token_edits_pair_by_position_alone_and_between_anchors() {
    let edits = [
        ("100", "105"),
        ("$1,250.00", "$1,375.00"),
        ("2025-12-01", "2026-01-15"),
        ("v1.0", "v1.1"),
        ("Draft", "Final"),
        ("Introduction", "Overview"),
        ("Recieved", "Received"),
        ("Invoice", "Invoices"),
        ("John Doe", "[REDACTED]"),
        ("你好", "您好"),
        ("二月", "三月"),
        ("안녕하세요", "안녕하십니까"),
        ("Text", ""),
    ];
    for (a, b) in edits {
        let alone = run(&[p(a)], &[p(b)]);
        assert_eq!(
            (alone[0].kind, alone[0].fmt.as_str()),
            ("Edited", a),
            "alone: {a} -> {b}"
        );
        let anchored = run(&[p("X"), p(a), p("Y")], &[p("X"), p(b), p("Y")]);
        assert_eq!(
            (anchored[1].kind, anchored[1].fmt.as_str()),
            ("Edited", a),
            "anchored: {a} -> {b}"
        );
    }

    let number_list = run(
        &[
            p("A"),
            p("B"),
            p("C"),
            p("100"),
            p("200"),
            p("300"),
            p("D"),
            p("E"),
        ],
        &[
            p("A"),
            p("B"),
            p("C"),
            p("105"),
            p("205"),
            p("305"),
            p("D"),
            p("E"),
        ],
    );
    assert_eq!(
        (
            number_list[3].kind,
            number_list[4].kind,
            number_list[5].kind
        ),
        ("Edited", "Edited", "Edited"),
        "{number_list:?}"
    );
}

#[test]
fn whole_sequence_translation_pairs_by_position_and_keeps_swaps_accurate() {
    let translated = run(
        &[
            p("Introduction").heading(1),
            p("The weather is good today"),
            p("Closing remarks here"),
        ],
        &[
            p("Einführung").heading(1),
            p("Das Wetter ist heute gut"),
            p("Abschließende Bemerkungen hier"),
        ],
    );
    let got: Vec<(&str, &str)> = translated
        .iter()
        .map(|r| (r.kind, r.fmt.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            ("Edited", "Introduction"),
            ("Edited", "The weather is good today"),
            ("Edited", "Closing remarks here"),
        ]
    );

    let with_unchanged_year = run(
        &[
            p("Introduction").heading(1),
            p("2026"),
            p("The weather is good today"),
            p("Sales grew in spring"),
            p("Costs stayed low all year"),
            p("Closing remarks here"),
        ],
        &[
            p("Einführung").heading(1),
            p("2026"),
            p("Das Wetter ist heute gut"),
            p("Umsatz wuchs im Frühling"),
            p("Kosten blieben das ganze Jahr niedrig"),
            p("Abschließende Bemerkungen hier"),
        ],
    );
    let got: Vec<&str> = with_unchanged_year.iter().map(|r| r.kind).collect();
    assert_eq!(
        got,
        [
            "Edited",
            "Unchanged",
            "Edited",
            "Edited",
            "Edited",
            "Edited"
        ]
    );

    let swapped_whole = run(
        &[p("alpha beta gamma delta"), p("one two three four")],
        &[p("one two three five"), p("alpha beta gamma epsilon")],
    );
    assert_eq!(
        (swapped_whole[0].kind, swapped_whole[0].fmt.as_str()),
        ("Edited", "one two three four")
    );
    assert_eq!(
        (swapped_whole[1].kind, swapped_whole[1].fmt.as_str()),
        ("Edited", "alpha beta gamma delta")
    );
}

#[test]
fn paired_table_cells_keep_format_when_column_values_and_cell_prose_change() {
    let src_rows = [
        ["Item", "Price"],
        ["Rent", "1000"],
        ["Food", "2000"],
        ["Power", "3000"],
        ["Water", "4000"],
        ["Notes", "Weather report for Monday"],
    ];
    let tree_rows = [
        ["Item", "Price"],
        ["Rent", "1100"],
        ["Food", "2200"],
        ["Power", "3300"],
        ["Water", "4400"],
        ["Notes", "Quarterly revenue grew"],
    ];
    let table_block = |rows: &[[&str; 2]]| {
        let rows = rows
            .iter()
            .map(|cells| weavon_ast::Row {
                attr: Attr::default(),
                cells: cells
                    .iter()
                    .map(|text| weavon_ast::Cell {
                        content: vec![block(&p(text))],
                        ..Default::default()
                    })
                    .collect(),
            })
            .collect();
        Block::Table(Box::new(weavon_ast::Table {
            bodies: vec![weavon_ast::TableBody {
                body: rows,
                ..Default::default()
            }],
            ..Default::default()
        }))
    };

    let mut b = builder();
    let body = b.body();
    let cells: Vec<Cell> = (0..src_rows.len() as u32)
        .flat_map(|r| (0..2u32).map(move |c| Cell::new(r, c)))
        .collect();
    let grid = Table::new(
        vec![Length::twips(2000); 2],
        vec![weavon_scene::Row::default(); src_rows.len()],
        cells,
        TableFormat::default(),
    )
    .unwrap();
    let (table, stories) = b.table(body, grid).unwrap();
    b.attach(TreePath::top(0), Attach::Table { table }).unwrap();
    let mut paras = Vec::new();
    for (r, row) in src_rows.iter().enumerate() {
        for (c, text) in row.iter().enumerate() {
            let word = (r * 2 + c) as u32;
            let run = text_run(&b, text);
            let para = para_of(&mut b, stories[word as usize], vec![run]);
            paras.push(para);
            let path = TreePath::top(0).child(
                Slot::Cell {
                    row: r as u32,
                    col: c as u32,
                },
                0,
            );
            b.attach(path, pieces(para, 0..1)).unwrap();
            b.attach_cell(TreePath::top(0), PandocCell::new(r as u32, c as u32), word)
                .unwrap();
        }
    }
    b.end_section(word_section()).unwrap();

    let source_doc = doc(vec![table_block(&src_rows)]);
    let built = b.finish(&source_doc);
    assert!(built.faults.is_empty(), "{:?}", built.faults);
    let filtered = doc(vec![table_block(&tree_rows)]);
    let linked = link(&built.scene, &filtered, 1 << 30);

    for (i, node) in linked.nodes().iter().enumerate() {
        if let (Slot::Cell { row, col }, Some(_)) = (node.slot, node.inlines()) {
            let placed = linked.placed(TreeIx::new(i as u32)).unwrap();
            let expected_para = paras[row as usize * 2 + col as usize];
            let got_para = placed
                .format
                .source()
                .map(|s| match &built.scene.node(s).attach {
                    Some(Attach::Paras { pieces }) => pieces.first().para,
                    other => panic!("unexpected attach: {other:?}"),
                });
            assert_eq!(got_para, Some(expected_para), "cell ({row}, {col})");
            if row > 0 && col == 1 {
                assert!(
                    matches!(placed.format, crate::Format::Edited { .. }),
                    "cell ({row}, {col}) expected Edited, got {:?}",
                    placed.format
                );
            }
        }
    }
}

fn boxed(box_text: &[&str]) -> (Pandoc, Built, DrawingId) {
    let mut b = builder();
    let body = b.body();
    let (drawing, story) = floating_box(&mut b, body);
    let mut blocks = Vec::new();
    let run0 = text_run(&b, "Body0");
    let anchor = Run::new(RunKind::Drawing { drawing }, b.current_defaults().run);
    let body0 = para_of(&mut b, body, vec![run0, anchor]);
    b.attach(TreePath::top(0), pieces(body0, 0..1)).unwrap();
    blocks.push(block(&p("Body0")));
    for text in box_text {
        let run = text_run(&b, text);
        let para = para_of(&mut b, story, vec![run]);
        b.attach(TreePath::top(blocks.len() as u32), pieces(para, 0..1))
            .unwrap();
        blocks.push(block(&p(text)));
    }
    for text in ["Body1", "Body2"] {
        let run = text_run(&b, text);
        let para = para_of(&mut b, body, vec![run]);
        b.attach(TreePath::top(blocks.len() as u32), pieces(para, 0..1))
            .unwrap();
        blocks.push(block(&p(text)));
    }
    b.end_section(word_section()).unwrap();
    let source = doc(blocks);
    let built = b.finish(&source);
    assert!(built.faults.is_empty());
    (source, built, drawing)
}

fn drawn(built: &Built, filtered: &[S]) -> Vec<(DrawingId, String)> {
    let filtered = tree(filtered);
    let linked = link(&built.scene, &filtered, 1 << 30);
    linked
        .drawings(built.scene.first_section())
        .iter()
        .map(|d| {
            let anchor = match d.anchor {
                AnchorAt::Block { ix } => {
                    plain(linked.nodes()[ix.get() as usize].inlines().unwrap_or(&[]))
                }
                other => format!("{other:?}"),
            };
            (d.drawing, anchor)
        })
        .collect()
}

#[test]
fn a_text_box_with_content_left_is_drawn_when_its_anchor_paragraph_is_gone() {
    let (_, built, drawing) = boxed(&["box text one"]);
    let got = drawn(&built, &[p("box text one"), p("Body1"), p("Body2")]);
    assert_eq!(got, [(drawing, "Body1".to_string())]);
    let got = drawn(&built, &[p("Body0"), p("box text one"), p("Body2")]);
    assert_eq!(got, [(drawing, "Body0".to_string())]);
}

#[test]
fn a_text_box_with_no_source_content_follows_its_anchor_paragraph() {
    let (_, built, drawing) = boxed(&[]);
    let got = drawn(&built, &[p("Body0"), p("Body1")]);
    assert_eq!(got, [(drawing, "Body0".to_string())]);
    assert_eq!(drawn(&built, &[p("Body1"), p("Body2")]), []);
}

#[test]
fn a_text_box_whose_content_a_filter_removed_is_not_drawn() {
    let (_, built, _) = boxed(&["box text one"]);
    assert_eq!(drawn(&built, &[p("Body0"), p("Body1"), p("Body2")]), []);
    assert_eq!(drawn(&built, &[p("Body1"), p("Body2")]), []);
}

#[test]
fn a_paragraph_that_no_leaf_holds_is_drawn_after_the_drawn_paragraph_before_it() {
    let mut b = builder();
    let body = b.body();
    let mut blocks = Vec::new();
    for text in ["A", "", "B"] {
        let runs = if text.is_empty() {
            vec![]
        } else {
            vec![text_run(&b, text)]
        };
        let para = para_of(&mut b, body, runs);
        if !text.is_empty() {
            b.attach(TreePath::top(blocks.len() as u32), pieces(para, 0..1))
                .unwrap();
            blocks.push(block(&p(text)));
        }
    }
    b.end_section(word_section()).unwrap();
    let built = b.finish(&doc(blocks));
    let filtered = tree(&[p("New first"), p("A"), p("B")]);
    let linked = link(&built.scene, &filtered, 1 << 30);
    let ghosts: Vec<Gap> = linked.ghosts().iter().map(|g| g.at).collect();
    assert_eq!(
        ghosts,
        [Gap {
            parent: None,
            slot: Slot::Top,
            index: 2,
        }]
    );
    let order: Vec<String> = linked
        .walk()
        .map(|step| match step {
            Step::Block { block, .. } => format!("{block:?}").chars().take(30).collect(),
            Step::Ghost { .. } => "ghost".into(),
            Step::Meta { .. } => "meta".into(),
        })
        .collect();
    assert_eq!(order[2], "ghost", "{order:?}");
    assert_eq!(order.len(), 4);
}

#[test]
fn a_paragraph_that_no_leaf_holds_goes_to_the_top_when_no_body_block_is_drawn() {
    let mut b = builder();
    let body = b.body();
    let run = text_run(&b, "Old text");
    let held = para_of(&mut b, body, vec![run]);
    b.attach(TreePath::top(0), pieces(held, 0..1)).unwrap();
    let run = text_run(&b, "Kept by the reader only");
    para_of(&mut b, body, vec![run]);
    b.end_section(word_section()).unwrap();
    let built = b.finish(&tree(&[p("Old text")]));
    let filtered = tree(&[p("").rule()]);
    let linked = link(&built.scene, &filtered, 1 << 30);
    let ghosts: Vec<Gap> = linked.ghosts().iter().map(|g| g.at).collect();
    assert_eq!(
        ghosts,
        [Gap {
            parent: None,
            slot: Slot::Top,
            index: 0,
        }]
    );
}

#[test]
fn an_edited_title_keeps_its_format_and_a_removed_author_is_not_drawn() {
    let mut b = builder();
    let body = b.body();
    let title_run = text_run(&b, "Annual report");
    let title = para_of(&mut b, body, vec![title_run]);
    let author_run = text_run(&b, "Jo Smith");
    let author = para_of(&mut b, body, vec![author_run]);
    let body_run = text_run(&b, "First body paragraph");
    let first = para_of(&mut b, body, vec![body_run]);
    b.attach(TreePath::top(0), pieces(first, 0..1)).unwrap();
    b.attach_meta(MetaPath::key("title"), pieces(title, 0..1))
        .unwrap();
    b.attach_meta(MetaPath::key("author"), pieces(author, 0..1))
        .unwrap();
    b.end_section(word_section()).unwrap();
    let mut source = tree(&[p("First body paragraph")]);
    source.meta.0.insert(
        "title".into(),
        MetaValue::MetaInlines(inlines("Annual report")),
    );
    source
        .meta
        .0
        .insert("author".into(), MetaValue::MetaInlines(inlines("Jo Smith")));
    let built = b.finish(&source);
    assert!(built.faults.is_empty(), "{:?}", built.faults);
    let mut filtered = tree(&[p("First body paragraph")]);
    filtered.meta.0.insert(
        "title".into(),
        MetaValue::MetaInlines(inlines("Annual report 2026")),
    );
    let linked = link(&built.scene, &filtered, 1 << 30);
    assert!(linked.ghosts().is_empty(), "{:?}", linked.ghosts());
    let meta = linked.meta();
    assert_eq!(meta.len(), 1);
    assert_eq!(meta[0].path, MetaPath::key("title"));
    assert!(matches!(meta[0].format, crate::Format::Edited { .. }));
    assert_eq!(
        meta[0].after,
        Gap {
            parent: None,
            slot: Slot::Top,
            index: 0
        }
    );
    assert!(linked.inline(meta[0].ix).is_some());
    let first_step = linked.walk().next();
    assert!(
        matches!(first_step, Some(Step::Meta { .. })),
        "{first_step:?}"
    );
}

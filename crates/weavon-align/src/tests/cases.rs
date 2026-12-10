use weavon_ast::{Attr, Block, Inline};
use weavon_scene::tokens::RunTokenKind;
use weavon_scene::tree::{PandocCell, Slot, TreePath};
use weavon_scene::*;

use super::*;
use crate::{InlineSpan, TreeIx, link};

#[test]
fn a_rule_inserted_at_the_top_keeps_each_block_in_its_section() {
    let src = [
        p("P0"),
        p("P1"),
        p("P2"),
        p("P3"),
        p("Q0").sec(1),
        p("Q1").sec(1),
        p("rule two").sec(2).rule(),
    ];
    let mut filtered = vec![p("").rule()];
    filtered.extend(src.iter().cloned());
    let rows = run(&src, &filtered);
    let sections: Vec<usize> = rows.iter().map(|r| r.sec).collect();
    assert_eq!(sections, [0, 0, 0, 0, 0, 1, 1, 2]);
    assert!(rows[1..].iter().all(|r| r.kind == "Unchanged"), "{rows:?}");
}

#[test]
fn a_body_copy_of_a_text_box_paragraph_stays_in_the_body() {
    let src = [
        p("Intro"),
        p("Note:").boxed(0),
        p("Body A"),
        p("Body B").sec(2),
    ];
    let filtered = [p("Intro"), p("Note:"), p("Body A"), p("Body B"), p("Note:")];
    let rows = run(&src, &filtered);
    assert_eq!(rows[1].story, "box0");
    assert_eq!((rows[4].story.as_str(), rows[4].sec), ("body", 2));
    assert_eq!(rows[4].kind, "New", "{rows:?}");
}

const LONG: &str = "the committee reviewed the annual budget in accordance with section four and \
     found that the allocation for maintenance of the northern facilities was lower than the \
     amount that the board approved last year so the treasurer will prepare a corrected \
     schedule for the next meeting and will send it to each member before the end of the \
     month together with the audit notes and the list of open contracts that need a decision \
     before the new fiscal year begins in april";

#[test]
fn a_long_paragraph_with_one_word_changed_finds_its_source() {
    let src = [
        p("Heading text").heading(1),
        p(LONG),
        p("in accordance with section four"),
        p("Closing text"),
    ];
    let edited = LONG.replace("treasurer", "controller");
    let filtered = [p("Heading text").heading(1), p(&edited), p("Closing text")];
    let rows = run(&src, &filtered);
    assert_eq!((rows[1].kind, rows[1].fmt.as_str()), ("Edited", LONG));
}

const JA: &str = "東京の会議では新しい計画について長い時間をかけて話し合いが行われ、参加者全員が最終的な案に同意しました。来月から実施";
const ZH: &str =
    "我们今天在会议上讨论了明年的预算计划，大家一致同意增加研究经费并减少行政开支的比例。";

fn chars(text: &str, range: std::ops::Range<usize>) -> String {
    text.chars()
        .skip(range.start)
        .take(range.end - range.start)
        .collect()
}

#[test]
fn short_and_spaceless_paragraphs_find_their_source() {
    let ja = chars(JA, 0..50);
    let ja_edit = format!("{}再来{}", chars(JA, 0..30), chars(JA, 32..50));
    let zh = chars(ZH, 0..40);
    let zh_edit = format!("{}削减{}", chars(ZH, 0..20), chars(ZH, 22..40));
    for (s, t) in [
        ("Total sales", "Total revenue".to_string()),
        (&ja, ja_edit),
        (&zh, zh_edit),
    ] {
        let src = [
            p("Anchor one"),
            p(s),
            p("Deleted other paragraph text here"),
            p("Anchor two"),
        ];
        let filtered = [p("Anchor one"), p(&t), p("Anchor two")];
        let rows = run(&src, &filtered);
        assert_eq!((rows[1].kind, rows[1].fmt.as_str()), ("Edited", s), "{t}");
    }
}

#[test]
fn a_moved_or_doubled_block_takes_its_place_from_its_neighbours() {
    let src = [
        p("Cover"),
        p("Intro text"),
        p("Body zero"),
        p("Exec summary").sec(2),
        p("Two body").sec(2),
    ];
    let filtered = [
        p("Exec summary"),
        p("Cover"),
        p("Intro text"),
        p("Body zero"),
        p("Exec summary"),
        p("Two body"),
    ];
    let rows = run(&src, &filtered);
    assert_eq!((rows[0].sec, rows[0].kind), (0, "Unchanged"));
    let sections: Vec<usize> = rows.iter().map(|r| r.sec).collect();
    assert_eq!(sections, [0, 0, 0, 0, 2, 2]);
}

const P: &str = "alpha beta gamma delta epsilon zeta eta theta iota kappa";
const Q: &str = "one two three four five six seven eight nine ten";

fn words(text: &str, range: std::ops::Range<usize>) -> String {
    text.split(' ')
        .skip(range.start)
        .take(range.end - range.start)
        .collect::<Vec<_>>()
        .join(" ")
}

#[test]
fn each_part_of_a_split_takes_its_paragraph() {
    let src = [p("Top"), p(P), p(Q), p("End")];
    let filtered = [
        p("Top"),
        p(&words(P, 0..5)),
        p(&words(P, 5..10)),
        p(&words(Q, 0..5)),
        p(&words(Q, 5..10)),
        p("End"),
    ];
    let rows = run(&src, &filtered);
    assert_eq!(fmts(&rows[1..5]), [P, P, Q, Q]);
}

#[test]
fn a_join_takes_the_last_paragraph() {
    let src = [p("Top"), p(P), p(Q), p("End")];
    let filtered = [p("Top"), p(&format!("x {P} {Q}")), p("End")];
    let rows = run(&src, &filtered);
    assert_eq!((rows[1].kind, rows[1].fmt.as_str()), ("Edited", Q));
}

#[test]
fn a_new_block_at_a_section_border_takes_the_next_section() {
    let src = [p("Last of zero"), p("First of one").sec(1)];
    let filtered = [
        p("Last of zero"),
        p("A note after zero"),
        p("Appendix").heading(1),
        p("First of one"),
    ];
    let rows = run(&src, &filtered);
    let sections: Vec<usize> = rows.iter().map(|r| r.sec).collect();
    assert_eq!(sections, [0, 1, 1, 1]);
}

#[test]
fn both_parts_of_a_split_text_box_paragraph_stay_in_the_box() {
    let src = [
        p("Body before"),
        p("one two three four").boxed(0),
        p("Body after"),
    ];
    let filtered = [
        p("Body before"),
        p("one two"),
        p("three four"),
        p("Body after"),
    ];
    let rows = run(&src, &filtered);
    assert_eq!(
        (rows[1].story.as_str(), rows[2].story.as_str()),
        ("box0", "box0")
    );
    assert_eq!(
        fmts(&rows[1..3]),
        ["one two three four", "one two three four"]
    );
}

const UNRELATED: [&str; 12] = [
    "The museum opens at nine in the morning and closes at six in the evening on weekdays.",
    "Our team will deploy the new billing service after the security review is complete.",
    "Rainfall in the coastal region was twice the average for the month of October.",
    "Please return the signed contract to the legal department before the end of the week.",
    "The recipe needs two cups of flour, one egg and a small amount of butter.",
    "Students who miss the exam must contact the faculty office within five working days.",
    "The bridge on the northern road will be closed for repairs until the spring.",
    "A new version of the library adds support for reading files from a network share.",
    "The orchestra played a programme of works by composers from the twentieth century.",
    "Sales of electric cars rose in the third quarter while sales of diesel cars fell.",
    "In accordance with the policy, the manager approved the request for annual leave.",
    "The garden has a pond, a small greenhouse and a path of old stone between the trees.",
];

#[test]
fn unrelated_paragraphs_stay_new_and_edited_ones_find_their_source() {
    let src: Vec<S> = UNRELATED[..6].iter().map(|t| p(t)).collect();
    let mut filtered: Vec<S> = UNRELATED[6..].iter().map(|t| p(t)).collect();
    filtered.push(p("extra"));
    let rows = run(&src, &filtered);
    assert!(rows.iter().all(|r| r.kind == "New"), "{rows:?}");
    let long: Vec<&str> = LONG.split(' ').collect();
    for n in [3usize, 5, 10, 30, 100] {
        let text: Vec<&str> = long.iter().cycle().take(n).copied().collect();
        let mut edited = text.clone();
        edited[n / 2] = "changedword";
        let src = [
            p("A"),
            p(&text.join(" ")),
            p("Other deleted words here"),
            p("B"),
        ];
        let filtered = [p("A"), p(&edited.join(" ")), p("B")];
        let rows = run(&src, &filtered);
        assert_eq!(rows[1].kind, "Edited", "{n} words");
    }
}

fn table_doc(rows: &[Vec<String>]) -> Block {
    let rows = rows
        .iter()
        .map(|cells| weavon_ast::Row {
            attr: Attr::default(),
            cells: cells
                .iter()
                .map(|text| weavon_ast::Cell {
                    content: vec![Block::Para(inlines(text))],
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
}

#[test]
fn a_deleted_row_and_a_new_column_keep_the_format_of_each_cell_that_stays() {
    let mut src_rows: Vec<Vec<String>> = (0..4)
        .map(|i| {
            (0..3)
                .map(|j| format!("r{i}c{j} value {}", i * 7 + j))
                .collect()
        })
        .collect();
    src_rows[3] = vec!["Total".into(), "99".into(), "100".into()];
    let mut b = builder();
    let body = b.body();
    let cells: Vec<Cell> = (0..4u32)
        .flat_map(|r| (0..3u32).map(move |c| Cell::new(r, c)))
        .collect();
    let grid = Table::new(
        vec![Length::twips(1000); 3],
        vec![weavon_scene::Row::default(); 4],
        cells,
        TableFormat::default(),
    )
    .unwrap();
    let (table, stories) = b.table(body, grid).unwrap();
    b.attach(TreePath::top(0), Attach::Table { table }).unwrap();
    let mut paras = Vec::new();
    for (r, row) in src_rows.iter().enumerate() {
        for (c, text) in row.iter().enumerate() {
            let word = (r * 3 + c) as u32;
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
    let source = doc(vec![table_doc(&src_rows)]);
    let built = b.finish(&source);
    assert!(built.faults.is_empty());
    let tree_rows: Vec<Vec<String>> = src_rows
        .iter()
        .enumerate()
        .filter(|(k, _)| *k != 1)
        .enumerate()
        .map(|(i, (_, row))| {
            let mut out = vec![format!("new {i}")];
            out.extend(row.iter().cloned());
            out
        })
        .collect();
    let filtered = doc(vec![table_doc(&tree_rows)]);
    let linked = link(&built.scene, &filtered, 1 << 30);
    let mut got = Vec::new();
    for (i, node) in linked.nodes().iter().enumerate() {
        if let (Slot::Cell { row, col }, Some(_)) = (node.slot, node.inlines()) {
            let placed = linked.placed(TreeIx::new(i as u32)).unwrap();
            let fmt = placed.format.source().map(|s| {
                let para = match &built.scene.node(s).attach {
                    Some(Attach::Paras { pieces }) => pieces.first().para,
                    _ => unreachable!(),
                };
                paras.iter().position(|&p| p == para).unwrap()
            });
            got.push(((row, col), fmt));
        }
    }
    let expect: Vec<((u32, u32), Option<usize>)> = [0usize, 2, 3]
        .iter()
        .enumerate()
        .flat_map(|(r, &sr)| {
            (0..4u32).map(move |c| ((r as u32, c), (c > 0).then(|| sr * 3 + c as usize - 1)))
        })
        .collect();
    assert_eq!(got, expect);
}

#[test]
fn one_changed_word_keeps_the_run_format_the_tab_and_the_page_break() {
    let mut b = builder();
    let body = b.body();
    let d = b.current_defaults();
    let mut red = RunFormat::default();
    red.color = ColorRef::Rgb {
        color: Color::rgb(255, 0, 0),
    };
    let red = b.run_format(red).unwrap();
    let runs = vec![
        Run::new(
            RunKind::Text {
                text: "The quarterly ".into(),
            },
            d.run,
        ),
        Run::new(
            RunKind::Text {
                text: "RESULTS".into(),
            },
            red,
        ),
        Run::new(RunKind::Tab, d.run),
        Run::new(
            RunKind::Text {
                text: "are good".into(),
            },
            d.run,
        ),
        Run::new(
            RunKind::Break {
                kind: BreakKind::Page,
            },
            d.run,
        ),
        Run::new(
            RunKind::Text {
                text: "Next page text".into(),
            },
            d.run,
        ),
    ];
    let para = para_of(&mut b, body, runs);
    b.attach(TreePath::top(0), pieces(para, 0..6)).unwrap();
    b.end_section(word_section()).unwrap();
    let leaf = |last: &str| {
        let mut out = inlines(&format!("The quarterly RESULTS are {last}"));
        out.push(Inline::LineBreak);
        out.extend(inlines("Next page text"));
        doc(vec![Block::Para(out)])
    };
    let built = b.finish(&leaf("good"));
    assert!(built.faults.is_empty());
    let filtered = leaf("great");
    let linked = link(&built.scene, &filtered, 1 << 30);
    let link0 = linked.inline(TreeIx::new(0)).expect("an inline link");
    let mut kinds = Vec::new();
    for span in link0.spans() {
        match *span {
            InlineSpan::Kept { tree, source, .. } => {
                kinds.push((
                    "kept",
                    tree.start,
                    tree.end,
                    source.start.run,
                    source.end.run,
                ));
            }
            InlineSpan::Typed { tree, .. } => {
                kinds.push(("typed", tree.start, tree.end, 0, 0));
            }
            InlineSpan::SourceOnly { .. } => kinds.push(("source", 0, 0, 0, 0)),
        }
    }
    let tokens = weavon_scene::tokens::leaf_tokens(&filtered.blocks[0]).unwrap();
    let text: Vec<&str> = tokens
        .tokens()
        .iter()
        .map(|t| tokens.token_text(t))
        .collect();
    let at = |word: &str| text.iter().position(|w| *w == word).unwrap() as u32;
    let tab = at("RESULTS") + 1;
    let leaf_source = built.scene.leaf(built.scene.node_ix(0).unwrap()).unwrap();
    let run_token = |k: u32| {
        link0.spans().iter().find_map(|span| match *span {
            InlineSpan::Kept { tree, source, .. } if tree.start <= k && k < tree.end => {
                let first = leaf_source
                    .runs()
                    .iter()
                    .position(|r| r.para == source.para && r.start == source.start)?;
                leaf_source
                    .runs()
                    .get(first + (k - tree.start) as usize)
                    .copied()
            }
            _ => None,
        })
    };
    let run_of = |k: u32| run_token(k).map(|r| r.kind);
    let format_of = |k: u32| {
        let typed = link0.spans().iter().find_map(|span| match *span {
            InlineSpan::Typed { tree, format } if tree.start <= k && k < tree.end => Some(format),
            _ => None,
        });
        typed.unwrap_or_else(|| {
            let token = run_token(k).unwrap();
            built.scene.para(token.para).runs[token.start.run as usize].format
        })
    };
    assert_eq!(format_of(at("RESULTS")), red, "{kinds:?}");
    assert_eq!(format_of(at("great")), d.run);
    assert_eq!(run_of(tab), Some(RunTokenKind::Tab), "{kinds:?}");
    let line = text
        .iter()
        .position(|w| *w == "\n" || w.is_empty())
        .map(|k| k as u32);
    let brk = line.and_then(run_of);
    assert_eq!(
        brk,
        Some(RunTokenKind::Break {
            kind: BreakKind::Page
        }),
        "{kinds:?} {text:?}"
    );
    assert!(
        link0
            .spans()
            .iter()
            .any(|s| matches!(s, InlineSpan::Typed { .. })),
        "{kinds:?}"
    );
}

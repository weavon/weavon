use weavon_ast::{Attr, Block, ListAttributes};
use weavon_scene::tree::{PandocCell, Slot, TreePath};
use weavon_scene::*;

use super::*;
use crate::{Format, TreeIx, link};

fn text_para(b: &mut SceneBuilder, story: StoryId, text: &str) -> ParaId {
    let run = text_run(b, text);
    para_of(b, story, vec![run])
}

fn source_para(scene: &SceneDoc, format: Format) -> Option<ParaId> {
    format.source().map(|s| match &scene.node(s).attach {
        Some(Attach::Paras { pieces }) => pieces.first().para,
        other => panic!("unexpected attach: {other:?}"),
    })
}

const KEEP: [&str; 3] = [
    "The first kept paragraph of the report.",
    "The second kept paragraph has other words.",
    "A third kept paragraph closes the file.",
];

#[test]
fn budget_table_between_kept_paragraphs_keeps_every_cell_source() {
    let labels = [
        "Rent", "Food", "Power", "Water", "Travel", "Staff", "Tools", "Other",
    ];
    let header: Vec<String> = std::iter::once("Item".to_string())
        .chain((1..=6).map(|m| format!("M{m}")))
        .collect();
    let make_rows = |up: f64| -> Vec<Vec<String>> {
        let mut rows = vec![header.clone()];
        for (r, label) in labels.iter().enumerate() {
            let mut row = vec![(*label).to_string()];
            for c in 0..6 {
                let n = ((1013 + 377 * r + 91 * c) as f64 * up).floor() as usize;
                row.push(n.to_string());
            }
            rows.push(row);
        }
        rows
    };
    let table_block = |rows: &[Vec<String>]| {
        let body = rows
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
                body,
                ..Default::default()
            }],
            ..Default::default()
        }))
    };

    let src_rows = make_rows(1.0);
    let tree_rows = make_rows(1.1);

    let mut b = builder();
    let body = b.body();
    let p0 = text_para(&mut b, body, KEEP[0]);
    b.attach(TreePath::top(0), pieces(p0, 0..1)).unwrap();

    let nrows = src_rows.len() as u32;
    let ncols = header.len() as u32;
    let cells: Vec<Cell> = (0..nrows)
        .flat_map(|r| (0..ncols).map(move |c| Cell::new(r, c)))
        .collect();
    let grid = Table::new(
        vec![Length::twips(1200); ncols as usize],
        vec![weavon_scene::Row::default(); nrows as usize],
        cells,
        TableFormat::default(),
    )
    .unwrap();
    let (table, stories) = b.table(body, grid).unwrap();
    b.attach(TreePath::top(1), Attach::Table { table }).unwrap();
    let mut cell_paras = Vec::new();
    for (r, row) in src_rows.iter().enumerate() {
        for (c, text) in row.iter().enumerate() {
            let word = (r * ncols as usize + c) as u32;
            let para = text_para(&mut b, stories[word as usize], text);
            cell_paras.push(para);
            let path = TreePath::top(1).child(
                Slot::Cell {
                    row: r as u32,
                    col: c as u32,
                },
                0,
            );
            b.attach(path, pieces(para, 0..1)).unwrap();
            b.attach_cell(TreePath::top(1), PandocCell::new(r as u32, c as u32), word)
                .unwrap();
        }
    }

    let p2 = text_para(&mut b, body, KEEP[1]);
    b.attach(TreePath::top(2), pieces(p2, 0..1)).unwrap();
    let p3 = text_para(&mut b, body, KEEP[2]);
    b.attach(TreePath::top(3), pieces(p3, 0..1)).unwrap();
    b.end_section(word_section()).unwrap();

    let source_doc = doc(vec![
        block(&p(KEEP[0])),
        table_block(&src_rows),
        block(&p(KEEP[1])),
        block(&p(KEEP[2])),
    ]);
    let built = b.finish(&source_doc);
    assert!(built.faults.is_empty(), "{:?}", built.faults);

    let filtered = doc(vec![
        block(&p(KEEP[0])),
        table_block(&tree_rows),
        block(&p(KEEP[1])),
        block(&p(KEEP[2])),
    ]);
    let linked = link(&built.scene, &filtered, 1 << 30);

    let mut checked = 0usize;
    for (i, node) in linked.nodes().iter().enumerate() {
        if let (Slot::Cell { row, col }, Some(_)) = (node.slot, node.inlines()) {
            let placed = linked.placed(TreeIx::new(i as u32)).unwrap();
            let expected = cell_paras[row as usize * ncols as usize + col as usize];
            assert_eq!(
                source_para(&built.scene, placed.format),
                Some(expected),
                "cell ({row}, {col})"
            );
            if row > 0 && col > 0 {
                assert!(
                    matches!(placed.format, Format::Edited { .. }),
                    "cell ({row}, {col}) expected Edited, got {:?}",
                    placed.format
                );
            }
            checked += 1;
        }
    }
    assert_eq!(checked, (nrows * ncols) as usize);
}

#[test]
fn lists_between_kept_paragraphs_keep_every_item_source() {
    let cases: [(&str, &[&str], &[&str], bool); 3] = [
        (
            "bullet-dates",
            &[
                "2024-01-11",
                "2024-02-12",
                "2024-03-13",
                "2024-04-14",
                "2024-05-15",
            ],
            &[
                "2031-01-11",
                "2031-02-12",
                "2031-03-13",
                "2031-04-14",
                "2031-05-15",
            ],
            false,
        ),
        (
            "bullet-numbers",
            &["111", "122", "133", "144", "155"],
            &["711", "722", "733", "744", "755"],
            false,
        ),
        (
            "ordered-names",
            &["Alice Smith", "Bob Jones", "Carol White"],
            &["Dan Brown", "Eve Green", "Fay Black"],
            true,
        ),
    ];

    for (label, src_items, tree_items, ordered) in cases {
        let make_list = |items: &[&str]| {
            let blocks: Vec<Vec<Block>> = items.iter().map(|t| vec![block(&p(t))]).collect();
            if ordered {
                Block::OrderedList(Box::new((ListAttributes::default(), blocks)))
            } else {
                Block::BulletList(blocks)
            }
        };

        let mut b = builder();
        let body = b.body();
        let p0 = text_para(&mut b, body, KEEP[0]);
        b.attach(TreePath::top(0), pieces(p0, 0..1)).unwrap();

        let mut item_paras = Vec::new();
        for (item, text) in src_items.iter().enumerate() {
            let para = text_para(&mut b, body, text);
            item_paras.push(para);
            let path = TreePath::top(1).child(Slot::Item { item: item as u32 }, 0);
            b.attach(path, pieces(para, 0..1)).unwrap();
        }

        let p2 = text_para(&mut b, body, KEEP[1]);
        b.attach(TreePath::top(2), pieces(p2, 0..1)).unwrap();
        let p3 = text_para(&mut b, body, KEEP[2]);
        b.attach(TreePath::top(3), pieces(p3, 0..1)).unwrap();
        b.end_section(word_section()).unwrap();

        let source_doc = doc(vec![
            block(&p(KEEP[0])),
            make_list(src_items),
            block(&p(KEEP[1])),
            block(&p(KEEP[2])),
        ]);
        let built = b.finish(&source_doc);
        assert!(built.faults.is_empty(), "{label}: {:?}", built.faults);

        let filtered = doc(vec![
            block(&p(KEEP[0])),
            make_list(tree_items),
            block(&p(KEEP[1])),
            block(&p(KEEP[2])),
        ]);
        let linked = link(&built.scene, &filtered, 1 << 30);

        let mut checked = 0usize;
        for (i, node) in linked.nodes().iter().enumerate() {
            if let (Slot::Item { item }, Some(_)) = (node.slot, node.inlines()) {
                let placed = linked.placed(TreeIx::new(i as u32)).unwrap();
                assert_eq!(
                    source_para(&built.scene, placed.format),
                    Some(item_paras[item as usize]),
                    "{label} item {item}"
                );
                assert!(
                    matches!(placed.format, Format::Edited { .. }),
                    "{label} item {item}: {:?}",
                    placed.format
                );
                checked += 1;
            }
        }
        assert_eq!(checked, src_items.len(), "{label}");
    }

    let make_defs = |entries: &[(&str, &str)]| {
        Block::DefinitionList(
            entries
                .iter()
                .map(|(term, def)| (inlines(term), vec![vec![block(&p(def))]]))
                .collect(),
        )
    };
    let src_defs = [("Alpha", "100"), ("Beta", "200"), ("Gamma", "300")];
    let tree_defs = [("Delta", "400"), ("Epsilon", "500"), ("Zeta", "600")];
    let mut b = builder();
    let body = b.body();
    let p0 = text_para(&mut b, body, KEEP[0]);
    b.attach(TreePath::top(0), pieces(p0, 0..1)).unwrap();
    let mut term_paras = Vec::new();
    let mut def_paras = Vec::new();
    for (item, (term, def)) in src_defs.iter().enumerate() {
        let tp = text_para(&mut b, body, term);
        let dp = text_para(&mut b, body, def);
        term_paras.push(tp);
        def_paras.push(dp);
        b.attach(
            TreePath::top(1).child(Slot::Term { item: item as u32 }, 0),
            pieces(tp, 0..1),
        )
        .unwrap();
        b.attach(
            TreePath::top(1).child(
                Slot::Definition {
                    item: item as u32,
                    def: 0,
                },
                0,
            ),
            pieces(dp, 0..1),
        )
        .unwrap();
    }
    let p2 = text_para(&mut b, body, KEEP[1]);
    b.attach(TreePath::top(2), pieces(p2, 0..1)).unwrap();
    let p3 = text_para(&mut b, body, KEEP[2]);
    b.attach(TreePath::top(3), pieces(p3, 0..1)).unwrap();
    b.end_section(word_section()).unwrap();
    let built = b.finish(&doc(vec![
        block(&p(KEEP[0])),
        make_defs(&src_defs),
        block(&p(KEEP[1])),
        block(&p(KEEP[2])),
    ]));
    assert!(built.faults.is_empty(), "{:?}", built.faults);
    let filtered = doc(vec![
        block(&p(KEEP[0])),
        make_defs(&tree_defs),
        block(&p(KEEP[1])),
        block(&p(KEEP[2])),
    ]);
    let linked = link(&built.scene, &filtered, 1 << 30);
    let (mut terms, mut defs) = (0usize, 0usize);
    for (i, node) in linked.nodes().iter().enumerate() {
        let placed = linked.placed(TreeIx::new(i as u32)).unwrap();
        match node.slot {
            Slot::Term { item } => {
                assert_eq!(
                    source_para(&built.scene, placed.format),
                    Some(term_paras[item as usize]),
                    "term {item}"
                );
                terms += 1;
            }
            Slot::Definition { item, .. } => {
                assert_eq!(
                    source_para(&built.scene, placed.format),
                    Some(def_paras[item as usize]),
                    "definition {item}"
                );
                defs += 1;
            }
            _ => {}
        }
    }
    assert_eq!((terms, defs), (3, 3));
}

#[test]
fn swapped_edited_lists_in_one_gap_pair_by_content_before_position() {
    let make_list =
        |items: &[&str]| Block::BulletList(items.iter().map(|t| vec![block(&p(t))]).collect());
    let list_a = ["mercury venus earth mars", "jupiter saturn uranus"];
    let list_b = ["oak maple birch cedar", "pine spruce willow"];
    let list_a_edit = ["mercury venus earth pluto", "jupiter saturn uranus"];
    let list_b_edit = ["oak maple birch alder", "pine spruce willow"];

    let mut b = builder();
    let body = b.body();
    let p0 = text_para(&mut b, body, KEEP[0]);
    b.attach(TreePath::top(0), pieces(p0, 0..1)).unwrap();
    let mut a_paras = Vec::new();
    for (item, text) in list_a.iter().enumerate() {
        let para = text_para(&mut b, body, text);
        a_paras.push(para);
        b.attach(
            TreePath::top(1).child(Slot::Item { item: item as u32 }, 0),
            pieces(para, 0..1),
        )
        .unwrap();
    }
    let mut b_paras = Vec::new();
    for (item, text) in list_b.iter().enumerate() {
        let para = text_para(&mut b, body, text);
        b_paras.push(para);
        b.attach(
            TreePath::top(2).child(Slot::Item { item: item as u32 }, 0),
            pieces(para, 0..1),
        )
        .unwrap();
    }
    let p3 = text_para(&mut b, body, KEEP[1]);
    b.attach(TreePath::top(3), pieces(p3, 0..1)).unwrap();
    let p4 = text_para(&mut b, body, KEEP[2]);
    b.attach(TreePath::top(4), pieces(p4, 0..1)).unwrap();
    b.end_section(word_section()).unwrap();

    let built = b.finish(&doc(vec![
        block(&p(KEEP[0])),
        make_list(&list_a),
        make_list(&list_b),
        block(&p(KEEP[1])),
        block(&p(KEEP[2])),
    ]));
    assert!(built.faults.is_empty(), "{:?}", built.faults);

    let filtered = doc(vec![
        block(&p(KEEP[0])),
        make_list(&list_b_edit),
        make_list(&list_a_edit),
        block(&p(KEEP[1])),
        block(&p(KEEP[2])),
    ]);
    let linked = link(&built.scene, &filtered, 1 << 30);

    let mut item_sources = Vec::new();
    for (i, node) in linked.nodes().iter().enumerate() {
        if let (Slot::Item { .. }, Some(_)) = (node.slot, node.inlines()) {
            let placed = linked.placed(TreeIx::new(i as u32)).unwrap();
            item_sources.push(source_para(&built.scene, placed.format));
        }
    }
    assert_eq!(
        item_sources,
        [
            Some(b_paras[0]),
            Some(b_paras[1]),
            Some(a_paras[0]),
            Some(a_paras[1]),
        ]
    );
}

#[test]
fn alternating_prose_and_code_translation_keeps_every_paragraph_source() {
    let en = [
        "The weather is good today and we walk.",
        "Please open the file before you begin.",
        "Then start the server and wait for it.",
        "Finally close every window on the screen.",
    ];
    let de = [
        "Das Wetter ist heute gut und wir laufen.",
        "Bitte öffnen Sie zuerst die Datei.",
        "Danach starten Sie den Dienst und warten.",
        "Zuletzt schließen Sie alle Fenster.",
    ];
    let code = [
        "run step0 --now",
        "run step1 --now",
        "run step2 --now",
        "run step3 --now",
    ];
    let src: Vec<S> = (0..4).flat_map(|i| [p(en[i]), p(code[i]).code()]).collect();
    let dst: Vec<S> = (0..4).flat_map(|i| [p(de[i]), p(code[i]).code()]).collect();
    let rows = run(&src, &dst);
    for i in 0..4 {
        assert_eq!(
            (rows[2 * i].kind, rows[2 * i].fmt.as_str()),
            ("Edited", en[i]),
            "paragraph {i}: {rows:?}"
        );
        assert_eq!(rows[2 * i + 1].kind, "Unchanged", "code {i}: {rows:?}");
    }

    let make_list = |texts: &[&str]| {
        let items: Vec<Vec<Block>> = (0..4)
            .map(|i| vec![block(&p(texts[i])), block(&p(code[i]).code())])
            .collect();
        Block::OrderedList(Box::new((ListAttributes::default(), items)))
    };
    let mut b = builder();
    let body = b.body();
    let mut text_paras = Vec::new();
    for i in 0..4 {
        let tp = text_para(&mut b, body, en[i]);
        let cp = text_para(&mut b, body, code[i]);
        text_paras.push(tp);
        let item = Slot::Item { item: i as u32 };
        b.attach(TreePath::top(0).child(item, 0), pieces(tp, 0..1))
            .unwrap();
        b.attach(TreePath::top(0).child(item, 1), pieces(cp, 0..1))
            .unwrap();
    }
    b.end_section(word_section()).unwrap();
    let built = b.finish(&doc(vec![make_list(&en)]));
    assert!(built.faults.is_empty(), "{:?}", built.faults);
    let filtered_list = doc(vec![make_list(&de)]);
    let linked = link(&built.scene, &filtered_list, 1 << 30);
    let mut checked = 0usize;
    for (i, node) in linked.nodes().iter().enumerate() {
        if let (Slot::Item { item }, Some(_)) = (node.slot, node.inlines()) {
            let placed = linked.placed(TreeIx::new(i as u32)).unwrap();
            assert_eq!(
                source_para(&built.scene, placed.format),
                Some(text_paras[item as usize]),
                "list item {item}"
            );
            assert!(matches!(placed.format, Format::Edited { .. }));
            checked += 1;
        }
    }
    assert_eq!(checked, 4);

    let code_only = run(
        &[p("let x = 1;").code(), p("let y = 2;").code()],
        &[p("const a = 9;").code(), p("const b = 8;").code()],
    );
    assert_eq!((code_only[0].kind, code_only[1].kind), ("Edited", "Edited"));

    let unrelated = run(
        &[
            p(KEEP[0]),
            p("Weather report for Monday morning."),
            p(KEEP[1]),
        ],
        &[
            p(KEEP[0]),
            p("Quarterly revenue grew strongly this year."),
            p(KEEP[1]),
        ],
    );
    assert_eq!(unrelated[1].kind, "New", "{unrelated:?}");
}

#[test]
fn join_in_an_equal_count_gap_stops_leftover_positional_pairing() {
    let a = "alpha beta gamma delta";
    let b = "one two three four";
    let c = "green blue red pink";
    let rows = run(
        &[p(a), p(b), p(c)],
        &[
            p("quarterly revenue grew strongly"),
            p("weather report monday morning"),
            p(&format!("{a} {b}")),
        ],
    );
    assert_eq!(rows[0].kind, "New", "{rows:?}");
    assert_eq!(rows[1].kind, "New", "{rows:?}");
    assert_eq!((rows[2].kind, rows[2].fmt.as_str()), ("Edited", b));
}

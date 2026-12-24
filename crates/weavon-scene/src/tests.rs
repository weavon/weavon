use weavon_ast::{Attr, Block, Inline, MetaValue, Pandoc};

use crate::tokens::RunTokenKind;
use crate::tree::{MetaPath, NodeKind, PandocCell, Slot, TreePath};
use crate::*;

fn builder() -> SceneBuilder {
    SceneBuilder::new(Family::Docx, DocSettings::default(), 1 << 30)
}

fn text_run(b: &SceneBuilder, text: &str) -> Run {
    Run::new(
        RunKind::Text { text: text.into() },
        b.current_defaults().run,
    )
}

fn para_of(b: &mut SceneBuilder, story: StoryId, runs: Vec<Run>) -> ParaId {
    let d = b.current_defaults();
    let mut para = Paragraph::new(d.para, d.run);
    para.runs = runs;
    b.para(story, para).unwrap()
}

fn doc(blocks: Vec<Block>) -> Pandoc {
    Pandoc {
        meta: Default::default(),
        blocks,
    }
}

fn str_para(words: &[&str]) -> Block {
    let mut inlines = Vec::new();
    for word in words {
        if !inlines.is_empty() {
            inlines.push(Inline::Space);
        }
        inlines.push(Inline::Str((*word).into()));
    }
    Block::Para(inlines)
}

fn pieces(para: ParaId, runs: std::ops::Range<u32>) -> Attach {
    Attach::Paras {
        pieces: NonEmpty::one(ParaPiece::new(para, runs)),
    }
}

#[test]
fn an_id_of_a_different_builder_is_refused() {
    let mut one = builder();
    let mut two = builder();
    let body = one.body();
    let story = two.header().unwrap();
    let d = one.current_defaults();
    assert_eq!(
        one.para(story, Paragraph::new(d.para, d.run)),
        Err(SceneError::ForeignId)
    );
    let foreign = two
        .revision(Revision::new(RevisionKind::Insert, "A".into()))
        .unwrap();
    let mut para = Paragraph::new(d.para, d.run);
    para.revision = Some(foreign);
    assert_eq!(one.para(body, para), Err(SceneError::ForeignId));
}

#[test]
fn a_reply_takes_a_parent_that_exists() {
    let mut b = builder();
    let mut other = builder();
    let (parent, _) = b.comment(Comment::default(), None).unwrap();
    assert!(b.comment(Comment::default(), Some(parent)).is_ok());
    let (foreign, _) = other.comment(Comment::default(), None).unwrap();
    assert_eq!(
        b.comment(Comment::default(), Some(foreign)).err(),
        Some(SceneError::ForeignId)
    );
}

fn text_box(b: &mut SceneBuilder, story: StoryId) -> DrawingId {
    let content = DrawingContent::TextBox {
        format: TextBoxFormat::default(),
    };
    let floating = DrawingPlacement::Floating {
        floating: Floating::default(),
    };
    b.drawing(story, Drawing::new(floating, Extent::default(), content))
        .unwrap()
        .0
}

#[test]
fn a_text_box_chain_with_a_cycle_or_two_predecessors_drops_the_link() {
    let mut b = builder();
    let body = b.body();
    let (x, y, z) = (
        text_box(&mut b, body),
        text_box(&mut b, body),
        text_box(&mut b, body),
    );
    b.link_text_boxes(x, y).unwrap();
    b.link_text_boxes(y, x).unwrap();
    b.link_text_boxes(z, y).unwrap();
    let built = b.finish(&doc(vec![]));
    let names: Vec<&str> = built.warnings.iter().map(|w| w.name).collect();
    assert_eq!(names, ["scene-text-box-link", "scene-text-box-link"]);
    assert_eq!(built.scene.next_text_box(x), Some(y));
    assert_eq!(built.scene.next_text_box(y), None);
    assert_eq!(built.scene.next_text_box(z), None);
}

#[test]
fn a_link_from_or_to_a_drawing_that_is_not_a_text_box_is_dropped() {
    let mut b = builder();
    let body = b.body();
    let text = text_box(&mut b, body);
    let content = DrawingContent::Picture {
        src: "a.png".into(),
    };
    let floating = DrawingPlacement::Floating {
        floating: Floating::default(),
    };
    let picture = b
        .drawing(body, Drawing::new(floating, Extent::default(), content))
        .unwrap()
        .0;
    b.link_text_boxes(text, picture).unwrap();
    b.link_text_boxes(picture, text).unwrap();
    let built = b.finish(&doc(vec![]));
    let names: Vec<&str> = built.warnings.iter().map(|w| w.name).collect();
    assert_eq!(names, ["scene-text-box-link", "scene-text-box-link"]);
    assert_eq!(built.scene.next_text_box(text), None);
    assert_eq!(built.scene.next_text_box(picture), None);
}

#[test]
fn each_scene_error_names_its_cause() {
    let mut b = builder();
    let d = b.current_defaults();
    let para = b.para(b.body(), Paragraph::new(d.para, d.run)).unwrap();
    let path = TreePath::top(2).child(Slot::Blocks, 1);
    let body = b.body();
    let drawing = text_box(&mut b, body);
    let section = b.end_section(slide(vec![])).unwrap();
    let cases = [
        (SceneError::ForeignId, "an id of a different scene builder"),
        (
            SceneError::NoSuchPath { path: path.clone() },
            "no tree node at",
        ),
        (
            SceneError::AttachKind { path },
            "the attach does not fit the node at",
        ),
        (SceneError::RunsOutside { para }, "runs outside paragraph 0"),
        (
            SceneError::PiecesOverlap { para },
            "two pieces of paragraph 0 overlap",
        ),
        (
            SceneError::CellOutside { cell: 3 },
            "cell 3 is outside its table",
        ),
        (
            SceneError::NotAGroup { drawing },
            "drawing 0 is not a group",
        ),
        (
            SceneError::ShapeList { drawing },
            "drawing 0 cannot be in this list of shapes",
        ),
        (
            SceneError::StoryKind { story: b.body() },
            "story 0 is of a different kind",
        ),
        (
            SceneError::NotASheet { section },
            "section 0 is not a sheet",
        ),
        (
            SceneError::Budget { max_bytes: 9 },
            "the scene is above 9 bytes",
        ),
    ];
    for (error, text) in cases {
        assert!(error.to_string().starts_with(text), "{error}");
    }
}

#[test]
fn the_mirror_has_the_kind_and_the_role_of_each_tree_node() {
    let mut tree = doc(vec![
        Block::header(1, Attr::default(), vec![Inline::Str("Title".into())]),
        Block::BulletList(vec![vec![str_para(&["a"])]]),
        Block::DefinitionList(vec![(
            vec![Inline::Str("t".into())],
            vec![vec![str_para(&["d"])]],
        )]),
    ]);
    tree.meta
        .0
        .insert("title".into(), MetaValue::MetaInlines(vec![]));
    let built = builder().finish(&tree);
    let nodes = tree::nodes(&tree);
    let mirror = built.scene.mirror();
    assert_eq!(mirror.len(), nodes.len());
    for (source, node) in mirror.iter().zip(&nodes) {
        assert_eq!(source.kind, node.kind());
        assert_eq!(source.role, node.role);
        assert_eq!(source.key, node.key);
        assert_eq!(source.end.index() as u32, node.end);
    }
    assert_eq!(mirror[0].role, Role::Heading { level: 1 });
    assert_eq!(mirror[4].kind, NodeKind::Term);
    assert_eq!(built.scene.meta_root("title"), built.scene.node_ix(6));
    assert_eq!(mirror[6].role, Role::Title);
}

#[test]
fn a_run_range_outside_its_paragraph_and_overlapping_pieces_are_faults() {
    let mut b = builder();
    let body = b.body();
    let runs = vec![text_run(&b, "a"), text_run(&b, "b")];
    let p = para_of(&mut b, body, runs);
    assert_eq!(
        b.attach(TreePath::top(0), pieces(p, 0..3)),
        Err(SceneError::RunsOutside { para: p })
    );
    assert!(b.attach(TreePath::top(0), pieces(p, 0..1)).is_ok());
    assert_eq!(
        b.attach(TreePath::top(1), pieces(p, 0..2)),
        Err(SceneError::PiecesOverlap { para: p })
    );
    assert!(b.attach(TreePath::top(1), pieces(p, 1..2)).is_ok());
}

#[test]
fn an_attach_to_a_missing_path_or_a_node_of_another_kind_is_a_fault_of_finish() {
    let mut b = builder();
    let body = b.body();
    let runs = vec![text_run(&b, "a")];
    let p = para_of(&mut b, body, runs);
    let q = para_of(&mut b, body, vec![]);
    let r = para_of(&mut b, body, vec![]);
    b.attach(TreePath::top(5), pieces(p, 0..1)).unwrap();
    b.attach(TreePath::top(0), pieces(q, 0..0)).unwrap();
    b.attach_meta(MetaPath::key("title"), pieces(r, 0..0))
        .unwrap();
    let tree = doc(vec![Block::BlockQuote(vec![str_para(&["a"])])]);
    let built = b.finish(&tree);
    assert_eq!(
        built.faults,
        [
            SceneError::NoSuchPath {
                path: TreePath::top(5)
            },
            SceneError::AttachKind {
                path: TreePath::top(0)
            },
            SceneError::NoSuchMeta {
                path: MetaPath::key("title")
            },
        ]
    );
    assert!(built.scene.mirror().iter().all(|n| n.attach.is_none()));
}

#[test]
fn finish_adds_the_default_section_and_places_each_paragraph() {
    let mut b = builder();
    let body = b.body();
    let first = para_of(&mut b, body, vec![]);
    let section = Section::new(SectionKind::Word {
        section: Box::default(),
    });
    let s0 = b.end_section(section.clone()).unwrap();
    let mut grid = Table::new(
        vec![Length::twips(100)],
        vec![Row::default()],
        vec![Cell::new(0, 0)],
        TableFormat::default(),
    )
    .unwrap();
    grid = grid.clone();
    let (_, cells) = b.table(body, grid).unwrap();
    let in_cell = para_of(&mut b, cells[0], vec![]);
    let boxed = text_box(&mut b, body);
    let anchor = Run::new(
        RunKind::Drawing { drawing: boxed },
        b.current_defaults().run,
    );
    let host = para_of(&mut b, body, vec![anchor]);
    let story = b.text_box_story(boxed);
    let in_box = para_of(&mut b, story, vec![]);
    let header = b.header().unwrap();
    let in_header = para_of(&mut b, header, vec![]);
    b.end_section(section).unwrap();
    let built = b.finish(&doc(vec![]));
    let scene = &built.scene;
    assert_eq!(scene.sections().len(), 2);
    let s1 = scene.section_id(1);
    assert_eq!(scene.para_section(first), Some(s0));
    assert_eq!(scene.para_section(in_cell), s1);
    assert_eq!(scene.para_section(host), s1);
    assert_eq!(scene.para_section(in_box), s1);
    assert_eq!(scene.para_section(in_header), None);
    assert_eq!(scene.drawing_anchor(boxed), Some(host));

    let empty = builder().finish(&doc(vec![]));
    assert_eq!(empty.scene.sections().len(), 1);
}

#[test]
fn the_budget_stops_the_builder_and_finish_drops_the_scene() {
    let mut b = SceneBuilder::new(Family::Docx, DocSettings::default(), 64);
    let body = b.body();
    let d = b.current_defaults();
    let mut para = Paragraph::new(d.para, d.run);
    para.runs = vec![Run::new(
        RunKind::Text {
            text: "x".repeat(100).into(),
        },
        d.run,
    )];
    assert_eq!(
        b.para(body, para),
        Err(SceneError::Budget { max_bytes: 64 })
    );
    let built = b.finish(&doc(vec![str_para(&["a"])]));
    assert!(built.warnings.iter().any(|w| w.name == "scene-budget"));
    assert!(built.scene.mirror().is_empty());
}

#[test]
fn a_duplicate_style_id_keeps_the_first_style() {
    let mut b = builder();
    let d = b.current_defaults();
    let body = StyleBody::Character { run: d.run };
    let first = b
        .style(NamedStyle::new(
            "Strong".into(),
            "Strong".into(),
            body.clone(),
        ))
        .unwrap();
    let second = b
        .style(NamedStyle::new("Strong".into(), "Other".into(), body))
        .unwrap();
    assert_eq!(first, second);
    let built = b.finish(&doc(vec![]));
    assert_eq!(built.warnings[0].name, "scene-style-duplicate");
    assert_eq!(built.scene.style_named("Strong"), Some(first));
}

#[test]
fn the_source_map_matches_a_tab_to_a_space_and_a_word_over_two_runs() {
    let mut b = builder();
    let body = b.body();
    let d = b.current_defaults();
    let runs = vec![
        text_run(&b, "Hel"),
        text_run(&b, "lo"),
        Run::new(RunKind::Tab, d.run),
        text_run(&b, "world"),
        Run::new(
            RunKind::PositionalTab {
                align: PtabAlign::Right,
                relative_to: PtabBase::Margin,
                leader: TabLeader::None,
            },
            d.run,
        ),
    ];
    let p = para_of(&mut b, body, runs);
    b.attach(TreePath::top(0), pieces(p, 0..5)).unwrap();
    let built = b.finish(&doc(vec![str_para(&["Hello", "world"])]));
    assert!(built.faults.is_empty());
    let leaf = built.scene.leaf(built.scene.node_ix(0).unwrap()).unwrap();
    let kinds: Vec<RunTokenKind> = leaf.runs().iter().map(|r| r.kind).collect();
    assert_eq!(
        kinds,
        [
            RunTokenKind::Word,
            RunTokenKind::Tab,
            RunTokenKind::Word,
            RunTokenKind::PositionalTab
        ]
    );
    assert_eq!(leaf.map(), [Some(0), Some(1), Some(2)]);
    let hello = leaf.runs()[0];
    assert_eq!(
        (hello.start.run, hello.end.run, hello.end.offset),
        (0, 1, 2)
    );
}

#[test]
fn a_cell_attach_needs_a_table_attach_and_a_cell_that_exists() {
    let mut b = builder();
    let body = b.body();
    let grid = Table::new(
        vec![Length::twips(100)],
        vec![Row::default()],
        vec![Cell::new(0, 0)],
        TableFormat::default(),
    )
    .unwrap();
    let (table, _) = b.table(body, grid).unwrap();
    b.attach(TreePath::top(0), Attach::Table { table }).unwrap();
    b.attach_cell(TreePath::top(0), PandocCell::new(0, 0), 0)
        .unwrap();
    b.attach_cell(TreePath::top(0), PandocCell::new(0, 0), 1)
        .unwrap();
    b.attach_cell(TreePath::top(0), PandocCell::new(3, 0), 0)
        .unwrap();
    let cell = weavon_ast::Cell {
        content: vec![str_para(&["x"])],
        ..Default::default()
    };
    let row = weavon_ast::Row {
        attr: Attr::default(),
        cells: vec![cell],
    };
    let tree_table = weavon_ast::Table {
        bodies: vec![weavon_ast::TableBody {
            body: vec![row],
            ..Default::default()
        }],
        ..Default::default()
    };
    let tree = doc(vec![Block::Table(Box::new(tree_table))]);
    let built = b.finish(&tree);
    assert_eq!(
        built.faults,
        [
            SceneError::CellOutside { cell: 1 },
            SceneError::CellOutside { cell: 0 }
        ]
    );
    let node = built.scene.node_ix(0).unwrap();
    assert_eq!(
        built.scene.cell_source(node, PandocCell::new(0, 0)),
        Some(0)
    );
    assert_eq!(
        built.scene.node(built.scene.node_ix(1).unwrap()).slot,
        Slot::Cell { row: 0, col: 0 }
    );
}

#[test]
fn a_custom_style_div_names_its_style() {
    let mut b = builder();
    let d = b.current_defaults();
    let body = StyleBody::Paragraph {
        para: d.para,
        run: d.run,
        list: None,
    };
    let style = b
        .style(NamedStyle::new("Callout".into(), "Call Out".into(), body))
        .unwrap();
    let div = Block::div(
        Attr {
            attributes: vec![("custom-style".into(), "Call Out".into())],
            ..Attr::default()
        },
        vec![str_para(&["x"])],
    );
    let built = b.finish(&doc(vec![div]));
    let node = built.scene.node(built.scene.node_ix(0).unwrap());
    assert_eq!(node.custom_style, Some(style));
    assert!(!node.transparent);
}

#[test]
fn a_table_refuses_two_cells_on_one_slot() {
    let cell = |row, col, rows, cols| {
        let mut cell = Cell::new(row, col);
        cell.rows = std::num::NonZeroU32::new(rows).unwrap();
        cell.cols = std::num::NonZeroU32::new(cols).unwrap();
        cell
    };
    let table = |cells| {
        let grid = vec![Length::twips(100); 3];
        Table::new(grid, vec![Row::default(); 3], cells, TableFormat::default()).map(|_| ())
    };
    let outside = |cell| Err(SceneError::CellOutside { cell });
    let tall = cell(0, 0, 2, 2);
    let beside = [cell(1, 2, 1, 1), cell(0, 2, 1, 1), cell(2, 0, 1, 3)];
    assert_eq!(
        table(vec![
            tall.clone(),
            beside[0].clone(),
            beside[1].clone(),
            beside[2].clone()
        ]),
        Ok(())
    );
    assert_eq!(
        table(vec![beside[2].clone(), beside[0].clone(), tall.clone()]),
        Ok(()),
        "any order"
    );
    assert_eq!(
        table(vec![tall.clone(), cell(1, 1, 1, 1)]),
        outside(1),
        "in the second row of a cell"
    );
    assert_eq!(
        table(vec![cell(0, 1, 1, 1), cell(0, 0, 1, 2)]),
        outside(1),
        "the end covers a cell"
    );
    assert_eq!(
        table(vec![cell(0, 0, 1, 1), cell(0, 0, 1, 1)]),
        outside(1),
        "the same slot"
    );
    assert_eq!(
        table(vec![cell(2, 2, 2, 1)]),
        outside(0),
        "below the last row"
    );
    assert_eq!(
        table(vec![cell(0, 2, 1, 2)]),
        outside(0),
        "after the last column"
    );
}

fn slide(shapes: Vec<DrawingId>) -> Section {
    let slide = SlideSection {
        shapes,
        ..SlideSection::default()
    };
    Section::new(SectionKind::Slide { slide })
}

fn sheet(grid: SheetGrid) -> SheetSection {
    SheetSection {
        grid,
        ..SheetSection::default()
    }
}

fn sheet_section(sheet: SheetSection) -> Section {
    Section::new(SectionKind::Sheet { sheet })
}

fn one_cell() -> SheetCell {
    SheetCell::new(CellPos::default(), CellValue::Text, "x".into())
}

#[test]
fn a_drawing_is_on_one_list_and_has_no_run() {
    let mut b = builder();
    let body = b.body();
    let refused = |drawing| Err(SceneError::ShapeList { drawing });
    let listed = text_box(&mut b, body);
    assert_eq!(
        b.end_section(slide(vec![listed, listed])),
        refused(listed),
        "two times on one list"
    );
    assert!(b.end_section(slide(vec![listed])).is_ok());
    assert_eq!(
        b.end_section(slide(vec![listed])),
        refused(listed),
        "on a second slide"
    );
    let master = SlideMaster {
        shapes: vec![listed],
        ..SlideMaster::default()
    };
    assert_eq!(
        b.slide_master(master),
        Err(SceneError::ShapeList { drawing: listed })
    );
    let d = b.current_defaults();
    let mut para = Paragraph::new(d.para, d.run);
    para.runs = vec![Run::new(RunKind::Drawing { drawing: listed }, d.run)];
    assert_eq!(
        b.para(body, para),
        Err(SceneError::ShapeList { drawing: listed })
    );

    let anchored = text_box(&mut b, body);
    let run = Run::new(RunKind::Drawing { drawing: anchored }, d.run);
    para_of(&mut b, body, vec![run]);
    assert_eq!(b.end_section(slide(vec![anchored])), refused(anchored));
    let header = b.header().unwrap();
    let in_header = text_box(&mut b, header);
    assert_eq!(b.end_section(slide(vec![in_header])), refused(in_header));
    let inline = Drawing::new(
        DrawingPlacement::Inline,
        Extent::default(),
        DrawingContent::Group,
    );
    let (inline, _) = b.drawing(body, inline).unwrap();
    assert_eq!(b.end_section(slide(vec![inline])), refused(inline));
}

#[test]
fn a_group_child_names_a_group() {
    let mut b = builder();
    let body = b.body();
    let child = |group| {
        let placement = DrawingPlacement::InGroup {
            group,
            offset: Extent::default(),
        };
        Drawing::new(placement, Extent::default(), DrawingContent::Group)
    };
    let boxed = text_box(&mut b, body);
    assert_eq!(
        b.drawing(body, child(boxed)),
        Err(SceneError::NotAGroup { drawing: boxed })
    );
    let floating = DrawingPlacement::Floating {
        floating: Floating::default(),
    };
    let group = Drawing::new(floating, Extent::default(), DrawingContent::Group);
    let (group, _) = b.drawing(body, group).unwrap();
    assert!(b.drawing(body, child(group)).is_ok());
}

#[test]
fn a_section_refuses_an_id_of_a_different_builder_or_a_story_of_a_different_kind() {
    let mut b = builder();
    let mut other = builder();
    let foreign = Err(SceneError::ForeignId);

    let base = SlideBase::Master {
        master: other.slide_master(SlideMaster::default()).unwrap(),
    };
    let with_master = SlideSection {
        base,
        ..SlideSection::default()
    };
    assert_eq!(
        b.end_section(Section::new(SectionKind::Slide { slide: with_master })),
        foreign
    );
    let other_body = other.body();
    let shape = text_box(&mut other, other_body);
    assert_eq!(b.end_section(slide(vec![shape])), foreign);

    let style = other
        .sheet_style(SheetStyle::new(other.current_defaults().run))
        .unwrap();
    let mut styled = one_cell();
    styled.style = Some(style);
    let grid = SheetGrid::from_source(vec![styled], vec![]);
    assert_eq!(b.end_section(sheet_section(sheet(grid))), foreign);
    let mut ruled = one_cell();
    ruled.conditional = Some(Box::new(ConditionalFormat {
        style: Some(style),
        ..ConditionalFormat::default()
    }));
    let grid = SheetGrid::from_source(vec![ruled], vec![]);
    assert_eq!(b.end_section(sheet_section(sheet(grid))), foreign);
    let mut band = Band::new(
        Span::new(ColIx::default(), ColIx::default()),
        ColumnWidth::Default,
    );
    band.style = Some(style);
    let with_band = SheetSection {
        columns: Bands::from_source(vec![band]),
        ..SheetSection::default()
    };
    assert_eq!(b.end_section(sheet_section(with_band)), foreign);

    let mut section = WordSection::default();
    section.headers.first = Some(other.header().unwrap());
    let word = |section| {
        Section::new(SectionKind::Word {
            section: Box::new(section),
        })
    };
    assert_eq!(b.end_section(word(section.clone())), foreign);
    let footer = b.footer().unwrap();
    section.headers.first = Some(footer);
    assert_eq!(
        b.end_section(word(section)),
        Err(SceneError::StoryKind { story: footer })
    );
    let with_notes = SlideSection {
        notes: Some(footer),
        ..SlideSection::default()
    };
    assert_eq!(
        b.end_section(Section::new(SectionKind::Slide { slide: with_notes })),
        Err(SceneError::StoryKind { story: footer })
    );
    let mut with_header = SheetSection::default();
    with_header.page.footers.left.default = Some(footer);
    with_header.page.headers.left.default = Some(footer);
    assert_eq!(
        b.end_section(sheet_section(with_header)),
        Err(SceneError::StoryKind { story: footer })
    );
    let anchor = Floating {
        anchor: FloatAnchor::Section {
            section: other.end_section(slide(vec![])).unwrap(),
        },
        ..Floating::default()
    };
    let placement = DrawingPlacement::Floating { floating: anchor };
    let drawing = Drawing::new(placement, Extent::default(), DrawingContent::Group);
    assert_eq!(b.drawing(b.body(), drawing), Err(SceneError::ForeignId));

    assert!(b.end_section(slide(vec![])).is_ok());
}

#[test]
fn a_sheet_attach_names_a_sheet_and_a_cell_that_exists() {
    let mut b = builder();
    let page = b.end_section(slide(vec![])).unwrap();
    assert_eq!(
        b.attach(TreePath::top(0), Attach::Sheet { section: page }),
        Err(SceneError::NotASheet { section: page })
    );
    let grid = SheetGrid::from_source(vec![one_cell()], vec![]);
    let section = b.end_section(sheet_section(sheet(grid))).unwrap();
    b.attach(TreePath::top(0), Attach::Sheet { section })
        .unwrap();
    b.attach(TreePath::top(1), Attach::Sheet { section })
        .unwrap();
    for source in [0, 1] {
        b.attach_cell(TreePath::top(0), PandocCell::new(0, 0), source)
            .unwrap();
    }
    let row = weavon_ast::Row {
        attr: Attr::default(),
        cells: vec![weavon_ast::Cell::default()],
    };
    let table = weavon_ast::Table {
        bodies: vec![weavon_ast::TableBody {
            body: vec![row],
            ..Default::default()
        }],
        ..Default::default()
    };
    let built = b.finish(&doc(vec![Block::Table(Box::new(table)), str_para(&["a"])]));
    assert_eq!(
        built.faults,
        [
            SceneError::AttachKind {
                path: TreePath::top(1)
            },
            SceneError::CellOutside { cell: 1 }
        ]
    );
    let node = built.scene.node_ix(0).unwrap();
    assert_eq!(
        built.scene.cell_source(node, PandocCell::new(0, 0)),
        Some(0)
    );
}

#[test]
fn a_dropped_cell_and_a_dropped_merged_range_give_one_warning_each() {
    let mut b = builder();
    let pos = |row, col| CellPos::new(RowIx::new(row).unwrap(), ColIx::new(col).unwrap());
    let area = CellRange::new(pos(0, 0), pos(1, 1));
    let grid = SheetGrid::from_source(vec![one_cell(), one_cell()], vec![area, area]);
    b.end_section(sheet_section(sheet(grid))).unwrap();
    let built = b.finish(&doc(vec![]));
    let names: Vec<&str> = built.warnings.iter().map(|w| w.name).collect();
    assert_eq!(names, ["scene-sheet-cell", "scene-sheet-merge"]);
}

#[test]
fn a_merged_range_stays_only_when_it_shares_no_cell_with_one_before_it() {
    let pos = |row, col| CellPos::new(RowIx::new(row).unwrap(), ColIx::new(col).unwrap());
    let area = |r0, c0, r1, c1| CellRange::new(pos(r0, c0), pos(r1, c1));
    let wide = area(0, 100, 2, 300);
    let last = area(0, 16_382, 3, 16_383);
    let below = area(3, 0, 3, 16_381);
    let merges = vec![
        area(1, 299, 5, 16_000),
        area(2, 127, 4, 128),
        below,
        last,
        area(3, 16_383, 4, 16_383),
        wide,
        area(4, 0, 5, 100),
    ];
    let grid = SheetGrid::from_source(vec![], merges);
    assert_eq!(grid.merges(), [wide, last, below, area(4, 0, 5, 100)]);
}

#[test]
fn the_budget_counts_the_cells_the_shapes_and_the_styles() {
    let budget = |max| SceneBuilder::new(Family::Xlsx, DocSettings::default(), max);
    let over = |max_bytes| Err(SceneError::Budget { max_bytes });
    let cells = (0..1000).map(|n| {
        let pos = CellPos::new(RowIx::new(n).unwrap(), ColIx::default());
        SheetCell::new(pos, CellValue::Text, "x".repeat(100).into())
    });
    let grid = SheetGrid::from_source(cells.collect(), vec![]);
    let mut b = budget(100_000);
    assert_eq!(
        b.end_section(sheet_section(sheet(grid.clone()))),
        over(100_000)
    );
    assert!(
        budget(1_000_000)
            .end_section(sheet_section(sheet(grid)))
            .is_ok()
    );

    let steps = vec![
        PathStep::Move {
            to: Offset::default()
        };
        1000
    ];
    let path = ShapePath::new(Extent::default(), steps).unwrap();
    let format = ShapeFormat {
        geometry: Geometry::Custom {
            paths: NonEmpty::one(path),
            text_area: RelativeRect::default(),
        },
        ..ShapeFormat::default()
    };
    let shape = Drawing::new(
        DrawingPlacement::Inline,
        Extent::default(),
        DrawingContent::Shape { format },
    );
    let mut b = budget(10_000);
    assert_eq!(
        b.drawing(b.body(), shape),
        Err(SceneError::Budget { max_bytes: 10_000 })
    );
    let mut style = SheetStyle::new(b.current_defaults().run);
    style.number_format = Some("0".repeat(20_000).into());
    assert_eq!(
        b.sheet_style(style),
        Err(SceneError::Budget { max_bytes: 10_000 })
    );
}

#[test]
fn a_shape_with_an_image_fill_matches_the_image_of_the_tree() {
    let mut b = builder();
    let body = b.body();
    let format = ShapeFormat {
        fill: Some(Fill::Image {
            image: ImageFill::new("a.png".into()),
        }),
        ..ShapeFormat::default()
    };
    let shape = Drawing::new(
        DrawingPlacement::Inline,
        Extent::default(),
        DrawingContent::Shape { format },
    );
    let (drawing, _) = b.drawing(body, shape).unwrap();
    let run = Run::new(RunKind::Drawing { drawing }, b.current_defaults().run);
    let para = para_of(&mut b, body, vec![run]);
    b.attach(TreePath::top(0), pieces(para, 0..1)).unwrap();
    let target = weavon_ast::Target {
        url: "a.png".into(),
        ..Default::default()
    };
    let image = Inline::image(Attr::default(), vec![], target);
    let built = b.finish(&doc(vec![Block::Para(vec![image])]));
    let leaf = built.scene.leaf(built.scene.node_ix(0).unwrap()).unwrap();
    assert_eq!(leaf.map(), [Some(0)]);
}

#[test]
fn the_background_of_a_layout_covers_the_background_of_its_master() {
    let mut b = builder();
    let fill = |r| {
        Fill::solid(ColorRef::Rgb {
            color: Color::rgb(r, 0, 0),
        })
    };
    let master = b
        .slide_master(SlideMaster {
            background: Background::Fill { fill: fill(1) },
            ..SlideMaster::default()
        })
        .unwrap();
    let mut shown = Vec::new();
    for background in [
        Background::Inherit,
        Background::None,
        Background::Fill { fill: fill(2) },
    ] {
        let mut layout = SlideLayout::new(master);
        layout.background = background;
        let layout = b.slide_layout(layout).unwrap();
        let slide = SlideSection {
            base: SlideBase::Layout { layout },
            ..SlideSection::default()
        };
        shown.push(
            b.end_section(Section::new(SectionKind::Slide { slide }))
                .unwrap(),
        );
    }
    let built = b.finish(&doc(vec![]));
    let got: Vec<Option<&Fill>> = shown
        .iter()
        .map(|&id| built.scene.slide_background(built.scene.slide(id).unwrap()))
        .collect();
    assert_eq!(got, [Some(&fill(1)), None, Some(&fill(2))]);
}

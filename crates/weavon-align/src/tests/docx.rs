//! The DOCX cases. `tools/record_docx_oracle.py` records the Pandoc tree of each input in
//! `tests/data/docx-inputs.zip` to `tests/data/docx-oracle.tsv`.

use std::num::{NonZeroU16, NonZeroU32};
use std::ops::Range;

use weavon_ast::Pandoc;
use weavon_scene::tree::{MetaPath, PandocCell, Slot, TreePath};
use weavon_scene::*;

use crate::{InlineSpan, TreeIx, link};

const ORACLE: &str = include_str!("../../tests/data/docx-oracle.tsv");

fn oracle(name: &str) -> Pandoc {
    let line = ORACLE
        .lines()
        .find(|line| line.split('\t').next() == Some(name))
        .unwrap_or_else(|| panic!("no oracle tree for {name}"));
    weavon_ast::json::from_json(&line[name.len() + 1..]).unwrap()
}

fn top(i: u32) -> TreePath {
    TreePath::top(i)
}

fn cell(row: u32, col: u32) -> Slot {
    Slot::Cell { row, col }
}

const NOTE: Slot = Slot::Note { note: 0 };

struct Doc {
    b: SceneBuilder,
    body: StoryId,
}

impl Doc {
    fn new() -> Self {
        Self::with(DocSettings::default())
    }

    fn with(settings: DocSettings) -> Self {
        let b = SceneBuilder::new(Family::Docx, settings, 1 << 30);
        let body = b.body();
        Self { b, body }
    }

    fn r(&self, kind: RunKind) -> Run {
        Run::new(kind, self.b.current_defaults().run)
    }

    fn t(&self, text: &str) -> Run {
        self.r(RunKind::Text { text: text.into() })
    }

    fn p(&mut self, story: StoryId, runs: Vec<Run>) -> ParaId {
        self.p_with(story, runs, |_| {})
    }

    fn p_with(
        &mut self,
        story: StoryId,
        runs: Vec<Run>,
        edit: impl FnOnce(&mut Paragraph),
    ) -> ParaId {
        let d = self.b.current_defaults();
        let mut para = Paragraph::new(d.para, d.run);
        para.runs = runs;
        edit(&mut para);
        self.b.para(story, para).unwrap()
    }

    fn at(&mut self, path: TreePath, para: ParaId, runs: Range<u32>) {
        self.at_pieces(path, &[(para, runs)]);
    }

    fn at_pieces(&mut self, path: TreePath, list: &[(ParaId, Range<u32>)]) {
        let pieces = list
            .iter()
            .map(|(para, runs)| ParaPiece::new(*para, runs.clone()))
            .collect();
        let pieces = NonEmpty::new(pieces).unwrap();
        self.b.attach(path, Attach::Paras { pieces }).unwrap();
    }

    fn meta(&mut self, key: &str, para: ParaId) {
        let pieces = NonEmpty::one(ParaPiece::new(para, 0..1));
        self.b
            .attach_meta(MetaPath::key(key), Attach::Paras { pieces })
            .unwrap();
    }

    fn sec(&mut self, section: WordSection) {
        let kind = SectionKind::Word {
            section: Box::new(section),
        };
        self.b.end_section(Section::new(kind)).unwrap();
    }

    fn drawing(
        &mut self,
        owner: StoryId,
        placement: DrawingPlacement,
        content: DrawingContent,
    ) -> (DrawingId, Option<StoryId>) {
        let extent = Extent::new(Length::twips(720), Length::twips(720));
        self.b
            .drawing(owner, Drawing::new(placement, extent, content))
            .unwrap()
    }

    fn picture(&mut self, owner: StoryId, floating: bool) -> Run {
        let placement = if floating {
            DrawingPlacement::Floating {
                floating: Floating::default(),
            }
        } else {
            DrawingPlacement::Inline
        };
        let content = DrawingContent::Picture {
            src: "media/image1.png".into(),
        };
        let (drawing, _) = self.drawing(owner, placement, content);
        self.r(RunKind::Drawing { drawing })
    }

    fn text_box(&mut self, owner: StoryId) -> (Run, StoryId) {
        let placement = DrawingPlacement::Floating {
            floating: Floating::default(),
        };
        let content = DrawingContent::TextBox {
            format: TextBoxFormat::default(),
        };
        let (drawing, story) = self.drawing(owner, placement, content);
        (self.r(RunKind::Drawing { drawing }), story.unwrap())
    }

    fn note(&mut self) -> (Run, StoryId) {
        let (note, story) = self.b.note(Note::new(NoteKind::Footnote)).unwrap();
        (self.r(RunKind::NoteRef { note }), story)
    }

    fn table(
        &mut self,
        story: StoryId,
        columns: usize,
        rows: usize,
        cells: Vec<Cell>,
    ) -> (TableId, Vec<StoryId>) {
        let grid = Table::new(
            vec![Length::twips(2000); columns],
            vec![weavon_scene::Row::default(); rows],
            cells,
            TableFormat::default(),
        )
        .unwrap();
        self.b.table(story, grid).unwrap()
    }

    fn attach_table(&mut self, path: &TreePath, table: TableId, cells: &[(u32, u32, u32)]) {
        self.b
            .attach(path.clone(), Attach::Table { table })
            .unwrap();
        for &(row, col, word) in cells {
            self.b
                .attach_cell(path.clone(), PandocCell::new(row, col), word)
                .unwrap();
        }
    }

    fn list(&mut self) -> ListMark {
        let d = self.b.current_defaults();
        let levels = std::array::from_fn(|_| LevelDef::new("%1.".into(), d.run, d.para));
        let def = self.b.list_def(ListDef::new(levels)).unwrap();
        let list = self.b.list(ListInstance::new(def)).unwrap();
        ListMark::new(ListRef::new(list, ListLevel::new(0).unwrap()), "1.".into())
    }

    fn style(&mut self, id: &str, list: Option<ListRef>) -> StyleId {
        let d = self.b.current_defaults();
        let body = StyleBody::Paragraph {
            para: d.para,
            run: d.run,
            list,
        };
        self.b
            .style(NamedStyle::new(id.into(), id.into(), body))
            .unwrap()
    }

    fn check(mut self, name: &str, ghosts: usize, sections: &[usize]) {
        self.sec(WordSection::default());
        let doc = oracle(name);
        let built = self.b.finish(&doc);
        assert!(built.faults.is_empty(), "{name}: {:?}", built.faults);
        assert!(built.warnings.is_empty(), "{name}: {:?}", built.warnings);
        let scene = &built.scene;
        let linked = link(scene, &doc, 1 << 30);
        assert!(
            linked.warnings().is_empty(),
            "{name}: {:?}",
            linked.warnings()
        );
        for (i, node) in linked.nodes().iter().enumerate() {
            let held = scene
                .node_ix(i)
                .and_then(|ix| scene.leaf(ix))
                .is_some_and(|leaf| !leaf.runs().is_empty());
            if !held {
                continue;
            }
            let inline = linked
                .inline(TreeIx::new(i as u32))
                .unwrap_or_else(|| panic!("{name}: node {i} has no inline link"));
            let tokens = weavon_scene::tokens::node_tokens(node).unwrap();
            let kept: u32 = inline
                .spans()
                .iter()
                .map(|span| match span {
                    InlineSpan::Kept { tree, .. } => tree.end - tree.start,
                    _ => 0,
                })
                .sum();
            assert_eq!(
                kept as usize,
                tokens.tokens().len(),
                "{name}: node {i} {:?}",
                inline.spans()
            );
        }
        assert_eq!(
            linked.ghosts().len(),
            ghosts,
            "{name}: {:?}",
            linked.ghosts()
        );
        let tops: Vec<usize> = linked
            .nodes()
            .iter()
            .enumerate()
            .filter(|(_, n)| n.parent.is_none() && n.slot == Slot::Top)
            .map(|(i, _)| {
                let first = linked
                    .placed(TreeIx::new(i as u32))
                    .unwrap()
                    .at
                    .sections
                    .first;
                (0..scene.sections().len())
                    .find(|&k| scene.section_id(k) == Some(first))
                    .unwrap()
            })
            .collect();
        assert_eq!(tops, sections, "{name}: sections");
    }
}

fn columns(count: u16) -> WordSection {
    let mut section = WordSection::default();
    section.start = SectionStart::Continuous;
    section.columns.columns = Columns::Equal {
        count: NonZeroU16::new(count).unwrap(),
        gap: Length::twips(720),
    };
    section
}

#[test]
fn title_subtitle_author_and_date_are_meta() {
    let mut d = Doc::new();
    let body = d.body;
    let mut meta = Vec::new();
    for text in ["My Report Title", "A Subtitle", "Jane Doe", "2026-12-09"] {
        let run = d.t(text);
        meta.push(d.p(body, vec![run]));
    }
    for (key, para) in ["title", "subtitle", "author", "date"].iter().zip(meta) {
        d.meta(key, para);
    }
    let run = d.t("First body paragraph.");
    let first = d.p(body, vec![run]);
    d.at(top(0), first, 0..1);
    d.check("01_title_author_date", 0, &[0]);
}

#[test]
fn a_list_across_a_section_break() {
    let mut d = Doc::new();
    let body = d.body;
    let mark = d.list();
    let run = d.t("Intro");
    let intro = d.p(body, vec![run]);
    d.at(top(0), intro, 0..1);
    let run = d.t("Item one");
    let one = d.p_with(body, vec![run], |p| p.list = Some(mark.clone()));
    d.at(top(1).child(Slot::Item { item: 0 }, 0), one, 0..1);
    d.sec(columns(2));
    let run = d.t("Item two");
    let two = d.p_with(body, vec![run], |p| p.list = Some(mark.clone()));
    d.at(top(1).child(Slot::Item { item: 1 }, 0), two, 0..1);
    let run = d.t("Outro");
    let outro = d.p(body, vec![run]);
    d.at(top(2), outro, 0..1);
    d.check("02_list_across_section", 0, &[0, 0, 1]);
}

#[test]
fn a_table_caption_below_its_table() {
    let mut d = Doc::new();
    let body = d.body;
    let run = d.t("Before table");
    let before = d.p(body, vec![run]);
    d.at(top(0), before, 0..1);
    let (table, cells) = d.table(body, 2, 1, vec![Cell::new(0, 0), Cell::new(0, 1)]);
    d.attach_table(&top(1), table, &[(0, 0, 0), (0, 1, 1)]);
    for (k, text) in ["A1", "B1"].iter().enumerate() {
        let run = d.t(text);
        let para = d.p(cells[k], vec![run]);
        d.at(top(1).child(cell(0, k as u32), 0), para, 0..1);
    }
    let run = d.t("Table 1: Caption below table");
    let caption = d.p(body, vec![run]);
    d.at(top(1).child(Slot::Caption, 0), caption, 0..1);
    let run = d.t("After caption");
    let after = d.p(body, vec![run]);
    d.at(top(2), after, 0..1);
    d.check("03_table_caption_below", 0, &[0, 0, 0]);
}

#[test]
fn a_jagged_table_with_a_vertical_merge() {
    let mut d = Doc::new();
    let body = d.body;
    let mut span = Cell::new(1, 1);
    span.cols = NonZeroU32::new(2).unwrap();
    let word = vec![
        Cell::new(0, 0),
        Cell::new(0, 1),
        span,
        Cell::new(2, 0),
        Cell::new(2, 1),
        Cell::new(2, 2),
    ];
    let (table, cells) = d.table(body, 3, 3, word);
    d.attach_table(
        &top(0),
        table,
        &[(0, 0, 0), (0, 1, 1), (1, 1, 2), (2, 0, 4)],
    );
    let texts = ["VTop", "R0C1", "ShiftedSpan", "ContText", "R2C1", "R2C2"];
    let paras: Vec<ParaId> = texts
        .iter()
        .enumerate()
        .map(|(k, text)| {
            let run = d.t(text);
            d.p(cells[k], vec![run])
        })
        .collect();
    for (row, col, word) in [(0, 0, 0), (0, 1, 1), (1, 1, 2), (2, 0, 4)] {
        d.at(top(0).child(cell(row, col), 0), paras[word], 0..1);
    }
    d.check("04_table_jagged_vmerge", 0, &[0]);
}

#[test]
fn an_empty_cell_a_deleted_run_and_an_empty_row() {
    let mut d = Doc::new();
    let body = d.body;
    let deleted =
        d.b.revision(Revision::new(RevisionKind::Delete, "A".into()))
            .unwrap();
    let (table, cells) = d.table(body, 2, 2, vec![Cell::new(0, 0), Cell::new(0, 1)]);
    d.attach_table(&top(0), table, &[(0, 0, 0), (0, 1, 1)]);
    d.p(cells[0], vec![]);
    let mut gone = d.t("Gone");
    gone.revision = Some(deleted);
    d.p(cells[1], vec![gone]);
    d.check("05_table_empty_and_deleted", 2, &[0]);
}

#[test]
fn a_table_with_no_grid_and_an_extra_cell() {
    let mut d = Doc::new();
    let body = d.body;
    let word = vec![
        Cell::new(0, 0),
        Cell::new(0, 1),
        Cell::new(1, 0),
        Cell::new(1, 1),
        Cell::new(1, 2),
    ];
    let (table, cells) = d.table(body, 3, 2, word);
    let pairs = [(0, 0, 0), (0, 1, 1), (1, 0, 2), (1, 1, 3)];
    d.attach_table(&top(0), table, &pairs);
    let paras: Vec<ParaId> = ["C0", "C1", "D0", "D1", "D2"]
        .iter()
        .enumerate()
        .map(|(k, text)| {
            let run = d.t(text);
            d.p(cells[k], vec![run])
        })
        .collect();
    for (row, col, word) in pairs {
        d.at(top(0).child(cell(row, col), 0), paras[word as usize], 0..1);
    }
    d.check("06_table_no_grid_and_overflow", 0, &[0]);
}

#[test]
fn a_deleted_note_reference_and_a_note_with_two_references() {
    let mut d = Doc::new();
    let body = d.body;
    let deleted =
        d.b.revision(Revision::new(RevisionKind::Delete, "A".into()))
            .unwrap();
    let (mut gone, gone_story) = d.note();
    gone.revision = Some(deleted);
    let (repeated, repeated_story) = d.note();
    let (_, box_story) = d.note();
    let runs = vec![
        d.t("Keep"),
        gone,
        d.t(" RefA"),
        repeated.clone(),
        d.t(" RefB"),
        repeated,
    ];
    let para = d.p(body, runs);
    d.at_pieces(top(0), &[(para, 0..1), (para, 2..6)]);
    for (story, text) in [
        (gone_story, "Deleted ref note"),
        (repeated_story, "Repeated note"),
        (box_story, "Box note"),
    ] {
        let run = d.t(text);
        let note = d.p(story, vec![run]);
        if story == repeated_story {
            d.at(top(0).child(NOTE, 0), note, 0..1);
        }
    }
    d.check("07_footnote_deleted_and_repeated", 0, &[0]);
}

#[test]
fn a_text_box_with_an_inline_picture_and_a_note() {
    let mut d = Doc::new();
    let body = d.body;
    let (ref1, story1) = d.note();
    let (ref2, story2) = d.note();
    let (ref3, story3) = d.note();
    let (anchor, inner) = d.text_box(body);
    let runs = vec![d.t("Before"), ref1, anchor, d.t("After"), ref2];
    let para = d.p(body, runs);
    let image = d.picture(inner, false);
    let runs = vec![d.t("BoxText"), ref3, image];
    let boxed = d.p(inner, runs);
    let caption = top(0).child(Slot::Caption, 0);
    d.at(caption.clone(), para, 0..2);
    d.at(top(0).child(Slot::Blocks, 0), boxed, 2..3);
    d.at(top(1), boxed, 0..2);
    d.at(top(2), para, 3..5);
    let notes = [
        (story1, "Deleted ref note", caption),
        (story2, "Repeated note", top(2)),
        (story3, "Box note", top(1)),
    ];
    for (story, text, owner) in notes {
        let run = d.t(text);
        let note = d.p(story, vec![run]);
        d.at(owner.child(NOTE, 0), note, 0..1);
    }
    d.check("08_textbox_with_inline_img_and_fn", 0, &[0, 0, 0]);
}

#[test]
fn one_picture_inline_and_twice_floating() {
    let mut d = Doc::new();
    let body = d.body;
    let inline = d.picture(body, false);
    let first = d.picture(body, true);
    let second = d.picture(body, true);
    let runs = vec![
        d.t("Start "),
        inline,
        d.t(" Mid "),
        first,
        second,
        d.t(" End"),
    ];
    let para = d.p(body, runs);
    d.at(top(0), para, 0..6);
    d.check("09_same_image_inline_and_anchors", 0, &[0]);
}

#[test]
fn a_figure_with_its_caption_below() {
    let mut d = Doc::new();
    let body = d.body;
    let image = d.picture(body, false);
    let picture = d.p(body, vec![image]);
    let run = d.t("Figure 1: My captioned image");
    let caption = d.p(body, vec![run]);
    d.at(top(0).child(Slot::Blocks, 0), picture, 0..1);
    d.at(top(0).child(Slot::Caption, 0), caption, 0..1);
    d.check("10_figure_with_caption", 0, &[0]);
}

#[test]
fn a_numbered_heading_and_a_heading_of_level_ten() {
    let mut d = Doc::new();
    let body = d.body;
    let mark = d.list();
    let heading = d.style("Heading1", Some(mark.list));
    d.b.role_style(Role::Heading { level: 1 }, heading).unwrap();
    let deep = d.style("Heading10", None);
    d.b.role_style(Role::Heading { level: 10 }, deep).unwrap();
    let run = d.t("Numbered Heading");
    let one = d.p_with(body, vec![run], |p| {
        p.style = Some(heading);
        p.list = Some(mark);
    });
    let run = d.t("Deep Heading 10");
    let ten = d.p_with(body, vec![run], |p| p.style = Some(deep));
    d.at(top(0), one, 0..1);
    d.at(top(1), ten, 0..1);
    d.check("11_numbered_heading_and_h10", 0, &[0, 0]);
}

#[test]
fn a_field_over_two_paragraphs_and_a_formatted_hyperlink_field() {
    let mut d = Doc::new();
    let body = d.body;
    let toc = d.r(RunKind::FieldBegin {
        instruction: " TOC \\o \"1-3\" ".into(),
        kind: FieldKind::Toc,
    });
    let runs = vec![
        toc,
        d.r(RunKind::FieldSeparate),
        d.t("Chapter 1"),
        d.r(RunKind::Tab),
        d.t("1"),
    ];
    let one = d.p(body, runs);
    let runs = vec![
        d.t("Chapter 2"),
        d.r(RunKind::Tab),
        d.t("5"),
        d.r(RunKind::FieldEnd),
    ];
    let two = d.p(body, runs);
    let link_field = d.r(RunKind::FieldBegin {
        instruction: " HYPERLINK \"https://example.com\" ".into(),
        kind: FieldKind::Hyperlink,
    });
    let runs = vec![
        link_field,
        d.r(RunKind::FieldSeparate),
        d.t("Bold "),
        d.t("Italic"),
        d.r(RunKind::FieldEnd),
    ];
    let three = d.p(body, runs);
    d.at(top(0), one, 0..5);
    d.at(top(1), two, 0..4);
    d.at(top(2), three, 0..5);
    d.check("12_multipar_toc_and_formatted_field", 0, &[0, 0, 0]);
}

#[test]
fn inline_and_display_math() {
    let mut d = Doc::new();
    let body = d.body;
    let inline = d.r(RunKind::Math {
        display: false,
        omml: "<m:oMath><m:r><m:t>x</m:t></m:r></m:oMath>".into(),
    });
    let runs = vec![d.t("Inline "), inline, d.t(" end.")];
    let one = d.p(body, runs);
    let display = d.r(RunKind::Math {
        display: true,
        omml: "<m:oMath><m:f><m:num><m:r><m:t>a</m:t></m:r></m:num><m:den><m:r><m:t>b</m:t></m:r></m:den></m:f></m:oMath>".into(),
    });
    let two = d.p(body, vec![display]);
    d.at(top(0), one, 0..3);
    d.at(top(1), two, 0..1);
    d.check("13_omml_math", 0, &[0, 0]);
}

#[test]
fn a_comment_across_two_cells_and_a_point_comment() {
    let mut d = Doc::new();
    let body = d.body;
    let mut alice = Comment::default();
    alice.author = "Alice".into();
    let (across, across_story) = d.b.comment(alice, None).unwrap();
    let mut bob = Comment::default();
    bob.author = "Bob".into();
    let (point, point_story) = d.b.comment(bob, None).unwrap();
    for (story, text) in [
        (across_story, "Cross-cell comment"),
        (point_story, "Point comment"),
    ] {
        let run = d.t(text);
        d.p(story, vec![run]);
    }
    let (table, cells) = d.table(body, 2, 1, vec![Cell::new(0, 0), Cell::new(0, 1)]);
    d.attach_table(&top(0), table, &[(0, 0, 0), (0, 1, 1)]);
    let runs = vec![d.r(RunKind::CommentStart { comment: across }), d.t("CellA")];
    let a = d.p(cells[0], runs);
    let runs = vec![
        d.t("CellB"),
        d.r(RunKind::CommentEnd { comment: across }),
        d.r(RunKind::CommentRef { comment: across }),
    ];
    let b = d.p(cells[1], runs);
    let runs = vec![d.t("NoRange"), d.r(RunKind::CommentRef { comment: point })];
    let after = d.p(body, runs);
    d.at(top(0).child(cell(0, 0), 0), a, 0..2);
    d.at(top(0).child(cell(0, 1), 0), b, 0..3);
    d.at(top(1), after, 0..2);
    d.check("14_comments_crosscell_and_point", 0, &[0, 0]);
}

#[test]
fn a_custom_style_and_a_page_break() {
    let mut d = Doc::new();
    let body = d.body;
    let callout = d.style("CustomCallout", None);
    let run = d.t("Callout para");
    let one = d.p_with(body, vec![run], |p| p.style = Some(callout));
    let runs = vec![
        d.t("BeforeBreak"),
        d.r(RunKind::Break {
            kind: BreakKind::Page,
        }),
        d.t("AfterBreak"),
    ];
    let two = d.p(body, runs);
    d.at(top(0), one, 0..1);
    d.at(top(1), two, 0..3);
    d.check("15_custom_styles_and_pagebreak", 0, &[0, 0]);
}

#[test]
fn a_text_box_in_a_group_shape() {
    let mut d = Doc::new();
    let body = d.body;
    let floating = DrawingPlacement::Floating {
        floating: Floating::default(),
    };
    let (group, _) = d.drawing(body, floating, DrawingContent::Group);
    let in_group = DrawingPlacement::InGroup {
        group,
        offset: Extent::new(Length::ZERO, Length::ZERO),
    };
    let content = DrawingContent::TextBox {
        format: TextBoxFormat::default(),
    };
    let (_, inner) = d.drawing(body, in_group, content);
    let run = d.t("InGroupChoice");
    d.p(inner.unwrap(), vec![run]);
    let runs = vec![
        d.t("BodyBefore"),
        d.r(RunKind::Drawing { drawing: group }),
        d.t("BodyAfter"),
    ];
    let para = d.p(body, runs);
    d.at(top(0), para, 0..3);
    d.check("16_group_shape_textbox", 0, &[0]);
}

#[test]
fn negative_top_and_bottom_margins_with_the_gutter_at_the_top() {
    let mut d = Doc::new();
    let body = d.body;
    let run = d.t("FixedMarginPage");
    let para = d.p(body, vec![run]);
    d.at(top(0), para, 0..1);
    let mut margins = PageMargins::default();
    margins.top = SignedLength::twips(-1440);
    margins.bottom = SignedLength::twips(-1440);
    margins.gutter = Length::twips(720);
    margins.gutter_edge = GutterEdge::Top;
    let size = PageSize::new(
        PositiveLength::new(Length::twips(12240)).unwrap(),
        PositiveLength::new(Length::twips(15840)).unwrap(),
    );
    let mut section = WordSection::default();
    section.page = PageSetup::new(size, margins, Orientation::Portrait);
    d.sec(section);
    d.check("17_negative_pgmar_gutter_at_top", 0, &[0]);
}

#[test]
fn a_code_block_of_three_paragraphs_across_a_section_break() {
    let mut d = Doc::new();
    let body = d.body;
    let code = d.style("SourceCode", None);
    let runs = vec![
        d.t("line1"),
        d.r(RunKind::Break {
            kind: BreakKind::Line,
        }),
        d.t("line1b"),
    ];
    let one = d.p_with(body, runs, |p| p.style = Some(code));
    d.sec(columns(2));
    let two = d.p_with(body, vec![], |p| p.style = Some(code));
    let run = d.t("line3");
    let three = d.p_with(body, vec![run], |p| p.style = Some(code));
    d.at_pieces(top(0), &[(one, 0..3), (two, 0..0), (three, 0..1)]);
    d.check("18_codeblock_empty_softbreak_section", 0, &[0]);
}

#[test]
fn a_word_split_over_two_runs() {
    let mut d = Doc::new();
    let body = d.body;
    let runs = vec![d.t("Hel"), d.t("lo world foo")];
    let para = d.p(body, runs);
    d.at(top(0), para, 0..2);
    d.check("19_split_word_runs_rsid_color", 0, &[0]);
}

#[test]
fn a_header_with_a_positional_tab_and_a_hyperlink() {
    let mut d = Doc::new();
    let body = d.body;
    let header = d.b.header().unwrap();
    let ptab = d.r(RunKind::PositionalTab {
        align: PtabAlign::Right,
        relative_to: PtabBase::Margin,
        leader: TabLeader::Dot,
    });
    let runs = vec![d.t("Left"), ptab, d.t("Right")];
    d.p(header, runs);
    let start = d.r(RunKind::HyperlinkStart {
        target: LinkTarget::External {
            url: "https://weavon.org".into(),
        },
    });
    let runs = vec![start, d.t("HeaderLink"), d.r(RunKind::HyperlinkEnd)];
    d.p(header, runs);
    let run = d.t("Body with header");
    let one = d.p(body, vec![run]);
    let run = d.t("Sec1End");
    let two = d.p(body, vec![run]);
    d.at(top(0), one, 0..1);
    d.at(top(1), two, 0..1);
    let mut section = WordSection::default();
    section.headers.default = Some(header);
    d.sec(section);
    d.check("20_header_ptab_hyperlink", 0, &[0, 0]);
}

#[test]
fn an_image_caption_above_its_image() {
    let mut d = Doc::new();
    let body = d.body;
    let run = d.t("Figure 1: Caption ABOVE image");
    let caption = d.p(body, vec![run]);
    let image = d.picture(body, false);
    let picture = d.p(body, vec![image]);
    d.at(top(0).child(Slot::Caption, 0), caption, 0..1);
    d.at(top(0).child(Slot::Blocks, 0), picture, 0..1);
    d.check("21a_image_caption_above", 0, &[0]);
}

#[test]
fn a_table_caption_above_its_table() {
    let mut d = Doc::new();
    let body = d.body;
    let run = d.t("Before");
    let before = d.p(body, vec![run]);
    let run = d.t("Table 1: Caption ABOVE table");
    let caption = d.p(body, vec![run]);
    let (table, cells) = d.table(body, 1, 1, vec![Cell::new(0, 0)]);
    d.attach_table(&top(1), table, &[(0, 0, 0)]);
    let run = d.t("A1");
    let a1 = d.p(cells[0], vec![run]);
    d.at(top(0), before, 0..1);
    d.at(top(1).child(Slot::Caption, 0), caption, 0..1);
    d.at(top(1).child(cell(0, 0), 0), a1, 0..1);
    d.check("21b_table_caption_above", 0, &[0, 0]);
}

#[test]
fn a_text_box_with_a_table_and_an_inline_picture() {
    let mut d = Doc::new();
    let body = d.body;
    let (anchor, inner) = d.text_box(body);
    let runs = vec![d.t("Before"), anchor, d.t("After")];
    let para = d.p(body, runs);
    let image = d.picture(inner, false);
    let runs = vec![d.t("BoxPara1 "), image];
    let boxed = d.p(inner, runs);
    let (table, cells) = d.table(inner, 1, 1, vec![Cell::new(0, 0)]);
    d.attach_table(&top(1), table, &[(0, 0, 0)]);
    let run = d.t("BoxCell");
    let box_cell = d.p(cells[0], vec![run]);
    d.at(top(0).child(Slot::Caption, 0), para, 0..1);
    d.at(top(0).child(Slot::Blocks, 0), boxed, 1..2);
    d.at(top(1).child(Slot::Caption, 0), boxed, 0..1);
    d.at(top(1).child(cell(0, 0), 0), box_cell, 0..1);
    d.at(top(2), para, 2..3);
    d.check("22_textbox_with_table_and_inline_img", 0, &[0, 0, 0]);
}

#[test]
fn a_nested_table_and_a_header_row() {
    let mut d = Doc::new();
    let body = d.body;
    let word = vec![
        Cell::new(0, 0),
        Cell::new(0, 1),
        Cell::new(1, 0),
        Cell::new(1, 1),
    ];
    let (table, cells) = d.table(body, 2, 2, word);
    let outer = top(0);
    d.attach_table(&outer, table, &[(0, 0, 0), (0, 1, 1), (1, 0, 2), (1, 1, 3)]);
    for (k, text) in ["H0", "H1"].iter().enumerate() {
        let run = d.t(text);
        let para = d.p(cells[k], vec![run]);
        d.at(outer.clone().child(cell(0, k as u32), 0), para, 0..1);
    }
    let run = d.t("BeforeNested");
    let before = d.p(cells[2], vec![run]);
    d.at(outer.clone().child(cell(1, 0), 0), before, 0..1);
    let (inner, inner_cells) = d.table(cells[2], 1, 1, vec![Cell::new(0, 0)]);
    let nested = outer.clone().child(cell(1, 0), 1);
    d.attach_table(&nested, inner, &[(0, 0, 0)]);
    let run = d.t("Inner");
    let inner_para = d.p(inner_cells[0], vec![run]);
    d.at(nested.child(cell(0, 0), 0), inner_para, 0..1);
    d.p(cells[2], vec![]);
    let run = d.t("RightCell");
    let right = d.p(cells[3], vec![run]);
    d.at(outer.child(cell(1, 1), 0), right, 0..1);
    d.check("23_table_nested_and_mid_header", 1, &[0]);
}

#[test]
fn a_note_in_a_note() {
    let mut d = Doc::new();
    let body = d.body;
    let (outer_ref, outer) = d.note();
    let (inner_ref, inner) = d.note();
    let runs = vec![d.t("Body"), outer_ref];
    let para = d.p(body, runs);
    let runs = vec![d.t("Outer"), inner_ref];
    let outer_para = d.p(outer, runs);
    let run = d.t("Inner");
    let inner_para = d.p(inner, vec![run]);
    d.at(top(0), para, 0..2);
    d.at(top(0).child(NOTE, 0), outer_para, 0..2);
    d.at(top(0).child(NOTE, 0).child(NOTE, 0), inner_para, 0..1);
    d.check("25_footnote_in_footnote", 0, &[0]);
}

#[test]
fn an_empty_paragraph_that_ends_a_section() {
    let mut d = Doc::new();
    let body = d.body;
    let run = d.t("Sec0");
    let first = d.p(body, vec![run]);
    d.p(body, vec![]);
    d.sec(WordSection::default());
    let run = d.t("Sec1");
    let second = d.p(body, vec![run]);
    d.at(top(0), first, 0..1);
    d.at(top(1), second, 0..1);
    d.check("26_empty_para_with_sectpr", 1, &[0, 1]);
}

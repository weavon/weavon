//! The cases that the model must hold. Each test builds its scene from outside
//! the crate.

#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

use std::num::NonZeroU32;

use weavon_ast::{Attr, Block, Inline, Pandoc};
use weavon_scene::tree::{PandocCell, Slot, TreePath};
use weavon_scene::*;

struct Source {
    b: SceneBuilder,
    blocks: Vec<Block>,
}

impl Source {
    fn new(family: Family) -> Self {
        Self {
            b: SceneBuilder::new(family, DocSettings::default(), 1 << 24),
            blocks: Vec::new(),
        }
    }

    fn run(&self, kind: RunKind) -> Run {
        Run::new(kind, self.b.current_defaults().run)
    }

    fn text(&self, text: &str) -> Run {
        self.run(RunKind::Text { text: text.into() })
    }

    fn para(&mut self, story: StoryId, format: ParaFormat, runs: Vec<Run>) -> ParaId {
        let format = self.b.para_format(format).unwrap();
        let mut para = Paragraph::new(format, self.b.current_defaults().run);
        para.runs = runs;
        self.b.para(story, para).unwrap()
    }

    fn attach(&mut self, path: TreePath, para: ParaId, runs: u32) {
        let pieces = NonEmpty::one(ParaPiece::new(para, 0..runs));
        self.b.attach(path, Attach::Paras { pieces }).unwrap();
    }

    fn block(&mut self, format: ParaFormat, text: &str) -> ParaId {
        let run = self.text(text);
        let para = self.para(self.b.body(), format, vec![run]);
        self.attach(TreePath::top(self.blocks.len() as u32), para, 1);
        self.blocks.push(tree_para(text));
        para
    }

    fn word_section(&mut self, section: WordSection) -> SectionId {
        self.b
            .end_section(Section::new(SectionKind::Word {
                section: Box::new(section),
            }))
            .unwrap()
    }

    fn finish(self) -> SceneDoc {
        let doc = Pandoc {
            meta: Default::default(),
            blocks: self.blocks,
        };
        let built = self.b.finish(&doc);
        assert_eq!(built.faults, []);
        assert_eq!(built.warnings, []);
        built.scene
    }
}

fn tree_para(text: &str) -> Block {
    Block::Para(vec![Inline::Str(text.into())])
}

fn tree_table(rows: &[&[&str]]) -> Block {
    let row = |cells: &&[&str]| weavon_ast::Row {
        attr: Attr::default(),
        cells: cells
            .iter()
            .map(|text| weavon_ast::Cell {
                content: vec![Block::Plain(vec![Inline::Str((*text).into())])],
                ..Default::default()
            })
            .collect(),
    };
    Block::Table(Box::new(weavon_ast::Table {
        bodies: vec![weavon_ast::TableBody {
            body: rows.iter().map(row).collect(),
            ..Default::default()
        }],
        ..Default::default()
    }))
}

fn after(points: u16) -> ParaFormat {
    let mut format = ParaFormat::default();
    format.space_after = Space::Abs {
        length: Length::points(points),
    };
    format
}

fn indent(twips: i32) -> ParaFormat {
    let mut format = ParaFormat::default();
    format.start = Indent::Abs {
        length: SignedLength::twips(twips),
    };
    format
}

fn attached(scene: &SceneDoc, node: usize) -> Vec<ParaId> {
    let node = scene.node(scene.node_ix(node).unwrap());
    let attach = node.attach.as_ref().unwrap();
    scene.attach_paras(attach).collect()
}

fn points(width: u16, height: u16) -> Extent {
    Extent::new(Length::points(width), Length::points(height))
}

fn at(x: i16, y: i16) -> DrawingPlacement {
    let mut floating = Floating::default();
    floating.position.h = HPos::Offset {
        from: HRef::Page,
        by: SignedLength::points(x),
    };
    floating.position.v = VPos::Offset {
        from: VRef::Page,
        by: SignedLength::points(y),
    };
    DrawingPlacement::Floating { floating }
}

fn rgb(r: u8, g: u8, b: u8) -> ColorRef {
    ColorRef::Rgb {
        color: Color::rgb(r, g, b),
    }
}

fn pct(percent: u32) -> Fraction {
    Fraction::new(percent * 1000).unwrap()
}

fn cell(row: u32, col: u32) -> CellPos {
    CellPos::new(RowIx::new(row).unwrap(), ColIx::new(col).unwrap())
}

#[test]
fn case_1_a_paragraph_with_a_tracked_change() {
    let mut s = Source::new(Family::Docx);
    let mut revision = Revision::new(RevisionKind::Delete, "Ana".into());
    revision.date = Some("2026-12-22T09:00:00Z".into());
    let revision = s.b.revision(revision).unwrap();
    let mut deleted = s.text("old ");
    deleted.revision = Some(revision);
    let kept = s.text("text");
    let para = s.para(s.b.body(), ParaFormat::default(), vec![deleted, kept]);
    s.attach(TreePath::top(0), para, 2);
    s.blocks.push(tree_para("text"));
    let scene = s.finish();
    let runs = &scene.para(para).runs;
    let change = scene.revision(runs[0].revision.unwrap());
    assert_eq!(change.kind, RevisionKind::Delete);
    assert_eq!(change.author, "Ana");
    assert_eq!(runs[1].revision, None);
}

#[test]
fn case_2_a_floating_image_with_wrap() {
    let mut s = Source::new(Family::Docx);
    let mut floating = Floating::default();
    floating.wrap = Wrap::Square;
    floating.side = WrapSide::Largest;
    floating.distance.start = Length::points(9);
    let content = DrawingContent::Picture {
        src: "media/a.png".into(),
    };
    let body = s.b.body();
    let placement = DrawingPlacement::Floating { floating };
    let picture = Drawing::new(placement.clone(), points(144, 72), content);
    let (picture, story) = s.b.drawing(body, picture).unwrap();
    assert_eq!(story, None);
    let run = s.run(RunKind::Drawing { drawing: picture });
    let para = s.para(body, ParaFormat::default(), vec![run]);
    let scene = s.finish();
    assert_eq!(scene.drawing_anchor(picture), Some(para));
    assert_eq!(scene.drawing(picture).placement, placement);
}

#[test]
fn case_3_a_slide_text_box() {
    let mut s = Source::new(Family::Pptx);
    let body = s.b.body();
    let content = DrawingContent::TextBox {
        format: TextBoxFormat::default(),
    };
    let (shape, story) =
        s.b.drawing(body, Drawing::new(at(36, 36), points(200, 50), content))
            .unwrap();
    let run = s.text("Hello");
    let para = s.para(story.unwrap(), ParaFormat::default(), vec![run]);
    let mut slide = SlideSection::default();
    slide.shapes = vec![shape];
    let slide =
        s.b.end_section(Section::new(SectionKind::Slide { slide }))
            .unwrap();
    s.attach(TreePath::top(0), para, 1);
    s.blocks.push(tree_para("Hello"));
    let scene = s.finish();
    assert_eq!(attached(&scene, 0), [para]);
    assert_eq!(scene.para_section(para), Some(slide));
    assert_eq!(
        scene.story(scene.para_place(para).story).kind(),
        StoryKind::TextBox { drawing: shape }
    );
}

#[test]
fn case_4_a_sheet_with_merged_cells() {
    let mut s = Source::new(Family::Xlsx);
    let merged = CellRange::new(cell(0, 0), cell(0, 1));
    let grid = SheetGrid::from_source(
        vec![
            SheetCell::new(cell(1, 1), CellValue::Number { value: 2.0 }, "2".into()),
            SheetCell::new(cell(1, 0), CellValue::Number { value: 1.0 }, "1".into()),
            SheetCell::new(cell(0, 0), CellValue::Text, "Total".into()),
        ],
        vec![merged],
    );
    let places = [
        (PandocCell::new(0, 0), grid.index_of(cell(0, 0)).unwrap()),
        (PandocCell::new(1, 1), grid.index_of(cell(1, 1)).unwrap()),
    ];
    let mut sheet = SheetSection::default();
    sheet.grid = grid;
    let section =
        s.b.end_section(Section::new(SectionKind::Sheet { sheet }))
            .unwrap();
    s.b.attach(TreePath::top(0), Attach::Sheet { section })
        .unwrap();
    for (tree_cell, source) in places {
        s.b.attach_cell(TreePath::top(0), tree_cell, source)
            .unwrap();
    }
    s.blocks.push(tree_table(&[&["Total", ""], &["1", "2"]]));
    let scene = s.finish();
    let node = scene.node_ix(0).unwrap();
    assert_eq!(scene.node(node).attach, Some(Attach::Sheet { section }));
    let grid = &scene.sheet(section).unwrap().grid;
    assert_eq!(grid.merges(), [merged]);
    let source = |row, col| {
        let index = scene.cell_source(node, PandocCell::new(row, col))?;
        Some(grid.cells()[index as usize].pos)
    };
    assert_eq!(source(0, 0), Some(cell(0, 0)));
    assert_eq!(source(1, 1), Some(cell(1, 1)));
    assert_eq!(source(0, 1), None);
}

#[test]
fn case_5_a_source_with_no_layout() {
    let mut s = Source::new(Family::Docx);
    s.blocks.push(tree_para("Markdown"));
    let scene = s.finish();
    assert_eq!(scene.sections().len(), 1);
    assert_eq!(scene.mirror().len(), 1);
    assert_eq!(scene.mirror()[0].attach, None);
    let format = scene.run_format(scene.defaults().run);
    assert_eq!(format.size.get(), Length::points(10));
}

#[test]
fn case_6_a_header_with_a_page_number_field() {
    let mut s = Source::new(Family::Docx);
    let header = s.b.header().unwrap();
    let runs = vec![
        s.text("Page "),
        s.run(RunKind::FieldBegin {
            instruction: "PAGE".into(),
            kind: FieldKind::Page,
        }),
        s.run(RunKind::FieldSeparate),
        s.text("7"),
        s.run(RunKind::FieldEnd),
    ];
    let para = s.para(header, ParaFormat::default(), runs);
    s.block(ParaFormat::default(), "Body");
    let mut section = WordSection::default();
    section.headers.default = Some(header);
    let section = s.word_section(section);
    let scene = s.finish();
    let SectionKind::Word { section } = &scene.section(section).kind else {
        panic!("a Word section");
    };
    let items = scene.story(section.headers.default.unwrap()).items();
    assert_eq!(items, [Content::Para { para }]);
    assert_eq!(scene.para_section(para), None);
    assert!(matches!(
        scene.para(para).runs[1].kind,
        RunKind::FieldBegin {
            kind: FieldKind::Page,
            ..
        }
    ));
}

#[test]
fn case_7_two_equal_paragraphs_keep_their_own_spacing() {
    let mut s = Source::new(Family::Docx);
    let first = s.block(after(6), "Same");
    let second = s.block(after(18), "Same");
    let scene = s.finish();
    let mirror = scene.mirror();
    assert_eq!(mirror[0].key, mirror[1].key);
    assert_eq!(attached(&scene, 0), [first]);
    assert_eq!(attached(&scene, 1), [second]);
    let space = |para| scene.para_format(scene.para(para).format).space_after;
    assert_eq!(space(first), after(6).space_after);
    assert_eq!(space(second), after(18).space_after);
}

#[test]
fn case_8_an_empty_spacer_paragraph_keeps_its_place() {
    let mut s = Source::new(Family::Docx);
    let before = s.block(after(6), "Before");
    let spacer = s.para(s.b.body(), after(40), vec![]);
    let next = s.block(after(6), "After");
    let scene = s.finish();
    assert_eq!(scene.mirror().len(), 2);
    let items = scene.story(scene.body()).items();
    let expected = [before, spacer, next].map(|para| Content::Para { para });
    assert_eq!(items, expected);
    assert_eq!(scene.para_section(spacer), scene.section_id(0));
    assert_eq!(
        [attached(&scene, 0), attached(&scene, 1)],
        [[before], [next]]
    );
}

fn list_of(s: &mut Source, items: &[(i32, &str)]) -> Vec<ParaId> {
    let mut paras = Vec::new();
    let mut tree_items = Vec::new();
    for &(twips, text) in items {
        let runs = match text {
            "" => vec![],
            text => vec![s.text(text)],
        };
        let para = s.para(s.b.body(), indent(twips), runs);
        paras.push(para);
        if !text.is_empty() {
            let item = Slot::Item {
                item: tree_items.len() as u32,
            };
            s.attach(TreePath::top(0).child(item, 0), para, 1);
            tree_items.push(vec![tree_para(text)]);
        }
    }
    let attrs = weavon_ast::ListAttributes::default();
    s.blocks.push(Block::ordered_list(attrs, tree_items));
    paras
}

fn start_of(scene: &SceneDoc, para: ParaId) -> Indent {
    scene.para_format(scene.para(para).format).start
}

#[test]
fn case_9_three_list_paragraphs_with_their_own_indents_make_one_block() {
    let mut s = Source::new(Family::Docx);
    let paras = list_of(&mut s, &[(360, "a"), (720, "b"), (1080, "c")]);
    let scene = s.finish();
    assert_eq!(scene.mirror()[0].role, Role::OrderedList);
    for (k, twips) in [360, 720, 1080].into_iter().enumerate() {
        assert_eq!(attached(&scene, k + 1), [paras[k]]);
        assert_eq!(start_of(&scene, paras[k]), indent(twips).start);
    }
}

#[test]
fn case_10_an_empty_paragraph_between_two_list_items_keeps_its_place() {
    let mut s = Source::new(Family::Docx);
    let paras = list_of(&mut s, &[(360, "a"), (0, ""), (360, "b")]);
    let scene = s.finish();
    assert_eq!(scene.mirror().len(), 3);
    assert_eq!(attached(&scene, 1), [paras[0]]);
    assert_eq!(attached(&scene, 2), [paras[2]]);
    assert_eq!(scene.para_place(paras[1]).index, 1);
}

#[test]
fn a_slide_shows_its_master_its_layout_and_its_own_shapes() {
    let mut s = Source::new(Family::Pptx);
    let body = s.b.body();
    let shape = |s: &mut Source, name: &str, fill: Option<Fill>| {
        let mut format = ShapeFormat::default();
        format.geometry = Geometry::preset(PrstGeom::from_name(name).unwrap());
        format.fill = fill;
        let content = DrawingContent::Shape { format };
        let drawing = Drawing::new(at(0, 0), points(10, 10), content);
        s.b.drawing(body, drawing).unwrap().0
    };

    let font = s.b.font(FontFace::new("Aptos".into())).unwrap();
    let mut palette = [Color::default(); 12];
    palette[ThemeColor::Accent1 as usize] = Color::rgb(21, 96, 130);
    let mut theme = Theme::new("Office".into(), ThemeColors::new(palette));
    theme.minor.ascii = Some(font);
    let theme = s.b.theme(theme).unwrap();
    let logo = shape(&mut s, "star5", None);
    let mut master = SlideMaster::default();
    master.theme = Some(theme);
    master.background = Background::Fill {
        fill: Fill::solid(rgb(255, 255, 255)),
    };
    master.shapes = vec![logo];
    let master = s.b.slide_master(master).unwrap();
    let band = shape(&mut s, "rect", Some(Fill::default()));
    let mut layout = SlideLayout::new(master);
    layout.shapes = vec![band];
    let layout = s.b.slide_layout(layout).unwrap();
    let mut bare = SlideLayout::new(master);
    bare.hide_master_shapes = true;
    let bare = s.b.slide_layout(bare).unwrap();

    let stops = GradientStops::from_source(vec![
        GradientStop::new(pct(100), Paint::new(rgb(0, 0, 255))),
        GradientStop::new(pct(0), Paint::new(rgb(255, 0, 0))),
    ])
    .unwrap();
    let mut angle = Rotation::default();
    angle.angle = 45 * 60_000;
    let line = GradientPath::Linear {
        angle,
        scaled: true,
    };
    let gradient = Fill::Gradient {
        gradient: Gradient::new(stops, line),
    };

    let mut format = TextBoxFormat::default();
    format.shape.geometry = Geometry::Preset {
        shape: PrstGeom::RoundRect,
        adjust: vec![Adjust::new("adj".into(), 16_667)],
    };
    let mut outline = Line::default();
    outline.width = Length::points(2);
    let three = Scale::new(300_000).unwrap();
    outline.dashes = vec![Dash::new(three, Scale::FULL)];
    format.shape.line = Some(outline);
    format.fit = TextFit::Shrink {
        font: Scale::new(62_500).unwrap(),
        line_reduction: pct(20),
    };
    format.insets.start = Length::points(7);
    format.vertical_align = VerticalAlign::Center;
    let mut title = Drawing::new(
        at(36, 30),
        points(600, 80),
        DrawingContent::TextBox { format },
    );
    title.rotation.angle = -5 * 60_000;
    title.placeholder = Some(Placeholder::new(PlaceholderKind::Title, 0));
    let (title, title_story) = s.b.drawing(body, title).unwrap();
    let run = s.text("Results");
    let title_para = s.para(title_story.unwrap(), ParaFormat::default(), vec![run]);

    let mut image = ImageFill::new("ppt/media/a.png".into());
    let side = PctThousandths::new;
    image.crop = RelativeRect::new(side(10_000), side(0), side(25_000), side(0)).unwrap();
    let picture = shape(&mut s, "ellipse", Some(Fill::Image { image }));

    let group = Drawing::new(at(300, 200), points(100, 100), DrawingContent::Group);
    let (group, _) = s.b.drawing(body, group).unwrap();
    let child = DrawingPlacement::InGroup {
        group,
        offset: points(10, 0),
    };
    let origin = Offset::default();
    let far = Offset::new(SignedLength::points(80), SignedLength::points(40));
    let path = ShapePath::new(
        points(80, 40),
        vec![
            PathStep::Move { to: origin },
            PathStep::Quad {
                control: far,
                to: origin,
            },
            PathStep::Close,
        ],
    )
    .unwrap();
    let mut custom = TextBoxFormat::default();
    custom.shape.geometry = Geometry::Custom {
        paths: NonEmpty::one(path),
        text_area: RelativeRect::default(),
    };
    let content = DrawingContent::TextBox { format: custom };
    let child = Drawing::new(child, points(80, 40), content);
    let (child, child_story) = s.b.drawing(body, child).unwrap();
    let run = s.text("Inside");
    let child_para = s.para(child_story.unwrap(), ParaFormat::default(), vec![run]);

    let content = DrawingContent::TextBox {
        format: TextBoxFormat::default(),
    };
    let frame = Drawing::new(at(36, 300), points(300, 60), content);
    let (frame, frame_story) = s.b.drawing(body, frame).unwrap();
    let table = Table::new(
        vec![Length::points(150); 2],
        vec![Row::default()],
        vec![Cell::new(0, 0), Cell::new(0, 1)],
        TableFormat::default(),
    )
    .unwrap();
    let (table, cells) = s.b.table(frame_story.unwrap(), table).unwrap();
    let run = s.text("Q1");
    let cell_para = s.para(cells[0], ParaFormat::default(), vec![run]);

    let notes = s.b.slide_notes().unwrap();
    let run = s.text("Say hello");
    let notes_para = s.para(notes, ParaFormat::default(), vec![run]);

    let mut slide = SlideSection::default();
    let side = |n| PositiveLength::new(Length::points(n)).unwrap();
    slide.size = Some(PageSize::new(side(960), side(540)));
    slide.base = SlideBase::Layout { layout };
    slide.background = Background::Fill {
        fill: gradient.clone(),
    };
    slide.shapes = vec![picture, title, group, frame];
    slide.notes = Some(notes);
    let one =
        s.b.end_section(Section::new(SectionKind::Slide { slide }))
            .unwrap();
    let mut plain = SlideSection::default();
    plain.base = SlideBase::Layout { layout };
    let two =
        s.b.end_section(Section::new(SectionKind::Slide {
            slide: plain.clone(),
        }))
        .unwrap();
    plain.hide_base_shapes = true;
    let three =
        s.b.end_section(Section::new(SectionKind::Slide { slide: plain }))
            .unwrap();

    let mut on_bare = SlideSection::default();
    on_bare.base = SlideBase::Layout { layout: bare };
    let slide = SectionKind::Slide { slide: on_bare };
    let four = s.b.end_section(Section::new(slide)).unwrap();
    let mut on_master = SlideSection::default();
    on_master.base = SlideBase::Master { master };
    let slide = SectionKind::Slide { slide: on_master };
    let five = s.b.end_section(Section::new(slide)).unwrap();

    let scene = s.finish();
    let slide = scene.slide(one).unwrap();
    let shown = |id| -> Vec<DrawingId> { scene.slide_shapes(scene.slide(id).unwrap()).collect() };
    assert_eq!(shown(one), [logo, band, picture, title, group, frame]);
    assert_eq!(shown(two), [logo, band]);
    assert_eq!(shown(three), []);
    assert_eq!(shown(four), []);
    assert_eq!(shown(five), [logo]);
    assert_eq!(scene.slide_background(slide), Some(&gradient));
    assert_eq!(
        scene.slide_background(scene.slide(two).unwrap()),
        Some(&Fill::solid(rgb(255, 255, 255)))
    );
    let theme = scene.slide_theme(slide).unwrap();
    assert_eq!(
        theme.colors.get(ThemeColor::Accent1),
        Color::rgb(21, 96, 130)
    );

    let DrawingPlacement::Floating { floating } = &scene.drawing(title).placement else {
        panic!("a floating shape");
    };
    assert_eq!(floating.anchor, FloatAnchor::Section { section: one });
    assert_eq!(floating.z.relative_height, 1);
    assert_eq!(scene.group_children(group), [child]);
    for para in [title_para, child_para, cell_para] {
        assert_eq!(scene.para_section(para), Some(one));
    }
    assert_eq!(scene.para_section(notes_para), None);
    assert_eq!(scene.table_place(table), (frame_story.unwrap(), 0));
    assert_eq!(
        scene
            .drawing(picture)
            .content
            .image_src()
            .map(|src| src.as_str()),
        Some("ppt/media/a.png")
    );
}

#[test]
fn a_sheet_holds_its_print_setup_its_sizes_and_its_cell_styles() {
    let mut s = Source::new(Family::Xlsx);
    let font = s.b.current_defaults().run;
    let row = |n| RowIx::new(n).unwrap();
    let col = |n| ColIx::new(n).unwrap();

    let mut money = SheetStyle::new(font);
    money.number_format = Some("#,##0.00".into());
    money.h = CellHAlign::Right;
    money.wrap = true;
    let mut border = Border::default();
    border.style = BorderStyle::DotDotDash;
    money.borders.bottom = Some(border);
    money.borders.diagonal_up = Some(border);
    money.rotation = CellRotation::Turned {
        angle: CellAngle::new(45).unwrap(),
    };
    let mut alert = money.clone();
    alert.fill = Some(Fill::Pattern {
        pattern: PatternFill::new(
            [0x88, 0x00, 0x22, 0x00, 0x88, 0x00, 0x22, 0x00],
            Paint::new(rgb(255, 0, 0)),
            Paint::default(),
        ),
    });
    let money = s.b.sheet_style(money).unwrap();
    let alert = s.b.sheet_style(alert).unwrap();

    let mut amount = SheetCell::new(
        cell(1, 2),
        CellValue::Number { value: 1234.5 },
        "1,234.50".into(),
    );
    amount.style = Some(money);
    let mut result = ConditionalFormat::default();
    result.style = Some(alert);
    result.bar = Some(DataBar::new(pct(0), pct(75), Paint::new(rgb(99, 142, 198))));
    result.icon = Some(CellIcon::new("3Arrows".into(), 2));
    amount.conditional = Some(Box::new(result));
    let mut label = SheetCell::new(cell(0, 0), CellValue::Text, "".into());
    label.text = CellText::Rich {
        runs: NonEmpty::one(CellRun::new("Net".into(), font)),
    };

    let header = s.b.header().unwrap();
    let mut sheet = SheetSection::default();
    sheet.name = "Report".into();
    sheet.page.scaling = SheetScaling::Fit {
        width: std::num::NonZeroU16::new(1),
        height: None,
    };
    sheet.page.setup = PageSetup::new(
        sheet.page.setup.size(),
        *sheet.page.setup.margins(),
        Orientation::Landscape,
    );
    sheet.page.gridlines = true;
    sheet.page.headers.center.default = Some(header);
    let area = CellRange::new(cell(0, 0), cell(40, 5));
    sheet.print_areas = vec![area];
    sheet.title_rows = Some(Span::new(row(0), row(1)));
    sheet.title_cols = Some(Span::new(col(0), col(0)));
    sheet.row_breaks = Breaks::from_source(vec![row(20)]);
    sheet.col_breaks = Breaks::from_source(vec![col(3)]);
    let chars = ColumnWidth::Chars {
        width: DigitWidths::new(2340),
    };
    let fixed = ColumnWidth::Abs {
        length: Length::points(90),
    };
    let mut hidden = Band::new(Span::new(col(4), col(5)), ColumnWidth::Default);
    hidden.hidden = true;
    sheet.columns = Bands::from_source(vec![
        hidden,
        Band::new(Span::new(col(0), col(1)), chars),
        Band::new(Span::new(col(2), col(2)), fixed),
    ]);
    let tall = RowHeight::Exact {
        length: Length::points(30),
    };
    sheet.rows = Bands::from_source(vec![Band::new(Span::new(row(0), row(0)), tall)]);
    let merged = CellRange::new(cell(0, 0), cell(0, 3));
    sheet.grid = SheetGrid::from_source(vec![amount.clone(), label], vec![merged]);
    let mut floating = Floating::default();
    floating.position.h = HPos::SheetColumn {
        column: col(1),
        by: SignedLength::points(4),
    };
    floating.position.v = VPos::SheetRow {
        row: row(3),
        by: SignedLength::ZERO,
    };
    let picture = Drawing::new(
        DrawingPlacement::Floating { floating },
        points(60, 60),
        DrawingContent::Picture {
            src: "xl/media/logo.png".into(),
        },
    );
    let (picture, _) = s.b.drawing(s.b.body(), picture).unwrap();
    sheet.drawings = vec![picture];
    let section =
        s.b.end_section(Section::new(SectionKind::Sheet { sheet }))
            .unwrap();

    let scene = s.finish();
    assert!(scene.slide(section).is_none());
    let sheet = scene.sheet(section).unwrap();
    assert_eq!(sheet.name, "Report");
    assert_eq!(sheet.page.setup.orientation(), Orientation::Landscape);
    assert_eq!(sheet.page.setup.margins().left, Length::twips(1008));
    assert!(sheet.print_areas[0].contains(cell(1, 2)));
    assert!(sheet.title_rows.unwrap().contains(row(1)));
    assert_eq!(sheet.row_breaks.get(), [row(20)]);
    assert_eq!(sheet.columns.at(col(1)).unwrap().size, chars);
    assert_eq!(sheet.columns.at(col(2)).unwrap().size, fixed);
    assert_eq!(sheet.columns.at(col(3)), None);
    assert!(sheet.columns.at(col(5)).unwrap().hidden);
    assert_eq!(sheet.rows.at(row(0)).unwrap().size, tall);
    assert_eq!(sheet.grid.merges(), [merged]);
    let found = sheet.grid.cell(cell(1, 2)).unwrap();
    assert_eq!(found, &amount);
    let style = scene.sheet_style(found.style.unwrap());
    assert_eq!(style.number_format.as_deref(), Some("#,##0.00"));
    let shown = found.conditional.as_ref().unwrap().style.unwrap();
    assert!(matches!(
        scene.sheet_style(shown).fill,
        Some(Fill::Pattern { .. })
    ));
    let DrawingPlacement::Floating { floating } = &scene.drawing(picture).placement else {
        panic!("a floating picture");
    };
    assert_eq!(floating.anchor, FloatAnchor::Section { section });
}

#[test]
fn a_word_text_box_floats_with_a_tight_wrap_and_holds_a_table_in_vertical_text() {
    let mut s = Source::new(Family::Docx);
    let body = s.b.body();
    let corner = |x, y| Offset::new(SignedLength::points(x), SignedLength::points(y));
    let outline = ShapePath::new(
        points(100, 100),
        vec![
            PathStep::Move { to: corner(0, 0) },
            PathStep::Line { to: corner(100, 0) },
            PathStep::Line {
                to: corner(50, 100),
            },
            PathStep::Close,
        ],
    )
    .unwrap();
    let mut floating = Floating::default();
    floating.position.h = HPos::Align {
        from: HRef::Margin,
        align: HAlign::Right,
    };
    floating.position.v = VPos::Offset {
        from: VRef::Line,
        by: SignedLength::points(-6),
    };
    floating.wrap = Wrap::Tight;
    floating.side = WrapSide::Left;
    floating.outline = Some(outline);
    floating.distance.start = Length::points(9);
    floating.z.relative_height = 251_658_240;
    floating.z.behind_text = true;
    let mut format = TextBoxFormat::default();
    format.writing_mode = WritingMode::VerticalRl;
    format.columns = Columns::Equal {
        count: std::num::NonZeroU16::new(2).unwrap(),
        gap: Length::points(12),
    };
    let drawing = Drawing::new(
        DrawingPlacement::Floating {
            floating: floating.clone(),
        },
        points(120, 240),
        DrawingContent::TextBox { format },
    );
    let (boxed, story) = s.b.drawing(body, drawing).unwrap();
    let story = story.unwrap();
    let run = s.text("縦書き");
    let first = s.para(story, ParaFormat::default(), vec![run]);
    let mut wide = Cell::new(0, 0);
    wide.cols = NonZeroU32::new(2).unwrap();
    let table = Table::new(
        vec![Length::points(50); 2],
        vec![Row::default()],
        vec![wide],
        TableFormat::default(),
    )
    .unwrap();
    let (table, cells) = s.b.table(story, table).unwrap();
    let run = s.text("内側");
    let nested = s.para(cells[0], ParaFormat::default(), vec![run]);
    let runs = vec![s.text("本文"), s.run(RunKind::Drawing { drawing: boxed })];
    let anchor = s.para(body, ParaFormat::default(), runs);

    let mut section = WordSection::default();
    section.writing_mode = WritingMode::VerticalRl;
    let mut grid = LineGrid::default();
    grid.line_pitch = Length::twips(360);
    grid.char_pitch = Some(Length::twips(210));
    grid.char_snap = CharSnap::Cell;
    section.line_grid = Some(grid);
    let section = s.word_section(section);

    let scene = s.finish();
    assert_eq!(scene.text_box_story(boxed), Some(story));
    assert_eq!(
        scene.story(story).items(),
        [Content::Para { para: first }, Content::Table { table }]
    );
    assert_eq!(scene.drawing_anchor(boxed), Some(anchor));
    assert_eq!(scene.para_section(nested), Some(section));
    assert_eq!(
        scene.drawing(boxed).placement,
        DrawingPlacement::Floating {
            floating: floating.clone()
        }
    );
    assert!(floating.is_behind_text());
    let SectionKind::Word { section } = &scene.section(section).kind else {
        panic!("a Word section");
    };
    assert_eq!(section.writing_mode, WritingMode::VerticalRl);
    assert_eq!(section.line_grid, Some(grid));
}

#[test]
fn a_drawing_with_no_wrap_is_behind_the_text_when_its_wrap_says_so() {
    let mut floating = Floating::default();
    assert!(!floating.is_behind_text());
    floating.wrap = Wrap::None { behind: true };
    assert!(floating.is_behind_text());
    floating.wrap = Wrap::None { behind: false };
    assert!(!floating.is_behind_text());
}

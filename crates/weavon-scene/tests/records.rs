//! Builds each record of the crate from outside it, through its public
//! constructor or `Default`, and sets its public fields. A record that a
//! later field breaks for an outside user fails to compile here.

use std::num::{NonZeroU16, NonZeroU32};

use weavon_ast::{Block, Inline, Pandoc};
use weavon_scene::tree::{MetaPath, MetaStep, PandocCell, Slot, TreePath, TreeStep};
use weavon_scene::*;

fn positive(twips: u32) -> PositiveLength {
    PositiveLength::new(Length::twips(twips)).unwrap_or(PositiveLength::MIN)
}

#[test]
fn each_record_builds_from_outside_the_crate() {
    let mut b = SceneBuilder::new(Family::Docx, DocSettings::default(), 1 << 24);
    let mut settings = DocSettings::default();
    settings.track_changes = TrackChanges::All;
    settings.footnotes = NoteSettings::default();

    let font = b.font(FontFace::new("Calibri".into())).unwrap();
    let mut run = RunFormat::default();
    run.fonts = FontSet::default();
    run.fonts.ascii = Some(font);
    run.color = ColorRef::Rgb {
        color: Color::rgb(255, 0, 0),
    };
    run.underline = Some(Underline::default());
    run.lang = LangSet::default();
    let run = b.run_format(run).unwrap();

    let mut para = ParaFormat::default();
    para.tabs = TabStops::from_source(vec![TabStop::new(
        SignedLength::twips(720),
        TabAlign::Start,
    )]);
    para.borders = ParaBorders::default();
    para.borders.top = Some(Border::default());
    para.shading = Some(Shading::default());
    para.space_before = Space::Lines {
        lines: LineHundredths::new(100),
    };
    para.first_line = Indent::Chars {
        chars: CharHundredths::new(-200),
    };
    para.line = LineSpacing::Exact {
        length: positive(240),
    };
    para.outline_level = OutlineLevel::new(1);
    let para = b.para_format(para).unwrap();
    b.defaults(ParaFormat::default(), RunFormat::default())
        .unwrap();

    let level = LevelDef::new("%1.".into(), run, para);
    let def = b
        .list_def(ListDef::new(std::array::from_fn(|_| level.clone())))
        .unwrap();
    let list = b.list(ListInstance::new(def)).unwrap();
    let list_ref = ListRef::new(list, ListLevel::new(0).unwrap_or_default());
    let style = b
        .style(NamedStyle::new(
            "Heading1".into(),
            "heading 1".into(),
            StyleBody::Paragraph {
                para,
                run,
                list: Some(list_ref),
            },
        ))
        .unwrap();
    b.role_style(Role::Heading { level: 1 }, style).unwrap();

    let revision = b
        .revision(Revision::new(RevisionKind::Insert, "A".into()))
        .unwrap();
    let mut comment = Comment::default();
    comment.author = "A".into();
    let (comment, _) = b.comment(comment, None).unwrap();
    let (note, note_story) = b.note(Note::new(NoteKind::Footnote)).unwrap();
    let header = b.header().unwrap();
    let footer = b.footer().unwrap();
    let body = b.body();

    let mut floating = Floating::default();
    floating.position = Position::default();
    floating.position.h = HPos::Pct {
        from: HRef::Page,
        pct: PctThousandths::new(-5000),
    };
    floating.wrap = Wrap::None { behind: true };
    floating.z = ZOrder::default();
    let mut drawing = Drawing::new(
        DrawingPlacement::Floating { floating },
        Extent::new(Length::points(72), Length::points(36)),
        DrawingContent::TextBox {
            format: TextBoxFormat::default(),
        },
    );
    drawing.rotation = Rotation::default();
    drawing.flip = Flip::default();
    let (boxed, _) = b.drawing(body, drawing).unwrap();
    let mut shape = ShapeFormat::default();
    shape.fill = Some(Fill::default());
    shape.line = Some(Line::default());
    let picture = Drawing::new(
        DrawingPlacement::Inline,
        Extent::default(),
        DrawingContent::Picture {
            src: "media/a.png".into(),
        },
    );
    let (image, _) = b.drawing(body, picture).unwrap();

    let mut paragraph = Paragraph::new(para, run);
    paragraph.style = Some(style);
    paragraph.list = Some(ListMark::new(list_ref, "1.".into()));
    paragraph.revision = Some(revision);
    paragraph.runs = vec![
        Run::new(RunKind::Text { text: "Hi".into() }, run),
        Run::new(RunKind::NoteRef { note }, run),
        Run::new(RunKind::Drawing { drawing: boxed }, run),
        Run::new(RunKind::Drawing { drawing: image }, run),
        Run::new(RunKind::CommentRef { comment }, run),
        Run::new(
            RunKind::FieldBegin {
                instruction: "PAGE".into(),
                kind: FieldKind::Page,
            },
            run,
        ),
        Run::new(RunKind::FieldEnd, run),
        Run::new(
            RunKind::HyperlinkStart {
                target: LinkTarget::External { url: "u".into() },
            },
            run,
        ),
        Run::new(RunKind::HyperlinkEnd, run),
        Run::new(
            RunKind::Break {
                kind: BreakKind::Page,
            },
            run,
        ),
        Run::new(
            RunKind::Math {
                display: false,
                omml: "<m:r/>".into(),
            },
            run,
        ),
    ];
    let p = b.para(body, paragraph).unwrap();
    b.para(note_story, Paragraph::new(para, run)).unwrap();
    b.para(header, Paragraph::new(para, run)).unwrap();
    b.para(footer, Paragraph::new(para, run)).unwrap();

    let mut cell = Cell::new(0, 0);
    cell.cols = NonZeroU32::MIN;
    cell.format = CellFormat::default();
    cell.format.margins = Some(Insets::default());
    let mut table_format = TableFormat::default();
    table_format.borders = TableBorders::default();
    table_format.width = Width::Pct {
        pct: Fiftieths::new(5000),
    };
    let mut row = Row::default();
    row.height = RowHeight::AtLeast {
        length: Length::twips(300),
    };
    let table = Table::new(
        vec![Length::twips(2000)],
        vec![row],
        vec![cell],
        table_format,
    )
    .unwrap();
    let (table, _) = b.table(body, table).unwrap();

    let mut section = WordSection::default();
    let mut margins = PageMargins::default();
    margins.top = SignedLength::twips(-720);
    margins.gutter_edge = GutterEdge::Top;
    section.page = PageSetup::new(
        PageSize::new(positive(12_240), positive(15_840)),
        margins,
        Orientation::Portrait,
    );
    section.columns = ColumnLayout::default();
    section.columns.columns = Columns::Equal {
        count: NonZeroU16::MIN,
        gap: Length::twips(720),
    };
    section.headers = HeaderSet::default();
    section.headers.default = Some(header);
    section.numbering = PageNumbering::default();
    section.line_grid = Some(LineGrid::default());
    let _ = Column::new(positive(100), Length::ZERO);
    let _ = SlideSection::default();
    let _ = SheetSection::default();
    b.end_section(Section::new(SectionKind::Word {
        section: Box::new(section),
    }))
    .unwrap();

    b.attach(
        TreePath::top(0),
        Attach::Paras {
            pieces: NonEmpty::one(ParaPiece::new(p, 0..1)),
        },
    )
    .unwrap();
    b.attach(TreePath::top(1), Attach::Table { table }).unwrap();
    b.attach_cell(TreePath::top(1), PandocCell::new(0, 0), 0)
        .unwrap();
    let _ = MetaPath::key("author").step(MetaStep::Block {
        step: TreeStep::new(Slot::Blocks, 0),
    });

    let tree_cell = weavon_ast::Cell {
        content: vec![Block::Plain(vec![])],
        ..Default::default()
    };
    let tree_table = weavon_ast::Table {
        bodies: vec![weavon_ast::TableBody {
            body: vec![weavon_ast::Row {
                attr: Default::default(),
                cells: vec![tree_cell],
            }],
            ..Default::default()
        }],
        ..Default::default()
    };
    let doc = Pandoc {
        meta: Default::default(),
        blocks: vec![
            Block::Para(vec![Inline::Str("Hi".into())]),
            Block::Table(Box::new(tree_table)),
        ],
    };
    let built = b.finish(&doc);
    assert!(built.faults.is_empty(), "{:?}", built.faults);
    assert!(built.warnings.is_empty());
    let scene = built.scene;
    assert_eq!(
        scene
            .style_for(Role::Heading { level: 1 })
            .map(|s| s.id.as_str()),
        Some("Heading1")
    );
    assert!(scene.style_for(Role::Code).is_none());
    assert!(matches!(
        scene.section(scene.first_section()).kind,
        SectionKind::Word { .. }
    ));
}

#[test]
fn the_body_area_follows_the_absolute_margins_and_the_gutter_edge() {
    let mut margins = PageMargins::default();
    margins.top = SignedLength::twips(-1440);
    margins.bottom = SignedLength::twips(1440);
    margins.left = Length::twips(1000);
    margins.right = Length::twips(1000);
    margins.gutter = Length::twips(500);
    margins.gutter_edge = GutterEdge::Top;
    let page = PageSetup::new(
        PageSize::new(positive(12_000), positive(16_000)),
        margins,
        Orientation::Portrait,
    );
    assert_eq!(
        page.body(),
        BodyArea::Fits {
            width: positive(10_000),
            height: positive(16_000 - 1440 - 1440 - 500),
        }
    );
    let mut wide = margins;
    wide.left = Length::twips(6000);
    wide.right = Length::twips(6000);
    let degenerate = PageSetup::new(
        PageSize::new(positive(12_000), positive(16_000)),
        wide,
        Orientation::Portrait,
    );
    assert_eq!(degenerate.body(), BodyArea::Degenerate);
}

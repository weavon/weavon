use std::sync::Arc;

use weavon_ast::{Block, Inline, Pandoc};
use weavon_scene::*;

const WIDTH: u16 = 960;
const HEIGHT: u16 = 540;

struct Deck {
    scene: SceneBuilder,
    face: FontId,
}

fn length(points: u16) -> Length {
    Length::points(points)
}

fn positive(points: u16) -> PositiveLength {
    PositiveLength::new(length(points)).unwrap()
}

fn rgb(hex: u32) -> ColorRef {
    let [_, r, g, b] = hex.to_be_bytes();
    ColorRef::Rgb {
        color: Color::rgb(r, g, b),
    }
}

fn accent(theme: ThemeColor) -> ColorRef {
    ColorRef::Theme {
        theme,
        tint: 255,
        shade: 255,
    }
}

fn fraction(percent: u32) -> Fraction {
    Fraction::new(percent * 1000).unwrap()
}

fn gradient(colors: &[(u32, u32)], path: GradientPath) -> Fill {
    let stops = colors
        .iter()
        .map(|&(at, hex)| GradientStop::new(fraction(at), Paint::new(rgb(hex))))
        .collect();
    Fill::Gradient {
        gradient: Gradient::new(GradientStops::from_source(stops).unwrap(), path),
    }
}

fn linear(degrees: i32) -> GradientPath {
    let mut angle = Rotation::default();
    angle.angle = degrees * 60_000;
    GradientPath::Linear {
        angle,
        scaled: false,
    }
}

fn line(color: u32, width: u16) -> Line {
    let mut line = Line::default();
    line.width = length(width);
    line.paint = Paint::new(rgb(color));
    line
}

fn shape(preset: PrstGeom, fill: Option<Fill>, line: Option<Line>) -> ShapeFormat {
    let mut format = ShapeFormat::default();
    format.geometry = Geometry::preset(preset);
    format.fill = fill;
    format.line = line;
    format
}

fn image_fill(crop: [i32; 4]) -> ImageFill {
    let mut image = ImageFill::new("photo.jpg".into());
    let [left, top, right, bottom] = crop.map(|percent| PctThousandths::new(percent * 1000));
    image.crop = RelativeRect::new(left, top, right, bottom).unwrap();
    image
}

type Place = (i16, i16, u16, u16);

fn drawing((x, y, w, h): Place, content: DrawingContent) -> Drawing {
    let mut floating = Floating::default();
    floating.position.h = HPos::Offset {
        from: HRef::Page,
        by: SignedLength::points(x),
    };
    floating.position.v = VPos::Offset {
        from: VRef::Page,
        by: SignedLength::points(y),
    };
    Drawing::new(
        DrawingPlacement::Floating { floating },
        Extent::new(length(w), length(h)),
        content,
    )
}

fn turned(mut drawing: Drawing, degrees: i32) -> Drawing {
    drawing.rotation.angle = degrees * 60_000;
    drawing
}

fn solid(hex: u32) -> Option<Fill> {
    Some(Fill::solid(rgb(hex)))
}

fn plain(format: ShapeFormat) -> DrawingContent {
    DrawingContent::Shape { format }
}

struct Words {
    size: u16,
    color: u32,
    bold: bool,
    align: Align,
}

const BODY: Words = Words {
    size: 18,
    color: 0x20_30_40,
    bold: false,
    align: Align::Start,
};

impl Deck {
    fn new() -> Self {
        let mut scene = SceneBuilder::new(Family::Pptx, DocSettings::default(), 1 << 26);
        let face = scene.font(FontFace::new("Arial".into())).unwrap();
        Self { scene, face }
    }

    fn add(&mut self, drawing: Drawing) -> DrawingId {
        let body = self.scene.body();
        self.scene.drawing(body, drawing).unwrap().0
    }

    fn run_format(&mut self, words: &Words) -> RunFormatId {
        let mut format = RunFormat::default();
        format.fonts.ascii = Some(self.face);
        format.size = positive(words.size);
        format.color = rgb(words.color);
        format.bold = words.bold;
        self.scene.run_format(format).unwrap()
    }

    fn para(&mut self, story: StoryId, words: &Words, runs: Vec<RunKind>) {
        let run = self.run_format(words);
        let mut format = ParaFormat::default();
        format.align = words.align;
        let format = self.scene.para_format(format).unwrap();
        let mut para = Paragraph::new(format, run);
        para.runs = runs.into_iter().map(|kind| Run::new(kind, run)).collect();
        self.scene.para(story, para).unwrap();
    }

    fn text(&mut self, story: StoryId, words: &Words, text: &str) {
        self.para(story, words, vec![RunKind::Text { text: text.into() }]);
    }

    fn text_box(
        &mut self,
        place: Place,
        edit: impl FnOnce(&mut TextBoxFormat, &mut i32),
    ) -> (DrawingId, StoryId) {
        let mut format = TextBoxFormat::default();
        format.insets.start = length(7);
        format.insets.end = length(7);
        format.insets.top = length(4);
        format.insets.bottom = length(4);
        let mut angle = 0;
        edit(&mut format, &mut angle);
        let body = self.scene.body();
        let text_box = turned(drawing(place, DrawingContent::TextBox { format }), angle);
        let (id, story) = self.scene.drawing(body, text_box).unwrap();
        (id, story.unwrap())
    }

    fn title(&mut self, text: &str) -> DrawingId {
        let body = self.scene.body();
        let mut format = TextBoxFormat::default();
        format.vertical_align = VerticalAlign::Center;
        let mut title = drawing((40, 24, 880, 60), DrawingContent::TextBox { format });
        title.placeholder = Some(Placeholder::new(PlaceholderKind::Title, 0));
        let (id, story) = self.scene.drawing(body, title).unwrap();
        let words = Words {
            size: 32,
            color: 0x1F_4E_79,
            bold: true,
            ..BODY
        };
        self.text(story.unwrap(), &words, text);
        id
    }

    fn slide(&mut self, base: SlideBase, shapes: Vec<DrawingId>, hidden: bool) {
        let mut slide = SlideSection::default();
        slide.size = Some(PageSize::new(positive(WIDTH), positive(HEIGHT)));
        slide.base = base;
        slide.shapes = shapes;
        slide.hidden = hidden;
        let section = Section::new(SectionKind::Slide { slide });
        self.scene.end_section(section).unwrap();
    }

    fn master(&mut self) -> SlideBase {
        let mut colors = [Color::rgb(0, 0, 0); 12];
        colors[ThemeColor::Light1 as usize] = Color::rgb(255, 255, 255);
        colors[ThemeColor::Accent1 as usize] = Color::rgb(0x2E, 0x75, 0xB6);
        colors[ThemeColor::Accent2 as usize] = Color::rgb(0xC5, 0x5A, 0x11);
        let theme = Theme::new("Deck".into(), ThemeColors::new(colors));
        let theme = self.scene.theme(theme).unwrap();
        let band = shape(
            PrstGeom::Rect,
            Some(Fill::solid(accent(ThemeColor::Accent1))),
            None,
        );
        let band = self.add(drawing((0, 512, WIDTH, 28), plain(band)));
        let (number, story) = self.text_box((800, 512, 140, 28), |format, _| {
            format.vertical_align = VerticalAlign::Center;
        });
        let words = Words {
            size: 12,
            color: 0xFF_FF_FF,
            align: Align::End,
            ..BODY
        };
        let field = |instruction: &str, kind| {
            [
                RunKind::FieldBegin {
                    instruction: instruction.into(),
                    kind,
                },
                RunKind::FieldSeparate,
                RunKind::Text { text: "0".into() },
                RunKind::FieldEnd,
            ]
        };
        let mut runs = vec![RunKind::Text {
            text: "Slide ".into(),
        }];
        runs.extend(field("PAGE", FieldKind::Page));
        self.para(story, &words, runs);
        let mut master = SlideMaster::default();
        master.theme = Some(theme);
        master.background = Background::Fill {
            fill: gradient(&[(0, 0xFF_FF_FF), (100, 0xDC_E8_F4)], linear(90)),
        };
        master.shapes = vec![band, number];
        SlideBase::Master {
            master: self.scene.slide_master(master).unwrap(),
        }
    }

    fn shapes_slide(&mut self, base: SlideBase) {
        let radial = GradientPath::Radial {
            form: RadialForm::Circle,
            focus: FocusRect::new(fraction(50), fraction(50), fraction(50), fraction(50)).unwrap(),
        };
        let mut glass = Paint::new(accent(ThemeColor::Accent2));
        glass.opacity = fraction(50);
        let hatch = Fill::Pattern {
            pattern: PatternFill::new(
                [0x11, 0x22, 0x44, 0x88, 0x11, 0x22, 0x44, 0x88],
                Paint::new(rgb(0x38_76_1D)),
                Paint::new(rgb(0xE2_F0_D9)),
            ),
        };
        let mut arrow = line(0x40_40_40, 4);
        arrow.tail = Some(LineEnd::default());
        let mut both = line(0xC0_00_00, 3);
        both.head = Some(LineEnd::default());
        both.tail = Some({
            let mut end = LineEnd::default();
            end.form = ArrowForm::Oval;
            end
        });
        let mut dashed = line(0x7030A0, 3);
        dashed.dashes = vec![Dash::new(
            Scale::new(400_000).unwrap(),
            Scale::new(300_000).unwrap(),
        )];
        let rainbow = [(0, 0xFF_C0_00), (50, 0xE0_40_40), (100, 0x5B_2C_83)];
        let mut ids = vec![self.title("Shapes, fills and lines")];
        for (place, angle, format) in [
            (
                (50, 110, 160, 90),
                0,
                shape(PrstGeom::Rect, solid(0x2E_75_B6), Some(line(0x1F_4E_79, 3))),
            ),
            (
                (240, 110, 160, 90),
                0,
                shape(
                    PrstGeom::RoundRect,
                    Some(gradient(&rainbow, linear(0))),
                    None,
                ),
            ),
            (
                (430, 110, 130, 90),
                0,
                shape(
                    PrstGeom::Ellipse,
                    Some(gradient(&[(0, 0xFF_FF_FF), (100, 0x0A_7A_3B)], radial)),
                    Some(line(0x0A_7A_3B, 1)),
                ),
            ),
            (
                (600, 110, 130, 80),
                30,
                shape(PrstGeom::Rect, Some(hatch), Some(line(0x38_76_1D, 2))),
            ),
            (
                (780, 105, 110, 105),
                0,
                shape(
                    PrstGeom::Star5,
                    solid(0xFF_C0_00),
                    Some(line(0x80_60_00, 1)),
                ),
            ),
            (
                (50, 240, 160, 90),
                0,
                shape(PrstGeom::RightArrow, solid(0xC5_5A_11), None),
            ),
            (
                (240, 240, 130, 90),
                0,
                shape(PrstGeom::Triangle, solid(0x5B_9B_D5), Some(dashed.clone())),
            ),
            (
                (400, 240, 130, 90),
                0,
                shape(PrstGeom::Chevron, solid(0x70_AD_47), None),
            ),
            (
                (560, 240, 120, 90),
                0,
                shape(PrstGeom::Hexagon, solid(0x44_54_6A), None),
            ),
            (
                (620, 270, 120, 90),
                0,
                shape(PrstGeom::Ellipse, Some(Fill::Solid { paint: glass }), None),
            ),
            (
                (780, 240, 110, 90),
                0,
                shape(PrstGeom::Heart, solid(0xE0_20_50), None),
            ),
            (
                (50, 380, 250, 60),
                0,
                shape(PrstGeom::Line, None, Some(arrow)),
            ),
            (
                (340, 410, 200, 0),
                0,
                shape(PrstGeom::Line, None, Some(both)),
            ),
            (
                (580, 380, 300, 0),
                0,
                shape(PrstGeom::Line, None, Some(dashed)),
            ),
        ] {
            ids.push(self.add(turned(drawing(place, plain(format)), angle)));
        }
        let mut group = drawing((580, 400, 300, 90), DrawingContent::Group);
        group.flip.horizontal = true;
        let group = self.add(group);
        for (index, height) in [30, 60, 90].into_iter().enumerate() {
            let bar = shape(PrstGeom::Rect, solid(0x2E_75_B6), None);
            let offset = Extent::new(length(index as u16 * 110), length(90 - height));
            let placement = DrawingPlacement::InGroup { group, offset };
            let extent = Extent::new(length(80), length(height));
            self.add(Drawing::new(placement, extent, plain(bar)));
        }
        ids.push(group);
        self.slide(base, ids, false);
    }

    fn text_slide(&mut self, base: SlideBase) {
        let mut ids = vec![self.title("Text boxes and a table")];
        for (index, (align, name)) in [
            (VerticalAlign::Top, "Text at the top of the box"),
            (VerticalAlign::Center, "Text in the middle of the box"),
            (VerticalAlign::Bottom, "Text at the bottom of the box"),
        ]
        .into_iter()
        .enumerate()
        {
            let place = (40 + 180 * index as i16, 100, 165, 110);
            let (id, story) = self.text_box(place, |format, _| {
                format.vertical_align = align;
                format.shape = shape(
                    PrstGeom::RoundRect,
                    solid(0xFF_FF_FF),
                    Some(line(0x2E_75_B6, 1)),
                );
            });
            let align = [Align::Start, Align::Center, Align::End][index];
            self.text(story, &Words { align, ..BODY }, name);
            ids.push(id);
        }
        let white = Words {
            color: 0xFF_FF_FF,
            bold: true,
            align: Align::Center,
            ..BODY
        };
        for (place, mode, angle, text) in [
            (
                (590, 100, 50, 110),
                WritingMode::TurnedLeft,
                0,
                "Turned left",
            ),
            (
                (660, 100, 50, 110),
                WritingMode::TurnedRight,
                0,
                "Turned right",
            ),
            (
                (740, 125, 170, 50),
                WritingMode::Horizontal,
                -15,
                "Rotated box",
            ),
        ] {
            let (id, story) = self.text_box(place, |format, turn| {
                format.writing_mode = mode;
                format.vertical_align = VerticalAlign::Center;
                format.shape = shape(PrstGeom::Rect, solid(0xC5_5A_11), None);
                *turn = angle;
            });
            self.text(story, &white, text);
            ids.push(id);
        }
        ids.push(self.table());
        let (id, story) = self.text_box((600, 240, 320, 240), |_, _| {});
        self.text(
            story,
            &BODY,
            "A paragraph that is longer than one line continues on the next line of the box.",
        );
        let link = RunKind::HyperlinkStart {
            target: LinkTarget::External {
                url: "https://weavon.org".into(),
            },
        };
        let words = Words {
            color: 0x05_63_C1,
            ..BODY
        };
        let text = RunKind::Text {
            text: "A link to weavon.org".into(),
        };
        self.para(story, &words, vec![link, text, RunKind::HyperlinkEnd]);
        self.text(story, &BODY, "שלום 123 עולם");
        ids.push(id);
        self.slide(base, ids, false);
    }

    fn table(&mut self) -> DrawingId {
        const ROWS: [[&str; 3]; 4] = [
            ["Quarter", "Orders", "Revenue"],
            ["Q1", "1,204", "$48,160"],
            ["Q2", "1,377", "$55,080"],
            ["Total", "2,581", "$103,240"],
        ];
        let (id, story) = self.text_box((40, 240, 520, 200), |format, _| {
            format.insets = Insets::default();
        });
        let mut rows = vec![Row::default(); ROWS.len()];
        rows[0].header = true;
        for row in &mut rows {
            row.height = RowHeight::AtLeast { length: length(40) };
        }
        let mut cells = Vec::new();
        for row in 0..ROWS.len() as u32 {
            for col in 0..3 {
                let mut cell = Cell::new(row, col);
                let mut shading = Shading::default();
                shading.fill = rgb(match row {
                    0 => 0x1F_4E_79,
                    _ if row % 2 == 1 => 0xDE_EA_F6,
                    _ => 0xFF_FF_FF,
                });
                cell.format.shading = Some(shading);
                cell.format.vertical_align = CellAlign::Center;
                cells.push(cell);
            }
        }
        let mut format = TableFormat::default();
        let mut border = Border::default();
        border.width = length(1);
        border.color = rgb(0x1F_4E_79);
        format.borders.top = Some(border);
        format.borders.bottom = Some(border);
        format.borders.start = Some(border);
        format.borders.end = Some(border);
        format.borders.inside_h = Some(border);
        format.borders.inside_v = Some(border);
        format.cell_margins.start = length(7);
        format.cell_margins.end = length(7);
        let grid = vec![length(200), length(140), length(180)];
        let table = Table::new(grid, rows, cells, format).unwrap();
        let (_, stories) = self.scene.table(story, table).unwrap();
        for (index, text) in ROWS.iter().flatten().enumerate() {
            let head = index < 3;
            let words = Words {
                size: 16,
                color: if head { 0xFF_FF_FF } else { BODY.color },
                bold: head || index >= 9,
                align: if index % 3 == 0 {
                    Align::Start
                } else {
                    Align::End
                },
            };
            self.text(stories[index], &words, text);
        }
        id
    }

    fn picture_slide(&mut self, base: SlideBase) {
        let mut ids = vec![self.title("Pictures")];
        let picture = DrawingContent::Picture {
            src: "photo.jpg".into(),
        };
        let filled = |preset, image| {
            let fill = Some(Fill::Image { image });
            plain(shape(preset, fill, Some(line(0x1F_4E_79, 2))))
        };
        let mut tiled = image_fill([0; 4]);
        let mut tile = Tile::default();
        tile.scale_x = Scale::new(20_000).unwrap();
        tile.scale_y = tile.scale_x;
        tiled.fit = ImageFit::Tile { tile };
        for (place, angle, content) in [
            ((40, 110, 200, 150), 0, picture),
            (
                (270, 110, 200, 150),
                0,
                filled(PrstGeom::Rect, image_fill([25, 25, 25, 25])),
            ),
            (
                (500, 110, 200, 150),
                0,
                filled(PrstGeom::Ellipse, image_fill([0; 4])),
            ),
            (
                (740, 120, 160, 120),
                12,
                filled(PrstGeom::RoundRect, image_fill([0; 4])),
            ),
            ((40, 300, 430, 180), 0, filled(PrstGeom::Rect, tiled)),
        ] {
            ids.push(self.add(turned(drawing(place, content), angle)));
        }
        self.slide(base, ids, false);
    }
}

pub(crate) fn deck() -> (Pandoc, Arc<SceneDoc>) {
    let mut deck = Deck::new();
    let base = deck.master();
    deck.shapes_slide(base);
    deck.text_slide(base);
    deck.picture_slide(base);
    let hidden = deck.title("Hidden");
    deck.slide(base, vec![hidden], true);
    let doc = Pandoc {
        meta: Default::default(),
        blocks: vec![Block::Para(vec![Inline::Str("Deck".into())])],
    };
    let built = deck.scene.finish(&doc);
    assert!(built.faults.is_empty() && built.warnings.is_empty());
    (doc, Arc::new(built.scene))
}

#[test]
fn a_modified_document_or_missing_mirror_cannot_reuse_source_slides() {
    let (mut doc, scene) = deck();
    assert!(weavon_typeset::unchanged_scene(&scene, &doc, 1 << 20));
    doc.blocks[0] = Block::Para(vec![Inline::Str("Changed".into())]);
    assert!(!weavon_typeset::unchanged_scene(&scene, &doc, 1 << 20));
    let mut deck = Deck::new();
    deck.slide(SlideBase::None, Vec::new(), true);
    let doc = Pandoc::default();
    let scene = deck.scene.finish(&doc).scene;
    assert!(weavon_typeset::has_scene_sections(&scene));
    assert!(!weavon_typeset::unchanged_scene(&scene, &doc, 1 << 20));
}

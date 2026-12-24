use weavon_scene::{
    Align, Border, Fiftieths, Fill, HAlign, ImageFill, Orientation, PageMargins, PageSetup,
    PageSize, PctThousandths, RelativeRect, SectionStart, ShapeFormat, TableFormat, Width,
};

use super::*;

fn cropped(crop: [i32; 4]) -> DrawingContent {
    let [left, top, right, bottom] = crop.map(|side| PctThousandths::new(side * 1000));
    let mut image = ImageFill::new("logo.png".into());
    image.crop = RelativeRect::new(left, top, right, bottom).unwrap();
    let mut format = ShapeFormat::default();
    format.fill = Some(Fill::Image { image });
    DrawingContent::Shape { format }
}

fn clips(page: &str) -> Vec<(&str, &str)> {
    let lines: Vec<_> = page.lines().collect();
    let clip = |pair: &[&'_ str]| pair[0].ends_with(" re W n") && pair[1].starts_with("q ");
    let pairs = lines.windows(2).filter(|pair| clip(pair));
    pairs.map(|pair| (pair[0], pair[1])).collect()
}

fn add_body_picture(word: &mut Word, drawing: Drawing, align: Align) {
    let body = word.b.body();
    let (drawing, _) = word.b.drawing(body, drawing).unwrap();
    let mut format = ParaFormat::default();
    format.align = align;
    let id = word.add(body, format, vec![RunKind::Drawing { drawing }]);
    let pieces = NonEmpty::one(ParaPiece::new(id, 0..1));
    let path = TreePath::top(u32::try_from(word.blocks.len()).unwrap());
    word.b.attach(path, Attach::Paras { pieces }).unwrap();
    let sides = ["width", "height"].map(|side| (side.into(), "100pt".into()));
    let attr = Attr::new("", vec![], sides.to_vec());
    let image = Inline::image(attr, vec![], Target::new("logo.png", ""));
    word.blocks.push(Block::Para(vec![image]));
}

fn word_with_cropped_pictures(align: Align) -> Word {
    let mut word = Word::new();
    let story = word.b.header().unwrap();
    let drawing = Drawing::new(floating(500, 10), size(40, 60), cropped([20, 0, 0, 25]));
    let (drawing, _) = word.b.drawing(story, drawing).unwrap();
    word.add(story, line_format(), vec![RunKind::Drawing { drawing }]);
    word.section.headers.default = Some(story);
    for crop in [[0, 0, 0, 0], [50, -10, 0, 10]] {
        let picture = Drawing::new(DrawingPlacement::Inline, size(100, 100), cropped(crop));
        add_body_picture(&mut word, picture, align);
    }
    word
}

#[test]
fn a_cropped_word_picture_shows_only_its_part() {
    let logo = png(1, 1, 8, 2, &[0, 0, 0, 255], &[]);
    let mut context = media_context(&[("logo.png", &logo)]);
    let pdf = word_with_cropped_pictures(Align::Center).pdf(&mut context);
    let page = &content_streams(&pdf)[0];
    let header = ("q 500 722 40 60 re W n", "q 50 0 0 80 490 702 cm /Im1 Do Q");
    let body = (
        "q 256 517 100 100 re W n",
        "q 200 0 0 100 156 507 cm /Im1 Do Q",
    );
    assert_eq!(clips(page), [header, body]);
    assert_eq!(pictures(page).len(), 3, "a full picture has no clip");
}

#[test]
fn a_word_picture_has_the_alignment_of_its_paragraph() {
    let logo = png(1, 1, 8, 2, &[0, 0, 0, 255], &[]);
    for (align, clip) in [
        (Align::Start, "q 72 517 100 100 re W n"),
        (Align::Center, "q 256 517 100 100 re W n"),
        (Align::End, "q 440 517 100 100 re W n"),
    ] {
        let mut context = media_context(&[("logo.png", &logo)]);
        let pdf = word_with_cropped_pictures(align).pdf(&mut context);
        let page = &content_streams(&pdf)[0];
        let body = clips(page).last().map(|(clip, _)| *clip);
        assert_eq!(body, Some(clip), "{align:?}");
    }
}

#[test]
fn a_floating_word_picture_has_its_own_horizontal_place() {
    let logo = png(1, 1, 8, 2, &[0, 0, 0, 255], &[]);
    let offset = |from, by| HPos::Offset {
        from,
        by: SignedLength::points(by),
    };
    let right = HPos::Align {
        from: HRef::Margin,
        align: HAlign::Right,
    };
    for (h, left) in [
        (offset(HRef::Column, 200), 272),
        (offset(HRef::Page, 20), 20),
        (offset(HRef::Page, 600), 512),
        (right, 440),
    ] {
        let mut floating = Floating::default();
        floating.position.h = h;
        let place = DrawingPlacement::Floating { floating };
        let content = DrawingContent::Picture {
            src: "logo.png".into(),
        };
        let mut word = Word::new();
        let picture = Drawing::new(place, size(100, 100), content);
        add_body_picture(&mut word, picture, Align::Center);
        let pdf = word.pdf(&mut media_context(&[("logo.png", &logo)]));
        let page = &content_streams(&pdf)[0];
        assert_eq!(pictures(page), [format!("100 0 0 100 {left} 620")], "{h:?}");
    }
}

#[test]
fn a_cropped_picture_stands_upright_in_vertical_lines() {
    let logo = png(1, 1, 8, 2, &[0, 0, 0, 255], &[]);
    let mut context = media_context(&[("logo.png", &logo)]);
    let meta = [("writing-mode", meta_text("vertical-rl"))];
    let pdf = word_with_cropped_pictures(Align::Center).pdf_with(&meta, &mut context);
    let page = &content_streams(&pdf)[0];
    let body = (
        "q 337 346 100 100 re W n",
        "q 200 0 0 100 237 336 cm /Im1 Do Q",
    );
    assert_eq!(clips(page).last(), Some(&body));
}

fn table_edges(grid: &[u16], edit: impl FnOnce(&mut TableFormat)) -> (f64, f64) {
    let mut line = Border::default();
    line.width = Length::points(1);
    let mut cells: Vec<_> = (0..)
        .zip(grid)
        .map(|(col, _)| scene::Cell::new(0, col))
        .collect();
    for cell in &mut cells {
        cell.format.borders.start = Some(line);
        cell.format.borders.end = Some(line);
    }
    let texts = vec![vec![para("cell")]; grid.len()];
    let grid = grid.iter().map(|width| Length::points(*width)).collect();
    let mut format = TableFormat::default();
    edit(&mut format);
    let table = scene::Table::new(grid, vec![scene::Row::default()], cells, format).unwrap();
    let mut word = Word::new();
    let body = word.b.body();
    let (table, stories) = word.b.table(body, table).unwrap();
    let path = TreePath::top(0);
    let source = Attach::Table { table };
    word.b.attach(path.clone(), source).unwrap();
    for (col, story) in (0..).zip(stories) {
        let cell = PandocCell::new(0, col);
        word.b.attach_cell(path.clone(), cell, col).unwrap();
        let place = path.clone().child(Slot::Cell { row: 0, col }, 0);
        word.text(story, line_format(), "cell", place);
    }
    word.blocks.push(table_of(texts, Vec::new()));
    let page = &word.pages()[0];
    let lines = page.lines().filter_map(|line| line.split_once(" w "));
    let mut edges: Vec<f64> = lines
        .map(|(_, line)| line.split(' ').next().unwrap().parse().unwrap())
        .collect();
    edges.sort_by(f64::total_cmp);
    (edges[0], edges[edges.len() - 1])
}

#[test]
fn a_word_table_has_the_place_of_the_source() {
    let narrow = &[100, 100];
    let align = |align| move |format: &mut TableFormat| format.align = align;
    assert_eq!(table_edges(narrow, align(Align::Start)), (72.0, 272.0));
    assert_eq!(table_edges(narrow, align(Align::Center)), (206.0, 406.0));
    assert_eq!(table_edges(narrow, align(Align::End)), (340.0, 540.0));
    let indent = |format: &mut TableFormat| format.indent = SignedLength::points(-10);
    assert_eq!(table_edges(narrow, indent), (62.0, 262.0));
}

#[test]
fn a_word_table_has_the_width_of_the_source_and_stays_on_the_page() {
    let wide = &[250, 250];
    assert_eq!(table_edges(wide, |_| ()), (72.0, 572.0), "over the margin");
    let center = |format: &mut TableFormat| format.align = Align::Center;
    assert_eq!(table_edges(wide, center), (56.0, 556.0));
    assert_eq!(table_edges(&[300, 300], |_| ()), (12.0, 612.0));
    assert_eq!(table_edges(&[400, 400], |_| ()), (0.0, 612.0));
    let percent = |part: u32| {
        let pct = Fiftieths::new(part * 50);
        move |format: &mut TableFormat| format.width = Width::Pct { pct }
    };
    assert_eq!(table_edges(&[50, 150], percent(50)), (72.0, 306.0));
    assert_eq!(table_edges(&[230, 230], percent(100)), (72.0, 532.0));
}

/// Word has a default stop at each multiple of `w:defaultTabStop`.
#[test]
fn a_tab_with_no_tab_stop_in_a_word_header_goes_to_the_default_stop() {
    let mut settings = DocSettings::default();
    settings.default_tab = Length::points(50);
    for (settings, step) in [(DocSettings::default(), 36.0), (settings, 50.0)] {
        let mut word = Word::with(settings);
        let tab = || RunKind::Tab;
        let kinds = vec![tab(), run_text("One"), tab(), tab(), run_text("Two")];
        word.section.headers.default = word.story(true, kinds);
        word.body(line_format(), "Body");
        let page = &word.pages()[0];
        let x = |text: &str| text_xy(page, &format!("({text}) Tj")).unwrap().0;
        assert_eq!((x("One"), x("Two")), (72.0 + step, 72.0 + 3.0 * step));
    }
}

fn page_boxes(pdf: &[u8]) -> Vec<String> {
    let file = text(pdf);
    let boxes = file.split("/MediaBox [").skip(1);
    boxes
        .map(|rest| rest[..rest.find(']').unwrap()].to_owned())
        .collect()
}

fn page_setup(size: [u16; 2], sides: [u16; 2]) -> PageSetup {
    let [width, height] = size.map(|side| PositiveLength::new(Length::points(side)).unwrap());
    let mut margins = PageMargins::default();
    [margins.left, margins.right] = sides.map(Length::points);
    let size = PageSize::new(width, height);
    PageSetup::new(size, margins, Orientation::Portrait)
}

fn core_text(font: &'static str) -> (Vec<String>, f64) {
    let mut word = Word::new();
    word.font = Some(font);
    word.body(ParaFormat::default(), "First");
    word.body(ParaFormat::default(), "Second");
    let pdf = word.pdf(&mut Context::pure());
    let page = &content_streams(&pdf)[0];
    let sizes = page
        .split(" Tf")
        .filter_map(|part| part.split(' ').next_back());
    let line = |text: &str| text_xy(page, &format!("({text}) Tj")).unwrap().1;
    let sizes = sizes.take(2).map(str::to_owned).collect();
    (sizes, line("First") - line("Second"))
}

#[test]
fn a_core_font_takes_the_width_and_the_line_height_of_an_absent_word_font() {
    for (font, size, line) in [
        ("Calibri", "9.15", 12.21),
        ("Times New Roman", "9.1", 11.5),
        ("Cambria", "9.77", 11.72),
        ("Verdana", "11.5", 12.15),
        ("Arial", "10", 11.5),
        ("Courier New", "10", 11.33),
    ] {
        let (sizes, pitch) = core_text(font);
        assert_eq!(sizes, [size; 2], "{font}");
        assert!((pitch - line).abs() < 0.02, "{font}: {pitch}");
    }
}

#[test]
fn each_word_section_has_its_own_page_size_and_side_margins() {
    let mut word = Word::new();
    let sections = [
        ("Portrait", page_setup([612, 792], [72, 72])),
        ("Landscape", page_setup([792, 612], [36, 100])),
        ("Narrow", page_setup([612, 792], [200, 200])),
    ];
    for (index, (text, page)) in sections.into_iter().enumerate() {
        if index > 0 {
            word.end_section();
        }
        word.section.page = page;
        // The new page size starts a new page.
        word.section.start = SectionStart::Continuous;
        word.section.footers.default = word.story(false, vec![run_text("Foot")]);
        word.body(line_format(), text);
        word.body(line_format(), &"word ".repeat(60));
    }
    let pdf = word.pdf(&mut Context::pure());
    assert_eq!(
        page_boxes(&pdf),
        ["0 0 612 792", "0 0 792 612", "0 0 612 792"]
    );
    let shown = content_streams(&pdf);
    let shown = shown.iter().zip(["Portrait", "Landscape", "Narrow"]);
    let places = shown.map(|(page, text)| {
        let (x, y) = text_xy(page, &format!("({text}) Tj")).unwrap();
        let foot = text_xy(page, "(Foot) Tj").unwrap().0;
        (x, foot, y, page.matches("word) Tj").count())
    });
    let expected = [
        (72.0, 72.0, 707.2, 4),
        (36.0, 36.0, 527.2, 3),
        (200.0, 200.0, 707.2, 8),
    ];
    assert_eq!(places.collect::<Vec<_>>(), expected, "text, footer, lines");
}

#[test]
fn an_option_with_the_page_size_of_the_first_word_section_applies_to_each_section() {
    let pages = |meta: &[(&str, MetaValue)]| {
        let mut word = Word::new();
        word.section.page = page_setup([612, 792], [72, 72]);
        word.body(line_format(), "Portrait");
        word.end_section();
        word.section.page = page_setup([792, 612], [72, 72]);
        word.body(line_format(), "Landscape");
        page_boxes(&word.pdf_with(meta, &mut Context::pure()))
    };
    assert_eq!(pages(&[]), ["0 0 612 792", "0 0 792 612"]);
    let letter = [("papersize", meta_text("letter"))];
    assert_eq!(pages(&letter), ["0 0 612 792"; 2]);
}

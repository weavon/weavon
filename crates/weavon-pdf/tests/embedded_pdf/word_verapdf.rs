use std::sync::Arc;

use weavon_pdf::{ComplianceStandard, check_pdf_compliance};
use weavon_scene::tree::{PandocCell, Slot, TreePath};
use weavon_scene::{
    self as scene, Attach, Color, ColorRef, DocSettings, Drawing, DrawingContent, DrawingPlacement,
    Extent, Family, FieldKind, Floating, FontFace, HPos, HRef, Indent, Length, LevelDef,
    LineSpacing, ListDef, ListInstance, ListLevel, ListMark, ListRef, NonEmpty, ParaFormat, ParaId,
    ParaPiece, Paragraph, PositiveLength, PtabAlign, PtabBase, RowHeight, Run, RunFormat, RunKind,
    SceneBuilder, Section, SectionKind, SignedLength, Space, StoryId, TabLeader, VPos, VRef,
    WordSection,
};

use super::*;

#[path = "word_page.rs"]
mod word_page;

fn table_check(pdf: &[u8]) -> (bool, String) {
    let report = check_pdf_compliance(pdf, ComplianceStandard::PdfUa1);
    let check = report
        .checks
        .into_iter()
        .find(|check| check.id == "pdfua.table_regularity");
    let check = check.expect("the table check runs");
    (check.passed, check.message)
}

/// A tree table whose rows have cells of (columns, rows, text).
fn spanned_table(columns: usize, rows: &[&[(i64, i64, &str)]]) -> Block {
    let head = vec![vec![para("H")]; columns];
    let Block::Table(mut table) = table_of(head, Vec::new()) else {
        unreachable!("table_of makes a table");
    };
    table.bodies[0].body = rows
        .iter()
        .map(|cells| Row {
            attr: Attr::default(),
            cells: cells
                .iter()
                .map(|&(col_span, row_span, text)| Cell {
                    attr: Attr::default(),
                    align: Alignment::AlignDefault,
                    row_span,
                    col_span,
                    content: match text {
                        "" => Vec::new(),
                        text => vec![para(text)],
                    },
                })
                .collect(),
        })
        .collect();
    Block::Table(table)
}

/// The rows of the only table of `pdf`: the structure type of each cell and
/// its attributes.
fn tagged_rows(pdf: &[u8]) -> Vec<Vec<String>> {
    let file = text(pdf);
    let body = |id: &str| object_body(&file, id).expect("the object is in the file");
    let kids = |body: &str| -> Vec<String> {
        let from = body.find("/K [").expect("the element has children") + 4;
        let list = &body[from..from + body[from..].find(']').unwrap()];
        list.split(" 0 R").map(|id| id.trim().to_owned()).collect()
    };
    let at = file.find("/S /Table ").expect("the table is in the tree");
    let rows = kids(&file[at..]).into_iter().filter(|id| !id.is_empty());
    rows.map(|row| {
        let cells = kids(&body(&row)).into_iter().filter(|id| !id.is_empty());
        cells
            .map(|cell| {
                let body = body(&cell);
                let tag = &body[body.find("/S /").unwrap() + 4..][..2];
                let spans = body.find("/O /Table").map_or("", |at| &body[at + 9..]);
                format!("{tag}{}", spans.trim_end_matches([' ', '>']))
            })
            .collect()
    })
    .collect()
}

#[test]
fn each_row_of_a_tagged_table_spans_the_same_columns() {
    let head = || vec!["TH /Scope /Column".to_owned(); 3];
    let row = |cells: &[&str]| cells.iter().map(|cell| (*cell).to_owned()).collect();
    type Shape<'a> = (&'a [&'a [(i64, i64, &'a str)]], Vec<Vec<String>>);
    let shapes: [Shape<'_>; 5] = [
        (&[&[(1, 1, "a")]], vec![row(&["TD", "TD /ColSpan 2"])]),
        (
            &[&[(1, 1, ""), (1, 1, "b"), (1, 1, "")]],
            vec![row(&["TD", "TD", "TD"])],
        ),
        (
            &[&[(1, 1, ""), (2, 1, "")], &[(3, 1, "c")]],
            vec![row(&["TD", "TD /ColSpan 2"]), row(&["TD /ColSpan 3"])],
        ),
        (
            &[&[(1, 1, "a"), (1, 2, "b")], &[(1, 1, "c")]],
            vec![row(&["TD", "TD /RowSpan 2", "TD"]), row(&["TD", "TD"])],
        ),
        (
            &[&[(2, 3, "a"), (1, 2, "b")], &[], &[(1, 1, "c")]],
            vec![row(&["TD /ColSpan 2 /RowSpan 2", "TD"]), row(&["TD"])],
        ),
    ];
    for (rows, tagged) in shapes {
        let pdf = render(&doc(&[], vec![spanned_table(3, rows)]));
        check_structure(&pdf);
        let expected: Vec<_> = std::iter::once(head()).chain(tagged).collect();
        assert_eq!(tagged_rows(&pdf), expected, "{rows:?}");
        let (passed, message) = table_check(&pdf);
        assert!(passed, "{rows:?}: {message}");
    }
}

#[test]
fn a_table_in_column_bands_stays_one_table_of_the_structure_tree() {
    let banner = (30, 1, "Banner");
    let row: Vec<_> = (0..30).map(|_| (1, 1, "cell")).collect();
    let pdf = render(&doc(&[], vec![spanned_table(30, &[&[banner], &row])]));
    check_structure(&pdf);
    let rows = tagged_rows(&pdf);
    let cells: Vec<usize> = rows.iter().map(Vec::len).collect();
    assert_eq!(cells, [30, 1, 30], "one row for all the bands");
    let banners = extracted_text(&pdf).matches("Banner").count();
    assert_eq!(banners, 1, "a later band repeats the banner as decoration");
}

/// A PDF whose only structure is a table. Each row has its cells as the
/// entries of the cell element after its `/K` array.
fn table_pdf(groups: &[(&str, &[&[&str]])]) -> Vec<u8> {
    let mut objects = vec![
        "<< /Type /Catalog /Pages 2 0 R /StructTreeRoot 4 0 R >>".to_owned(),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_owned(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 200] >>".to_owned(),
        "<< /Type /StructTreeRoot /ParentTree << /Nums [] >> /K [5 0 R] /RoleMap << /Zeile /TR >> \
         /ClassMap << /wide << /O /Table /ColSpan 2 >> >> >>"
            .to_owned(),
        String::new(),
    ];
    let mut add = |tag: &str, kids: &[usize], more: &str| {
        let kids: Vec<String> = kids.iter().map(|id| format!("{id} 0 R")).collect();
        let kids = kids.join(" ");
        objects.push(format!(
            "<< /Type /StructElem /S /{tag} /K [{kids}] {more} >>"
        ));
        objects.len()
    };
    let mut top = Vec::new();
    for (tag, rows) in groups {
        let rows: Vec<usize> = rows
            .iter()
            .map(|cells| {
                let cells: Vec<usize> = cells.iter().map(|cell| add("TD", &[], cell)).collect();
                add(if tag.is_empty() { "Zeile" } else { "TR" }, &cells, "")
            })
            .collect();
        if tag.is_empty() {
            top.extend(rows);
        } else {
            top.push(add(tag, &rows, ""));
        }
    }
    let table = add("Table", &top, "");
    objects[4] = objects[table - 1].clone();
    let mut pdf = b"%PDF-1.7\n".to_vec();
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        pdf.extend(format!("{} 0 obj\n{object}\nendobj\n", index + 1).bytes());
    }
    let (start, size) = (pdf.len(), objects.len() + 1);
    pdf.extend(format!("xref\n0 {size}\n0000000000 65535 f \n").bytes());
    for offset in offsets {
        pdf.extend(format!("{offset:010} 00000 n \n").bytes());
    }
    pdf.extend(
        format!("trailer << /Size {size} /Root 1 0 R >>\nstartxref\n{start}\n%%EOF\n").bytes(),
    );
    pdf
}

/// The verdicts are those of veraPDF 1.30.4 for the same shapes, from its
/// tests 7.2-15, 7.2-42 and 7.2-43.
#[test]
fn the_table_check_agrees_with_verapdf() {
    const ONE: &str = "";
    const WIDE: &str = "/A << /O /Table /ColSpan 2 >>";
    const TALL: &str = "/A << /O /Table /RowSpan 2 >>";
    const TALLER: &str = "/A [<< /O /Layout >> 0 << /O /Table /RowSpan 3 >> 0]";
    type Rows<'a> = &'a [&'a [&'a str]];
    let regular: [Rows<'_>; 6] = [
        &[&[ONE, ONE], &[ONE, ONE]],
        &[&[ONE, ONE], &[WIDE]],
        &[&[ONE, ONE], &["/C /wide"]],
        &[&[TALL, ONE], &[ONE]],
        &[&[ONE, TALL, ONE], &[ONE, ONE]],
        &[&[TALL, TALL]],
    ];
    for rows in regular {
        let (passed, message) = table_check(&table_pdf(&[("", rows)]));
        assert!(passed, "{rows:?}: {message}");
    }
    let irregular: [(Rows<'_>, &str); 10] = [
        (&[&[ONE, ONE], &[ONE]], "row 2 spans 1 column(s) and not 2"),
        (&[&[ONE], &[ONE, ONE]], "row 2 spans 2 column(s) and not 1"),
        (&[&[ONE, ONE], &[]], "row 2 spans 0 column(s) and not 2"),
        (&[&[TALL, TALL], &[]], "row 2 spans 0 column(s) and not 2"),
        (
            &[&[ONE, ONE], &["/A << /ColSpan 2 >>"]],
            "row 2 spans 1 column(s) and not 2",
        ),
        (
            &[&[ONE, ONE], &["/A << /O /Table /ColSpan 2.0 >>"]],
            "row 2 spans 1 column(s) and not 2",
        ),
        (
            &[&[ONE, ONE], &["/A << /O /Table /ColSpan -2 >>", ONE]],
            "row 2 spans 1 column(s) and not 2",
        ),
        (
            &[&[ONE, ONE, TALL], &[ONE]],
            "row 2 spans 2 column(s) and not 3",
        ),
        (
            &[&[ONE, TALL, ONE], &[WIDE]],
            "row 2 has cells that intersect",
        ),
        (
            &[&[TALLER, ONE], &[ONE]],
            "has a cell that spans rows after the last row",
        ),
    ];
    for (rows, issue) in irregular {
        let (passed, message) = table_check(&table_pdf(&[("", rows)]));
        assert!(!passed && message.contains(issue), "{rows:?}: {message}");
    }
    let head: Rows<'_> = &[&[TALL, ONE]];
    let groups = |body| table_check(&table_pdf(&[("THead", head), ("TBody", body)])).0;
    assert!(groups(&[&[ONE]]), "a cell can span rows of the next group");
    assert!(!groups(&[&[ONE, ONE]]));
}

/// A Word document with Letter pages, one-inch margins and 10 pt text in
/// lines of 20 pt.
struct Word {
    b: SceneBuilder,
    section: WordSection,
    blocks: Vec<Block>,
    /// The font of the next paragraphs.
    font: Option<&'static str>,
}

fn line_format() -> ParaFormat {
    let mut format = ParaFormat::default();
    format.line = LineSpacing::Exact {
        length: PositiveLength::new(Length::points(20)).unwrap(),
    };
    format
}

const CELL: Slot = Slot::Cell { row: 0, col: 0 };

fn run_text(text: &str) -> RunKind {
    RunKind::Text { text: text.into() }
}

impl Word {
    fn new() -> Self {
        Self::with(DocSettings::default())
    }

    fn with(settings: DocSettings) -> Self {
        Self {
            b: SceneBuilder::new(Family::Docx, settings, 1 << 24),
            section: WordSection::default(),
            blocks: Vec::new(),
            font: None,
        }
    }

    fn add(&mut self, story: StoryId, format: ParaFormat, kinds: Vec<RunKind>) -> ParaId {
        self.add_item(story, format, kinds, None)
    }

    fn add_item(
        &mut self,
        story: StoryId,
        format: ParaFormat,
        kinds: Vec<RunKind>,
        label: Option<&str>,
    ) -> ParaId {
        let mut run = RunFormat::default();
        run.size = PositiveLength::new(Length::points(10)).unwrap();
        if let Some(font) = self.font {
            run.fonts.ascii = Some(self.b.font(FontFace::new(font.into())).unwrap());
        }
        let run = self.b.run_format(run).unwrap();
        let format = self.b.para_format(format).unwrap();
        let mut para = Paragraph::new(format, run);
        para.runs = kinds.into_iter().map(|kind| Run::new(kind, run)).collect();
        para.list = label.map(|label| {
            let levels = [(); 9].map(|_| LevelDef::new("".into(), run, format));
            let def = self.b.list_def(ListDef::new(levels)).unwrap();
            let list = self.b.list(ListInstance::new(def)).unwrap();
            let level = ListLevel::new(0).unwrap();
            ListMark::new(ListRef::new(list, level), label.into())
        });
        self.b.para(story, para).unwrap()
    }

    fn text(&mut self, story: StoryId, format: ParaFormat, text: &str, path: TreePath) {
        let id = self.add(story, format, vec![run_text(text)]);
        let pieces = NonEmpty::one(ParaPiece::new(id, 0..1));
        self.b.attach(path, Attach::Paras { pieces }).unwrap();
    }

    fn body(&mut self, format: ParaFormat, text: &str) {
        let path = TreePath::top(self.blocks.len() as u32);
        let body = self.b.body();
        self.text(body, format, text, path);
        self.blocks.push(para(text));
    }

    /// Adds a table with one column. A row has the paragraphs of its cell. An
    /// empty paragraph is not in the tree.
    fn table(&mut self, rows: &[(scene::Row, &[&str])]) {
        let path = TreePath::top(self.blocks.len() as u32);
        let cells = (0..rows.len()).map(|row| scene::Cell::new(row as u32, 0));
        let format = scene::TableFormat::default();
        let grid = vec![Length::points(300)];
        let kinds = rows.iter().map(|(row, _)| *row).collect();
        let table = scene::Table::new(grid, kinds, cells.collect(), format).unwrap();
        let body = self.b.body();
        let (table, stories) = self.b.table(body, table).unwrap();
        self.b
            .attach(path.clone(), Attach::Table { table })
            .unwrap();
        let mut tree = Vec::new();
        for (row, (story, (_, texts))) in (0..).zip(stories.into_iter().zip(rows)) {
            let cell = PandocCell::new(row, 0);
            self.b.attach_cell(path.clone(), cell, row).unwrap();
            let mut content = Vec::new();
            for text in *texts {
                if text.is_empty() {
                    self.add(story, line_format(), Vec::new());
                    continue;
                }
                let slot = Slot::Cell { row, col: 0 };
                let path = path.clone().child(slot, content.len() as u32);
                self.text(story, line_format(), text, path);
                content.push(para(text));
            }
            tree.push(vec![content]);
        }
        let head = tree.remove(0);
        self.blocks.push(table_of(head, tree));
    }

    /// Adds the source of a table with one cell. Returns the story of the
    /// cell and the path of the table.
    fn one_cell(&mut self) -> (StoryId, TreePath) {
        let path = TreePath::top(self.blocks.len() as u32);
        let grid = vec![Length::points(200)];
        let cells = vec![scene::Cell::new(0, 0)];
        let format = scene::TableFormat::default();
        let table = scene::Table::new(grid, vec![row_of(|_| ())], cells, format).unwrap();
        let body = self.b.body();
        let (table, stories) = self.b.table(body, table).unwrap();
        let source = Attach::Table { table };
        self.b.attach(path.clone(), source).unwrap();
        let cell = PandocCell::new(0, 0);
        self.b.attach_cell(path.clone(), cell, 0).unwrap();
        (stories[0], path)
    }

    fn list(&mut self, story: StoryId, path: TreePath, items: &[(&str, &str)]) -> Block {
        let items = (0..).zip(items).map(|(item, (label, text))| {
            let kinds = vec![run_text(text)];
            let id = self.add_item(story, indented(40, -15), kinds, Some(label));
            let pieces = NonEmpty::one(ParaPiece::new(id, 0..1));
            let place = path.clone().child(Slot::Item { item }, 0);
            self.b.attach(place, Attach::Paras { pieces }).unwrap();
            vec![para(text)]
        });
        Block::BulletList(items.collect())
    }

    /// Adds a header or a footer with one paragraph.
    fn story(&mut self, header: bool, kinds: Vec<RunKind>) -> Option<StoryId> {
        let story = if header {
            self.b.header()
        } else {
            self.b.footer()
        };
        let story = story.unwrap();
        self.add(story, line_format(), kinds);
        Some(story)
    }

    fn end_section(&mut self) {
        let section = Box::new(self.section.clone());
        let section = Section::new(SectionKind::Word { section });
        self.b.end_section(section).unwrap();
    }

    fn pdf(self, context: &mut Context) -> Vec<u8> {
        self.pdf_with(&[], context)
    }

    fn pdf_with(mut self, meta: &[(&str, MetaValue)], context: &mut Context) -> Vec<u8> {
        self.end_section();
        let reader_doc = doc(meta, self.blocks);
        context.set_compat_mode(CompatMode::Native);
        context.scene = Some(Arc::new(self.b.finish(&reader_doc).scene));
        let pdf = write_embedded_pdf(&reader_doc, &EmbeddedPdfOptions::default(), context);
        let pdf = pdf.unwrap();
        check_structure(&pdf);
        let (passed, message) = table_check(&pdf);
        assert!(passed, "{message}");
        pdf
    }

    fn pages(self) -> Vec<String> {
        content_streams(&self.pdf(&mut Context::pure()))
    }
}

fn row_of(edit: impl FnOnce(&mut scene::Row)) -> scene::Row {
    let mut row = scene::Row::default();
    edit(&mut row);
    row
}

fn y_of(page: &str, needle: &str) -> f64 {
    let place = text_xy(page, &format!("({needle}) Tj"));
    place.unwrap_or_else(|| panic!("{needle} is on the page")).1
}

fn assert_drop(page: &str, from: &str, to: &str, expected: f64) {
    let drop = y_of(page, from) - y_of(page, to);
    assert!((drop - expected).abs() < 0.02, "{from} to {to}: {drop}");
}

/// The number of pages that show `needle`.
fn shown_on(pages: &[String], needle: &str) -> usize {
    let needle = format!("({needle}) Tj");
    pages.iter().filter(|page| page.contains(&needle)).count()
}

#[test]
fn a_word_table_with_no_lines_or_fills_shows_none() {
    let mut word = Word::new();
    word.table(&[
        (row_of(|row| row.header = true), &["Head"]),
        (row_of(|_| ()), &["Cell"]),
    ]);
    let pages = word.pages();
    assert!(!pages[0].contains(" RG "), "no line");
    assert!(!pages[0].contains(" re f"), "no fill");
    let font = |needle: &str| {
        let at = pages[0].find(&format!("({needle}) Tj")).unwrap();
        let text = &pages[0][..at];
        text[text.rfind('/').unwrap()..]
            .split(' ')
            .next()
            .map(str::to_owned)
    };
    assert_eq!(font("Head"), font("Cell"), "no bold head");
}

#[test]
fn only_a_header_row_of_word_repeats_on_each_page() {
    let shown = |header| {
        let mut word = Word::new();
        let texts: Vec<String> = (0..60).map(|row| format!("Row{row}")).collect();
        let texts: Vec<[&str; 1]> = texts.iter().map(|text| [text.as_str()]).collect();
        let mut rows: Vec<(scene::Row, &[&str])> =
            vec![(row_of(|row| row.header = header), &["Head"])];
        rows.extend(texts.iter().map(|text| (row_of(|_| ()), text.as_slice())));
        word.table(&rows);
        let pages = word.pages();
        assert_eq!((pages.len(), shown_on(&pages, "Row59")), (2, 1));
        shown_on(&pages, "Head")
    };
    assert_eq!((shown(true), shown(false)), (2, 1));
}

#[test]
fn the_empty_paragraphs_of_a_word_cell_keep_their_lines() {
    let mut word = Word::new();
    word.table(&[
        (row_of(|_| ()), &["", "First", "", "", "Second", ""]),
        (row_of(|_| ()), &[""]),
        (row_of(|_| ()), &["Third"]),
    ]);
    word.body(line_format(), "After");
    let page = &word.pages()[0];
    assert_drop(page, "First", "Second", 60.0);
    assert_drop(page, "Second", "Third", 60.0);
    assert_drop(page, "Third", "After", 20.0);
}

#[test]
fn a_merged_word_cell_hides_the_empty_paragraphs_of_its_lower_rows() {
    let mut word = Word::new();
    let mut tall = scene::Cell::new(1, 0);
    tall.rows = 3.try_into().unwrap();
    let mut cells = vec![scene::Cell::new(0, 0), scene::Cell::new(0, 1), tall];
    cells.extend((1..4).map(|row| scene::Cell::new(row, 1)));
    let texts = ["H", "H", "Tall", "One", "Two", "Three"];
    let grid = vec![Length::points(100); 2];
    let rows = vec![scene::Row::default(); 4];
    let table = scene::Table::new(grid, rows, cells, scene::TableFormat::default()).unwrap();
    let body = word.b.body();
    let (table, stories) = word.b.table(body, table).unwrap();
    let path = TreePath::top(0);
    let source = Attach::Table { table };
    word.b.attach(path.clone(), source).unwrap();
    let places = [(0, 0), (0, 1), (1, 0), (1, 1), (2, 0), (3, 0)];
    for (index, (row, col)) in (0..).zip(places) {
        let cell = PandocCell::new(row, col);
        word.b.attach_cell(path.clone(), cell, index).unwrap();
        let place = path.clone().child(Slot::Cell { row, col }, 0);
        let (story, text) = (stories[index as usize], texts[index as usize]);
        word.text(story, line_format(), text, place);
    }
    for _ in 0..2 {
        word.add(stories[2], line_format(), Vec::new());
    }
    let rows: [&[_]; 3] = [
        &[(1, 3, "Tall"), (1, 1, "One")],
        &[(1, 1, "Two")],
        &[(1, 1, "Three")],
    ];
    word.blocks.push(spanned_table(2, &rows));
    let page = &word.pages()[0];
    assert_drop(page, "Tall", "One", 0.0);
    assert_drop(page, "One", "Two", 20.0);
    assert_drop(page, "Two", "Three", 20.0);
}

fn indented(start: i16, first: i16) -> ParaFormat {
    let mut format = line_format();
    let abs = |points| Indent::Abs {
        length: SignedLength::points(points),
    };
    (format.start, format.first_line) = (abs(start), abs(first));
    format
}

#[test]
fn the_lists_and_indents_of_a_word_cell_keep_their_format() {
    let mut word = Word::new();
    let (cell, at) = word.one_cell();
    word.text(cell, line_format(), "Plain", at.clone().child(CELL, 0));
    let quote = at.clone().child(CELL, 1).child(Slot::Blocks, 0);
    word.text(cell, indented(30, 0), "Indented", quote);
    let long = "Item with a text that needs more than one line of its cell";
    let list = word.list(cell, at.child(CELL, 2), &[("x", "Short"), ("y", long)]);
    let content = vec![
        para("Plain"),
        Block::BlockQuote(vec![para("Indented")]),
        list,
    ];
    word.blocks.push(table_of(vec![content], Vec::new()));
    let page = &word.pages()[0];
    let xy = |text: &str| text_xy(page, &format!("({text}")).unwrap();
    let (x, y) = xy("Plain");
    assert_eq!(xy("Indented"), (x + 30.0, y - 20.0));
    assert_eq!(xy("x"), (x + 25.0, y - 40.0));
    assert_eq!(xy("Short"), (x + 40.0, y - 40.0));
    assert_eq!(xy("y"), (x + 25.0, y - 60.0));
    assert_eq!(xy("Item"), (x + 40.0, y - 60.0));
    let lines = page.matches(" Tj").count();
    assert!(lines > 6, "the long item has more than one line");
}

#[test]
fn a_list_label_of_a_word_cell_stays_on_the_page_of_its_text() {
    let mut word = Word::new();
    for _ in 0..20 {
        word.body(line_format(), "Above");
    }
    let (cell, at) = word.one_cell();
    let texts: Vec<[String; 2]> = (0..20)
        .map(|item| [format!("n{item}"), format!("Item{item}")])
        .collect();
    let items: Vec<(&str, &str)> = texts
        .iter()
        .map(|[label, text]| (label.as_str(), text.as_str()))
        .collect();
    let list = word.list(cell, at.child(CELL, 0), &items);
    word.blocks.push(table_of(vec![vec![list]], Vec::new()));
    let pages = word.pages();
    assert_eq!(pages.len(), 2);
    for (label, text) in items {
        let page = pages.iter().find(|page| page.contains(&format!("({text}")));
        assert!(page.unwrap().contains(&format!("({label}")), "{label}");
    }
}

#[test]
fn a_word_row_takes_its_height_from_the_source() {
    let height = |height| row_of(|row| row.height = height);
    let least = |points| RowHeight::AtLeast {
        length: Length::points(points),
    };
    let exact = RowHeight::Exact {
        length: Length::points(30),
    };
    let mut word = Word::new();
    word.table(&[
        (height(least(50)), &["One"]),
        (height(least(10)), &["Two"]),
        (height(exact), &["Three", "Cut", "Off"]),
        (height(RowHeight::Auto), &["Four"]),
    ]);
    let page = &word.pages()[0];
    assert_drop(page, "One", "Two", 50.0);
    assert_drop(page, "Two", "Three", 20.0);
    assert_drop(page, "Three", "Four", 30.0);
}

#[test]
fn contextual_spacing_drops_the_space_between_paragraphs_of_one_style() {
    let mut word = Word::new();
    let spaced = |contextual| {
        let mut format = line_format();
        format.space_after = Space::Abs {
            length: Length::points(12),
        };
        format.contextual_spacing = contextual;
        format
    };
    word.body(spaced(true), "One");
    word.body(spaced(true), "Two");
    word.body(spaced(false), "Three");
    word.body(spaced(false), "Four");
    let page = &word.pages()[0];
    assert_drop(page, "One", "Two", 20.0);
    assert_drop(page, "Three", "Four", 32.0);
}

#[test]
fn a_high_word_row_splits_unless_the_source_keeps_it_together() {
    let texts: Vec<String> = (0..20).map(|line| format!("Line{line}")).collect();
    let texts: Vec<&str> = texts.iter().map(String::as_str).collect();
    let first_page = |cant_split| {
        let mut word = Word::new();
        for _ in 0..20 {
            word.body(line_format(), "Above");
        }
        word.table(&[(row_of(|row| row.cant_split = cant_split), &texts)]);
        let pages = word.pages();
        assert_eq!(pages.len(), 2);
        let on_first = |text: &&&str| shown_on(&pages[..1], text) == 1;
        texts.iter().filter(on_first).count()
    };
    assert_eq!(first_page(false), 12, "the rest of the page has 12 lines");
    assert_eq!(first_page(true), 0, "the row starts on the next page");
}

#[test]
fn the_foot_of_a_table_repeats_on_each_page() {
    let rows = (0..90).map(|row| vec![vec![para(&format!("Row{row}"))]]);
    let table = table_of(vec![vec![para("Head")]], rows.collect());
    let Block::Table(mut table) = table else {
        unreachable!("table_of makes a table");
    };
    let foot = table_of(vec![vec![para("Foot")]], Vec::new());
    let Block::Table(foot) = foot else {
        unreachable!("table_of makes a table");
    };
    table.foot.rows = foot.head.rows;
    let pdf = render(&doc(&[], vec![Block::Table(table)]));
    check_structure(&pdf);
    let pages = content_streams(&pdf);
    assert!(pages.len() > 2);
    assert_eq!(shown_on(&pages, "Foot"), pages.len());
    for page in &pages {
        let rows = page.match_indices("(Row").map(|(at, _)| {
            let row = &page[at + 1..at + 1 + page[at + 1..].find(')').unwrap()];
            y_of(page, row)
        });
        let lowest = rows.fold(f64::INFINITY, f64::min);
        assert!(y_of(page, "Foot") < lowest, "the foot is below the rows");
    }
    let read = extracted_text(&pdf);
    assert_eq!(read.matches("Foot").count(), 1, "one foot in the structure");
}

fn field(kind: FieldKind, instruction: &str) -> [RunKind; 4] {
    let instruction = instruction.into();
    [
        RunKind::FieldBegin { instruction, kind },
        RunKind::FieldSeparate,
        run_text("cached"),
        RunKind::FieldEnd,
    ]
}

#[test]
fn each_page_shows_the_word_header_of_its_section_and_parity() {
    let mut settings = DocSettings::default();
    settings.even_and_odd_headers = true;
    let mut word = Word::with(settings);
    let page_break = || {
        let mut format = line_format();
        format.page_break_before = true;
        format
    };
    word.section.headers.default = word.story(true, vec![run_text("Odd")]);
    word.section.headers.even = word.story(true, vec![run_text("Even")]);
    word.section.headers.first = word.story(true, vec![run_text("First")]);
    word.section.title_page = true;
    let mut footer = field(FieldKind::Page, "PAGE").to_vec();
    footer.push(run_text("of"));
    footer.extend(field(FieldKind::NumPages, "NUMPAGES"));
    word.section.footers.default = word.story(false, footer.clone());
    word.section.footers.even = word.section.footers.default;
    word.body(line_format(), "A");
    word.body(page_break(), "B");
    word.body(page_break(), "C");
    word.end_section();
    word.section.headers.default = word.story(true, vec![run_text("Second")]);
    word.section.title_page = false;
    word.section.numbering.start = Some(7);
    word.body(line_format(), "D");
    let pages = word.pages();
    let headers = ["First", "Even", "Odd", "Second"];
    assert_eq!(pages.len(), headers.len());
    for (page, header) in pages.iter().zip(headers) {
        let shown: Vec<&str> = headers
            .into_iter()
            .filter(|text| page.contains(&format!("({text}) Tj")))
            .collect();
        assert_eq!(shown, [header]);
        assert!(y_of(page, header) > 720.0, "above the body");
        assert!(page.contains("/Artifact <</Type /Pagination /Subtype /Header>>"));
    }
    assert!(!pages[0].contains("of4) Tj"), "a first page with no footer");
    assert!(pages[1].contains("(2of4) Tj") && pages[2].contains("(3of4) Tj"));
    assert!(
        pages[3].contains("(7of4) Tj"),
        "the section sets its number"
    );
}

fn picture_of(src: &str) -> DrawingContent {
    DrawingContent::Picture { src: src.into() }
}

fn size(width: u16, height: u16) -> Extent {
    Extent::new(Length::points(width), Length::points(height))
}

/// A drawing at a place on the page.
fn floating(left: i16, top: i16) -> DrawingPlacement {
    let mut floating = Floating::default();
    floating.position.h = HPos::Offset {
        from: HRef::Page,
        by: SignedLength::points(left),
    };
    floating.position.v = VPos::Offset {
        from: VRef::Page,
        by: SignedLength::points(top),
    };
    DrawingPlacement::Floating { floating }
}

/// The places of the pictures of `page`.
fn pictures(page: &str) -> Vec<&str> {
    let lines = page.lines().filter_map(|line| line.strip_prefix("q "));
    let places = lines.filter_map(|line| line.split_once(" cm /"));
    places.map(|(place, _)| place).collect()
}

#[test]
fn a_tab_to_a_place_before_the_text_of_a_word_footer_starts_a_new_line() {
    let tab = |align| RunKind::PositionalTab {
        align,
        relative_to: PtabBase::Margin,
        leader: TabLeader::None,
    };
    let mut word = Word::new();
    let kinds = vec![
        run_text("Start"),
        tab(PtabAlign::Right),
        run_text("End"),
        tab(PtabAlign::Left),
        run_text("Below"),
    ];
    word.section.footers.default = word.story(false, kinds);
    word.body(line_format(), "Body");
    let page = &word.pages()[0];
    let xy = |text: &str| text_xy(page, &format!("({text}) Tj")).unwrap();
    let (x, y) = xy("Start");
    assert!(xy("End").0 > 500.0 && xy("End").1 == y);
    assert_eq!(xy("Below"), (x, y - 20.0));
}

/// Adds a table with one row to `story`, with a text in each cell.
fn story_table(
    word: &mut Word,
    story: StoryId,
    grid: &[u16],
    width: scene::Width,
    border: Option<scene::Border>,
) {
    let grid = grid.iter().map(|width| Length::points(*width)).collect();
    let mut cells = vec![scene::Cell::new(0, 0), scene::Cell::new(0, 1)];
    cells[0].format.borders.bottom = border;
    let mut format = scene::TableFormat::default();
    format.width = width;
    let table = scene::Table::new(grid, vec![row_of(|_| ())], cells, format).unwrap();
    let (_, stories) = word.b.table(story, table).unwrap();
    for (story, text) in stories.into_iter().zip(["Left", "Right"]) {
        word.add(story, line_format(), vec![run_text(text)]);
    }
}

#[test]
fn a_word_header_draws_its_tables_and_pictures() {
    let mut word = Word::new();
    let story = word.b.header().unwrap();
    let mut line = scene::Border::default();
    line.width = Length::points(1);
    line.color = ColorRef::Rgb {
        color: Color::rgb(255, 0, 0),
    };
    story_table(
        &mut word,
        story,
        &[100, 200],
        scene::Width::Auto,
        Some(line),
    );
    let places = [DrawingPlacement::Inline, floating(500, 10)];
    let kinds = places.map(|place| {
        let picture = Drawing::new(place, size(40, 60), picture_of("logo.png"));
        let (drawing, _) = word.b.drawing(story, picture).unwrap();
        RunKind::Drawing { drawing }
    });
    word.add(story, ParaFormat::default(), kinds.to_vec());
    word.section.headers.default = Some(story);
    word.body(line_format(), "Body");
    let logo = png(1, 1, 8, 2, &[0, 0, 0, 255], &[]);
    let pdf = word.pdf(&mut media_context(&[("logo.png", &logo)]));
    assert_eq!(image_objects(&pdf).len(), 1, "one image for both pictures");
    let page = &content_streams(&pdf)[0];
    let (left, y) = text_xy(page, "(Left) Tj").unwrap();
    let (right, right_y) = text_xy(page, "(Right) Tj").unwrap();
    assert_eq!((right - left, right_y), (100.0, y), "the grid of the table");
    assert!(page.contains("1 0 0 RG 1 w "), "the border of the cell");
    let pictures = pictures(page);
    assert_eq!(pictures.len(), 2);
    assert!(pictures.contains(&"40 0 0 60 500 722"), "{pictures:?}");
    let header = 36.0 + 20.0 + 60.0;
    assert!(y_of(page, "Body") < 792.0 - header, "the body is below");
}

#[test]
fn a_word_header_group_and_a_watermark_take_no_space_from_the_body() {
    let mut word = Word::new();
    let story = word.b.header().unwrap();
    let group = Drawing::new(floating(100, 50), size(200, 100), DrawingContent::Group);
    let (group, _) = word.b.drawing(story, group).unwrap();
    let part = |left, top| DrawingPlacement::InGroup {
        group,
        offset: size(left, top),
    };
    let text_box = DrawingContent::TextBox {
        format: scene::TextBoxFormat::default(),
    };
    let mut add = |place, extent, content| {
        let drawing = Drawing::new(place, extent, content);
        word.b.drawing(story, drawing).unwrap()
    };
    let (logo, _) = add(part(10, 5), size(40, 30), picture_of("logo.png"));
    let (label, text) = add(part(60, 5), size(90, 30), text_box);
    let watermark = picture_of("logo.png");
    let (watermark, _) = add(DrawingPlacement::Inline, size(300, 400), watermark);
    word.add(text.unwrap(), line_format(), vec![run_text("Label")]);
    let kinds = [group, logo, label, watermark].map(|drawing| RunKind::Drawing { drawing });
    word.add(story, line_format(), kinds.to_vec());
    word.section.headers.default = Some(story);
    word.body(line_format(), "Body");
    let logo = png(1, 1, 8, 2, &[0, 0, 0, 255], &[]);
    let pdf = word.pdf(&mut media_context(&[("logo.png", &logo)]));
    let page = &content_streams(&pdf)[0];
    assert_eq!(page.matches("(Label) Tj").count(), 1);
    assert_eq!(text_xy(page, "(Label) Tj").unwrap().0, 160.0);
    let centre = "300 0 0 400 156 196";
    assert_eq!(pictures(page), ["40 0 0 30 110 707", centre]);
    let mut plain = Word::new();
    plain.body(line_format(), "Body");
    assert_eq!(y_of(page, "Body"), y_of(&plain.pages()[0], "Body"));
}

#[test]
fn a_word_header_table_with_no_width_fits_the_text_column() {
    let step = |grid: &[u16], width: scene::Width| {
        let mut word = Word::new();
        let story = word.b.header().unwrap();
        story_table(&mut word, story, grid, width, None);
        word.section.headers.default = Some(story);
        word.body(line_format(), "Body");
        let page = &word.pages()[0];
        let left = |needle| text_xy(page, needle).unwrap().0;
        left("(Right) Tj") - left("(Left) Tj")
    };
    let half = (612.0 - 144.0) / 2.0;
    assert_eq!(step(&[0, 0], scene::Width::Auto), half, "no grid");
    assert_eq!(step(&[300, 300], scene::Width::Auto), half);
    assert_eq!(step(&[100, 100], scene::Width::Auto), 100.0);
    let length = Length::points(600);
    assert_eq!(step(&[300, 300], scene::Width::Abs { length }), 300.0);
}

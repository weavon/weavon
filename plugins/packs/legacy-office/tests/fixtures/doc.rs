use super::{MIN_STREAM, cfb, le16, le32, utf16};

pub(crate) const BOLD: u16 = 0x0835;
pub(crate) const ITALIC: u16 = 0x0836;
pub(crate) const DELETED: u16 = 0x0800;
const HIDDEN: u16 = 0x083C;
pub(crate) const SPECIAL: u16 = 0x0855;
pub(crate) const IN_TABLE: u16 = 0x2416;
pub(crate) const ROW_END: u16 = 0x2417;
pub(crate) const INNER_CELL: u16 = 0x244B;
pub(crate) const INNER_ROW_END: u16 = 0x244C;
pub(crate) const LIST_LEVEL: u16 = 0x260A;
const SCRIPT: u16 = 0x2A48;
const HEADER_ROW: u16 = 0x3404;
pub(crate) const LIST: u16 = 0x460B;
const CHARACTER_STYLE: u16 = 0x4A30;
pub(crate) const MORE_SPRMS: u16 = 0x6646;
pub(crate) const TABLE_DEPTH: u16 = 0x6649;
const SYMBOL: u16 = 0x6A09;
pub(crate) const TABLE_DEFINITION: u16 = 0xD608;

pub(crate) const NORMAL: u16 = 0;
pub(crate) const HEADING_1: u16 = 1;
const HEADING_2: u16 = 2;
const TITLE: u16 = 3;
const SUBTITLE: u16 = 4;
const QUOTE: u16 = 5;
const CHAPTER: u16 = 6;
const STRONG: u16 = 7;
const LIST_BULLET: u16 = 8;

/// The numbers of the `FibRgFcLcb97` fields.
const PIECES: usize = 33;
const FIELD_COUNT: usize = 93;
const PAGE: usize = 512;
const TEXT_START: usize = MIN_STREAM;

pub(crate) fn sprm(code: u16, operand: &[u8]) -> Vec<u8> {
    [&code.to_le_bytes(), operand].concat()
}

#[derive(Clone)]
pub(crate) struct Para {
    runs: Vec<(String, Vec<u8>)>,
    mark: (char, Vec<u8>),
    style: u16,
    sprms: Vec<u8>,
}

pub(crate) fn para(text: &str) -> Para {
    Para {
        runs: vec![(text.to_owned(), Vec::new())],
        mark: ('\r', Vec::new()),
        style: NORMAL,
        sprms: Vec::new(),
    }
}

impl Para {
    pub(crate) fn run(mut self, text: &str, sprms: &[Vec<u8>]) -> Self {
        self.runs.push((text.to_owned(), sprms.concat()));
        self
    }

    pub(crate) fn special(self, ch: char) -> Self {
        self.run(&ch.to_string(), &[sprm(SPECIAL, &[1])])
    }

    pub(crate) fn field(self, instruction: &str, result: &str) -> Self {
        self.special('\u{13}')
            .run(instruction, &[])
            .special('\u{14}')
            .run(result, &[])
            .special('\u{15}')
    }

    pub(crate) fn style(mut self, style: u16) -> Self {
        self.style = style;
        self
    }

    pub(crate) fn sprm(mut self, code: u16, operand: &[u8]) -> Self {
        self.sprms.extend(sprm(code, operand));
        self
    }

    pub(crate) fn mark(mut self, mark: char) -> Self {
        self.mark.0 = mark;
        self
    }

    fn deleted_mark(mut self) -> Self {
        self.mark.1 = sprm(DELETED, &[1]);
        self
    }

    pub(crate) fn list(self, list: u16, level: u8) -> Self {
        self.sprm(LIST_LEVEL, &[level])
            .sprm(LIST, &list.to_le_bytes())
    }

    pub(crate) fn cell(self) -> Self {
        self.sprm(IN_TABLE, &[1]).mark('\u{7}')
    }

    fn all_runs(&self) -> Vec<(String, Vec<u8>)> {
        let (mark, sprms) = &self.mark;
        [self.runs.clone(), vec![(mark.to_string(), sprms.clone())]].concat()
    }
}

pub(crate) fn table_definition(edges: &[i16], flags: &[u16]) -> Vec<u8> {
    let mut body = vec![flags.len() as u8];
    body.extend(edges.iter().flat_map(|edge| edge.to_le_bytes()));
    for flags in flags {
        body.extend(le16(&[*flags]));
        body.extend([0; 18]);
    }
    [le16(&[body.len() as u16 + 1]), body].concat()
}

pub(crate) fn row_end(edges: &[i16], flags: &[u16]) -> Para {
    para("")
        .sprm(IN_TABLE, &[1])
        .sprm(ROW_END, &[1])
        .sprm(TABLE_DEFINITION, &table_definition(edges, flags))
        .mark('\u{7}')
}

#[derive(Default)]
pub(crate) struct Doc {
    pub(crate) main: Vec<Para>,
    pub(crate) footnotes: Vec<Para>,
    pub(crate) endnotes: Vec<Para>,
    pub(crate) boxes: Vec<Para>,
    pub(crate) bookmarks: Vec<(&'static str, &'static str)>,
    pub(crate) data: Vec<u8>,
    pub(crate) is_reversed: bool,
}

pub(crate) struct Streams {
    pub(crate) word: Vec<u8>,
    pub(crate) table: Vec<u8>,
    pub(crate) data: Vec<u8>,
}

impl Streams {
    pub(crate) fn doc(self) -> Vec<u8> {
        cfb(&[
            ("WordDocument", self.word),
            ("1Table", self.table),
            ("Data", self.data),
            super::summary(),
        ])
    }

    pub(crate) fn pair(field: usize) -> usize {
        0x9A + field * 8
    }

    pub(crate) fn set_clx(&mut self, clx: &[u8]) {
        let place = le32(&[self.table.len() as u32, clx.len() as u32]);
        self.table.extend_from_slice(clx);
        let pair = Self::pair(PIECES);
        self.word.splice(pair..pair + 8, place);
    }
}

pub(crate) fn clx(positions: &[u32], pieces: &[(u32, u16)]) -> Vec<u8> {
    let mut table = le32(positions);
    for (place, prm) in pieces {
        table.extend([0; 2]);
        table.extend(le32(&[*place]));
        table.extend(le16(&[*prm]));
    }
    [vec![2], le32(&[table.len() as u32]), table].concat()
}

fn units(text: &str) -> u32 {
    text.encode_utf16().count() as u32
}

fn length(paragraphs: &[Para]) -> u32 {
    let runs = paragraphs.iter().flat_map(Para::all_runs);
    runs.map(|(text, _)| units(&text)).sum()
}

fn positions(paragraphs: &[Para], wanted: &[char]) -> Vec<(u32, char)> {
    let runs = paragraphs.iter().flat_map(Para::all_runs);
    let text: String = runs.map(|(text, _)| text).collect();
    let mut at = 0;
    let mut found = Vec::new();
    for ch in text.chars() {
        if wanted.contains(&ch) {
            found.push((at, ch));
        }
        at += ch.len_utf16() as u32;
    }
    found
}

fn plc(positions: Vec<u32>, items: Vec<Vec<u8>>) -> Vec<u8> {
    [le32(&positions), items.concat()].concat()
}

fn fields(story: &[Para]) -> Vec<u8> {
    let fields = positions(story, &['\u{13}', '\u{14}', '\u{15}']);
    let items = fields.iter().map(|(_, ch)| vec![*ch as u8, 0]);
    let starts = fields.iter().map(|(at, _)| *at);
    plc(starts.chain([length(story)]).collect(), items.collect())
}

fn starts(paragraphs: &[Para]) -> Vec<u32> {
    let mut at = 0;
    let mut starts = vec![0];
    for paragraph in paragraphs {
        at += length(std::slice::from_ref(paragraph));
        starts.push(at);
    }
    starts
}

fn pages(word: &mut Vec<u8>, runs: &[(usize, usize, Vec<u8>)], item: usize) -> Vec<u8> {
    let mut positions = Vec::new();
    let mut numbers = Vec::new();
    let mut rest = runs;
    while !rest.is_empty() {
        let mut used = 4 + 1;
        let mut count = 0;
        for (_, _, data) in rest {
            used += 4 + item + data.len() + 1;
            if used > PAGE || count == 0xFF {
                break;
            }
            count += 1;
        }
        assert!(count > 0, "the properties of a run fit in one page");
        let (page_runs, next) = rest.split_at(count);
        rest = next;
        let mut page = vec![0; PAGE];
        let mut data_at = PAGE - 1;
        for (index, (start, end, data)) in page_runs.iter().enumerate() {
            let ends = le32(&[*start as u32, *end as u32]);
            page.splice(index * 4..index * 4 + 8, ends);
            if data.is_empty() {
                continue;
            }
            data_at = (data_at - data.len()) & !1;
            page.splice(data_at..data_at + data.len(), data.iter().copied());
            let place = (count + 1) * 4 + index * item;
            page.splice(place..=place, [(data_at / 2) as u8]);
        }
        page.splice(PAGE - 1.., [count as u8]);
        positions.push(page_runs.first().map_or(0, |run| run.0) as u32);
        numbers.push(le32(&[(word.len() / PAGE) as u32]));
        word.extend(page);
    }
    positions.push(runs.last().map_or(0, |run| run.1) as u32);
    plc(positions, numbers)
}

/// A `PapxInFkp` structure.
fn paragraph_properties(style: u16, sprms: &[u8]) -> Vec<u8> {
    let mut properties = [&style.to_le_bytes(), sprms].concat();
    let mut head = vec![(properties.len().div_ceil(2)) as u8];
    if properties.len().is_multiple_of(2) {
        head = vec![0, (properties.len() / 2) as u8];
    }
    head.append(&mut properties);
    head
}

fn style(built_in: u16, kind: u16, base: u16, paragraph: &[u8], characters: &[u8]) -> Vec<u8> {
    let mut style = le16(&[built_in, kind | base << 4, 2, 0, 0]);
    style.extend(le16(&[1]));
    style.extend(utf16("s"));
    style.extend(le16(&[0]));
    let mut properties = vec![characters.to_vec()];
    if kind == 1 {
        properties.insert(0, [&le16(&[0]), paragraph].concat());
    }
    for properties in properties {
        style.extend(le16(&[properties.len() as u16]));
        style.extend(properties);
        style.resize(style.len().next_multiple_of(2), 0);
    }
    [le16(&[style.len() as u16]), style].concat()
}

fn style_sheet() -> Vec<u8> {
    const NONE: u16 = 0xFFF;
    let bold = sprm(BOLD, &[1]);
    let bullet = sprm(LIST, &1_u16.to_le_bytes());
    let styles = [
        style(0, 1, NONE, &[], &[]),
        style(1, 1, NORMAL, &[], &bold),
        style(2, 1, NORMAL, &[], &bold),
        style(62, 1, NORMAL, &[], &[]),
        style(74, 1, NORMAL, &[], &[]),
        style(180, 1, NORMAL, &[], &[]),
        style(0xFFE, 1, HEADING_2, &[], &[]),
        style(0xFFE, 2, NONE, &[], &bold),
        style(48, 1, NORMAL, &bullet, &[]),
    ];
    let mut sheet = le16(&[18, styles.len() as u16, 10]);
    sheet.resize(20, 0);
    sheet.extend(styles.concat());
    sheet
}

fn level(format: u8, start: u32, text: &str) -> Vec<u8> {
    let mut level = le32(&[start]);
    level.push(format);
    level.resize(28, 0);
    level.extend(le16(&[units(text) as u16]));
    level.extend(utf16(text));
    level
}

fn lists() -> (Vec<u8>, usize, Vec<u8>) {
    let mut headers = le16(&[2]);
    for (id, is_simple) in [(11, 0), (22, 0)] {
        let mut header = le32(&[id]);
        header.resize(26, 0);
        header.extend([is_simple, 0]);
        headers.extend(header);
    }
    let size = headers.len();
    let mut structure = headers;
    structure.extend(level(23, 1, "\u{F0B7}").repeat(9));
    structure.extend(level(0, 1, "\u{0}."));
    structure.extend(level(4, 1, "(\u{1})"));
    structure.extend(level(2, 1, "\u{2})").repeat(7));

    let header = |id: u32, levels: u32| le32(&[id, 0, 0, levels]);
    let mut overrides = le32(&[4]);
    overrides.extend([header(11, 0), header(22, 0), header(22, 1), header(22, 1)].concat());
    overrides.extend(le32(&[u32::MAX, u32::MAX]));
    overrides.extend(le32(&[u32::MAX, 4, 1 << 4]));
    overrides.extend(le32(&[u32::MAX, 0, 1 << 5]));
    overrides.extend(level(1, 1, "\u{0})"));
    (structure, size, overrides)
}

fn fonts() -> Vec<u8> {
    let names = ["Times New Roman", "Symbol"];
    let mut table = le16(&[names.len() as u16, 0]);
    for name in names {
        let mut font = vec![0; 39];
        font.extend(utf16(name));
        font.extend([0; 2]);
        table.push(font.len() as u8);
        table.extend(font);
    }
    table
}

impl Doc {
    pub(crate) fn new(main: Vec<Para>) -> Self {
        Doc {
            main,
            ..Doc::default()
        }
    }

    pub(crate) fn streams(self) -> Streams {
        let stories = [&self.main, &self.footnotes, &self.endnotes, &self.boxes];
        let [main, footnotes, endnotes, boxes] = stories.map(|story| length(story));

        let paragraphs: Vec<&Para> = stories.into_iter().flatten().collect();
        let mut order: Vec<usize> = (0..paragraphs.len()).collect();
        if self.is_reversed {
            order.reverse();
        }
        let mut word = vec![0; TEXT_START];
        let mut places = vec![(0, 0); paragraphs.len()];
        let (mut character_runs, mut paragraph_runs) = (Vec::new(), Vec::new());
        for index in order {
            let paragraph = paragraphs[index];
            let runs = paragraph.all_runs();
            let is_narrow = runs.iter().all(|(text, _)| text.chars().all(is_latin_1));
            let start = word.len();
            places[index] = if is_narrow {
                (1 << 30 | (start * 2) as u32, 0)
            } else {
                (start as u32, 0)
            };
            for (text, sprms) in runs {
                let run_start = word.len();
                if is_narrow {
                    word.extend(text.chars().map(|ch| ch as u8));
                } else {
                    word.extend(utf16(&text));
                }
                if word.len() > run_start {
                    let data = if sprms.is_empty() {
                        Vec::new()
                    } else {
                        [vec![sprms.len() as u8], sprms].concat()
                    };
                    character_runs.push((run_start, word.len(), data));
                }
            }
            let properties = paragraph_properties(paragraph.style, &paragraph.sprms);
            paragraph_runs.push((start, word.len(), properties));
        }
        word.resize(word.len().next_multiple_of(PAGE), 0);
        let character_pages = pages(&mut word, &character_runs, 1);
        let paragraph_pages = pages(&mut word, &paragraph_runs, 13);

        let owned: Vec<Para> = paragraphs.into_iter().cloned().collect();
        let note_marks: Vec<u32> = positions(&self.main, &['\u{2}'])
            .into_iter()
            .map(|(at, _)| at)
            .collect();
        let (footnote_marks, endnote_marks) = note_marks.split_at(self.footnotes.len());
        let refs = |marks: &[u32]| {
            let items = vec![le16(&[1]); marks.len()];
            plc([marks, &[main]].concat(), items)
        };
        let texts = |story: &[Para]| {
            let mut starts = starts(story);
            starts.extend(starts.last().copied());
            le32(&starts)
        };
        let shape_id = |number: usize| 1025 + number as u32;
        let shapes = positions(&self.main, &['\u{8}']);
        let shape_items = (0..shapes.len()).map(|number| {
            let mut item = le32(&[shape_id(number)]);
            item.resize(26, 0);
            item
        });
        let shape_starts = shapes.iter().map(|(at, _)| *at).chain([main]).collect();
        let box_items = (0..self.boxes.len()).map(|number| {
            let mut item = vec![0; 14];
            item.extend(le32(&[shape_id(number)]));
            item.resize(22, 0);
            item
        });
        let runs = self.main.iter().flat_map(Para::all_runs);
        let text: String = runs.map(|(text, _)| text).collect();
        let mut names = le16(&[0xFFFF, self.bookmarks.len() as u16, 0]);
        let mut bookmark_starts = Vec::new();
        for (name, at) in &self.bookmarks {
            names.extend(le16(&[units(name) as u16]));
            names.extend(utf16(name));
            let start = text.find(at).unwrap_or_default();
            bookmark_starts.push(units(&text[..start]));
        }
        let bookmark_items = vec![vec![0; 4]; bookmark_starts.len()];
        bookmark_starts.push(main);
        let (lists, lists_size, overrides) = lists();

        let mut table = vec![0; MIN_STREAM];
        let mut pairs = vec![(0, 0); FIELD_COUNT];
        let mut part = |field: usize, bytes: Vec<u8>, size: usize| {
            pairs[field] = (table.len() as u32, size as u32);
            table.extend(bytes);
        };
        let parts = [
            (1, style_sheet()),
            (2, refs(footnote_marks)),
            (3, texts(&self.footnotes)),
            (12, character_pages),
            (13, paragraph_pages),
            (15, fonts()),
            (16, fields(&self.main)),
            (18, fields(&self.footnotes)),
            (21, names),
            (22, plc(bookmark_starts, bookmark_items)),
            (PIECES, clx(&starts(&owned), &places)),
            (40, plc(shape_starts, shape_items.collect())),
            (46, refs(endnote_marks)),
            (47, texts(&self.endnotes)),
            (48, fields(&self.endnotes)),
            (56, plc(starts(&self.boxes), box_items.collect())),
            (57, fields(&self.boxes)),
            (74, overrides),
        ];
        for (field, bytes) in parts {
            let size = bytes.len();
            part(field, bytes, size);
        }
        part(73, lists, lists_size);

        // The flags name the stream `1Table`.
        let mut fib = le16(&[0xA5EC, 0x00C1, 0, 0, 0, 0x0200]);
        fib.resize(0x20, 0);
        fib.extend(le16(&[14]));
        fib.resize(0x3E, 0);
        fib.extend(le16(&[22]));
        fib.resize(0x4C, 0);
        fib.extend(le32(&[main, footnotes, 0, 0, 0, endnotes, boxes, 0]));
        fib.resize(0x98, 0);
        fib.extend(le16(&[FIELD_COUNT as u16]));
        fib.extend(pairs.iter().flat_map(|(at, size)| le32(&[*at, *size])));
        word.splice(..fib.len(), fib);
        Streams {
            word,
            table,
            data: self.data,
        }
    }

    pub(crate) fn doc(self) -> Vec<u8> {
        self.streams().doc()
    }
}

fn is_latin_1(ch: char) -> bool {
    matches!(u32::from(ch), ..0x80 | 0xA0..=0xFF)
}

pub(crate) fn document() -> Doc {
    const MERGED_LEFT: u16 = 1;
    const FIRST_BELOW: u16 = 3 << 5;
    const MERGED_ABOVE: u16 = 1 << 5;
    let inner = |para: Para| para.sprm(IN_TABLE, &[1]).sprm(TABLE_DEPTH, &le32(&[2]));
    let mut more = sprm(IN_TABLE, &[1]);
    more.extend(sprm(ROW_END, &[1]));
    let wide = table_definition(&[0, 100, 200, 300], &[0, 0, MERGED_LEFT]);
    more.extend(sprm(TABLE_DEFINITION, &wide));
    let data = [vec![0xAA; 4], le16(&[more.len() as u16]), more].concat();
    let main = vec![
        para("The Title").style(TITLE),
        para("A subtitle ж").style(SUBTITLE),
        para("First heading").style(HEADING_1),
        para("Plain ")
            .run("bold", &[sprm(BOLD, &[1])])
            .run(" ", &[])
            .run("both", &[sprm(BOLD, &[1]), sprm(ITALIC, &[1])])
            .run(" H", &[])
            .run("2", &[sprm(SCRIPT, &[2])])
            .run("O caf\u{E9} \u{20AC} \u{1F600}", &[])
            .run(" gone", &[sprm(DELETED, &[1])])
            .run(" hidden", &[sprm(HIDDEN, &[1])])
            .run(" strong", &[sprm(CHARACTER_STYLE, &le16(&[STRONG]))])
            .run(".", &[]),
        para("Soft\u{B}break, joined").deleted_mark(),
        para(" with the next").run(
            "(",
            &[sprm(SPECIAL, &[1]), sprm(SYMBOL, &le16(&[1, 0xF061]))],
        ),
        para("Chapter").style(CHAPTER),
        para("See ")
            .field(
                " HYPERLINK \"https://example.com/a b\" \\o \"tip\" ",
                "the site",
            )
            .run(" and ", &[])
            .field("HYPERLINK \\l \"target\"", "below")
            .run(", page ", &[])
            .field("PAGE", "3")
            .run(".", &[]),
        para("Note")
            .special('\u{2}')
            .run(" end", &[])
            .special('\u{2}'),
        para("Said").style(QUOTE),
        para("Box here").special('\u{8}'),
        para("bullet").style(LIST_BULLET),
        para("deeper").list(1, 1),
        para("one").list(2, 0),
        para("alpha").list(2, 1),
        para("two").list(2, 0),
        para("again").list(3, 0),
        para("roman").list(4, 0),
        para("a").cell(),
        para("b1").sprm(IN_TABLE, &[1]),
        para("b2").cell(),
        para("tall").cell(),
        row_end(&[0, 100, 200, 300], &[0, 0, FIRST_BELOW]).sprm(HEADER_ROW, &[1]),
        para("wide").cell(),
        para("").cell(),
        row_end(&[0, 200, 300], &[0, MERGED_ABOVE]),
        inner(para("x")).sprm(INNER_CELL, &[1]),
        inner(para("y")).sprm(INNER_CELL, &[1]),
        inner(para(""))
            .sprm(INNER_CELL, &[1])
            .sprm(INNER_ROW_END, &[1])
            .sprm(TABLE_DEFINITION, &table_definition(&[0, 50, 100], &[0, 0])),
        para("after").cell(),
        para("c").cell(),
        para("").cell(),
        para("").sprm(MORE_SPRMS, &le32(&[4])).mark('\u{7}'),
        para("Target line"),
        para("Page end").mark('\u{C}'),
        para("Last"),
    ];
    let note = |text: &str| para("").special('\u{2}').run(text, &[]);
    Doc {
        main,
        footnotes: vec![note(" A footnote.")],
        endnotes: vec![note(" An endnote.")],
        boxes: vec![para("In the box"), para("In a free box")],
        bookmarks: vec![("_Unused", "Plain"), ("target", "Target")],
        data,
        is_reversed: false,
    }
}

pub(crate) const DOCUMENT_OUTLINE: &str = "\
meta author: Ann Example
meta date: 2024-03-05T14:30:00Z
meta keywords: [red; green; blue]
meta subtitle: A subtitle ж
meta title: The Title
h1: First heading
para: Plain [b:bold] [b:[i:both]] H[sub:2]O café € 😀 [b:strong].
para: Soft<br>break, joined with the nextα
h2: Chapter
para: See [the site](https://example.com/a b) and [below](#target), page 3.
para: Note[note:para: A footnote.] end[note:para: An endnote.]
> para: Said
para: Box here
para: In the box
- plain: bullet
- - plain: deeper
1. plain: one
1. 1. plain: alpha
2. plain: two
4. plain: again
3. plain: roman
th: a | para: b1 para: b2 | tall
th: wide
td: td: x | y para: after | c
para: [span.anchor#target:]Target line
para: Page end
para: Last
para: In a free box";

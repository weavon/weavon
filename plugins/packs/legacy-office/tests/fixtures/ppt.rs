use super::{MIN_STREAM, cfb, le16, le32, utf16};

pub(crate) const TITLE: u32 = 0;
pub(crate) const BODY: u32 = 1;
pub(crate) const NOTES: u32 = 2;
pub(crate) const OTHER: u32 = 4;

const DOCUMENT: u16 = 0x03E8;
const SLIDE: u16 = 0x03EE;
const SLIDE_ATOM: u16 = 0x03EF;
const NOTES_CONTAINER: u16 = 0x03F0;
const ENVIRONMENT: u16 = 0x03F2;
const SLIDE_PERSIST_ATOM: u16 = 0x03F3;
const MAIN_MASTER: u16 = 0x03F8;
const EXTERNAL_OBJECTS: u16 = 0x0409;
const DRAWING: u16 = 0x040C;
const LIST: u16 = 0x07D0;
const FONT_COLLECTION: u16 = 0x07D5;
const PLACEHOLDER_ATOM: u16 = 0x0BC3;
const OUTLINE_TEXT_REF_ATOM: u16 = 0x0F9E;
const TEXT_HEADER_ATOM: u16 = 0x0F9F;
const TEXT_CHARS_ATOM: u16 = 0x0FA0;
const STYLE_TEXT_PROP_ATOM: u16 = 0x0FA1;
const TEXT_MASTER_STYLE_ATOM: u16 = 0x0FA3;
const TEXT_BYTES_ATOM: u16 = 0x0FA8;
const STYLE_TEXT_PROP_9_ATOM: u16 = 0x0FAC;
const OUTLINE_TEXT_PROPS_9: u16 = 0x0FAE;
const OUTLINE_TEXT_PROPS_HEADER_9_ATOM: u16 = 0x0FAF;
const FONT_ENTITY_ATOM: u16 = 0x0FB7;
const C_STRING: u16 = 0x0FBA;
const EXTERNAL_HYPERLINK_ATOM: u16 = 0x0FD3;
const EXTERNAL_HYPERLINK: u16 = 0x0FD7;
const SLIDE_NUMBER_ATOM: u16 = 0x0FD8;
const TEXT_INTERACTIVE_INFO_ATOM: u16 = 0x0FDF;
const SLIDE_LIST_WITH_TEXT: u16 = 0x0FF0;
const INTERACTIVE_INFO: u16 = 0x0FF2;
const INTERACTIVE_INFO_ATOM: u16 = 0x0FF3;
const USER_EDIT_ATOM: u16 = 0x0FF5;
const CURRENT_USER_ATOM: u16 = 0x0FF6;
const PROG_TAGS: u16 = 0x1388;
const PROG_BINARY_TAG: u16 = 0x138A;
const BINARY_TAG_DATA: u16 = 0x138B;
const PERSIST_DIRECTORY_ATOM: u16 = 0x1772;
const ART_DRAWING: u16 = 0xF002;
const ART_GROUP: u16 = 0xF003;
const ART_SHAPE: u16 = 0xF004;
const ART_FSP: u16 = 0xF00A;
const ART_CLIENT_TEXTBOX: u16 = 0xF00D;
const ART_CHILD_ANCHOR: u16 = 0xF00F;
const ART_CLIENT_DATA: u16 = 0xF011;
const ART_TERTIARY_OPTIONS: u16 = 0xF122;

const FIRST_SLIDE_ID: u32 = 256;
const MASTER_ID: u32 = 0x8000_0000;
const NOTES_ID: u32 = 512;

fn header(version: u16, instance: u16, kind: u16, len: usize) -> Vec<u8> {
    let mut header = le16(&[version | instance << 4, kind]);
    header.extend(le32(&[len as u32]));
    header
}

fn atom(instance: u16, kind: u16, body: &[u8]) -> Vec<u8> {
    [&header(0, instance, kind, body.len())[..], body].concat()
}

pub(crate) fn container(instance: u16, kind: u16, children: &[Vec<u8>]) -> Vec<u8> {
    let body = children.concat();
    [header(0xF, instance, kind, body.len()), body].concat()
}

pub(crate) fn paragraphs(count: u32, level: u16, bullet: Option<bool>) -> Vec<u8> {
    let mut run = le32(&[count]);
    run.extend(le16(&[level]));
    run.extend(paragraph_format(bullet));
    run
}

fn paragraph_format(bullet: Option<bool>) -> Vec<u8> {
    match bullet {
        None => le32(&[0]),
        Some(bullet) => [le32(&[1]), le16(&[bullet.into()])].concat(),
    }
}

pub(crate) const BOLD: u16 = 1;
pub(crate) const ITALIC: u16 = 2;
pub(crate) const UNDERLINE: u16 = 4;

/// A character run with the flags `style`. The bits above the flags are the
/// group of the run in the extended properties.
pub(crate) fn characters(count: u32, style: u16) -> Vec<u8> {
    let mut run = le32(&[count, u32::from(style)]);
    if style != 0 {
        run.extend(le16(&[style]));
    }
    run
}

fn symbols(count: u32, font: u16) -> Vec<u8> {
    [le32(&[count, 1 << 23]), le16(&[font])].concat()
}

fn raised(count: u32, position: i16) -> Vec<u8> {
    let mut run = le32(&[count, 1 << 19]);
    run.extend(position.to_le_bytes());
    run
}

/// A `StyleTextProp9` with a number scheme.
pub(crate) fn numbered(scheme: u16, start: u16) -> Vec<u8> {
    let mut item = le32(&[1 << 24 | 1 << 25]);
    item.extend(le16(&[1, scheme, start]));
    item.extend(le32(&[0, 0]));
    item
}

#[derive(Clone)]
pub(crate) struct Text {
    kind: u32,
    records: Vec<Vec<u8>>,
}

impl Text {
    pub(crate) fn new(kind: u32, text: &str) -> Self {
        let units: Vec<u16> = text.encode_utf16().collect();
        let narrow: Option<Vec<u8>> = units.iter().map(|&unit| u8::try_from(unit).ok()).collect();
        let chars = match narrow {
            Some(bytes) => atom(0, TEXT_BYTES_ATOM, &bytes),
            None => atom(0, TEXT_CHARS_ATOM, &utf16(text)),
        };
        Text {
            kind,
            records: vec![chars],
        }
    }

    pub(crate) fn styled(mut self, runs: &[Vec<u8>]) -> Self {
        self.records
            .push(atom(0, STYLE_TEXT_PROP_ATOM, &runs.concat()));
        self
    }

    pub(crate) fn link(mut self, start: u32, end: u32, link: u32) -> Self {
        let info = [le32(&[0, link]), vec![4, 0, 0, 8, 0, 0, 0, 0]].concat();
        let info = atom(0, INTERACTIVE_INFO_ATOM, &info);
        self.records.push(container(0, INTERACTIVE_INFO, &[info]));
        let range = atom(0, TEXT_INTERACTIVE_INFO_ATOM, &le32(&[start, end]));
        self.records.push(range);
        self
    }

    fn slide_number(mut self, position: u32) -> Self {
        self.records
            .push(atom(0, SLIDE_NUMBER_ATOM, &le32(&[position])));
        self
    }

    fn records(&self, instance: u16) -> Vec<Vec<u8>> {
        let header = atom(instance, TEXT_HEADER_ATOM, &le32(&[self.kind]));
        [vec![header], self.records.clone()].concat()
    }
}

fn shape_with(properties: &[Vec<u8>], textbox: &[Vec<u8>]) -> Vec<u8> {
    let mut records = vec![atom(1, ART_FSP, &le32(&[1025, 0x0A00]))];
    records.extend_from_slice(properties);
    records.push(container(0, ART_CLIENT_TEXTBOX, textbox));
    container(0, ART_SHAPE, &records)
}

pub(crate) fn shape(text: &Text) -> Vec<u8> {
    shape_with(&[], &text.records(0))
}

pub(crate) fn outline_shape(number: u32) -> Vec<u8> {
    shape_with(&[], &[atom(0, OUTLINE_TEXT_REF_ATOM, &le32(&[number]))])
}

fn powerpoint_9(records: &[Vec<u8>]) -> Vec<u8> {
    let name = atom(0, C_STRING, &utf16("___PPT9"));
    let data = container(0, BINARY_TAG_DATA, records);
    container(
        0,
        PROG_TAGS,
        &[container(0, PROG_BINARY_TAG, &[name, data])],
    )
}

fn numbered_shape(text: &Text, numbers: &[Vec<u8>]) -> Vec<u8> {
    let tag = powerpoint_9(&[atom(0, STYLE_TEXT_PROP_9_ATOM, &numbers.concat())]);
    shape_with(&[container(0, ART_CLIENT_DATA, &[tag])], &text.records(0))
}

fn placeholder_shape(placement: u8, text: &Text) -> Vec<u8> {
    let mut placeholder = le32(&[0]);
    placeholder.extend([placement, 0, 0, 0]);
    let data = container(
        0,
        ART_CLIENT_DATA,
        &[atom(0, PLACEHOLDER_ATOM, &placeholder)],
    );
    shape_with(&[data], &text.records(0))
}

pub(crate) fn group(shapes: &[Vec<u8>]) -> Vec<u8> {
    let own = container(0, ART_SHAPE, &[atom(0, ART_FSP, &le32(&[1024, 1]))]);
    container(0, ART_GROUP, &[&[own][..], shapes].concat())
}

pub(crate) fn table(cells: &[([u32; 4], &str)]) -> Vec<u8> {
    let options = [le16(&[0x039F]), le32(&[1])].concat();
    let options = atom(1, ART_TERTIARY_OPTIONS, &options);
    let own = container(
        0,
        ART_SHAPE,
        &[atom(0, ART_FSP, &le32(&[1024, 1])), options],
    );
    let mut shapes = vec![own];
    for (sides, text) in cells {
        let anchor = atom(0, ART_CHILD_ANCHOR, &le32(sides));
        shapes.push(shape_with(&[anchor], &Text::new(OTHER, text).records(0)));
    }
    // A border of the table is a line with no area.
    let line = atom(0, ART_CHILD_ANCHOR, &le32(&[0, 0, 100, 0]));
    shapes.push(container(0, ART_SHAPE, &[line]));
    container(0, ART_GROUP, &shapes)
}

fn drawing(shapes: &[Vec<u8>]) -> Vec<u8> {
    let art = container(0, ART_DRAWING, &[group(shapes)]);
    container(0, DRAWING, &[art])
}

#[derive(Clone, Default)]
pub(crate) struct Slide {
    pub(crate) outline: Vec<Text>,
    pub(crate) outline_numbers: Vec<(u16, Vec<u8>)>,
    pub(crate) shapes: Vec<Vec<u8>>,
    pub(crate) notes: Vec<Vec<u8>>,
}

#[derive(Clone, Default)]
pub(crate) struct Presentation {
    pub(crate) slides: Vec<Slide>,
    pub(crate) links: Vec<[&'static str; 2]>,
    pub(crate) fonts: Vec<&'static str>,
    pub(crate) body_bullets: Option<bool>,
    pub(crate) old_first_slide: Option<Slide>,
}

fn slide_atom(master: u32, notes: u32) -> Vec<u8> {
    let mut body = le32(&[0, 0, 0, master, notes]);
    body.extend([0; 4]);
    atom(0, SLIDE_ATOM, &body)
}

fn persist_atom(persist: u32, id: u32) -> Vec<u8> {
    atom(0, SLIDE_PERSIST_ATOM, &le32(&[persist, 0, 0, id, 0]))
}

impl Presentation {
    fn document(&self, first_slide: u32, first_notes: u32) -> Vec<u8> {
        let mut slides = Vec::new();
        let mut notes = Vec::new();
        let mut numbers = Vec::new();
        for (number, slide) in (0..).zip(&self.slides) {
            slides.push(persist_atom(first_slide + number, FIRST_SLIDE_ID + number));
            for (instance, text) in (0..).zip(&slide.outline) {
                slides.extend(text.records(instance));
            }
            notes.push(persist_atom(first_notes + number, NOTES_ID + number));
            for (text, items) in &slide.outline_numbers {
                let target = le32(&[FIRST_SLIDE_ID + number, BODY]);
                numbers.push(atom(*text, OUTLINE_TEXT_PROPS_HEADER_9_ATOM, &target));
                numbers.push(atom(0, STYLE_TEXT_PROP_9_ATOM, items));
            }
        }
        let links = self.links.iter().zip(1..).map(|([target, location], id)| {
            let strings = [(1, target), (3, location)];
            let strings = strings.into_iter().filter(|(_, text)| !text.is_empty());
            let mut records = vec![atom(0, EXTERNAL_HYPERLINK_ATOM, &le32(&[id]))];
            records.extend(strings.map(|(instance, text)| atom(instance, C_STRING, &utf16(text))));
            container(0, EXTERNAL_HYPERLINK, &records)
        });
        let links: Vec<Vec<u8>> = links.collect();
        let fonts = self.fonts.iter().map(|name| {
            let mut font = utf16(name);
            font.resize(68, 0);
            atom(0, FONT_ENTITY_ATOM, &font)
        });
        let fonts: Vec<Vec<u8>> = fonts.collect();
        let numbers = container(0, OUTLINE_TEXT_PROPS_9, &numbers);
        container(
            0,
            DOCUMENT,
            &[
                container(0, EXTERNAL_OBJECTS, &links),
                container(0, ENVIRONMENT, &[container(0, FONT_COLLECTION, &fonts)]),
                container(1, SLIDE_LIST_WITH_TEXT, &[persist_atom(2, MASTER_ID)]),
                container(0, LIST, &[powerpoint_9(&[numbers])]),
                container(0, SLIDE_LIST_WITH_TEXT, &slides),
                container(2, SLIDE_LIST_WITH_TEXT, &notes),
            ],
        )
    }

    fn master(&self) -> Vec<u8> {
        let mut style = le16(&[1]);
        style.extend(paragraph_format(self.body_bullets));
        style.extend(le32(&[0]));
        container(0, MAIN_MASTER, &[atom(1, TEXT_MASTER_STYLE_ATOM, &style)])
    }

    pub(crate) fn stream(&self) -> (Vec<u8>, u32) {
        let count = self.slides.len() as u32;
        let slide = |number: u32, slide: &Slide| {
            let atom = slide_atom(MASTER_ID, NOTES_ID + number);
            container(0, SLIDE, &[atom, drawing(&slide.shapes)])
        };
        let first_slide = 3;
        let first_notes = first_slide + count;
        let mut stream = vec![0; MIN_STREAM];
        let mut last_edit = 0;
        if let Some(old) = &self.old_first_slide {
            let offset = stream.len() as u32;
            stream.extend(slide(0, old));
            last_edit = edit(&mut stream, last_edit, &[(first_slide, offset)]);
        }
        let mut offsets = Vec::new();
        let mut objects = vec![
            (1, self.document(first_slide, first_notes)),
            (2, self.master()),
        ];
        for (number, item) in (0..).zip(&self.slides) {
            objects.push((first_slide + number, slide(number, item)));
            let notes = [slide_atom(MASTER_ID, 0), drawing(&item.notes)];
            objects.push((first_notes + number, container(0, NOTES_CONTAINER, &notes)));
        }
        for (persist, object) in objects {
            offsets.push((persist, stream.len() as u32));
            stream.extend(object);
        }
        let last_edit = edit(&mut stream, last_edit, &offsets);
        (stream, last_edit)
    }

    pub(crate) fn ppt(&self) -> Vec<u8> {
        let (stream, last_edit) = self.stream();
        ppt(stream, &current_user(last_edit, 0xE391_C05F))
    }
}

pub(crate) fn edit(stream: &mut Vec<u8>, previous: u32, offsets: &[(u32, u32)]) -> u32 {
    let directory = stream.len() as u32;
    let entries = offsets
        .iter()
        .flat_map(|(persist, offset)| le32(&[persist | 1 << 20, *offset]));
    stream.extend(atom(
        0,
        PERSIST_DIRECTORY_ATOM,
        &entries.collect::<Vec<u8>>(),
    ));
    let edit = stream.len() as u32;
    let body = le32(&[FIRST_SLIDE_ID, 0x0300_0000, previous, directory, 1, 0, 0]);
    stream.extend(atom(0, USER_EDIT_ATOM, &body));
    edit
}

pub(crate) fn current_user(edit: u32, token: u32) -> Vec<u8> {
    let mut body = le32(&[0x14, token, edit]);
    body.extend(le16(&[0, 0x03F4, 3, 0]));
    atom(0, CURRENT_USER_ATOM, &body)
}

pub(crate) fn ppt(stream: Vec<u8>, current_user: &[u8]) -> Vec<u8> {
    cfb(&[
        ("PowerPoint Document", stream),
        ("Current User", current_user.to_vec()),
        super::summary(),
    ])
}

pub(crate) fn presentation() -> Presentation {
    let body = "First point\rSecond\rLast";
    let first = Slide {
        outline: vec![
            Text::new(TITLE, "Plan\u{B}for “Q3”"),
            Text::new(BODY, body).styled(&[
                paragraphs(12, 0, None),
                paragraphs(7, 1, None),
                paragraphs(5, 0, Some(false)),
                characters(6, BOLD),
                characters(18, 0),
            ]),
        ],
        shapes: vec![
            outline_shape(1),
            outline_shape(0),
            placeholder_shape(9, &Text::new(OTHER, "Footer")),
        ],
        notes: vec![
            shape(&Text::new(OTHER, "Copy of the slide")),
            shape(&Text::new(NOTES, "Say hello.\rThen start.")),
        ],
        ..Slide::default()
    };
    let steps =
        Text::new(OTHER, "Cut\rPaste").styled(&[paragraphs(10, 0, Some(true)), characters(10, 0)]);
    let cells = [
        ([0, 0, 200, 50], "Head"),
        ([0, 50, 101, 100], "a"),
        ([99, 50, 200, 150], "tall"),
        ([0, 100, 100, 150], "b"),
    ];
    let second = Slide {
        outline: vec![
            Text::new(BODY, "One\rTwo\rThree"),
            Text::new(OTHER, "Only in the outline"),
        ],
        outline_numbers: vec![(0, numbered(3, 5))],
        shapes: vec![
            outline_shape(0),
            shape(
                &Text::new(OTHER, "Site and slide 1, page *")
                    .link(0, 4, 1)
                    .link(9, 16, 2)
                    .slide_number(23),
            ),
            group(&[numbered_shape(&steps, &[numbered(9, 1)])]),
            table(&cells),
            shape(&Text::new(OTHER, "\u{F061}x2\u{F0E0}").styled(&[
                paragraphs(5, 0, None),
                symbols(1, 0),
                characters(1, ITALIC | UNDERLINE),
                raised(1, 30),
                symbols(2, 1),
            ])),
        ],
        ..Slide::default()
    };
    Presentation {
        slides: vec![first, second],
        links: vec![["https://example.com/", ""], ["", "256,1,Plan"]],
        fonts: vec!["Symbol", "Wingdings"],
        body_bullets: Some(true),
        old_first_slide: Some(Slide {
            shapes: vec![shape(&Text::new(TITLE, "Old title"))],
            ..Slide::default()
        }),
    }
}

pub(crate) const PRESENTATION_OUTLINE: &str = "\
meta author: Ann Example
meta date: 2024-03-05T14:30:00Z
meta keywords: [red; green; blue]
meta title: Résumé
h2#slide-1: Plan for “Q3”
- plain: [b:First] point
- - plain: Second
para: Last
div.notes> para: Say hello.
div.notes> para: Then start.
h2#slide-2: Slide 2
5. plain: One
6. plain: Two
7. plain: Three
para: [Site](https://example.com/) and [slide 1](#slide-1), page 2
1. plain: Cut
2. plain: Paste
th: Head
td: a | tall
td: b
para: α[i:[u:x]][sup:2]→
para: Only in the outline";

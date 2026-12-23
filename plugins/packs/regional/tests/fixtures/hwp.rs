use std::io::Write;

use flate2::Compression;
use flate2::write::DeflateEncoder;

use super::{CREATED, Property, cfb, le16, le32, property_set, utf16};

pub(crate) const COMPRESSED: u32 = 1;
pub(crate) const PASSWORD: u32 = 1 << 1;
pub(crate) const DISTRIBUTION: u32 = 1 << 2;

pub(crate) const ITALIC: u32 = 1;
pub(crate) const BOLD: u32 = 1 << 1;
pub(crate) const SUPERSCRIPT: u32 = 1 << 15;

const FIRST_TAG: u16 = 0x10;
const CHAR_SHAPE: u16 = FIRST_TAG + 5;
pub(crate) const NUMBERING: u16 = FIRST_TAG + 7;
const PARA_SHAPE: u16 = FIRST_TAG + 9;
const STYLE: u16 = FIRST_TAG + 10;
pub(crate) const DISTRIBUTE_DOC_DATA: u16 = FIRST_TAG + 12;
pub(crate) const PARA_HEADER: u16 = FIRST_TAG + 50;
pub(crate) const PARA_TEXT: u16 = FIRST_TAG + 51;
const PARA_CHAR_SHAPE: u16 = FIRST_TAG + 52;
const CTRL_HEADER: u16 = FIRST_TAG + 55;
const LIST_HEADER: u16 = FIRST_TAG + 56;
const SHAPE_COMPONENT: u16 = FIRST_TAG + 60;
const TABLE: u16 = FIRST_TAG + 61;
const EQEDIT: u16 = FIRST_TAG + 72;

const OBJECT: u16 = 11;
const FIELD: u16 = 3;
const FIELD_END: u16 = 4;
const NOTE: u16 = 17;
const AUTO_NUMBER: u16 = 18;
const RUBY: u16 = 23;

#[derive(Clone)]
pub(crate) struct Tree {
    pub(crate) tag: u16,
    pub(crate) data: Vec<u8>,
    pub(crate) below: Vec<Tree>,
}

impl Tree {
    fn new(tag: u16, data: Vec<u8>) -> Self {
        Tree {
            tag,
            data,
            below: Vec::new(),
        }
    }

    fn write(&self, level: u32, out: &mut Vec<u8>) {
        const LONG_SIZE: u32 = 0xFFF;
        let size = self.data.len() as u32;
        let header = u32::from(self.tag) | level << 10 | size.min(LONG_SIZE) << 20;
        out.extend(header.to_le_bytes());
        if size >= LONG_SIZE {
            out.extend(size.to_le_bytes());
        }
        out.extend(&self.data);
        for tree in &self.below {
            tree.write(level + 1, out);
        }
    }
}

fn counted(text: &str) -> Vec<u8> {
    [le16(&[text.encode_utf16().count() as u16]), utf16(text)].concat()
}

pub(crate) fn char_shape(bits: u32) -> Tree {
    let mut data = vec![0; 46];
    data.extend(bits.to_le_bytes());
    data.resize(72, 0);
    Tree::new(CHAR_SHAPE, data)
}

#[derive(Clone, Copy)]
pub(crate) enum Head {
    None,
    Outline,
    Number,
    Bullet,
}

pub(crate) fn para_shape(head: Head, level: u32, list: u16) -> Tree {
    let mut data = ((head as u32) << 23 | level << 25).to_le_bytes().to_vec();
    data.resize(30, 0);
    data.extend(list.to_le_bytes());
    data.resize(54, 0);
    Tree::new(PARA_SHAPE, data)
}

pub(crate) fn numbering(levels: [(u32, &str); 7], starts: [u32; 7]) -> Tree {
    let mut data = Vec::new();
    for (style, format) in levels {
        data.extend((style << 5).to_le_bytes());
        data.extend([0; 8]);
        data.extend(counted(format));
    }
    data.extend(le16(&[1]));
    data.extend(le32(&starts));
    Tree::new(NUMBERING, data)
}

pub(crate) fn style(name: &str, english: &str) -> Tree {
    let mut data = [counted(name), counted(english)].concat();
    data.extend([0; 10]);
    Tree::new(STYLE, data)
}

#[derive(Clone, Default)]
pub(crate) struct Para {
    shape: u16,
    style: u8,
    units: Vec<u16>,
    shapes: Vec<u32>,
    controls: Vec<Tree>,
}

pub(crate) fn para(text: &str) -> Para {
    Para::default().run(text, 0)
}

impl Para {
    pub(crate) fn shaped(mut self, shape: u16) -> Self {
        self.shape = shape;
        self
    }

    pub(crate) fn styled(mut self, style: u8) -> Self {
        self.style = style;
        self
    }

    pub(crate) fn run(mut self, text: &str, char_shape: u32) -> Self {
        self.shapes.extend([self.units.len() as u32, char_shape]);
        self.units.extend(text.encode_utf16());
        self
    }

    pub(crate) fn units(mut self, units: &[u16]) -> Self {
        self.units.extend(units);
        self
    }

    fn mark(mut self, unit: u16) -> Self {
        self.units.extend([unit, 0, 0, 0, 0, 0, 0, unit]);
        self
    }

    pub(crate) fn control(self, unit: u16, id: &[u8; 4], data: &[u8], below: Vec<Tree>) -> Self {
        let id = u32::from_be_bytes(*id).to_le_bytes();
        let mut para = self.mark(unit);
        para.controls.push(Tree {
            tag: CTRL_HEADER,
            data: [&id, data].concat(),
            below,
        });
        para
    }

    pub(crate) fn table(self, table: Vec<Tree>) -> Self {
        self.control(OBJECT, b"tbl ", &[0; 42], table)
    }

    pub(crate) fn equation(self, script: &str) -> Self {
        let mut data = vec![0; 4];
        data.extend(counted(script));
        data.extend([0; 12]);
        let below = vec![Tree::new(EQEDIT, data)];
        self.control(OBJECT, b"eqed", &[0; 42], below)
    }

    pub(crate) fn footnote(self, text: Vec<Para>) -> Self {
        self.control(NOTE, b"fn  ", &[0; 12], list(&[0; 8], text))
    }

    pub(crate) fn text_box(self, text: Vec<Para>) -> Self {
        let component = Tree {
            below: list(&[0; 8], text),
            ..Tree::new(SHAPE_COMPONENT, vec![0; 100])
        };
        self.control(OBJECT, b"gso ", &[0; 42], vec![component])
    }

    pub(crate) fn auto_number(self, kind: u32, number: u16) -> Self {
        let mut data = le32(&[kind]);
        data.extend(le16(&[number, 0, 0, 0]));
        self.control(AUTO_NUMBER, b"atno", &data, Vec::new())
    }

    pub(crate) fn ruby(self, base: &str, reading: &str) -> Self {
        let data = [counted(base), counted(reading), vec![0; 16]].concat();
        self.control(RUBY, b"tdut", &data, Vec::new())
    }

    pub(crate) fn link(self, command: &str, text: &str) -> Self {
        let data = [vec![0; 5], counted(command), vec![0; 4]].concat();
        self.control(FIELD, b"%hlk", &data, Vec::new())
            .run(text, 0)
            .mark(FIELD_END)
    }

    pub(crate) fn tree(&self) -> Tree {
        let mut units = self.units.clone();
        units.push(13);
        let mut header = le32(&[units.len() as u32, 0]);
        header.extend(self.shape.to_le_bytes());
        header.push(self.style);
        header.resize(24, 0);
        let mut below = vec![
            Tree::new(PARA_TEXT, le16(&units)),
            Tree::new(PARA_CHAR_SHAPE, le32(&self.shapes)),
        ];
        below.extend(self.controls.iter().cloned());
        Tree {
            below,
            ..Tree::new(PARA_HEADER, header)
        }
    }
}

/// A paragraph list. Its paragraphs have the level of its header.
pub(crate) fn list(header: &[u8], text: Vec<Para>) -> Vec<Tree> {
    let mut trees = vec![Tree::new(LIST_HEADER, header.to_vec())];
    trees.extend(text.iter().map(Para::tree));
    trees
}

pub(crate) fn table_properties(rows: u16, columns: u16, repeats_header: bool) -> Tree {
    let mut data = le32(&[u32::from(repeats_header) << 2]);
    data.extend(le16(&[rows, columns]));
    data.resize(22, 0);
    Tree::new(TABLE, data)
}

/// The cell `[column, row, column span, row span]`.
pub(crate) fn cell(place: [u16; 4], text: Vec<Para>) -> Vec<Tree> {
    let mut header = vec![0; 8];
    header.extend(le16(&place));
    header.resize(47, 0);
    list(&header, text)
}

pub(crate) fn table_with_a_cell_outside() -> Vec<u8> {
    let table = [
        vec![table_properties(3, 2, true)],
        cell([0, 0, 1, 1], vec![para("a")]),
        cell([1, 0, 1, 2], vec![para("b")]),
        cell([5, 0, 1, 3], vec![para("outside")]),
        cell([0, 1, 1, 1], vec![para("c")]),
        cell([0, 2, 1, 1], vec![para("d")]),
        cell([1, 2, 1, 1], vec![para("e")]),
    ];
    hwp(&[para("").table(table.concat())])
}

pub(crate) fn record(tag: u16, level: u32, data: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    Tree::new(tag, data.to_vec()).write(level, &mut out);
    out
}

pub(crate) fn skipped_record(len: usize) -> Vec<u8> {
    record(FIRST_TAG, 0, &vec![0; len])
}

pub(crate) fn section(text: &[Para]) -> Vec<u8> {
    let mut out = Vec::new();
    for para in text {
        para.tree().write(0, &mut out);
    }
    out
}

pub(crate) fn trees(trees: &[Tree]) -> Vec<u8> {
    let mut out = Vec::new();
    for tree in trees {
        tree.write(0, &mut out);
    }
    out
}

pub(crate) fn deflate(data: &[u8]) -> Vec<u8> {
    let mut encoder = DeflateEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(data).expect("the data compresses");
    encoder.finish().expect("the data compresses")
}

pub(crate) fn file_header(flags: u32) -> Vec<u8> {
    let mut header = b"HWP Document File".to_vec();
    header.resize(32, 0);
    header.extend(le32(&[0x0500_0304, flags]));
    header.resize(256, 0);
    header
}

pub(crate) fn file(flags: u32, info: Vec<u8>, section: Vec<u8>, extra: Extra) -> Vec<u8> {
    let storage = if flags & DISTRIBUTION == 0 {
        "BodyText/Section0"
    } else {
        "ViewText/Section0"
    };
    let mut streams = vec![
        ("FileHeader", file_header(flags)),
        ("DocInfo", info),
        (storage, section),
    ];
    streams.extend(extra);
    cfb(&streams)
}

pub(crate) fn with_sections(flags: u32, sections: &[Vec<u8>]) -> Vec<u8> {
    let document_info = if flags & COMPRESSED == 0 {
        info()
    } else {
        deflate(&info())
    };
    let names: Vec<String> = (0..sections.len())
        .map(|number| format!("BodyText/Section{number}"))
        .collect();
    let mut streams = vec![
        ("FileHeader", file_header(flags)),
        ("DocInfo", document_info),
    ];
    for (name, section) in names.iter().zip(sections) {
        streams.push((name, section.clone()));
    }
    cfb(&streams)
}

type Extra = Vec<(&'static str, Vec<u8>)>;

pub(crate) fn hwp(text: &[Para]) -> Vec<u8> {
    let (info, section) = (deflate(&info()), deflate(&section(text)));
    file(COMPRESSED, info, section, Vec::new())
}

pub(crate) const PLAIN: u32 = 0;
pub(crate) const STRONG: u32 = 1;
pub(crate) const EMPHASIS: u32 = 2;
pub(crate) const RAISED: u32 = 3;

pub(crate) const OUTLINE_2: u16 = 1;
pub(crate) const NUMBER_1: u16 = 2;
pub(crate) const NUMBER_2: u16 = 3;
pub(crate) const BULLET: u16 = 4;

pub(crate) const OUTLINE_STYLE: u8 = 1;

pub(crate) fn info() -> Vec<u8> {
    trees(&[
        char_shape(0),
        char_shape(BOLD),
        char_shape(ITALIC),
        char_shape(SUPERSCRIPT),
        numbering(
            [
                (0, "^1."),
                (5, "^2)"),
                (0, "(^3)"),
                (0, "^4"),
                (0, "^5"),
                (0, "^6"),
                (0, "^7"),
            ],
            [3, 1, 1, 1, 1, 1, 1],
        ),
        para_shape(Head::None, 0, 0),
        para_shape(Head::Outline, 1, 0),
        para_shape(Head::Number, 0, 1),
        para_shape(Head::Number, 1, 1),
        para_shape(Head::Bullet, 0, 1),
        style("바탕글", "Normal"),
        style("개요 1", "Outline 1"),
    ])
}

pub(crate) fn document_text() -> Vec<Para> {
    let table = [
        list(&[0; 8], vec![para("표 1")]),
        vec![table_properties(3, 2, true)],
        cell([0, 0, 1, 1], vec![para("품목")]),
        cell([1, 0, 1, 1], vec![para("수량")]),
        cell([0, 1, 1, 2], vec![para("사과")]),
        cell([1, 1, 1, 1], vec![para("3"), para("4")]),
        cell([1, 2, 1, 1], vec![para("")]),
    ];
    vec![
        para("연간 보고서").styled(OUTLINE_STYLE),
        para("이 문서는 ")
            .run("중요한", STRONG)
            .run(" 내용과 ", PLAIN)
            .run("강조", EMPHASIS)
            .run("를 담는다. x", PLAIN)
            .run("2", RAISED)
            .footnote(vec![para("각주 본문")]),
        para("").link("http\\://example.org/a;1;0;0;", "누리집"),
        para("목록").shaped(OUTLINE_2),
        para("첫째").shaped(NUMBER_1),
        para("가지").shaped(NUMBER_2),
        para("둘째").shaped(NUMBER_1),
        para("점").shaped(BULLET),
        para("").table(table.concat()),
        para("").equation("x = {-b +- sqrt {b^2 - 4ac}} over {2a}"),
        para("그림 ").auto_number(3, 7).run(" 설명", PLAIN),
        para("").ruby("漢字", "한자"),
        para("").text_box(vec![para("글상자")]),
    ]
}

pub(crate) const DOCUMENT_OUTLINE: &str = "\
meta author: 홍길동
meta date: 2024-03-05T14:30:00Z
meta title: 보고서
h1: 연간 보고서
para: 이 문서는 [b:중요한] 내용과 [i:강조]를 담는다. x[sup:2][note:para: 각주 본문]
para: [누리집](http://example.org/a)
h2: 목록
3. plain: 첫째
3. 1. plain: 가지
4. plain: 둘째
- plain: 점
th: 품목 | 수량
td: 사과 | para: 3 para: 4
td:
para: Math(DisplayMath, \"x = \\\\frac{-b \\\\pm \\\\sqrt{b^{2} - 4ac}}{2a}\")
para: 그림 7 설명
para: 漢字(한자)
para: 글상자";

pub(crate) fn summary() -> (&'static str, Vec<u8>) {
    let properties = [
        (2, Property::Utf16("보고서")),
        (4, Property::Utf16("홍길동")),
        (12, Property::Time(CREATED)),
    ];
    ("\u{5}HwpSummaryInformation", property_set(&properties))
}

pub(crate) fn document() -> Vec<u8> {
    let (info, section) = (deflate(&info()), deflate(&section(&document_text())));
    file(COMPRESSED, info, section, vec![summary()])
}

/// A stream of a distribution document. The first record has the seed of the
/// numbers that hide the key, and the key.
pub(crate) fn distribute(data: &[u8]) -> Vec<u8> {
    const SEED: u32 = 0x1234_5677;
    const KEY: [u8; 16] = *b"0123456789ABCDEF";
    let mut record = SEED.to_le_bytes().to_vec();
    record.resize(256, 0x5A);
    let start = 4 + (SEED & 0xF) as usize;
    record[start..start + 16].copy_from_slice(&KEY);
    let mut state = SEED;
    let mut random = || {
        state = state.wrapping_mul(214_013).wrapping_add(2_531_011);
        state >> 16 & 0x7FFF
    };
    let mut at = 0;
    while at < record.len() {
        let value = (random() & 0xFF) as u8;
        let count = (random() & 0xF) as usize + 1;
        for (index, byte) in record.iter_mut().enumerate().skip(at).take(count) {
            if index >= 4 {
                *byte ^= value;
            }
        }
        at += count;
    }
    let mut stream = trees(&[Tree::new(DISTRIBUTE_DOC_DATA, record)]);
    let mut data = data.to_vec();
    data.resize(data.len().next_multiple_of(16), 0);
    stream.extend(aes_encrypt(&KEY, &data));
    stream
}

/// AES-128 (FIPS 197) for each block on its own, as the standard writes it.
fn aes_encrypt(key: &[u8; 16], data: &[u8]) -> Vec<u8> {
    fn times(a: u8, b: u8) -> u8 {
        let product = (0..8)
            .filter(|bit| b >> bit & 1 == 1)
            .fold(0_u16, |sum, bit| sum ^ u16::from(a) << bit);
        (8..15).rev().fold(product, |rest, bit| {
            if rest >> bit & 1 == 1 {
                rest ^ 0x11B << (bit - 8)
            } else {
                rest
            }
        }) as u8
    }
    let sbox: Vec<u8> = (0..=255)
        .map(|value| {
            let inverse = (0..=255).find(|&other| times(value, other) == 1);
            let inverse = inverse.unwrap_or(0);
            (1..5).fold(inverse ^ 0x63, |sum, turn| sum ^ inverse.rotate_left(turn))
        })
        .collect();
    let sub = |byte: u8| sbox[usize::from(byte)];
    let mut words: Vec<[u8; 4]> = key.as_chunks::<4>().0.to_vec();
    let mut constant = 1;
    for index in 4..44 {
        let mut word = words[index - 1];
        if index % 4 == 0 {
            word.rotate_left(1);
            word = word.map(sub);
            word[0] ^= constant;
            constant = times(constant, 2);
        }
        let before = words[index - 4];
        words.push(std::array::from_fn(|at| before[at] ^ word[at]));
    }
    let keys = words.concat();
    let mut out = Vec::with_capacity(data.len());
    for block in data.as_chunks::<16>().0 {
        let add_key = |state: [u8; 16], round: usize| -> [u8; 16] {
            std::array::from_fn(|at| state[at] ^ keys[round * 16 + at])
        };
        let mut state = add_key(*block, 0);
        for round in 1..=10 {
            state = std::array::from_fn(|at| sub(state[(at + at % 4 * 4) % 16]));
            if round < 10 {
                state = std::array::from_fn(|at| {
                    let byte = |step: usize| state[at / 4 * 4 + (at + step) % 4];
                    times(byte(0), 2) ^ times(byte(1), 3) ^ byte(2) ^ byte(3)
                });
            }
            state = add_key(state, round);
        }
        out.extend(state);
    }
    out
}

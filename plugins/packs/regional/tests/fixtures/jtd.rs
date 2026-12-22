use super::{CREATED, Property, cfb, property_set};

pub(crate) const PARAGRAPH_END: u16 = 0x0A;
pub(crate) const ROW_END: u16 = 0x0E;
pub(crate) const RECORD: u16 = 0x1C;

const RECORD_END: u16 = 0x1F;
const INLINE: u16 = 0x01;
const LINE_HEADER: u16 = 0x10;
const CELL: u16 = 0x30;

/// A post over the full height of a line.
const POST: u16 = 0x13;
/// A rule below a line.
const BELOW: u16 = 0x08;

pub(crate) const BOLD: u32 = 1 << 31 | 1 << 26;

/// The units of a text. A line feed ends a paragraph.
pub(crate) fn text(text: &str) -> Vec<u16> {
    text.encode_utf16().collect()
}

pub(crate) fn record(class: u16, payload: &[u16]) -> Vec<u16> {
    let len = payload.len() as u16 + 7;
    let mut units = vec![RECORD, class, len];
    units.extend(payload);
    units.extend([len, 0, class, RECORD_END]);
    units
}

/// The text of a phonetic guide, which comes after its base text.
pub(crate) fn reading(text: &str) -> Vec<u16> {
    let mut units = vec![RECORD, INLINE, 0, 0, 1, 0x82, 0x1D];
    units.extend(text.encode_utf16());
    units.extend([0x1E, 0, 0, INLINE, RECORD_END]);
    units
}

pub(crate) fn line_header(rules: &[u16]) -> Vec<u16> {
    let mut payload = vec![0, 0x20, 4, 3, 0, 3, 0, 0x8F, rules.len() as u16];
    payload.extend(rules);
    payload.extend([0xFFFF, 0]);
    record(LINE_HEADER, &payload)
}

/// The line above a ruled area. The rule below it is the top edge.
pub(crate) fn top_line(width: u16) -> Vec<u16> {
    let mut units = line_header(&[0xA0, 0, 0, BELOW, width - 1, 0, 0]);
    units.extend(record(CELL, &[0, 0, 0xA0, 0xFF, 0]));
    units.push(ROW_END);
    units
}

pub(crate) fn ruled_line(posts: &[u16], cells: &[&str], is_last: bool) -> Vec<u16> {
    let mut rules = vec![0xA0, 0, 0];
    let below = if is_last { BELOW } else { 0 };
    for pair in posts.windows(2) {
        rules.extend([POST, 0, below, pair[1] - pair[0] - 2]);
    }
    rules.push(POST);
    let mut units = line_header(&rules);
    for (pair, cell) in posts.windows(2).zip(cells) {
        units.extend(record(CELL, &[0, pair[0] + 1, pair[1] - 1, 0xFF, 0]));
        units.extend(text(cell));
    }
    units.push(ROW_END);
    units
}

fn be32(value: usize) -> [u8; 4] {
    (value as u32).to_be_bytes()
}

pub(crate) fn text_stream(units: &[u16], events: &[u8]) -> Vec<u8> {
    let mut stream = b"TextV.01".to_vec();
    stream.extend(be32(units.len()));
    stream.extend(units.iter().flat_map(|unit| unit.to_be_bytes()));
    stream.extend(events);
    stream
}

/// The list of the pieces of a text. A piece has a length and the number of
/// its sub-stream.
pub(crate) fn piece_list(pieces: &[(usize, usize)]) -> Vec<u8> {
    let mut stream = b"QLSTV.01".to_vec();
    stream.extend(be32(pieces.len()));
    for (len, number) in pieces {
        stream.extend([be32(*len), be32(*number)].concat());
    }
    stream
}

pub(crate) fn keep(count: usize) -> Vec<u8> {
    [&[0][..], &be32(count)].concat()
}

pub(crate) fn change(flags: u32) -> Vec<u8> {
    [&[0xFE, 20, 4][..], &flags.to_be_bytes(), &[0xFF, 0]].concat()
}

pub(crate) fn store(streams: &[Vec<u8>]) -> Vec<u8> {
    store_of_blocks(64, streams)
}

pub(crate) fn store_of_blocks(block: usize, streams: &[Vec<u8>]) -> Vec<u8> {
    let mut blocks = Vec::new();
    let mut entries = Vec::new();
    for (number, stream) in streams.iter().enumerate() {
        let first = blocks.len() / block;
        let count = stream.len().div_ceil(block);
        entries.extend([number, 0, stream.len(), count, 0].map(be32).concat());
        entries.extend((first..first + count).flat_map(be32));
        blocks.extend(stream);
        blocks.resize(blocks.len().next_multiple_of(block), 0);
    }
    let mut store = b"SsmgV.01".to_vec();
    let counts = [streams.len(), block, blocks.len() / block];
    store.extend(counts.map(be32).concat());
    store.extend(blocks);
    store.extend(entries);
    store
}

pub(crate) fn jtd(units: &[u16]) -> Vec<u8> {
    let store = store(&[text_stream(units, &[])]);
    cfb(&[("DocumentText", store)])
}

pub(crate) fn file(document_text: Vec<u8>) -> Vec<u8> {
    let summary = ("\u{5}SummaryInformation", summary());
    cfb(&[("DocumentText", document_text), summary])
}

pub(crate) fn summary() -> Vec<u8> {
    property_set(&[
        (1, Property::Codepage(932)),
        // The code page 932 bytes of 報告書 and 山田.
        (2, Property::Bytes(b"\x95\xF1\x8D\x90\x8F\x91")),
        (4, Property::Bytes(b"\x8ER\x93c")),
        (12, Property::Time(CREATED)),
    ])
}

pub(crate) fn document_store() -> Vec<u8> {
    let bold = 3..6;
    let mut units = text("本文の重要な語。\n漢字");
    units.extend(reading("かんじ"));
    units.push(PARAGRAPH_END);
    units.extend(top_line(20));
    units.extend(ruled_line(&[1, 11, 21], &["品目", "数量"], true));
    units.extend(ruled_line(&[1, 11, 21], &["りん", "3\n4"], false));
    units.extend(ruled_line(&[1, 11, 21], &["ご", ""], true));
    units.extend(ruled_line(&[1, 21], &["備考"], true));
    units.extend(text("終わり\n"));
    let events = [
        keep(bold.start),
        change(BOLD),
        keep(bold.len() - 1),
        change(0),
    ];
    store(&[text_stream(&units, &events.concat())])
}

pub(crate) fn document() -> Vec<u8> {
    file(document_store())
}

pub(crate) const DOCUMENT_OUTLINE: &str = "\
meta author: 山田
meta date: 2024-03-05T14:30:00Z
meta title: 報告書
para: 本文の[b:重要な]語。
para: 漢字(かんじ)
td: 品目 | 数量
td: りんご | para: 3 para: 4
td: 備考
para: 終わり";

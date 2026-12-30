use crate::{accepts, refusal};
use std::collections::BTreeMap;
use weavon_safe_output::GrammarId::SafeFontV1;

type Tables = BTreeMap<[u8; 4], Vec<u8>>;

fn sum(bytes: &[u8]) -> u32 {
    let words = bytes.chunks(4).map(|c| {
        let mut word = [0; 4];
        word[..c.len()].copy_from_slice(c);
        u32::from_be_bytes(word)
    });
    words.fold(0, u32::wrapping_add)
}

fn words(values: &[i32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|v| (*v as u16).to_be_bytes())
        .collect()
}

fn build(tables: &Tables) -> Vec<u8> {
    let count = tables.len() as u16;
    let level = count.ilog2() as u16;
    let range = 16 << level;
    let mut out = vec![0, 1, 0, 0];
    out.extend(
        [count, range, level, count * 16 - range]
            .iter()
            .flat_map(|v| v.to_be_bytes()),
    );
    let mut body = vec![];
    let mut head = 0;
    for (tag, bytes) in tables {
        let offset = 12 + 16 * tables.len() + body.len();
        let mut bytes = bytes.clone();
        if tag == b"head" {
            head = offset + 8;
            bytes[8..12].fill(0);
        }
        out.extend(tag);
        for v in [sum(&bytes), offset as u32, bytes.len() as u32] {
            out.extend(v.to_be_bytes());
        }
        body.extend(bytes);
        body.resize(body.len().next_multiple_of(4), 0);
    }
    out.extend(body);
    let adjustment = 0xb1b0_afba_u32.wrapping_sub(sum(&out));
    out[head..head + 4].copy_from_slice(&adjustment.to_be_bytes());
    out
}

fn triangle() -> Vec<u8> {
    let mut glyph = words(&[1, 0, 0, 100, 100, 2, 0]);
    glyph.extend([0x31, 0x33, 0x27, 100, 50, 100]);
    glyph
}

fn composite(target: i32, more: &[i32]) -> Vec<u8> {
    words(&[&[-1, 0, 0, 100, 100, 0x0203, target, 0, 0][..], more].concat())
}

fn outlines(tables: &mut Tables, glyphs: &[Vec<u8>]) {
    let mut glyf = vec![];
    let mut loca = vec![0];
    for glyph in glyphs {
        glyf.extend(glyph);
        glyf.resize(glyf.len().next_multiple_of(4), 0);
        loca.push(glyf.len() as i32 / 2);
    }
    tables.insert(*b"glyf", glyf);
    tables.insert(*b"loca", words(&loca));
}

fn font() -> Tables {
    let mut tables = Tables::new();
    let mut head = vec![0; 54];
    head[..4].copy_from_slice(&[0, 1, 0, 0]);
    head[12..16].copy_from_slice(&[0x5f, 0x0f, 0x3c, 0xf5]);
    head[18..20].copy_from_slice(&[3, 232]);
    head[36..44].copy_from_slice(&words(&[0, 0, 100, 100]));
    tables.insert(*b"head", head);
    let mut hhea = vec![0; 36];
    hhea[1] = 1;
    hhea[35] = 2;
    tables.insert(*b"hhea", hhea);
    tables.insert(*b"hmtx", words(&[500, 0, 600, 0, 0, 0]));
    tables.insert(
        *b"maxp",
        words(&[1, 0, 4, 3, 1, 3, 1, 2, 0, 0, 0, 0, 0, 0, 1, 2]),
    );
    let mut cmap = words(&[
        0, 1, 3, 1, 0, 12, 4, 32, 0, 4, 4, 1, 0, 66, -1, 0, 65, -1, -64, 1,
    ]);
    cmap.extend([0; 4]);
    tables.insert(*b"cmap", cmap);
    outlines(
        &mut tables,
        &[triangle(), composite(0, &[]), composite(1, &[]), vec![]],
    );
    tables
}

fn fits(edit: impl FnOnce(&mut Tables)) -> bool {
    let mut tables = font();
    assert!(accepts(SafeFontV1, &build(&tables)));
    edit(&mut tables);
    accepts(SafeFontV1, &build(&tables))
}

fn with(tag: &[u8; 4], bytes: Vec<u8>) -> bool {
    fits(|t| {
        t.insert(*tag, bytes);
    })
}

fn patch(tag: &[u8; 4], at: usize, value: i32) -> bool {
    fits(|t| {
        let bytes = t.get_mut(tag).unwrap();
        bytes[2 * at..2 * at + 2].copy_from_slice(&words(&[value]));
    })
}

#[test]
fn glyphs_stay_inside_the_profile() {
    assert!(fits(|_| ()));
    let glyphs = |list: &[Vec<u8>]| fits(|t| outlines(t, list));
    let base = [triangle(), composite(0, &[]), composite(1, &[]), vec![]];
    let change = |i: usize, glyph: Vec<u8>| {
        let mut list = base.clone();
        list[i] = glyph;
        glyphs(&list)
    };
    assert!(!change(3, composite(2, &[])));
    assert!(!patch(b"maxp", 15, 1));
    assert!(change(3, composite(0, &[])));
    assert!(!change(1, composite(1, &[])));
    assert!(!change(1, composite(2, &[])));
    assert!(!change(1, composite(4, &[])));
    let mut two = composite(0, &[]);
    two[10] = 0x02;
    two[11] = 0x23;
    two.extend(words(&[0x0203, 0, 5, 5]));
    assert!(!change(1, two));
    let mut box_ = triangle();
    box_[7] = 99;
    assert!(!change(0, box_));
    let mut tail = triangle();
    tail.extend([0, 0, 0, 0]);
    assert!(!change(0, tail));
    let mut program = composite(0, &[]);
    program[10] = 0x03;
    program.extend([0, 1, 0]);
    assert!(!change(1, program));
}

#[test]
fn metrics_and_maps_agree_with_the_glyph_count() {
    assert!(!patch(b"maxp", 2, 5));
    assert!(!patch(b"maxp", 3, 2));
    assert!(!patch(b"hhea", 17, 3));
    assert!(!patch(b"hhea", 17, 0));
    assert!(!patch(b"head", 6, 1));
    assert!(!patch(b"head", 9, 15));
    assert!(!patch(b"cmap", 17, 1));
    assert!(!patch(b"cmap", 18, -60));
    assert!(!patch(b"cmap", 20, 4));
    assert!(!patch(b"cmap", 2, 1));
    assert!(!fits(|t| t.get_mut(b"hmtx").unwrap().extend([0, 0])));
    assert!(!fits(|t| t.get_mut(b"cmap").unwrap().extend([0, 0, 0, 0])));
    for tag in [
        b"head", b"hhea", b"hmtx", b"maxp", b"cmap", b"loca", b"glyf",
    ] {
        assert!(!fits(|t| drop(t.remove(tag))), "{tag:?}");
    }
}

fn names(text: &[u8], platform: [i32; 3], len: i32) -> Vec<u8> {
    let mut out = words(&[0, 1, 18, platform[0], platform[1], platform[2], 1, len, 0]);
    out.extend(text);
    out
}

#[test]
fn names_and_glyph_labels_are_text() {
    let unicode = words(&[0x41, 0xd83d, -0x2200]);
    assert!(with(b"name", names(&unicode, [3, 1, 0x409], 6)));
    assert!(with(b"name", names(b"Abc", [1, 0, 0], 3)));
    assert!(!with(b"name", names(&unicode, [3, 1, 0x409], 4)));
    assert!(!with(b"name", names(&unicode[..4], [3, 1, 0x409], 4)));
    assert!(!with(b"name", names(&words(&[7]), [3, 1, 0x409], 2)));
    assert!(!with(b"name", names(b"A\0c", [1, 0, 0], 3)));
    assert!(!with(b"name", names(b"Abcd", [1, 0, 0], 3)));
    assert!(!with(b"name", names(b"Abc", [2, 0, 0], 3)));
    let post = |indices: [i32; 4], labels: &[u8]| {
        let mut out = words(&[2, 0]);
        out.extend([0; 28]);
        out.extend(words(&[4]));
        out.extend(words(&indices));
        out.extend(labels);
        with(b"post", out)
    };
    assert!(post([0, 258, 3, 259], b"\x01A\x03a.b"));
    assert!(post([0, 1, 2, 3], b""));
    assert!(!post([0, 258, 3, 259], b"\x01A"));
    assert!(!post([0, 259, 3, 258], b"\x01A\x03a.b"));
    assert!(!post([0, 258, 3, 4], b"\x01A\x03a.b"));
    assert!(!post([0, 258, 3, 4], b"\x01 "));
    assert!(!post([0, 258, 3, 4], b"\x00"));
}

fn layout(lookup: &[i32]) -> Vec<u8> {
    let head = [
        1, 0, 10, 30, 44, 1, 0x4446, 0x4c54, 8, 4, 0, 0, -1, 1, 0, 1, 0x6c69, 0x6761, 8, 0, 1, 0,
        1, 4,
    ];
    words(&[&head[..], lookup].concat())
}

#[test]
fn layout_tables_cover_every_byte_once() {
    let ligature = [4, 0, 1, 8, 1, 8, 1, 14, 1, 1, 0, 1, 4, 3, 2, 1];
    assert!(with(b"GSUB", layout(&ligature)));
    let gsub = |at: usize, value: i32| {
        let mut lookup = ligature;
        lookup[at] = value;
        with(b"GSUB", layout(&lookup))
    };
    assert!(gsub(13, 2));
    assert!(!gsub(0, 5));
    assert!(!gsub(1, 0x20));
    assert!(!gsub(1, 0x10));
    assert!(!gsub(3, 10));
    assert!(!gsub(9, 2));
    assert!(!gsub(10, 4));
    assert!(!gsub(13, 4));
    assert!(!gsub(14, 3));
    assert!(!gsub(15, 9));
    let trailing = [&ligature[..], &[0]].concat();
    assert!(!with(b"GSUB", layout(&trailing)));
    let kerning = [2, 0, 1, 8, 1, 18, 4, 0, 1, 12, 1, 2, -50, 1, 1, 1];
    assert!(with(b"GPOS", layout(&kerning)));
    let gpos = |at: usize, value: i32| {
        let mut lookup = kerning;
        lookup[at] = value;
        with(b"GPOS", layout(&lookup))
    };
    assert!(gpos(12, 50));
    assert!(!gpos(6, 5));
    assert!(!gpos(6, 0x104));
    assert!(!gpos(11, 9));
    assert!(!gpos(5, 12));
}

#[test]
fn unknown_or_orphan_tables_are_refused() {
    assert!(!with(b"fpgm", vec![0, 0]));
    assert!(!with(b"DSIG", vec![0; 8]));
    assert!(!with(b"CFF ", vec![0; 8]));
    assert!(!with(b"vmtx", words(&[1, 1, 1, 1, 1])));
    let mut vhea = vec![0; 36];
    vhea[1] = 1;
    vhea[35] = 1;
    assert!(fits(|t| {
        t.insert(*b"vhea", vhea.clone());
        t.insert(*b"vmtx", words(&[1000, 0, 0, 0, 0]));
    }));
    assert!(!with(b"vhea", vhea));
}

#[test]
fn a_refusal_points_into_the_faulty_table() {
    let offset = |tag: &[u8; 4], file: &[u8]| {
        let entry = file.windows(4).position(|w| w == tag).unwrap();
        let field = |i: usize| u32::from_be_bytes(file[i..i + 4].try_into().unwrap()) as usize;
        field(entry + 8)..field(entry + 8) + field(entry + 12) + 1
    };
    let faults: [(&[u8; 4], usize, i32); 6] = [
        (b"glyf", 1, 1),
        (b"head", 9, 15),
        (b"cmap", 18, -60),
        (b"maxp", 8, 1),
        (b"loca", 0, 1),
        (b"hhea", 17, 0),
    ];
    for (tag, at, value) in faults {
        let mut tables = font();
        let bytes = tables.get_mut(tag).unwrap();
        bytes[2 * at..2 * at + 2].copy_from_slice(&words(&[value]));
        let file = build(&tables);
        let found = refusal(SafeFontV1, &file).unwrap();
        let table = offset(tag, &file);
        assert!(table.contains(&found), "{tag:?} {found} {table:?}");
    }
}

#[test]
fn negative_contour_count_is_not_a_simple_glyph() {
    assert!(!fits(|tables| {
        tables.get_mut(b"head").unwrap()[51] = 1;
        tables.get_mut(b"maxp").unwrap()[6..10].copy_from_slice(&words(&[32768, 32768]));
        let mut glyph = words(&[0x8000, 0, 0, 0, 0]);
        glyph.extend((0..32768u16).flat_map(u16::to_be_bytes));
        glyph.extend([0, 0]);
        glyph.extend([0x38, 0xff].repeat(128));
        let end = glyph.len() as u32;
        tables.insert(*b"glyf", glyph);
        let offsets = [0, end, end, end, end];
        tables.insert(
            *b"loca",
            offsets.into_iter().flat_map(u32::to_be_bytes).collect(),
        );
    }));
}

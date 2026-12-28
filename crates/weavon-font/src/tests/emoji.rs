//! Tests of the glyphs of emoji sequences with tables that the tests build.

use super::*;

const WOMAN: char = '\u{1F469}';
const JOINER: char = '\u{200D}';
const LAPTOP: char = '\u{1F4BB}';
const HEART: char = '\u{2764}';
const SELECTOR: char = '\u{FE0F}';

/// Glyph 5 shows `WOMAN JOINER LAPTOP`, and glyph 6 shows `HEART SELECTOR`.
fn emoji_font(tables: Vec<([u8; 4], Vec<u8>)>) -> Vec<u8> {
    let letters = [
        (HEART, 4),
        (JOINER, 2),
        (SELECTOR, 7),
        (LAPTOP, 3),
        (WOMAN, 1),
    ];
    let mut map = letters.map(|(c, glyph)| (u32::from(c), glyph));
    map.sort_unstable();
    let cmap = build_cmap(&map).expect("cmap");
    font(&vec![square(); 8], cmap, tables)
}

/// A `GSUB` table with one `ccmp` lookup of the ligature `1 2 3` = `5`.
fn ccmp() -> Vec<u8> {
    let mut out = u16s(&[1, 0, 10, 12, 26]);
    out.extend(u16s(&[0, 1]));
    out.extend(b"ccmp");
    out.extend(u16s(&[8, 0, 1, 0]));
    out.extend(u16s(&[1, 4, 4, 0, 1, 8]));
    out.extend(u16s(&[1, 20, 1, 8, 1, 4, 5, 3, 2, 3]));
    out.extend(u16s(&[1, 1, 1]));
    out
}

fn longs(values: &[u32]) -> Vec<u8> {
    values
        .iter()
        .flat_map(|value| value.to_be_bytes())
        .collect()
}

/// A subtable of a `morx` state machine. `classes` starts with glyph 1.
fn machine(
    kind: u32,
    classes: &[u16],
    states: &[&[u16]],
    entries: &[&[u16]],
    more: &[Vec<u8>],
) -> Vec<u8> {
    let count = states.first().expect("a state").len();
    let glyphs = u16::try_from(classes.len()).expect("count");
    let mut class_table = u16s(&[8, 1, glyphs]);
    class_table.extend(u16s(classes));
    let parts = [class_table, u16s(&states.concat()), u16s(&entries.concat())];
    let mut at = 4 * (4 + more.len());
    let mut head = longs(&[u32::try_from(count).expect("count")]);
    let mut body = Vec::new();
    for part in parts.iter().chain(more) {
        head.extend(longs(&[u32::try_from(at).expect("offset")]));
        body.extend(part);
        at += part.len();
    }
    let size = u32::try_from(12 + head.len() + body.len()).expect("size");
    [longs(&[size, kind, 1]), head, body].concat()
}

fn morx(subtables: &[Vec<u8>]) -> Vec<u8> {
    let body = subtables.concat();
    let size = u32::try_from(16 + body.len()).expect("size");
    let count = u32::try_from(subtables.len()).expect("count");
    [longs(&[0x0002_0000, 1, 1, size, 0, count]), body].concat()
}

/// The ligature `1 2 3` = `5`, and glyph 4 before glyph 7 becomes glyph 6.
fn emoji_morx() -> Vec<u8> {
    let sum_zero = |glyph: u32| glyph.wrapping_neg() & 0x3FFF_FFFF;
    let ligature = machine(
        2,
        &[4, 5, 6],
        &[
            &[0, 0, 0, 0, 1, 0, 0],
            &[0, 0, 0, 0, 1, 0, 0],
            &[0, 0, 0, 0, 1, 2, 0],
            &[0, 0, 0, 0, 1, 0, 3],
        ],
        &[
            &[0, 0, 0],
            &[2, 0x8000, 0],
            &[3, 0x8000, 0],
            &[0, 0xA000, 0],
        ],
        &[
            longs(&[sum_zero(3), sum_zero(2), 0x8000_0000 | sum_zero(1)]),
            u16s(&[0]),
            u16s(&[5]),
        ],
    );
    let mut lookup = longs(&[4]);
    lookup.extend(u16s(&[6, 4, 1, 4, 0, 0, 4, 6]));
    let context = machine(
        1,
        &[1, 1, 1, 4, 1, 1, 5],
        &[
            &[0, 0, 0, 0, 1, 0],
            &[0, 0, 0, 0, 1, 0],
            &[0, 0, 0, 0, 1, 2],
        ],
        &[
            &[0, 0, 0xFFFF, 0xFFFF],
            &[2, 0x8000, 0xFFFF, 0xFFFF],
            &[0, 0, 0, 0xFFFF],
        ],
        &[lookup],
    );
    morx(&[ligature, context])
}

fn shaped(font: &[u8], text: &str) -> Vec<(u16, String)> {
    let face = FaceData::new(font.to_vec(), &FontLimits::default()).expect("parse");
    let faces = vec![Arc::new(face)];
    let run = shape(text, &FontStack { faces }, Direction::Ltr);
    let glyphs = run.glyphs.into_iter();
    glyphs
        .map(|g| (g.glyph.0, text[g.cluster].to_owned()))
        .collect()
}

#[test]
fn an_emoji_sequence_becomes_the_glyph_of_the_font() {
    let text: String = [WOMAN, JOINER, LAPTOP].iter().collect();
    for table in [(*b"GSUB", ccmp()), (*b"morx", emoji_morx())] {
        let font = emoji_font(vec![table]);
        assert_eq!(shaped(&font, &text), [(5, text.clone())]);
        let twice = text.repeat(2);
        assert_eq!(
            shaped(&font, &twice),
            [(5, text.clone()), (5, text.clone())]
        );
    }
    let plain = [(1, format!("{WOMAN}{JOINER}")), (3, LAPTOP.to_string())];
    assert_eq!(shaped(&emoji_font(vec![]), &text), plain);
}

#[test]
fn a_context_replaces_the_glyph_before_a_variation_selector() {
    let text: String = [HEART, SELECTOR].iter().collect();
    let font = emoji_font(vec![(*b"morx", emoji_morx())]);
    assert_eq!(shaped(&font, &text), [(6, text)]);
    assert_eq!(shaped(&font, &HEART.to_string()), [(4, HEART.to_string())]);
}

#[test]
fn a_damaged_emoji_table_keeps_the_text() {
    let text: String = [WOMAN, JOINER, LAPTOP, HEART, SELECTOR].iter().collect();
    for (tag, table) in [(*b"GSUB", ccmp()), (*b"morx", emoji_morx())] {
        for at in 0..table.len() {
            for value in [0, 1, 0x7F, 0xFF] {
                let mut damaged = table.clone();
                damaged[at] = value;
                let glyphs = shaped(&emoji_font(vec![(tag, damaged)]), &text);
                let read: String = glyphs.iter().map(|(_, text)| text.as_str()).collect();
                assert_eq!(read, text, "byte {at} of {tag:?} is {value}");
            }
        }
    }
}

#[test]
fn a_variation_selector_selects_the_font_with_pictures() {
    let load = |tables| {
        let font = FaceData::new(emoji_font(tables), &FontLimits::default());
        Arc::new(font.expect("parse"))
    };
    let faces = vec![load(vec![]), load(vec![(*b"COLR", vec![0; 14])])];
    let stack = FontStack { faces };
    let face_of = |text: &str| shape(text, &stack, Direction::Ltr).glyphs[0].face;
    assert_eq!(face_of("\u{2764}"), 0);
    assert_eq!(face_of("\u{2764}\u{FE0F}"), 1);
}

#[test]
fn a_color_font_first_shows_its_letters_but_not_text_symbols() {
    let chars = [
        ('A', 5),
        ('\u{1F600}', 1),
        ('\u{2708}', 2),
        ('\u{2764}', 3),
        ('\u{FE0E}', 4),
        ('\u{FE0F}', 5),
    ];
    let mut map = chars.map(|(c, g)| (u32::from(c), g));
    map.sort_unstable();
    let cmap = build_cmap(&map).expect("cmap");
    let make = |tables| {
        let bytes = font(&vec![square(); 6], cmap.clone(), tables);
        Arc::new(FaceData::new(bytes, &FontLimits::default()).expect("parse"))
    };
    let stack = FontStack {
        faces: vec![make(vec![(*b"COLR", vec![0; 14])]), make(vec![])],
    };
    let face_of = |text: &str| shape(text, &stack, Direction::Ltr).glyphs[0].face;
    assert_eq!(face_of("\u{1F600}"), 0);
    assert_eq!(face_of("\u{2764}\u{FE0F}"), 0);
    assert_eq!(face_of("\u{2708}"), 1);
    assert_eq!(face_of("\u{2764}"), 1);
    assert_eq!(face_of("\u{2764}\u{FE0E}"), 1);
    assert_eq!(face_of("A"), 0);
    assert_eq!(stack.resolve_cluster("A"), Some(0));
}

fn mark_to_base_gpos(
    base_gid: u16,
    mark_gid: u16,
    base_xy: (i16, i16),
    mark_xy: (i16, i16),
) -> Vec<u8> {
    let mut out = u16s(&[1, 0, 10, 12, 26]);
    out.extend(u16s(&[0, 1]));
    out.extend(b"mark");
    out.extend(u16s(&[8, 0, 1, 0]));
    out.extend(u16s(&[1, 4, 4, 0, 1, 8]));
    let mark_cov_off = 12u16;
    let base_cov_off = 18u16;
    let mark_arr_off = 24u16;
    let base_arr_off = 36u16;
    out.extend(u16s(&[
        1,
        mark_cov_off,
        base_cov_off,
        1,
        mark_arr_off,
        base_arr_off,
    ]));
    out.extend(u16s(&[1, 1, mark_gid]));
    out.extend(u16s(&[1, 1, base_gid]));
    out.extend(u16s(&[1, 0, 6, 1]));
    out.extend(mark_xy.0.to_be_bytes());
    out.extend(mark_xy.1.to_be_bytes());
    out.extend(u16s(&[1, 4, 1]));
    out.extend(base_xy.0.to_be_bytes());
    out.extend(base_xy.1.to_be_bytes());
    out
}

#[test]
fn couple_sequence_applies_gpos_mark_to_base_offset_and_zeroes_mark_advance() {
    let mut lookup = longs(&[4]);
    lookup.extend(u16s(&[6, 4, 2, 1, 0, 0, 1, 5, 3, 6]));
    let context = machine(
        1,
        &[4, 5, 6],
        &[
            &[0, 0, 0, 0, 1, 0, 0],
            &[0, 0, 0, 0, 1, 2, 0],
            &[0, 0, 0, 0, 1, 0, 3],
            &[0, 0, 0, 0, 1, 0, 0],
        ],
        &[
            &[0, 0, 0xFFFF, 0xFFFF],
            &[1, 0x8000, 0xFFFF, 0xFFFF],
            &[2, 0x0000, 0xFFFF, 0xFFFF],
            &[0, 0x0000, 0, 0],
        ],
        &[lookup],
    );
    let gpos = mark_to_base_gpos(5, 6, (0, 0), (0, 0));
    let bytes = emoji_font(vec![(*b"morx", morx(&[context])), (*b"GPOS", gpos)]);
    let face = Arc::new(FaceData::new(bytes, &FontLimits::default()).expect("parse"));
    let adv = face.face().advance(GlyphId(5));
    let stack = FontStack { faces: vec![face] };
    let text: String = [WOMAN, JOINER, LAPTOP].iter().collect();
    for dir in [Direction::Ltr, Direction::Rtl] {
        let run = shape_placed(&text, &stack, dir);
        assert_eq!(run.glyphs.len(), 2, "dir={dir:?}");
        assert_eq!(run.glyphs[0].glyph.glyph, GlyphId(5));
        assert_eq!(run.glyphs[1].glyph.glyph, GlyphId(6));
        assert_eq!(run.glyphs[0].x_offset, 0, "dir={dir:?}");
        assert_eq!(run.glyphs[1].x_offset, -(adv as i16), "dir={dir:?}");
        assert_eq!(run.glyphs[1].y_offset, 0, "dir={dir:?}");
        let total: i32 = run
            .glyphs
            .iter()
            .map(|g| i32::from(g.glyph.advance) + i32::from(g.glyph.kern))
            .sum();
        assert_eq!(total, i32::from(adv), "dir={dir:?}");
        let legacy = shape(&text, &stack, dir);
        assert_eq!(legacy.glyphs.len(), 2, "dir={dir:?}");
        assert_eq!(legacy.glyphs[0], run.glyphs[0].glyph);
        assert_eq!(legacy.glyphs[1], run.glyphs[1].glyph);
    }
}

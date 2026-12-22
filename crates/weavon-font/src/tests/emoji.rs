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

/// The glyphs of a text, each with the characters that it stands for.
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

#![cfg(test)]
//! The font parser on small font files that the tests make.

mod common;

use common::{Font, arial, assemble, collection};
use weavon_office_metrics::{FontMetrics, Hhea, Os2, SfntError};

fn error(data: &[u8]) -> Option<SfntError> {
    FontMetrics::parse(data, 0).err()
}

#[test]
fn each_metric_field_is_read() {
    let data = arial().build();
    let font = FontMetrics::parse(&data, 0).unwrap();
    assert_eq!((font.units_per_em.get(), font.num_glyphs), (2048, 4));
    assert_eq!(
        font.hhea,
        Hhea {
            ascender: 1854,
            descender: -434,
            line_gap: 67,
            number_of_h_metrics: std::num::NonZeroU16::new(2).unwrap(),
        }
    );
    assert_eq!(
        font.os2,
        Some(Os2 {
            version: 3,
            weight_class: 400,
            selection: 0x40,
            typo_ascender: 1491,
            typo_descender: -431,
            typo_line_gap: 307,
            win_ascent: 1854,
            win_descent: 434,
        })
    );
}

#[test]
fn a_glyph_after_the_last_metric_has_the_last_advance_width() {
    let data = arial().build();
    let font = FontMetrics::parse(&data, 0).unwrap();
    let widths = [0, 1, 2, 3, 4].map(|glyph| font.advance_width(glyph));
    assert_eq!(
        widths,
        [Some(1536), Some(1139), Some(1139), Some(1139), None]
    );
}

#[test]
fn the_us_english_windows_name_comes_first() {
    let names = vec![
        (1, 0, 0, 1, "Mac"),
        (3, 1, 0x407, 1, "Deutsch"),
        (0, 3, 0, 1, "Unicode"),
        (3, 1, 0x409, 1, "Curunír CF"),
        (3, 1, 0x409, 2, "Bold Italic"),
    ];
    let mut family = Vec::new();
    for removed in [None, Some(3), Some(2), Some(1)] {
        let mut font = arial();
        font.names.clone_from(&names);
        if let Some(from) = removed {
            font.names.drain(from..4);
        }
        let data = font.build();
        family.push(FontMetrics::parse(&data, 0).unwrap().family().unwrap());
    }
    assert_eq!(family, ["Curunír CF", "Unicode", "Deutsch", "Mac"]);

    let data = Font { names, ..arial() }.build();
    let style = FontMetrics::parse(&data, 0).unwrap().subfamily();
    assert_eq!(style.as_deref(), Some("Bold Italic"));
}

#[test]
fn a_collection_gives_each_face() {
    let mut second = arial();
    second.units_per_em = 1000;
    second.magic = *b"OTTO";
    let data = collection(&[arial(), second]);
    let units = |index| FontMetrics::parse(&data, index).map(|font| font.units_per_em.get());
    assert_eq!(units(0), Ok(2048));
    assert_eq!(units(1), Ok(1000));
    assert_eq!(units(2), Err(SfntError::NoFace(2)));
    assert_eq!(units(u32::MAX), Err(SfntError::NoFace(u32::MAX)));
}

#[test]
fn a_font_without_line_metrics_in_os2_has_none() {
    let mut font = arial();
    font.os2 = None;
    assert!(FontMetrics::parse(&font.build(), 0).unwrap().os2.is_none());

    let mut tables = arial().tables();
    for (tag, table) in &mut tables {
        if tag == b"OS/2" {
            table.truncate(68);
        }
    }
    let data = assemble([0, 1, 0, 0], &tables, 0);
    assert!(FontMetrics::parse(&data, 0).unwrap().os2.is_none());
}

#[test]
fn a_file_that_is_not_a_font_is_an_error() {
    assert_eq!(error(b""), Some(SfntError::NotAFont));
    assert_eq!(error(b"wOF2\0\0\0\0\0\0\0\0"), Some(SfntError::NotAFont));
    let data = arial().build();
    let second = FontMetrics::parse(&data, 1).err();
    assert_eq!(second, Some(SfntError::NoFace(1)));
}

#[test]
fn a_missing_or_invalid_table_is_named() {
    for tag in ["head", "hhea", "hmtx", "maxp"] {
        let mut tables = arial().tables();
        tables.retain(|(name, _)| name != tag.as_bytes());
        let data = assemble([0, 1, 0, 0], &tables, 0);
        assert_eq!(error(&data), Some(SfntError::MissingTable(tag)));

        let mut tables = arial().tables();
        for (name, table) in &mut tables {
            if name == tag.as_bytes() {
                table.truncate(3);
            }
        }
        let data = assemble([0, 1, 0, 0], &tables, 0);
        assert_eq!(error(&data), Some(SfntError::BadTable(tag)));
    }

    let mut font = arial();
    font.units_per_em = 0;
    assert_eq!(error(&font.build()), Some(SfntError::BadTable("head")));
    let mut font = arial();
    font.glyphs = 1;
    assert_eq!(error(&font.build()), Some(SfntError::BadTable("hhea")));
}

#[test]
fn a_damaged_file_never_stops_the_parser() {
    let whole = collection(&[arial(), arial()]);
    let read = |data: &[u8]| {
        for index in 0..3 {
            if let Ok(font) = FontMetrics::parse(data, index) {
                let _ = (font.family(), font.subfamily());
                let _ = [0, 1, u16::MAX].map(|glyph| font.advance_width(glyph));
            }
        }
    };
    for end in 0..whole.len() {
        read(&whole[..end]);
    }
    for at in 0..whole.len() {
        for value in [0x00, 0x7F, 0x80, 0xFF] {
            let mut data = whole.clone();
            data[at] = value;
            read(&data);
        }
    }
}

#[test]
fn an_advance_table_needs_at_least_one_width() {
    let mut font = arial();
    font.advances.clear();
    assert_eq!(error(&font.build()), Some(SfntError::BadTable("hhea")));
    font.advances.push(700);
    let data = font.build();
    let parsed = FontMetrics::parse(&data, 0).unwrap();
    assert_eq!(parsed.advance_width(3), Some(700));
    assert_eq!(parsed.hhea.number_of_h_metrics, std::num::NonZeroU16::MIN);
}

#[test]
fn an_invalid_preferred_name_does_not_hide_a_valid_name() {
    let font = Font {
        names: vec![(3, 1, 0x409, 1, "Broken"), (0, 3, 0, 1, "Fallback")],
        ..arial()
    };
    for (offset, value) in [(16, u16::MAX), (14, 3)] {
        let mut tables = font.tables();
        let (_, names) = tables.iter_mut().find(|(tag, _)| tag == b"name").unwrap();
        names[offset..offset + 2].copy_from_slice(&value.to_be_bytes());
        let data = assemble(font.magic, &tables, 0);
        assert_eq!(
            FontMetrics::parse(&data, 0).unwrap().family().as_deref(),
            Some("Fallback")
        );
    }
}

#[test]
fn a_later_mac_name_can_supply_the_style() {
    let data = Font {
        names: vec![(1, 0, 0, 2, "é"), (1, 0, 0, 2, "Bold")],
        ..arial()
    }
    .build();
    assert_eq!(
        FontMetrics::parse(&data, 0).unwrap().subfamily().as_deref(),
        Some("Bold")
    );
}

#[test]
fn a_truncated_collection_offset_array_is_not_a_font() {
    let data = collection(&[arial(), arial()]);
    for index in [1, 2] {
        assert_eq!(
            FontMetrics::parse(&data[..19], index).err(),
            Some(SfntError::NotAFont)
        );
    }
}

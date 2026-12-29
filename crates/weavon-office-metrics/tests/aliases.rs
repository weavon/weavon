#![cfg(test)]
//! The table of Office families and their open fonts.

#![allow(clippy::unwrap_used, reason = "a helper of a test can panic")]

mod common;

use common::{Font, Os2, arial};
use weavon_office_metrics::{Fit, FontMetrics, LineMetrics, Source, line_metrics, office_family};

fn open_fonts(name: &str, fit: Fit) -> Vec<(&'static str, Source)> {
    let family = office_family(name).unwrap();
    let fonts = family.substitutes.iter().filter(|font| font.fit == fit);
    fonts.map(|font| (font.family, font.source)).collect()
}

#[test]
fn compatifont_comes_before_the_office_pack() {
    use Source::{Compatifont, Croscore, OfficePack};
    for (office, compatifont, pack) in [
        ("Calibri", "Celeborn CF", "Carlito"),
        ("Cambria", "Caladea CF", "Caladea"),
        ("Georgia", "Gelasio CF", "Gelasio"),
        ("Segoe UI", "Sindar CF", "Selawik"),
    ] {
        let expected = [(compatifont, Compatifont), (pack, OfficePack)];
        assert_eq!(open_fonts(office, Fit::Widths), expected, "{office}");
    }
    for (office, compatifont, pack, croscore) in [
        ("Arial", "Arimo CF", "Liberation Sans", "Arimo"),
        ("Times New Roman", "Tinos CF", "Liberation Serif", "Tinos"),
        ("Courier New", "Curunír CF", "Liberation Mono", "Cousine"),
    ] {
        let expected = [
            (compatifont, Compatifont),
            (pack, OfficePack),
            (croscore, Croscore),
        ];
        assert_eq!(open_fonts(office, Fit::Widths), expected, "{office}");
    }
    for (office, compatifont) in [
        ("Aptos", "Intos CF"),
        ("Aptos Display", "Intos Display CF"),
        ("Verdana", "Varda CF"),
        ("Tahoma", "Tulkas CF"),
        ("Comic Sans MS", "Comic Relief CF"),
        ("Arial Narrow", "Arimo Narrow CF"),
        ("Arial Black", "Arimo Black CF"),
    ] {
        let expected = [(compatifont, Compatifont)];
        assert_eq!(open_fonts(office, Fit::Widths), expected, "{office}");
    }
}

#[test]
fn a_family_with_no_font_of_its_widths_takes_a_font_of_its_kind() {
    for (office, first) in [
        ("Consolas", "Curunír CF"),
        ("Trebuchet MS", "Arimo CF"),
        ("Palatino Linotype", "Tinos CF"),
        ("Calibri Light", "Celeborn CF"),
    ] {
        assert_eq!(open_fonts(office, Fit::Widths), [], "{office}");
        assert_eq!(open_fonts(office, Fit::Kind)[0].0, first, "{office}");
    }
}

#[test]
fn each_family_lists_a_font_one_time_and_the_closest_fonts_first() {
    for family in weavon_office_metrics::aliases::OFFICE_FAMILIES {
        let fits: Vec<bool> = family
            .substitutes
            .iter()
            .map(|font| font.fit == Fit::Kind)
            .collect();
        assert!(fits.is_sorted(), "{}", family.name);
        let mut names: Vec<&str> = family.substitutes.iter().map(|font| font.family).collect();
        let count = names.len();
        names.sort_unstable();
        names.dedup();
        assert_eq!(names.len(), count, "{}", family.name);
        if names.first().is_some_and(|name| {
            name.starts_with("Noto ") || matches!(*name, "Caladea Math CF" | "Plumeria CF")
        }) {
            assert_eq!(count, 1, "{}", family.name);
        } else {
            assert!(count >= 3, "{}", family.name);
        }
    }
}

#[test]
fn a_name_from_a_document_finds_its_family() {
    let found = |name| office_family(name).map(|family| family.name);
    for (name, family) in [
        ("calibri", "Calibri"),
        (" Segoe UI ", "Segoe UI"),
        ("\"Courier New\", monospace", "Courier New"),
        ("Times New Roman CYR", "Times New Roman"),
        ("arial ce", "Arial"),
        ("Helvetica", "Arial"),
        ("Times", "Times New Roman"),
        ("Courier", "Courier New"),
        ("SymbolMT", "Symbol"),
        ("Wingdings 2", "Wingdings"),
        ("Wingdings 3", "Wingdings"),
    ] {
        assert_eq!(found(name), Some(family), "{name}");
    }
    for name in [
        "",
        " CE",
        "Calibri CYR",
        "Arial Unicode MS",
        "Celeborn CF",
        "é",
    ] {
        assert_eq!(found(name), None, "{name}");
    }
}

fn gelasio(family: &'static str) -> Font {
    Font {
        hhea: [1900, -700, 0],
        os2: Some(Os2 {
            version: 4,
            weight: 400,
            selection: 0xC0,
            typo: [1900, -700, 0],
            win: [2600, 800],
        }),
        names: vec![(3, 1, 0x409, 1, family)],
        ..arial()
    }
}

#[test]
fn a_substitute_takes_the_line_height_of_the_office_font() {
    let height = |named, family| {
        let data = gelasio(family).build();
        let font = FontMetrics::parse(&data, 0).unwrap();
        assert_eq!(LineMetrics::of(&font).height(), 2600);
        line_metrics(named, &font).height()
    };
    assert_eq!(height("Georgia", "Gelasio"), 2327);
    assert_eq!(height("Georgia", "Georgia"), 2600);
    assert_eq!(height("Gelasio", "Gelasio"), 2600);
}

#[test]
fn office_families_use_the_measured_regular_face() {
    for (office, open, em, ascent, descent, leading) in [
        ("Cambria Math", "Caladea Math CF", 2048, 6383, 5045, 0),
        ("Leelawadee UI", "Plumeria CF", 2048, 2210, 514, 0),
        ("DengXian", "Noto Clean SC CF", 2048, 1659, 475, 0),
        ("MS Gothic", "Noto Gothic JP CF", 2048, 1760, 288, 0),
        ("SimHei", "Noto Hei SC CF", 2048, 1760, 288, 288),
        ("Yu Gothic", "Noto Sans JP CF", 2048, 2017, 619, 645),
        ("Malgun Gothic", "Noto Sans KR CF", 2048, 2229, 495, 0),
        ("Microsoft YaHei", "Noto Sans SC CF", 2048, 2167, 536, 0),
        ("Microsoft JhengHei", "Noto Sans TC CF", 2048, 2203, 521, 0),
        ("MS Mincho", "Noto Serif JP CF", 2048, 1760, 288, 0),
        ("SimSun", "Noto Serif SC CF", 2048, 1760, 288, 288),
        ("PMingLiU", "Noto Serif TC CF", 2048, 1640, 408, 408),
        ("Symbol", "Noto Symbols CF", 1000, 3105, 2550, 0),
        ("Wingdings", "Noto Symbols CF", 1000, 3105, 2550, 0),
        ("Webdings", "Noto Symbols CF", 1000, 3105, 2550, 0),
    ] {
        let family = office_family(office).unwrap();
        let first = family.substitutes[0];
        assert_eq!((first.family, first.source), (open, Source::Compatifont));
        let line = family.line;
        assert_eq!(
            (
                line.units_per_em.get(),
                line.ascent,
                line.descent,
                line.leading
            ),
            (em, ascent, descent, leading),
            "{office}"
        );
    }
}

#[test]
fn native_helvetica_keeps_its_own_metrics() {
    let data = gelasio("Helvetica").build();
    let font = FontMetrics::parse(&data, 0).unwrap();
    assert_eq!(
        line_metrics("helvetica, sans-serif", &font),
        LineMetrics::of(&font)
    );
    assert_eq!(
        line_metrics("Arial", &font),
        office_family("Arial").unwrap().line
    );
}

#[test]
fn substitute_styles_use_their_office_baselines() {
    for (office, style, expected) in [
        ("Arial Narrow", "Regular", [1888, 431, 31]),
        ("Arial Narrow", "Bold", [1910, 431, 9]),
        ("Arial Narrow", "Italic", [1873, 431, 46]),
        ("Arial Narrow", "Bold Italic", [1916, 434, 0]),
        ("Yu Gothic", "Bold", [2024, 612, 645]),
    ] {
        let mut other = gelasio("Other");
        other.names.push((3, 1, 0x409, 2, style));
        let data = other.build();
        let line = line_metrics(office, &FontMetrics::parse(&data, 0).unwrap());
        assert_eq!(
            [line.ascent, line.descent, line.leading],
            expected,
            "{office} {style}"
        );
    }
}

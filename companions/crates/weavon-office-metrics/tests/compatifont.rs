//! Use the complete Compatifont 0.3.1 set. The source checkout omits the East
//! Asian faces. Its font manifests list the files and their checksums.
//!
//! ```sh
//! WEAVON_COMPATIFONT_DIR=<folder> cargo test --test compatifont -- --ignored --nocapture
//! ```

use std::collections::BTreeMap;
use std::error::Error;
use std::path::{Path, PathBuf};
use std::{env, fs, io};

use weavon_office_metrics::aliases::OFFICE_FAMILIES;
use weavon_office_metrics::{Compat, Fit, FontMetrics, LineMetrics, Source, line_metrics};

type Result<T> = std::result::Result<T, Box<dyn Error>>;

/// The `hhea`, `sTypo` and `usWin` values of a Regular face, and the height in
/// points of a single-spaced line at 11 points.
struct Expected {
    family: &'static str,
    hhea: [i16; 3],
    typo: [i16; 3],
    win: [u16; 2],
    single_at_11: f64,
}

const fn expected(
    family: &'static str,
    hhea: [i16; 3],
    typo: [i16; 3],
    win: [u16; 2],
    single_at_11: f64,
) -> Expected {
    Expected {
        family,
        hhea,
        typo,
        win,
        single_at_11,
    }
}

#[rustfmt::skip]
const FAMILIES: [Expected; 7] = [
    expected("Celeborn CF", [1536, -512, 452], [1536, -512, 452], [1950, 550], 13.4277),
    expected("Caladea CF", [1946, -455, 0], [1593, -455, 353], [1946, 455], 12.8960),
    expected("Arimo CF", [1854, -434, 67], [1491, -431, 307], [1854, 434], 12.6489),
    expected("Tinos CF", [1825, -443, 87], [1420, -442, 307], [1825, 443], 12.6489),
    expected("Curunír CF", [1705, -615, 0], [1255, -386, 0], [1705, 615], 12.4609),
    expected("Gelasio CF", [1878, -449, 0], [1549, -444, 198], [1878, 449], 12.4985),
    expected("Sindar CF", [2210, -514, 0], [1491, -431, 269], [2210, 514], 14.6309),
];

fn font_files(folder: &Path, out: &mut Vec<PathBuf>) -> io::Result<()> {
    for entry in fs::read_dir(folder)? {
        let path = entry?.path();
        if path.is_dir() {
            font_files(&path, out)?;
        } else if path.extension().is_some_and(|extension| extension == "ttf") {
            out.push(path);
        }
    }
    Ok(())
}

/// The bytes of each face, by its family and its style.
fn faces() -> Result<BTreeMap<(String, String), Vec<u8>>> {
    let folder = env::var_os("WEAVON_COMPATIFONT_DIR")
        .ok_or("set WEAVON_COMPATIFONT_DIR to the folder of the Compatifont files")?;
    let mut files = Vec::new();
    font_files(Path::new(&folder), &mut files)?;
    let mut faces = BTreeMap::new();
    for file in files {
        let data = fs::read(&file)?;
        let font = FontMetrics::parse(&data, 0).map_err(|e| format!("{}: {e}", file.display()))?;
        let family = font.family().ok_or("a font has no family name")?;
        let style = font.subfamily().ok_or("a font has no style name")?;
        if faces.insert((family, style), data).is_some() {
            return Err(format!("{} is a second copy of a face", file.display()).into());
        }
    }
    Ok(faces)
}

fn print_row(family: &str, style: &str, font: &FontMetrics<'_>) -> Result<()> {
    let os2 = font.os2.ok_or("a font has no OS/2 table")?;
    let line = LineMetrics::of(font);
    println!(
        "{family:<17}{style:<12}{:>5}{:>7}{:>6}{:>5}{:>7}{:>6}{:>5}{:>7}{:>6}{:>5}{:>6}{:>6}{:>10.4}",
        font.units_per_em,
        font.hhea.ascender,
        font.hhea.descender,
        font.hhea.line_gap,
        os2.typo_ascender,
        os2.typo_descender,
        os2.typo_line_gap,
        os2.win_ascent,
        os2.win_descent,
        os2.weight_class,
        if os2.uses_typo_metrics() {
            "typo"
        } else {
            "win"
        },
        line.height(),
        line.line_box(11.0, &Compat::default()).height(),
    );
    Ok(())
}

#[test]
#[ignore = "I-COMP-02 Needs the Compatifont files in WEAVON_COMPATIFONT_DIR"]
fn compatifont_files_have_the_line_metrics_of_the_office_fonts() -> Result<()> {
    let faces = faces()?;
    println!(
        "{:<17}{:<12}{:>5}{:>18}{:>18}{:>13}{:>5}{:>6}{:>6}{:>10}",
        "family",
        "style",
        "em",
        "hhea asc desc gap",
        "typo asc desc gap",
        "win asc desc",
        "wt",
        "rule",
        "line",
        "11 pt"
    );
    for ((family, style), data) in &faces {
        print_row(family, style, &FontMetrics::parse(data, 0)?)?;
    }

    for expected in &FAMILIES {
        for style in ["Regular", "Bold", "Italic", "Bold Italic"] {
            let key = (expected.family.to_owned(), style.to_owned());
            let data = faces.get(&key).ok_or(format!("no file for {key:?}"))?;
            let font = FontMetrics::parse(data, 0)?;
            let os2 = font.os2.ok_or("a font has no OS/2 table")?;
            let hhea = [font.hhea.ascender, font.hhea.descender, font.hhea.line_gap];
            assert_eq!(font.units_per_em.get(), 2048, "{key:?}");
            assert_eq!(hhea, expected.hhea, "{key:?}");
            assert_eq!([os2.win_ascent, os2.win_descent], expected.win, "{key:?}");
            assert!(!os2.uses_typo_metrics(), "{key:?}");
            if style == "Regular" {
                let typo = [os2.typo_ascender, os2.typo_descender, os2.typo_line_gap];
                assert_eq!(typo, expected.typo, "{key:?}");
            }
            let line = LineMetrics::of(&font).line_box(11.0, &Compat::default());
            let error = (line.height() - expected.single_at_11).abs();
            assert!(error < 0.0001, "{key:?} is {} high", line.height());
        }
    }
    Ok(())
}

#[test]
#[ignore = "I-COMP-02 Needs the Compatifont files in WEAVON_COMPATIFONT_DIR"]
fn each_compatifont_family_has_the_line_of_its_office_family() -> Result<()> {
    let faces = faces()?;
    for office in OFFICE_FAMILIES {
        let open = office.substitutes.first().ok_or("no substitute")?;
        if open.source != Source::Compatifont
            || open.fit == Fit::Kind && open.family != "Noto Symbols CF"
        {
            continue;
        }
        let mut styles = Vec::new();
        for ((family, style), data) in &faces {
            if family != open.family {
                continue;
            }
            let font = FontMetrics::parse(data, 0)?;
            let measured = LineMetrics::of(&font);
            if style == "Regular" {
                assert_eq!(office.line, measured, "{family}");
            }
            assert_eq!(
                line_metrics(office.name, &font),
                measured,
                "{family} {style}"
            );
            styles.push(style.as_str());
        }
        assert!(
            styles.contains(&"Regular"),
            "no Regular face for {}",
            open.family
        );
        if office.name == "Arial Narrow" {
            assert_eq!(styles, ["Bold", "Bold Italic", "Italic", "Regular"]);
        }
        if office.name == "Yu Gothic" {
            assert!(styles.contains(&"Bold"));
        }
    }
    Ok(())
}

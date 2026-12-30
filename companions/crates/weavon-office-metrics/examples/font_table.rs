//! Prints the line metrics of font files, one face for each line.
//!
//! ```sh
//! cargo run --example font_table -- <font file>...
//! ```

use std::error::Error;
use std::{env, fs};

use weavon_office_metrics::{FontMetrics, LineMetrics, SfntError};

fn main() -> Result<(), Box<dyn Error>> {
    println!("family\tstyle\tem\thhea\ttypo\twin\tversion\tglyphs\tascent\tdescent\tleading");
    for path in env::args_os().skip(1) {
        let data = fs::read(&path)?;
        for index in 0.. {
            let font = match FontMetrics::parse(&data, index) {
                Ok(font) => font,
                Err(SfntError::NoFace(1..)) => break,
                Err(error) => return Err(format!("{}: {error}", path.display()).into()),
            };
            let (hhea, os2) = (font.hhea, font.os2);
            let line = LineMetrics::of(&font);
            println!(
                "{}\t{}\t{}\t{:?}\t{:?}\t{:?}\t{:?}\t{}\t{}\t{}\t{}",
                font.family().as_deref().map_or("", |name| name),
                font.subfamily().as_deref().map_or("", |name| name),
                font.units_per_em,
                [hhea.ascender, hhea.descender, hhea.line_gap],
                os2.map(|os2| [os2.typo_ascender, os2.typo_descender, os2.typo_line_gap]),
                os2.map(|os2| [os2.win_ascent, os2.win_descent]),
                os2.map(|os2| os2.version),
                font.num_glyphs,
                line.ascent,
                line.descent,
                line.leading,
            );
        }
    }
    Ok(())
}

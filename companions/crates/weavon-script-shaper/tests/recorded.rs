//! Generated fonts and text with the output of `hb-shape` 15.2.0.
pub mod common;
use common::*;
use weavon_script_shaper::*;

#[test]
fn glyphs_clusters_and_positions_match_the_recorded_output() {
    let mut fonts = 0;
    let mut lines = 0;
    for Recorded {
        name,
        font,
        lines: cases,
    } in recorded()
    {
        let mut fuel = Fuel::new(64 << 20, 100_000_000, 32);
        let font = Font::parse(&font, &mut fuel).unwrap();
        fonts += 1;
        for (text, expected) in cases {
            let shaped = font.shape(&text, &Options::default(), &mut fuel).unwrap();
            assert_eq!(row(&shaped.glyphs), expected, "{name}, {text:?}");
            lines += 1
        }
    }
    assert_eq!((fonts, lines), (43, 1896));
}

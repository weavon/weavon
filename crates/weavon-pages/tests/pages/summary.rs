use weavon_pages::{Color, Fill, Page, PageBoxes, PageItem, PageNumber, Stroke, VectorPath};

use crate::common::{line, point, rect};

fn page_of(items: Vec<PageItem>) -> Page {
    let mut page = Page::new(
        PageNumber::FIRST,
        PageBoxes::new(rect(0.0, 0.0, 612.0, 792.0)),
    );
    page.items = items;
    page
}

fn painted(fill: Option<Fill>, stroke: Option<Stroke>) -> bool {
    let mut path = VectorPath::new(Vec::new(), rect(10.0, 10.0, 20.0, 20.0));
    path.fill = fill;
    path.stroke = stroke;
    page_of(vec![PageItem::Path(path)])
        .summary()
        .ink_bbox
        .is_some()
}

#[test]
fn only_a_fill_or_a_stroke_that_paints_is_ink() {
    let clear = Color::Rgba {
        r: 0,
        g: 0,
        b: 0,
        a: 0,
    };
    let fill = |color: Color, opacity: f32| {
        let mut fill = Fill::new(color);
        fill.opacity = opacity;
        Some(fill)
    };
    let stroke = |color: Color, opacity: f32, width: f32| {
        let mut stroke = Stroke::new(color, width);
        stroke.opacity = opacity;
        Some(stroke)
    };
    let cases = [
        ("no paint", None, None, false),
        (
            "transparent fill",
            fill(Color::Transparent, 1.0),
            None,
            false,
        ),
        ("fill with alpha 0", fill(clear, 1.0), None, false),
        ("fill with opacity 0", fill(Color::BLACK, 0.0), None, false),
        (
            "fill with NaN opacity",
            fill(Color::BLACK, f32::NAN),
            None,
            false,
        ),
        (
            "transparent stroke",
            None,
            stroke(Color::Transparent, 1.0, 1.0),
            false,
        ),
        (
            "stroke with opacity 0",
            None,
            stroke(Color::BLACK, 0.0, 1.0),
            false,
        ),
        ("opaque fill", fill(Color::BLACK, 1.0), None, true),
        (
            "hairline stroke",
            None,
            stroke(Color::BLACK, 1.0, 0.0),
            true,
        ),
        (
            "clear fill with a stroke",
            fill(Color::Transparent, 1.0),
            stroke(Color::BLACK, 1.0, 1.0),
            true,
        ),
    ];
    for (name, fill, stroke, ink) in cases {
        assert_eq!(painted(fill, stroke), ink, "{name}");
    }
}

#[test]
fn a_run_with_nan_opacity_is_invisible() {
    let mut run = line("Serif", 12.0, "hidden", point(72.0, 72.0));
    run.opacity = f32::NAN;
    assert!(run.is_invisible());
    let summary = page_of(vec![PageItem::GlyphRun(run)]).summary();
    assert_eq!(summary.invisible_run_count, 1);
    assert_eq!(summary.ink_bbox, None);
}

#[test]
fn a_run_with_no_glyphs_or_no_usable_size_has_no_font_size_entry() {
    let sized = |size: f32, text: &str| {
        let mut run = line("Serif", 12.0, text, point(72.0, 72.0));
        run.font_size = size;
        PageItem::GlyphRun(run)
    };
    let page = page_of(vec![
        sized(f32::NAN, "nan"),
        sized(f32::INFINITY, "huge"),
        sized(f32::NEG_INFINITY, "-huge"),
        sized(0.0, "zero"),
        sized(0.01, "tiny"),
        sized(7000.0, "poster"),
        sized(9.5, ""),
        sized(-12.0, "mirrored"),
        sized(12.0, "body"),
    ]);
    let summary = page.summary();
    assert_eq!(summary.font_sizes, [(120, 12)]);
    assert_eq!(summary.run_count, 9);
    assert_eq!(summary.glyph_count, 3 + 4 + 5 + 4 + 4 + 6 + 8 + 4);
}

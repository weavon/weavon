//! Tests of the PNG glyph images with tables that the tests build.

use super::*;

fn png(width: u32, height: u32, mark: u8) -> Vec<u8> {
    let mut out = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
    out.extend(width.to_be_bytes());
    out.extend(height.to_be_bytes());
    out.push(mark);
    out
}

fn sbix_image(x: i16, y: i16, kind: &[u8; 4], data: &[u8]) -> Vec<u8> {
    [&i16b(x)[..], &i16b(y), kind, data].concat()
}

fn sbix_strike(pixels_per_em: u16, images: &[Vec<u8>]) -> Vec<u8> {
    let mut out = u16s(&[pixels_per_em, 72]);
    let mut pos = 4 + 4 * (images.len() + 1);
    out.extend(u32::try_from(pos).expect("offset").to_be_bytes());
    for image in images {
        pos += image.len();
        out.extend(u32::try_from(pos).expect("offset").to_be_bytes());
    }
    out.extend(images.concat());
    out
}

fn sbix(strikes: &[Vec<u8>]) -> Vec<u8> {
    let mut out = u16s(&[1, 1]);
    out.extend(u32::try_from(strikes.len()).expect("count").to_be_bytes());
    let mut pos = 8 + 4 * strikes.len();
    for strike in strikes {
        out.extend(u32::try_from(pos).expect("offset").to_be_bytes());
        pos += strike.len();
    }
    out.extend(strikes.concat());
    out
}

fn sbix_font(table: Vec<u8>) -> Vec<u8> {
    let outline = simple(&[
        (200, 100, true),
        (200, 600, true),
        (700, 600, true),
        (700, 100, true),
    ]);
    let glyphs = [vec![], outline.clone(), vec![], vec![], outline, vec![]];
    font(&glyphs, Vec::new(), vec![(*b"sbix", table)])
}

fn sbix_images() -> [Vec<u8>; 6] {
    [
        Vec::new(),
        sbix_image(10, 20, b"png ", &png(50, 40, 1)),
        sbix_image(10, 20, b"png ", &png(50, 40, 2)),
        sbix_image(0, 0, b"dupe", &[0, 1]),
        sbix_image(0, 0, b"flip", &[0, 1]),
        sbix_image(0, 0, b"dupe", &[0, 3]),
    ]
}

fn parse(bytes: &[u8]) -> Face<'_> {
    Face::parse(bytes, &FontLimits::default()).expect("parse")
}

fn edges(bitmap: &GlyphBitmap<'_>) -> [f32; 4] {
    let p = bitmap.placement;
    assert_eq!((p.yx, p.xy), (0.0, 0.0));
    [p.dx, p.dy, p.dx + p.xx, p.dy + p.yy]
}

/// The expected edges are the edges that macOS 27.3 draws for the same
/// tables.
#[test]
fn sbix_images_start_at_the_corner_of_the_outline() {
    let bytes = sbix_font(sbix(&[sbix_strike(100, &sbix_images())]));
    let face = parse(&bytes);
    let read = |g| face.glyph_bitmap(GlyphId(g), 100);
    for (g, mark, expected) in [
        (1, 1, [300.0, 300.0, 800.0, 700.0]),
        (2, 2, [100.0, 200.0, 600.0, 600.0]),
        (3, 1, [100.0, 200.0, 600.0, 600.0]),
        (4, 1, [800.0, 300.0, 300.0, 700.0]),
    ] {
        let bitmap = read(g).expect("image");
        assert_eq!(bitmap.png, png(50, 40, mark), "glyph {g}");
        assert_eq!((bitmap.width, bitmap.height), (50, 40));
        assert_eq!(bitmap.pixels_per_em, 100);
        assert_eq!(edges(&bitmap), expected, "glyph {g}");
    }
    for g in [0, 5, 6, u16::MAX] {
        assert_eq!(read(g), None, "glyph {g}");
    }
}

#[test]
fn a_lookup_selects_the_nearest_large_size() {
    let image = |mark| sbix_image(0, 0, b"png ", &png(8, 8, mark));
    let empty = Vec::new;
    let bytes = font(
        &[square(), square(), square()],
        Vec::new(),
        vec![(
            *b"sbix",
            sbix(&[
                sbix_strike(64, &[empty(), image(64), empty()]),
                sbix_strike(16, &[empty(), image(16), image(17)]),
                sbix_strike(32, &[empty(), image(32), image(33)]),
            ]),
        )],
    );
    let face = parse(&bytes);
    let selected = |g, size| {
        let bitmap = face.glyph_bitmap(GlyphId(g), size).expect("image");
        (bitmap.pixels_per_em, bitmap.png.last().copied())
    };
    assert_eq!(selected(1, 1), (16, Some(16)));
    assert_eq!(selected(1, 16), (16, Some(16)));
    assert_eq!(selected(1, 17), (32, Some(32)));
    assert_eq!(selected(1, 200), (64, Some(64)));
    assert_eq!(selected(2, 64), (32, Some(33)));
}

#[test]
fn an_image_that_is_not_a_usable_png_is_left_out() {
    let huge = png(4097, 8, 0);
    let empty_image = png(0, 8, 0);
    for image in [
        sbix_image(0, 0, b"jpg ", &png(8, 8, 0)),
        sbix_image(0, 0, b"png ", b"GIF89a"),
        sbix_image(0, 0, b"png ", &png(8, 8, 0)[..20]),
        sbix_image(0, 0, b"png ", &huge),
        sbix_image(0, 0, b"png ", &empty_image),
        sbix_image(0, 0, b"flip", &[0xFF, 0xFF]),
        sbix_image(0, 0, b"dupe", &[]),
    ] {
        let images = [Vec::new(), image, Vec::new()];
        let table = sbix(&[sbix_strike(16, &images)]);
        let bytes = font(&vec![square(); 3], Vec::new(), vec![(*b"sbix", table)]);
        assert_eq!(parse(&bytes).glyph_bitmap(GlyphId(1), 16), None);
    }
}

const METRICS: [u8; 8] = [40, 50, 5, 30, 60, 0, 0, 60];

fn cbdt_image(format: u16, mark: u8) -> Vec<u8> {
    let file = png(50, 40, mark);
    let metrics = match format {
        17 => &METRICS[..5],
        18 => &METRICS[..],
        _ => &[],
    };
    let len = u32::try_from(file.len()).expect("length").to_be_bytes();
    [metrics, &len, &file].concat()
}

fn cbdt_font(index_format: u16, image_format: u16) -> Vec<u8> {
    let images = [cbdt_image(image_format, 2), cbdt_image(image_format, 3)];
    let size = u32::try_from(images[0].len()).expect("size");
    let short = u16::try_from(size).expect("size");
    let mut table = u16s(&[index_format, image_format]);
    table.extend(4u32.to_be_bytes());
    match index_format {
        1 => table.extend([0, size, 2 * size].map(u32::to_be_bytes).concat()),
        3 => table.extend(u16s(&[0, short, 2 * short])),
        4 => {
            table.extend(2u32.to_be_bytes());
            table.extend(u16s(&[2, 0, 3, short, 0, 2 * short]));
        }
        _ => {
            table.extend(size.to_be_bytes());
            table.extend(METRICS);
            if index_format == 5 {
                table.extend(2u32.to_be_bytes());
                table.extend(u16s(&[2, 3]));
            }
        }
    }
    let ranges = {
        let mut out = u16s(&[2, 3]);
        out.extend(8u32.to_be_bytes());
        out.extend(table);
        out
    };
    let mut index = u16s(&[3, 0, 0, 1]);
    index.extend([56, 0, 1, 0].map(u32::to_be_bytes).concat());
    index.extend([0; 24]);
    index.extend(u16s(&[2, 3]));
    index.extend([100, 50, 32, 1]);
    index.extend(ranges);
    let data = [u16s(&[3, 0]), images.concat()].concat();
    font(
        &vec![square(); 5],
        Vec::new(),
        vec![(*b"CBLC", index), (*b"CBDT", data)],
    )
}

#[test]
fn each_cblc_index_format_finds_the_images() {
    for (index_format, image_format) in [
        (1, 17),
        (1, 18),
        (2, 19),
        (3, 17),
        (3, 18),
        (4, 17),
        (4, 18),
        (5, 19),
    ] {
        let name = format!("index format {index_format}, image format {image_format}");
        let bytes = cbdt_font(index_format, image_format);
        let face = parse(&bytes);
        for g in [2, 3] {
            let bitmap = face.glyph_bitmap(GlyphId(g), 10).expect(&name);
            let mark = u8::try_from(g).expect("glyph");
            assert_eq!(bitmap.png, png(50, 40, mark), "{name}");
            assert_eq!(bitmap.pixels_per_em, 50);
            assert_eq!(edges(&bitmap), [50.0, -200.0, 550.0, 600.0], "{name}");
        }
        for g in [0, 1, 4] {
            assert_eq!(face.glyph_bitmap(GlyphId(g), 10), None, "{name}");
        }
    }
}

#[test]
fn damaged_bitmap_tables_do_not_panic() {
    let read_all = |bytes: &[u8]| {
        let Ok(face) = Face::parse(bytes, &FontLimits::default()) else {
            return;
        };
        for g in 0..face.num_glyphs() {
            for size in [0, 60, u16::MAX] {
                if let Some(bitmap) = face.glyph_bitmap(GlyphId(g), size) {
                    assert!(bitmap.width <= 4096 && bitmap.height <= 4096);
                    assert!(edges(&bitmap).iter().all(|v| v.is_finite()));
                }
            }
        }
    };
    let mut fonts = vec![sbix_font(sbix(&[
        sbix_strike(100, &sbix_images()),
        sbix_strike(50, &sbix_images()),
    ]))];
    for (index_format, image_format) in [(1, 17), (2, 19), (3, 18), (4, 17), (5, 19)] {
        fonts.push(cbdt_font(index_format, image_format));
    }
    for bytes in fonts {
        for at in 0..bytes.len() {
            for byte in [0, 1, 0x7F, 0xFF] {
                let mut damaged = bytes.clone();
                damaged[at] = byte;
                read_all(&damaged);
            }
        }
    }
}

#[test]
fn a_font_of_images_does_not_show_a_part_of_a_sequence() {
    let mut images = sbix_images().to_vec();
    images.resize(8, Vec::new());
    let letters = [(' ', 2), ('1', 6), ('A', 1)].map(|(c, glyph)| (u32::from(c), glyph));
    let cmap = build_cmap(&letters).expect("cmap");
    let table = sbix(&[sbix_strike(100, &images)]);
    let bytes = font(&vec![Vec::new(); 8], cmap, vec![(*b"sbix", table)]);
    let limits = FontLimits::default();
    let pictures = Arc::new(FaceData::new(bytes, &limits).expect("images"));
    assert!(pictures.is_bitmap_only());
    let cmap = build_cmap(&[(u32::from('1'), 1)]).expect("cmap");
    let bytes = font(&vec![square(); 2], cmap, vec![]);
    let outlines = Arc::new(FaceData::new(bytes, &limits).expect("outlines"));
    let mut stack = FontStack::new();
    stack.push(pictures);
    stack.push(outlines);
    let face_of = |c: char| stack.resolve_char(c).map(|(face, _)| face);
    assert_eq!(
        ['A', ' ', '1', 'B'].map(face_of),
        [Some(0), Some(0), Some(1), None]
    );
}

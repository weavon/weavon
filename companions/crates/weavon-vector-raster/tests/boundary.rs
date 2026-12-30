use std::f64::consts::{FRAC_PI_2, PI, TAU};
use weavon_vector_raster::{Command::*, *};

const ID: Affine = Affine::IDENTITY;
const NZ: FillRule = FillRule::NonZero;

fn fuel() -> Fuel {
    Fuel::new(1 << 28, 3_000_000_000, 64)
}
fn stroke(path: &[Command], style: Stroke) -> Mask {
    Mask::stroke((200, 200), path, ID, style, &mut fuel()).unwrap()
}
fn area(mask: &Mask) -> f64 {
    let sum: u64 = mask.rows().flat_map(|(_, _, r)| r).map(|&v| v as u64).sum();
    sum as f64 / 255.
}
fn near(got: f64, want: f64, slack: f64) {
    assert!((got - want).abs() <= slack, "area {got:.2}, want {want:.2}");
}
fn pen(width: f64) -> Stroke<'static> {
    Stroke {
        width,
        ..Stroke::default()
    }
}
fn cover(c: &mut Canvas, color: Color, blend: Blend, f: &mut Fuel) {
    let comp = Composite {
        blend,
        ..Composite::default()
    };
    c.fill(&rectangle(0., 0., 4., 4.), ID, NZ, color.into(), comp, f)
        .unwrap();
}

/// Glyph 1 is a square, x from 100 to 600 and y from 0 to 500. Glyph 2 is a composite of glyph 1.
fn face(bearing: i16, composite: i16, stray: bool) -> Vec<u8> {
    let words = |v: &[i16]| v.iter().flat_map(|x| x.to_be_bytes()).collect::<Vec<u8>>();
    let mut head = vec![0; 54];
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    let mut hhea = vec![0; 36];
    hhea[1] = 1;
    hhea[35] = 3;
    let mut maxp = vec![0; 32];
    maxp[1] = 1;
    maxp[5] = 3;
    let mut glyf = words(&[1, 100, 0, 600, 500, 3, 0]);
    glyf.extend([1, 1, 1, 1]);
    glyf.extend(words(&[100, 500, 0, -500, 0, 0, 500, 0]));
    let split = glyf.len() as i16 / 2;
    glyf.extend(words(&[composite, 100, 0, 600, 500, 2, 1, 0]));
    let loca = words(&[0, 0, split, glyf.len() as i16 / 2]);
    let hmtx = words(&[700, 0, 700, bearing, 700, bearing]);
    let tables: [(&[u8; 4], Vec<u8>); 6] = [
        (b"glyf", glyf),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", hmtx),
        (b"loca", loca),
        (b"maxp", maxp),
    ];
    let count = tables.len() + usize::from(stray);
    let mut out = vec![0, 1, 0, 0, 0, count as u8, 0, 0, 0, 0, 0, 0];
    let mut start = 12 + 16 * count;
    if stray {
        out.extend(b"DSIG\0\0\0\0\x7f\0\0\0\0\0\0\x08");
    }
    for (tag, body) in &tables {
        out.extend(*tag);
        out.extend([0; 4]);
        out.extend((start as u32).to_be_bytes());
        out.extend((body.len() as u32).to_be_bytes());
        start += body.len();
    }
    tables.iter().for_each(|(_, body)| out.extend(body));
    out
}

#[test]
fn control_well_formed_input_is_correct() {
    let square = rectangle(30., 30., 40., 40.);
    near(area(&stroke(&square, pen(20.))), 60. * 60. - 20. * 20., 0.5);
    let bytes = face(100, -1, false);
    let f = &mut fuel();
    let font = Font::parse(&bytes, f).unwrap();
    assert_eq!(font.outline(1, f), font.outline(2, f));
}

#[test]
fn f01_truetype_glyph_uses_its_left_side_bearing() {
    let bytes = face(300, -1, false);
    let f = &mut fuel();
    let font = Font::parse(&bytes, f).unwrap();
    let mut c = Canvas::new(120, 120, f).unwrap();
    let text = Text {
        origin: Point(0., 100.),
        size: 100.,
        ..Text::default()
    };
    c.glyphs(
        &font,
        [Glyph {
            id: 1,
            x: 0.,
            y: 0.,
        }],
        text,
        f,
    )
    .unwrap();
    let ink = |x| c.pixel(x, 75).unwrap()[3];
    assert_eq!([ink(15), ink(45), ink(75)], [0, 255, 255]);
}

#[test]
fn f02_closing_error_of_one_ulp_adds_no_spike() {
    let s = 33.50000000000001;
    let mut p = Point(30.3, 30.7);
    let mut path = vec![MoveTo(p)];
    for d in [Point(s, 0.), Point(0., s), Point(-s, 0.), Point(0., -s)] {
        p = p + d;
        path.push(LineTo(p));
    }
    path.push(Close);
    near(area(&stroke(&path, pen(20.))), 2680., 3.);
}

#[test]
fn f02_arc_after_computed_start_adds_no_wedge() {
    let arc = Arc {
        center: Point(100., 100.),
        radii: Point(60., 60.),
        rotation: 0.,
        start: 0.6981317007977318,
        sweep: 1.,
    };
    let start = MoveTo(Point(145.96266658713867, 138.56725658119234));
    near(area(&stroke(&[start, arc], pen(20.))), 1200., 3.);
}

#[test]
fn f02_rounded_rectangle_has_smooth_corners() {
    let (x, y, w, h, r) = (28.6, 30.4, 61.6, 78.1, 4.2);
    let arc = |cx, cy, start| Arc {
        center: Point(cx, cy),
        radii: Point(r, r),
        rotation: 0.,
        start,
        sweep: FRAC_PI_2,
    };
    let path = [
        MoveTo(Point(x + r, y)),
        LineTo(Point(x + w - r, y)),
        arc(x + w - r, y + r, -FRAC_PI_2),
        LineTo(Point(x + w, y + h - r)),
        arc(x + w - r, y + h - r, 0.),
        LineTo(Point(x + r, y + h)),
        arc(x + r, y + h - r, FRAC_PI_2),
        LineTo(Point(x, y + r)),
        arc(x + r, y + r, PI),
        Close,
    ];
    let want = 8. * (2. * (w - 2. * r) + 2. * (h - 2. * r) + TAU * r);
    near(area(&stroke(&path, pen(8.))), want, 1.);
}

#[test]
fn f03_one_ring_at_300_dpi_fits_the_readme_budget() {
    let k = 300. / 72.;
    let mask = Mask::stroke(
        (3750, 3750),
        &circle(Point(450., 450.), 200.),
        Affine::scale(k, k),
        pen(100.),
        &mut Fuel::new(32 << 20, 100_000_000, 48),
    );
    assert!(mask.is_ok(), "{:?}", mask.err());
}

fn quarter(r: f64) -> [Command; 2] {
    let k = 0.5522847498 * r;
    [
        MoveTo(Point(100. + r, 50.)),
        CubicTo(
            Point(100. + r, 50. + k),
            Point(100. + k, 50. + r),
            Point(100., 50. + r),
        ),
    ]
}

#[test]
fn f04_cap_follows_the_tangent_of_a_curve() {
    let value = stroke(&quarter(20.), pen(40.)).at(139, 50);
    assert!(value >= 250, "coverage {value}, want 254");
}

#[test]
fn f04_cap_of_a_wide_curve_is_not_two_pixels_away() {
    let mask = stroke(&quarter(1.), pen(100.));
    assert_eq!(
        [mask.at(140, 49), mask.at(140, 50), mask.at(140, 51)],
        [0, 255, 255]
    );
}

#[test]
fn f05_knockout_inside_knockout_uses_the_initial_backdrop() {
    let f = &mut fuel();
    let mut c = Canvas::new(4, 4, f).unwrap();
    cover(&mut c, Color::WHITE, Blend::Normal, f);
    let knockout = Group {
        isolated: false,
        knockout: true,
    };
    c.begin_group(knockout, f).unwrap();
    cover(&mut c, Color(255, 0, 0, 255), Blend::Normal, f);
    c.begin_group(knockout, f).unwrap();
    cover(&mut c, Color(0, 255, 0, 255), Blend::Multiply, f);
    c.end_group(Composite::default(), f).unwrap();
    c.end_group(Composite::default(), f).unwrap();
    assert_eq!(c.pixel(1, 1), Some([0, 255, 0, 255]));
}

#[test]
fn f06_trailing_move_draws_nothing() {
    let path = [
        MoveTo(Point(20., 100.)),
        LineTo(Point(60., 100.)),
        MoveTo(Point(150., 150.)),
    ];
    let mask = stroke(
        &path,
        Stroke {
            cap: Cap::Round,
            ..pen(20.)
        },
    );
    assert_eq!([mask.at(40, 100), mask.at(150, 150)], [255, 0]);
}

#[test]
fn f07_zero_dash_square_cap_follows_the_line() {
    let line = [MoveTo(Point(100., 100.)), LineTo(Point(180., 180.))];
    let style = Stroke {
        cap: Cap::Square,
        dash: &[0., 300.],
        ..pen(20.)
    };
    let mask = stroke(&line, style);
    assert_eq!([mask.at(100, 87), mask.at(108, 91)], [255, 0]);
}

#[test]
fn f08_dash_pattern_keeps_a_round_dot() {
    let dot = [MoveTo(Point(50., 50.)), LineTo(Point(50., 50.))];
    let style = Stroke {
        cap: Cap::Round,
        dash: &[5., 5.],
        ..pen(20.)
    };
    near(area(&stroke(&dot, style)), 100. * PI, 1.);
}

#[test]
fn f09_round_cap_is_a_half_circle() {
    let path = [
        MoveTo(Point(20., 50.)),
        LineTo(Point(60., 50.)),
        LineTo(Point(59., 50.6)),
    ];
    let style = Stroke {
        cap: Cap::Round,
        join: Join::Bevel,
        ..pen(20.)
    };
    let mask = stroke(&path, style);
    assert_eq!([mask.at(58, 50), mask.at(66, 50)], [255, 0]);
}

#[test]
fn f11_first_stop_colours_the_area_before_the_gradient() {
    let stops = [
        Stop(0., Color(255, 0, 0, 255)),
        Stop(0., Color(0, 0, 255, 255)),
        Stop(1., Color(0, 0, 255, 255)),
    ];
    let paint = Paint::Gradient {
        kind: Gradient::Linear(Point(50., 0.), Point(150., 0.)),
        stops: &stops,
        spread: Spread::Pad,
        space: Space::Srgb,
    };
    let got = paint.sample(Point(20., 0.), &mut fuel());
    assert_eq!(got, Ok([255, 0, 0, 255]));
}

#[test]
fn f12_every_negative_contour_count_is_a_composite() {
    let bytes = face(100, -2, false);
    let f = &mut fuel();
    let font = Font::parse(&bytes, f).unwrap();
    assert_eq!(font.outline(2, f), font.outline(1, f));
}

#[test]
fn f13_unused_table_cannot_reject_a_font() {
    let bytes = face(100, -1, true);
    assert_eq!(Font::parse(&bytes, &mut fuel()).err(), None);
}

#[test]
fn f14_png_does_not_drop_the_page_below_an_open_group() {
    let f = &mut fuel();
    let mut c = Canvas::new(4, 4, f).unwrap();
    cover(&mut c, Color::WHITE, Blend::Normal, f);
    c.begin_group(
        Group {
            isolated: true,
            knockout: false,
        },
        f,
    )
    .unwrap();
    let blank = Canvas::new(4, 4, f).unwrap().png(f).unwrap();
    assert_ne!(c.png(f), Ok(blank), "the white page became transparent");
}

use weavon_vector_raster::{Command::*, *};

fn fuel() -> Fuel {
    Fuel::new(1 << 24, 10_000_000, 64)
}

/// Glyph 1 is a square with xMin 100 and bearing 100. Glyph 2 is a composite of glyph 1 with bearing 150.
fn face(flags: i16, metrics: &[i16]) -> Vec<u8> {
    let words = |v: &[i16]| v.iter().flat_map(|x| x.to_be_bytes()).collect::<Vec<u8>>();
    let mut head = vec![0; 54];
    head[18..20].copy_from_slice(&1000u16.to_be_bytes());
    let mut hhea = vec![0; 36];
    hhea[35] = 3;
    let mut maxp = vec![0; 32];
    maxp[5] = 3;
    let mut glyf = words(&[1, 100, 0, 600, 500, 3, 0]);
    glyf.extend([1, 1, 1, 1]);
    glyf.extend(words(&[100, 500, 0, -500, 0, 0, 500, 0]));
    let split = glyf.len() as i16 / 2;
    glyf.extend(words(&[-1, 100, 0, 600, 500, flags, 1, 0]));
    let loca = words(&[0, 0, split, glyf.len() as i16 / 2]);
    let tables = [
        (b"glyf", glyf),
        (b"head", head),
        (b"hhea", hhea),
        (b"hmtx", words(metrics)),
        (b"loca", loca),
        (b"maxp", maxp),
    ];
    let mut out = vec![0, 1, 0, 0, 0, 6, 0, 0, 0, 0, 0, 0];
    let mut start = 12 + 16 * tables.len();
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
const FULL: [i16; 6] = [700, 0, 700, 100, 700, 150];

fn left(bytes: &[u8], id: u16) -> f64 {
    let f = &mut fuel();
    let path = Font::parse(bytes, f).unwrap().outline(id, f).unwrap();
    path.iter().fold(f64::MAX, |m, c| match c {
        MoveTo(p) | LineTo(p) => m.min(p.0),
        _ => m,
    })
}

#[test]
fn control_composite_without_the_flag_uses_its_own_bearing() {
    assert_eq!(left(&face(2, &FULL), 2), 150.);
}

#[test]
fn r1_use_my_metrics_takes_the_shift_of_the_component() {
    assert_eq!(left(&face(0x202, &FULL), 2), 100.);
}

#[test]
fn r2_closed_single_point_draws_a_round_dot() {
    let path = [MoveTo(Point(50., 50.)), Close];
    let pen = Stroke {
        width: 20.,
        cap: Cap::Round,
        ..Stroke::default()
    };
    let mask = Mask::stroke((100, 100), &path, Affine::IDENTITY, pen, &mut fuel()).unwrap();
    assert_eq!(mask.at(50, 50), 255);
}

#[test]
fn r3_short_hmtx_does_not_reject_the_font() {
    let bytes = face(2, &FULL[..5]);
    assert_eq!(Font::parse(&bytes, &mut fuel()).err(), None);
}

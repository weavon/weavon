use std::path::PathBuf;
use weavon_vector_raster::{Command::*, *};
fn fuel() -> Fuel {
    Fuel::new(64 << 20, 32 << 20, 48)
}
fn system_face(name: &str, var: &str) -> Vec<u8> {
    let path = std::env::var_os(var)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("/System/Library/Fonts/Supplemental").join(name));
    std::fs::read(path).unwrap_or_else(|e| panic!("Set {var} to {name}. {e}"))
}

#[test]
#[cfg_attr(
    not(target_os = "macos"),
    ignore = "requires Arial.ttf and STIXGeneral.otf"
)]
fn system_fonts() -> Result<()> {
    for (name, var, id, units) in [
        ("Arial.ttf", "RASTER_TTF", 112, 2048),
        ("STIXGeneral.otf", "RASTER_CFF", 169, 1000),
    ] {
        let bytes = system_face(name, var);
        let font = Font::parse(&bytes, &mut fuel())?;
        assert_eq!(font.units_per_em(), units);
        let mut errors = Vec::new();
        let mut drawn = 0;
        for i in 0..font.glyph_count() {
            match font.outline(i, &mut fuel()) {
                Ok(path) => drawn += usize::from(!path.is_empty()),
                Err(e) => errors.push((i, e)),
            }
        }
        println!(
            "{name} total {} nonempty {drawn} errors {} {:?}",
            font.glyph_count(),
            errors.len(),
            &errors[..errors.len().min(12)]
        );
        assert!(errors.is_empty());
        let path = font.outline(id, &mut fuel())?;
        assert!(path.iter().filter(|c| matches!(c, MoveTo(_))).count() >= 3);
        assert!(path.iter().any(|c| if units == 2048 {
            matches!(c, QuadTo(..))
        } else {
            matches!(c, CubicTo(..))
        }));
        for dpi in [72., 150., 300., 600.] {
            let f = &mut fuel();
            let mut canvas = Canvas::new(480, 240, f)?;
            let text = Text {
                origin: Point(1.25, 23.),
                size: 20.,
                dpi,
                ..Text::default()
            };
            canvas.shaped(
                &font,
                [(id, 0, 0, units as i32, 0), (id, 0, 0, 0, 0)],
                text,
                f,
            )?;
            let mut partial = 0;
            let mut black = 0;
            for p in canvas.pixels().as_chunks::<4>().0 {
                if p[3] == 255 {
                    black += 1;
                } else if p[3] > 0 {
                    partial += 1;
                }
            }
            println!("{name} {dpi} dpi, opaque {black} antialiased {partial}");
            assert!(partial > 10 && black > 10);
        }
    }
    Ok(())
}
fn sfnt(tables: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut bytes = vec![0; 12 + tables.len() * 16];
    bytes[1] = 1;
    bytes[5] = tables.len() as u8;
    for (i, (tag, body)) in tables.iter().enumerate() {
        let pos = 12 + i * 16;
        let start = bytes.len() as u32;
        bytes[pos..pos + 4].copy_from_slice(*tag);
        bytes[pos + 8..pos + 12].copy_from_slice(&start.to_be_bytes());
        bytes[pos + 12..pos + 16].copy_from_slice(&(body.len() as u32).to_be_bytes());
        bytes.extend_from_slice(body);
    }
    bytes
}
fn tiny_ttf(cycle: bool, long: bool) -> Vec<u8> {
    ttf_with_tables(cycle, long, &[])
}
fn ttf_with_tables(cycle: bool, long: bool, extra: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
    let mut head = [0; 54];
    head[18] = 4;
    head[51] = long as u8;
    let maxp = [0, 1, 0, 0, 0, 2];
    let mut glyf = vec![
        0, 1, 0, 0, 0, 0, 0, 100, 0, 100, 0, 3, 0, 0, 49, 50, 52, 35, 100, 100, 100, 0,
    ];
    glyf.extend([
        255,
        255,
        0,
        0,
        0,
        0,
        0,
        100,
        0,
        100,
        0,
        11,
        0,
        cycle as u8,
        0,
        10,
        0,
        20,
        32,
        0,
    ]);
    let loca = if long {
        vec![0, 0, 0, 0, 0, 0, 0, 22, 0, 0, 0, 42]
    } else {
        vec![0, 0, 0, 11, 0, 21]
    };
    let mut tables: Vec<(&[u8; 4], &[u8])> = vec![
        (b"head", &head),
        (b"maxp", &maxp),
        (b"glyf", &glyf),
        (b"loca", &loca),
    ];
    tables.extend_from_slice(extra);
    sfnt(&tables)
}
#[test]
fn offsets_midpoints_and_recursion() -> Result<()> {
    for long in [false, true] {
        let bytes = tiny_ttf(false, long);
        let f = &mut fuel();
        let font = Font::parse(&bytes, f)?;
        let p = font.outline(1, f)?;
        assert_eq!(
            p,
            [
                MoveTo(Point(10., 20.)),
                QuadTo(Point(60., 20.), Point(60., 45.)),
                QuadTo(Point(60., 70.), Point(10., 70.)),
                Close
            ]
        );
        let bytes = tiny_ttf(true, long);
        let cyclic = Font::parse(&bytes, f)?;
        assert_eq!(
            cyclic.outline(1, f),
            Err(Error::Budget(BudgetError::DepthExceeded))
        );
        assert_eq!(f.depth(), 0);
        assert_eq!(
            font.outline(1, &mut Fuel::new(9999, 9999, 0)),
            Err(Error::Budget(BudgetError::DepthExceeded))
        );
    }
    Ok(())
}
#[test]
fn truncated_and_mutated_sfnt() {
    let data = tiny_ttf(false, true);
    for i in 0..data.len() {
        assert!(Font::parse(&data[..i], &mut fuel()).is_err());
        for v in [0, 1, 128, 255] {
            let mut changed = data.clone();
            changed[i] = v;
            let f = &mut Fuel::new(1 << 17, 10000, 16);
            if let Ok(font) = Font::parse(&changed, f) {
                let _ = font.outline(1, f);
            }
            assert_eq!(f.depth(), 0);
        }
    }
}
fn tiny_cff(program: &[u8], sub: &[u8]) -> Vec<u8> {
    let mut head = [0; 54];
    head[18] = 4;
    let maxp = [0, 0, 80, 0, 0, 1];
    let mut cff = vec![
        1, 0, 4, 4, 0, 1, 1, 1, 2, b'X', 0, 1, 1, 1, 7, 28, 0, 0, 17, 139, 0, 0, 0,
    ];
    let index = |data: &[u8]| {
        let mut a = vec![0, 1, 1, 1, 1 + data.len() as u8];
        a.extend(data);
        a
    };
    cff.extend(index(sub));
    cff[17] = cff.len() as u8;
    cff.extend(index(program));
    sfnt(&[(b"head", &head), (b"maxp", &maxp), (b"CFF ", &cff)])
}
#[test]
fn type2_curves_stack_and_calls() -> Result<()> {
    let read = |program: &[u8], sub: &[u8]| {
        let bytes = tiny_cff(program, sub);
        let f = &mut fuel();
        let result = Font::parse(&bytes, f)?.outline(0, f);
        assert_eq!(f.depth(), 0);
        result
    };
    let sub = [149, 139, 5, 11];
    let program = [
        139, 139, 21, 32, 29, 140, 141, 142, 143, 144, 145, 8, 140, 141, 142, 143, 27, 140, 141,
        142, 143, 26, 140, 141, 142, 143, 144, 31, 140, 141, 142, 143, 144, 30, 14,
    ];
    let p = read(&program, &sub)?;
    assert_eq!(
        p,
        [
            MoveTo(Point(0., 0.)),
            LineTo(Point(10., 0.)),
            CubicTo(Point(11., 2.), Point(14., 6.), Point(19., 12.)),
            CubicTo(Point(20., 12.), Point(22., 15.), Point(26., 15.)),
            CubicTo(Point(26., 16.), Point(28., 19.), Point(28., 23.)),
            CubicTo(Point(29., 23.), Point(31., 26.), Point(36., 30.)),
            CubicTo(Point(36., 31.), Point(38., 34.), Point(42., 39.)),
            Close
        ]
    );
    assert_eq!(read(&[139; 49], &sub), Err(Error::Font));
    assert_eq!(
        read(&[32, 29, 14], &[32, 29, 11]),
        Err(Error::Budget(BudgetError::DepthExceeded))
    );
    assert_eq!(read(&[139, 139, 21, 5, 14], &sub), Err(Error::Font));
    Ok(())
}

#[test]
fn shortened_metrics_shift_the_whole_composite_once() -> Result<()> {
    let mut hhea = [0; 36];
    hhea[35] = 1;
    let hmtx = [1, 0, 0, 100, 255, 206];
    let full = ttf_with_tables(false, false, &[(b"hhea", &hhea), (b"hmtx", &hmtx)]);
    let f = &mut fuel();
    let font = Font::parse(&full, f)?;
    assert_eq!(font.outline(0, f)?[0], MoveTo(Point(100., 0.)));
    assert_eq!(font.outline(1, f)?[0], MoveTo(Point(-40., 20.)));
    let mut bytes = full;
    bytes[12 + 4 * 16 + 8..12 + 4 * 16 + 12].copy_from_slice(&u32::MAX.to_be_bytes());
    assert_eq!(Font::parse(&bytes, f).err(), Some(Error::Font));
    Ok(())
}

#[test]
fn missing_bearings_preserve_the_remaining_outlines() -> Result<()> {
    let mut hhea = [0; 36];
    let hmtx = [1, 0, 0, 100, 255];
    for count in [0, 1, 2, 3] {
        hhea[35] = count;
        let bytes = ttf_with_tables(false, false, &[(b"hhea", &hhea), (b"hmtx", &hmtx)]);
        let f = &mut fuel();
        let font = Font::parse(&bytes, f)?;
        let first = if matches!(count, 1 | 2) { 100. } else { 0. };
        assert_eq!(font.outline(0, f)?[0], MoveTo(Point(first, 0.)));
        assert_eq!(font.outline(1, f)?[0], MoveTo(Point(10., 20.)));
    }
    hhea[35] = 1;
    let bytes = ttf_with_tables(false, false, &[(b"hhea", &hhea)]);
    let f = &mut fuel();
    assert_eq!(
        Font::parse(&bytes, f)?.outline(0, f)?[0],
        MoveTo(Point(0., 0.))
    );
    Ok(())
}

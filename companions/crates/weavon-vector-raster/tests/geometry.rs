use std::f64::consts::{PI, TAU};
use weavon_vector_raster::{Command::*, *};
fn budget() -> Fuel {
    Fuel::new(64 << 20, 50_000_000, 64)
}
fn measure(name: &str, mask: &Mask, expected: f64) {
    let area = mask
        .rows()
        .flat_map(|(_, _, v)| v.iter())
        .map(|&v| v as u64)
        .sum::<u64>() as f64
        / 255.;
    let error = (area / expected - 1.).abs();
    println!(
        "{name} expected {expected:.6} measured {area:.6} error {:.5}%",
        100. * error
    );
    assert!(error < 0.005);
}
#[test]
fn analytical_regions() -> Result<()> {
    let fill = |p: &[Command], m, r| Mask::fill((160, 160), p, m, r, &mut budget());
    let identity = Affine::IDENTITY;
    let nz = FillRule::NonZero;
    measure(
        "circle",
        &fill(&circle(Point(80., 80.), 50.), identity, nz)?,
        PI * 2500.,
    );
    measure(
        "rotated square",
        &fill(
            &rectangle(-32., -32., 64., 64.),
            Affine::rotate(0.726).then(Affine::translate(80., 80.)),
            nz,
        )?,
        4096.,
    );
    measure(
        "cubic",
        &fill(
            &[
                MoveTo(Point(0., 0.)),
                CubicTo(Point(0., 80.), Point(80., 80.), Point(80., 0.)),
            ],
            identity,
            nz,
        )?,
        3840.,
    );
    measure(
        "quadratic",
        &fill(
            &[
                MoveTo(Point(0., 0.)),
                QuadTo(Point(40., 80.), Point(80., 0.)),
            ],
            identity,
            nz,
        )?,
        6400. / 3.,
    );
    let mut star = Vec::new();
    for i in 0..5 {
        let (s, c) = (TAU * 2. * i as f64 / 5.).sin_cos();
        let p = Point(80. + 70. * c, 80. + 70. * s);
        star.push(if i == 0 { MoveTo(p) } else { LineTo(p) });
    }
    let r = 70. * (TAU / 5.).cos() / (PI / 5.).cos();
    let outer = 5. * 70. * r * (PI / 5.).sin();
    measure("nonzero star", &fill(&star, identity, nz)?, outer);
    measure(
        "even odd star",
        &fill(&star, identity, FillRule::EvenOdd)?,
        outer - 2.5 * r * r * (TAU / 5.).sin(),
    );
    let bow = [
        MoveTo(Point(0., 0.)),
        LineTo(Point(1., 1.)),
        LineTo(Point(0., 1.)),
        LineTo(Point(1., 0.)),
    ];
    assert_eq!(fill(&bow, identity, nz)?.at(0, 0), 128);
    let mut doubled = rectangle(0., 0., 0.25, 1.).to_vec();
    doubled.extend_from_within(..);
    assert_eq!(fill(&doubled, identity, nz)?.at(0, 0), 64);
    assert_eq!(fill(&doubled, identity, FillRule::EvenOdd)?.at(0, 0), 0);
    Ok(())
}
#[test]
fn strokes() -> Result<()> {
    let stroke = |p: &[Command], s| Mask::stroke((160, 160), p, Affine::IDENTITY, s, &mut budget());
    let line = [MoveTo(Point(20., 20.)), LineTo(Point(100., 20.))];
    let style = Stroke {
        width: 10.,
        ..Stroke::default()
    };
    for (cap, area) in [
        (Cap::Butt, 800.),
        (Cap::Round, 800. + 25. * PI),
        (Cap::Square, 900.),
    ] {
        measure(
            &format!("{cap:?}"),
            &stroke(&line, Stroke { cap, ..style })?,
            area,
        );
    }
    let corner = [line[0], line[1], LineTo(Point(100., 100.))];
    for (join, miter_limit, area) in [
        (Join::Miter, 4., 1600.),
        (Join::Bevel, 4., 1587.5),
        (Join::Round, 4., 1575. + 25. * PI / 4.),
        (Join::Miter, 1., 1587.5),
    ] {
        measure(
            &format!("{join:?} {miter_limit}"),
            &stroke(
                &corner,
                Stroke {
                    join,
                    miter_limit,
                    ..style
                },
            )?,
            area,
        );
    }
    let mask = stroke(
        &line,
        Stroke {
            dash: &[5.],
            offset: -2.,
            ..style
        },
    )?;
    measure("dashed", &mask, 400.);
    assert_eq!(mask.at(20, 20), 0);
    assert_eq!(mask.at(22, 20), 255);
    measure(
        "thin diagonal",
        &stroke(
            &[line[0], corner[2]],
            Stroke {
                width: 0.3,
                ..style
            },
        )?,
        80. * 2f64.sqrt() * 0.3,
    );
    Ok(())
}
#[test]
fn rejects_unbounded_geometry() {
    let mut f = budget();
    assert!(matches!(
        Mask::fill(
            (u32::MAX, 65536),
            &[],
            Affine::IDENTITY,
            FillRule::NonZero,
            &mut f
        ),
        Err(Error::Budget(_))
    ));
    assert!(
        Mask::fill(
            (10, 10),
            &circle(Point(f64::NAN, 0.), 2.),
            Affine::IDENTITY,
            FillRule::NonZero,
            &mut f
        )
        .is_err()
    );
    let mut tiny = Fuel::new(1 << 20, 10, 16);
    assert!(matches!(
        Mask::fill(
            (10, 10),
            &circle(Point(2., 2.), 9.),
            Affine::IDENTITY,
            FillRule::NonZero,
            &mut tiny
        ),
        Err(Error::Budget(_))
    ));
    assert!(matches!(
        Mask::stroke(
            (10, 10),
            &rectangle(0., 0., 4., 4.),
            Affine::IDENTITY,
            Stroke {
                dash: &[1e-30],
                ..Default::default()
            },
            &mut Fuel::new(1 << 18, 1000, 8)
        ),
        Err(Error::Budget(_))
    ));
}

#[test]
fn large_offsets_and_ellipse() -> Result<()> {
    let line = [MoveTo(Point(0., 3.)), LineTo(Point(30., 3.))];
    let stroke = |offset| {
        Mask::stroke(
            (30, 6),
            &line,
            Affine::IDENTITY,
            Stroke {
                width: 4.,
                dash: &[3., 2.],
                offset,
                ..Default::default()
            },
            &mut budget(),
        )
    };
    let a = stroke(f64::MAX)?;
    let b = stroke(3.)?;
    for x in 0..30 {
        assert_eq!(a.at(x, 3), b.at(x, 3));
    }
    let ellipse = [
        Arc {
            center: Point(60., 60.),
            radii: Point(33., 7.),
            rotation: 0.8,
            start: 1.,
            sweep: -TAU,
        },
        Close,
    ];
    let m = Affine([1., 0.2, 0.4, 1., 0., 0.]);
    measure(
        "ellipse",
        &Mask::fill((150, 150), &ellipse, m, FillRule::NonZero, &mut budget())?,
        PI * 33. * 7. * 0.92,
    );
    Ok(())
}

#[test]
fn pixel_integrals() -> Result<()> {
    let mask = |path: &[Command]| {
        Mask::fill(
            (3, 3),
            path,
            Affine::IDENTITY,
            FillRule::NonZero,
            &mut budget(),
        )
    };
    let quarter = mask(&circle(Point(1., 1.), 1.))?;
    for x in 0..2 {
        for y in 0..2 {
            assert!((f64::from(quarter.at(x, y)) - PI * 255. / 4.).abs() <= 1.);
        }
    }
    let cubic = mask(&[
        MoveTo(Point(0., 0.)),
        CubicTo(Point(1. / 3., 0.), Point(2. / 3., 0.), Point(1., 1.)),
        LineTo(Point(1., 0.)),
    ])?;
    assert_eq!(cubic.at(0, 0), 64);
    let triangle = mask(&[
        MoveTo(Point(-1., -1.)),
        LineTo(Point(4., -1.)),
        LineTo(Point(-1., 4.)),
    ])?;
    assert_eq!(triangle.at(0, 0), 255);
    assert_eq!(triangle.at(1, 0), 255);
    assert!((127..=128).contains(&triangle.at(1, 1)));
    assert_eq!(triangle.at(2, 2), 0);
    Ok(())
}

#[test]
fn wide_pen_covers_the_center_past_the_inner_radius() -> Result<()> {
    let center = Point(60., 60.);
    let draw = |p: &[Command]| {
        Mask::stroke(
            (120, 120),
            p,
            Affine::IDENTITY,
            Stroke {
                width: 30.,
                ..Stroke::default()
            },
            &mut budget(),
        )
    };
    for r in [1., 4., 10., 15., 18.] {
        for sweep in [TAU, -TAU] {
            let ring = [
                Arc {
                    center,
                    radii: Point(r, r),
                    rotation: 0.,
                    start: 0.,
                    sweep,
                },
                Close,
            ];
            let mask = draw(&ring)?;
            assert_eq!(mask.at(60, 60), if r <= 15. { 255 } else { 0 });
            measure(
                "wide ring",
                &mask,
                PI * ((r + 15.) * (r + 15.) - (r - 15.).max(0.).powi(2)),
            );
        }
    }
    let square = draw(&rectangle(50., 50., 20., 20.))?;
    assert_eq!(square.at(60, 60), 255);
    measure("wide square", &square, 2500.);
    Ok(())
}

#[test]
fn offset_arc_matches_exact_quarter_disk_at_the_outer_edge() -> Result<()> {
    for (r, width) in [
        (1., 100.),
        (1., 40.),
        (2., 40.),
        (5., 40.),
        (20., 40.),
        (1., 10.),
    ] {
        let arc = Arc {
            center: Point(60., 60.),
            radii: Point(r, r),
            rotation: 0.,
            start: 0.,
            sweep: PI / 2.,
        };
        let mask = Mask::stroke(
            (120, 120),
            &[arc],
            Affine::IDENTITY,
            Stroke {
                width,
                ..Stroke::default()
            },
            &mut budget(),
        )?;
        let outer = r + width / 2.;
        let edge = |x: f64| (outer * outer - x * x).max(0.).sqrt();
        let integral = |x: f64| (x * edge(x) + outer * outer * (x / outer).asin()) * 0.5;
        for y in 0..outer as usize {
            for x in 0..outer as usize {
                let (u, v) = (x as f64, y as f64);
                let a = edge(v + 1.).clamp(u, u + 1.);
                let b = edge(v).clamp(u, u + 1.);
                let exact = (a - u) + integral(b) - integral(a) - v * (b - a);
                let got = f64::from(mask.at(60 + x, 60 + y)) / 255.;
                let tolerance = 0.004 * 2f64.sqrt() + 1. / 255.;
                assert!(
                    (got - exact).abs() <= tolerance,
                    "r={r}, width={width}, ({x},{y}) got {got}, want {exact}"
                );
            }
        }
    }
    Ok(())
}

#[test]
fn moves_and_dash_gaps_are_empty() -> Result<()> {
    let p = Point(20., 20.);
    for cap in [Cap::Round, Cap::Square] {
        let mask = |path: &[Command], offset| {
            Mask::stroke(
                (40, 40),
                path,
                Affine::IDENTITY,
                Stroke {
                    width: 10.,
                    cap,
                    dash: &[4., 4.],
                    offset,
                    ..Stroke::default()
                },
                &mut budget(),
            )
        };
        assert_eq!(mask(&[MoveTo(p), MoveTo(p)], 0.)?.at(20, 20), 0);
        assert_eq!(mask(&[MoveTo(p), Close], 4.)?.at(20, 20), 0);
        assert_eq!(mask(&[MoveTo(p), Close], 8.)?.at(20, 20), 255);
        assert_eq!(mask(&[MoveTo(p), LineTo(p)], 4.)?.at(20, 20), 0);
        assert_eq!(mask(&[MoveTo(p), LineTo(p)], 8.)?.at(20, 20), 255);
    }
    Ok(())
}

#[test]
fn multiway_crossings_match_independent_scanlines() -> Result<()> {
    let mut path = Vec::new();
    let mut segments = Vec::new();
    for (left, right) in [(0., 8.), (1., 5.), (2., 7.), (3., 4.), (6., 8.)] {
        path.extend([
            MoveTo(Point(left, 0.)),
            LineTo(Point(right, 1.)),
            LineTo(Point(right, 0.)),
            LineTo(Point(left, 1.)),
            Close,
        ]);
        segments.extend([
            (left, right, 1),
            (right, right, -1),
            (right, left, 1),
            (left, left, -1),
        ]);
    }
    for rule in [FillRule::EvenOdd, FillRule::NonZero] {
        let mask = Mask::fill((8, 1), &path, Affine::IDENTITY, rule, &mut budget())?;
        let mut reference = [0.; 8];
        for row in 0..4096 {
            let t = (f64::from(row) + 0.5) / 4096.;
            let mut hits: Vec<_> = segments
                .iter()
                .map(|&(a, b, d)| (a + t * (b - a), d))
                .collect();
            hits.sort_by(|a, b| a.0.total_cmp(&b.0));
            let mut winding = 0;
            for pair in hits.windows(2) {
                winding += pair[0].1;
                let inside = match rule {
                    FillRule::EvenOdd => winding & 1 != 0,
                    FillRule::NonZero => winding != 0,
                };
                if inside {
                    for (x, cell) in reference.iter_mut().enumerate() {
                        *cell += (pair[1].0 - x as f64).clamp(0., 1.)
                            - (pair[0].0 - x as f64).clamp(0., 1.);
                    }
                }
            }
        }
        for (x, total) in reference.into_iter().enumerate() {
            assert!((f64::from(mask.at(x, 0)) - total * 255. / 4096.).abs() <= 1.);
        }
    }
    Ok(())
}

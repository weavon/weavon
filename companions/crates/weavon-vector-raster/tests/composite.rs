use weavon_vector_raster::*;
fn fuel() -> Fuel {
    Fuel::new(1 << 24, 1 << 26, 48)
}
#[test]
fn all_blend_functions() {
    use Blend::*;
    for (blend, expected) in [
        (Normal, [0.9, 0.2, 0.6]),
        (Multiply, [0.18, 0.08, 0.48]),
        (Screen, [0.92, 0.52, 0.92]),
        (Overlay, [0.36, 0.16, 0.84]),
        (Darken, [0.2, 0.2, 0.6]),
        (Lighten, [0.9, 0.4, 0.8]),
        (ColorDodge, [1., 0.5, 1.]),
        (ColorBurn, [1. / 9., 0., 2. / 3.]),
        (HardLight, [0.84, 0.16, 0.84]),
        (SoftLight, [0.3984, 0.256, 0.8188854381999832]),
        (Difference, [0.7, 0.2, 0.2]),
        (Exclusion, [0.74, 0.44, 0.44]),
        (Hue, [0.766285714286, 0.166285714286, 0.509142857143]),
        (Saturation, [0.169333333333, 0.402666666667, 0.869333333333]),
        (Color, [0.83, 0.13, 0.53]),
        (Luminosity, [0.27, 0.47, 0.87]),
    ] {
        let actual = blend.apply([0.2, 0.4, 0.8], [0.9, 0.2, 0.6]);
        for (got, want) in actual.into_iter().zip(expected) {
            assert!((got - want).abs() < 1e-10, "{blend:?} {actual:?}");
        }
    }
    assert_eq!(ColorDodge.apply([0.; 3], [1.; 3]), [0.; 3]);
    assert_eq!(ColorBurn.apply([1.; 3], [0.; 3]), [1.; 3]);
}
#[test]
fn porter_duff() {
    use Operator::*;
    for (operator, expected) in [
        (Clear, [0; 4]),
        (Source, [128, 0, 0, 128]),
        (Destination, [0, 0, 128, 128]),
        (SourceOver, [128, 0, 64, 192]),
        (DestinationOver, [64, 0, 128, 192]),
        (SourceIn, [64, 0, 0, 64]),
        (DestinationIn, [0, 0, 64, 64]),
        (SourceOut, [64, 0, 0, 64]),
        (DestinationOut, [0, 0, 64, 64]),
        (SourceAtop, [64, 0, 64, 128]),
        (DestinationAtop, [64, 0, 64, 128]),
        (Xor, [64, 0, 64, 127]),
    ] {
        assert_eq!(
            Composite {
                operator,
                ..Default::default()
            }
            .apply([0, 0, 128, 128], [128, 0, 0, 128]),
            expected,
            "{operator:?}"
        );
    }
}
#[test]
fn gradients() -> Result<()> {
    let stops = [Stop(0., Color::BLACK), Stop(1., Color::WHITE)];
    let sample = |kind, spread, space, p| {
        Paint::Gradient {
            kind,
            stops: &stops,
            spread,
            space,
        }
        .sample(p, &mut fuel())
    };
    let linear = Gradient::Linear(Point(0., 0.), Point(10., 0.));
    for (spread, expected) in [
        (Spread::Pad, 255),
        (Spread::Repeat, 64),
        (Spread::Reflect, 191),
    ] {
        assert_eq!(
            sample(linear, spread, Space::Srgb, Point(12.5, 0.))?[0],
            expected
        );
    }
    assert_eq!(
        sample(linear, Spread::Pad, Space::Linear, Point(5., 0.))?[0],
        188
    );
    assert_eq!(
        sample(
            Gradient::Conic {
                center: Point(0., 0.),
                angle: 0.
            },
            Spread::Pad,
            Space::Srgb,
            Point(0., 3.)
        )?[0],
        64
    );
    let focal = Gradient::Radial {
        start: Point(1., 1.),
        r0: 1.,
        end: Point(3., 1.),
        r1: 9.,
    };
    assert_eq!(
        sample(focal, Spread::Pad, Space::Srgb, Point(7., 1.))?[0],
        128
    );
    assert_eq!(Color::cmyk(255, 0, 0, 0), Color(0, 255, 255, 255));
    let patch = CoonsPatch {
        boundary: [
            Point(0., 0.),
            Point(1., -1.),
            Point(2., -1.),
            Point(3., 0.),
            Point(3., 1.),
            Point(3., 2.),
            Point(3., 3.),
            Point(2., 3.),
            Point(1., 3.),
            Point(0., 3.),
            Point(0., 2.),
            Point(0., 1.),
        ],
        colors: [Color::BLACK, Color::WHITE, Color::WHITE, Color::BLACK],
    };
    for (spread, expected) in [
        (Spread::Pad, 255),
        (Spread::Reflect, 191),
        (Spread::Repeat, 64),
    ] {
        let paint = Paint::Patch {
            patch: &patch,
            space: Space::Srgb,
            spread,
        };
        assert_eq!(paint.sample(Point(3.75, 2.), &mut fuel())?[0], expected);
    }
    let patches = [patch];
    let mesh = Paint::Mesh(&patches, Space::Srgb);
    assert_eq!(
        mesh.sample(Point(1.5, 1.125), &mut fuel())?,
        [128, 128, 128, 255]
    );
    assert_eq!(
        mesh.sample(Point(0.75, -0.5625), &mut fuel())?,
        [64, 64, 64, 255]
    );
    assert_eq!(mesh.sample(Point(5., 0.), &mut fuel())?, [0; 4]);
    Ok(())
}
fn draw(c: &mut Canvas, color: Color, f: &mut Fuel) -> Result<()> {
    c.fill(
        &rectangle(0., 0., 8., 8.),
        Affine::IDENTITY,
        FillRule::NonZero,
        color.into(),
        Composite::default(),
        f,
    )
}
#[test]
fn groups_masks_and_nested_clips() -> Result<()> {
    let f = &mut fuel();
    let mut mask = Canvas::new(8, 8, f)?;
    draw(&mut mask, Color(255, 0, 0, 128), f)?;
    for (mode, alpha) in [(MaskMode::Alpha, 128), (MaskMode::Luminosity, 38)] {
        let mut canvas = Canvas::new(8, 8, f)?;
        for path in [rectangle(0., 0., 4., 8.), rectangle(0., 0., 8., 4.)] {
            canvas.push_clip(&path, Affine::IDENTITY, FillRule::NonZero, f)?;
        }
        canvas.push_mask(mask.soft_mask(mode, f)?, f)?;
        draw(&mut canvas, Color::WHITE, f)?;
        assert_eq!(canvas.pixel(1, 1), Some([alpha; 4]));
        assert_eq!(canvas.pixel(5, 1), Some([0; 4]));
        assert_eq!(canvas.pixel(1, 5), Some([0; 4]));
        for _ in 0..3 {
            canvas.pop_mask()?;
        }
        assert_eq!(canvas.pop_mask(), Err(Error::State));
    }
    for isolated in [true, false] {
        for knockout in [true, false] {
            let mut canvas = Canvas::new(8, 8, f)?;
            draw(&mut canvas, Color::WHITE, f)?;
            canvas.begin_group(Group { isolated, knockout }, f)?;
            draw(&mut canvas, Color(255, 0, 0, 255), f)?;
            draw(&mut canvas, Color(0, 0, 255, 128), f)?;
            canvas.end_group(Composite::default(), f)?;
            assert_eq!(
                canvas.pixel(2, 2),
                Some(if knockout {
                    [127, 127, 255, 255]
                } else {
                    [127, 0, 128, 255]
                })
            );
        }
    }
    Ok(())
}

#[test]
fn nested_knockout_uses_initial_backdrop() -> Result<()> {
    let f = &mut fuel();
    let mut c = Canvas::new(8, 8, f)?;
    draw(&mut c, Color::WHITE, f)?;
    c.begin_group(
        Group {
            isolated: false,
            knockout: true,
        },
        f,
    )?;
    draw(&mut c, Color(255, 0, 0, 255), f)?;
    c.begin_group(Group::default(), f)?;
    c.fill(
        &rectangle(0., 0., 4., 4.),
        Affine::IDENTITY,
        FillRule::NonZero,
        Color(0, 255, 0, 255).into(),
        Composite {
            blend: Blend::Multiply,
            ..Default::default()
        },
        f,
    )?;
    c.end_group(Composite::default(), f)?;
    c.end_group(Composite::default(), f)?;
    assert_eq!(c.pixel(1, 1), Some([0, 255, 0, 255]));
    assert_eq!(c.pixel(6, 6), Some([255, 0, 0, 255]));
    Ok(())
}

#[test]
fn failed_budgets_leave_the_target_unchanged() -> Result<()> {
    let f = &mut fuel();
    let mut c = Canvas::new(8, 8, f)?;
    let bytes = &mut Fuel::new(4, 50000, 4);
    assert!(matches!(
        c.begin_group(Group::default(), bytes),
        Err(Error::Budget(BudgetError::BytesExhausted))
    ));
    assert_eq!(c.end_group(Composite::default(), f), Err(Error::State));
    c.begin_group(
        Group {
            isolated: true,
            knockout: false,
        },
        f,
    )?;
    draw(&mut c, Color::WHITE, f)?;
    assert_eq!(
        c.end_group(Composite::default(), &mut Fuel::new(0, 0, 0)),
        Err(Error::Budget(BudgetError::StepsExhausted))
    );
    c.end_group(Composite::default(), f)?;
    assert_eq!(c.pixel(5, 5), Some([255; 4]));
    let invalid = Paint::Gradient {
        kind: Gradient::Linear(Point(0., 0.), Point(1., 1.)),
        space: Space::Srgb,
        spread: Spread::Repeat,
        stops: &[],
    };
    assert_eq!(
        c.fill(
            &rectangle(0., 0., 8., 8.),
            Affine::IDENTITY,
            FillRule::NonZero,
            invalid,
            Composite::default(),
            f
        ),
        Err(Error::Paint)
    );
    assert!(c.pixels().iter().all(|&v| v == 255));
    Ok(())
}

#[test]
fn clips_intersect_before_coverage_quantization() -> Result<()> {
    let f = &mut fuel();
    let mut c = Canvas::new(1, 1, f)?;
    for _ in 0..2 {
        c.push_clip(
            &rectangle(0., 0., 0.5, 1.),
            Affine::IDENTITY,
            FillRule::NonZero,
            f,
        )?;
    }
    draw(&mut c, Color::WHITE, f)?;
    assert_eq!(c.pixel(0, 0), Some([128; 4]));
    c.fill(
        &rectangle(0.5, 0., 0.5, 1.),
        Affine::IDENTITY,
        FillRule::EvenOdd,
        Color::BLACK.into(),
        Composite::default(),
        f,
    )?;
    assert_eq!(c.pixel(0, 0), Some([128; 4]));
    Ok(())
}

#[test]
fn linear_light_matches_transfer_curve_at_byte_boundaries() -> Result<()> {
    let f = &mut fuel();
    let stops = [Stop(0., Color::BLACK), Stop(1., Color::WHITE)];
    let gradient = Paint::Gradient {
        kind: Gradient::Linear(Point(0., 0.), Point(1., 0.)),
        stops: &stops,
        spread: Spread::Pad,
        space: Space::Linear,
    };
    for code in 0..255 {
        let limit = weavon_base::math::srgb_to_linear((f64::from(code) + 0.5) / 255.);
        for t in [limit - 1e-10, limit, limit + 1e-10] {
            let expected = (weavon_base::math::linear_to_srgb(t * 255. / 255.) * 255. + 0.5) as u8;
            assert_eq!(gradient.sample(Point(t, 0.), f)?[0], expected);
        }
    }
    let linear_cost = f.steps_left();
    gradient.sample(Point(0.5, 0.), f)?;
    let srgb_cost = f.steps_left();
    Paint::Gradient {
        kind: Gradient::Linear(Point(0., 0.), Point(1., 0.)),
        stops: &stops,
        spread: Spread::Pad,
        space: Space::Srgb,
    }
    .sample(Point(0.5, 0.), f)?;
    assert!(linear_cost - srgb_cost > srgb_cost - f.steps_left());
    Ok(())
}

#[test]
fn isolated_ancestor_and_unfinished_groups() -> Result<()> {
    let f = &mut fuel();
    let mut c = Canvas::new(2, 2, f)?;
    let cover = |c: &mut Canvas, color: Color, blend, f: &mut Fuel| {
        c.fill(
            &rectangle(0., 0., 2., 2.),
            Affine::IDENTITY,
            FillRule::NonZero,
            color.into(),
            Composite {
                blend,
                ..Composite::default()
            },
            f,
        )
    };
    cover(&mut c, Color::BLACK, Blend::Normal, f)?;
    for isolated in [true, false, false] {
        c.begin_group(
            Group {
                isolated,
                knockout: true,
            },
            f,
        )?;
        assert_eq!(c.pixel(0, 0), Some([0; 4]));
        cover(&mut c, Color(255, 0, 0, 255), Blend::Normal, f)?;
    }
    assert_eq!(c.png(f), Err(Error::State));
    cover(&mut c, Color(0, 255, 0, 255), Blend::Multiply, f)?;
    for _ in 0..3 {
        assert_eq!(c.pixel(0, 0), Some([0, 255, 0, 255]));
        c.end_group(Composite::default(), f)?;
    }
    assert!(c.png(f).is_ok());
    c.begin_group(
        Group {
            isolated: true,
            knockout: false,
        },
        f,
    )?;
    assert_eq!(c.into_pixels(), [0; 16]);
    Ok(())
}

#[test]
fn translucent_linear_stops_match_direct_transfer() -> Result<()> {
    let f = &mut fuel();
    for (a, b) in [(0, 255), (237, 19), (89, 89), (255, 255)] {
        let stops = [
            Stop(0., Color(255, 11, 0, a)),
            Stop(1., Color(0, 241, 255, b)),
        ];
        let paint = Paint::Gradient {
            kind: Gradient::Linear(Point(0., 0.), Point(1., 0.)),
            stops: &stops,
            space: Space::Linear,
            spread: Spread::Pad,
        };
        for i in 0..=4096 {
            let t = f64::from(i) / 4096.;
            let u = (1. - t) * f64::from(a) / 255.;
            let v = t * f64::from(b) / 255.;
            let alpha = u + v;
            let encode = |x: f64| (x * 255. + 0.5) as u8;
            let channel = |s, e| {
                let x = weavon_base::math::srgb8_to_linear(s) * u
                    + weavon_base::math::srgb8_to_linear(e) * v;
                if alpha == 0. {
                    0
                } else {
                    encode(alpha * weavon_base::math::linear_to_srgb(x / alpha))
                }
            };
            assert_eq!(
                paint.sample(Point(t, 0.), f)?,
                [
                    channel(255, 0),
                    channel(11, 241),
                    channel(0, 255),
                    encode(alpha)
                ]
            );
        }
    }
    Ok(())
}

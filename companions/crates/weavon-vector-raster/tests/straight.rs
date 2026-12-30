use weavon_vector_raster::*;

#[test]
fn straight_gradient_interpolates_transparent_stops_only_when_requested() -> Result<()> {
    let f = &mut Fuel::new(1 << 20, 1 << 20, 16);
    let mask = Mask::fill(
        (1, 1),
        &rectangle(0., 0., 1., 1.),
        Affine::IDENTITY,
        FillRule::NonZero,
        f,
    )?;
    let stops = [
        Stop(0., Color(255, 0, 0, 255)),
        Stop(1., Color(0, 0, 255, 0)),
    ];
    for kind in [
        Gradient::Linear(Point(0., 0.), Point(1., 0.)),
        Gradient::Radial {
            start: Point(0., 0.5),
            end: Point(0., 0.5),
            r0: 0.,
            r1: 1.,
        },
    ] {
        for (space, v) in [(Space::Srgb, 64), (Space::Linear, 94)] {
            let paint = Paint::Gradient {
                kind,
                stops: &stops,
                spread: Spread::Pad,
                space,
            };
            let mut svg = Canvas::new(1, 1, f)?;
            svg.paint_straight_alpha(&mask, paint, Composite::default(), f)?;
            assert_eq!(svg.pixel(0, 0), Some([v, 0, v, 128]));
            let mut css = Canvas::new(1, 1, f)?;
            css.paint(&mask, paint, Composite::default(), f)?;
            assert_eq!(css.pixel(0, 0), Some([128, 0, 0, 128]));
        }
    }
    Ok(())
}

use std::{
    io::Write,
    process::{Command, Stdio},
};
use weavon_vector_raster::*;
#[test]
fn independent_decode() -> Result<()> {
    let f = &mut Fuel::new(1 << 25, 100_000_000, 48);
    let mut c = Canvas::new(128, 128, f)?;
    let stops = [
        Stop(0., Color(24, 74, 247, 255)),
        Stop(1., Color(39, 204, 81, 97)),
    ];
    let gradient = Paint::Gradient {
        kind: Gradient::Linear(Point(3., 3.), Point(26., 90.)),
        stops: &stops,
        spread: Spread::Reflect,
        space: Space::Srgb,
    };
    c.fill(
        &circle(Point(64., 64.), 60.),
        Affine::IDENTITY,
        FillRule::NonZero,
        gradient,
        Composite::default(),
        f,
    )?;
    c.fill(
        &rectangle(0., 0., 128., 3.),
        Affine::IDENTITY,
        FillRule::NonZero,
        Color::WHITE.into(),
        Composite::default(),
        f,
    )?;
    let png = c.png(f)?;
    let mut child = Command::new("python3")
        .args(["-I", "tools/check_png.py"])
        .stdin(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = child.stdin.take().unwrap();
    input
        .write_all(&(c.pixels().len() as u32).to_be_bytes())
        .unwrap();
    input.write_all(c.pixels()).unwrap();
    input.write_all(&png).unwrap();
    drop(input);
    assert!(child.wait().unwrap().success());
    assert!(matches!(
        c.png(&mut Fuel::new(100, 100, 1)),
        Err(Error::Budget(_))
    ));
    Ok(())
}

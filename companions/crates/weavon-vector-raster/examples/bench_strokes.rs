#![forbid(unsafe_code)]
use std::time::Instant;
use weavon_vector_raster::{Command::*, *};

fn random(seed: &mut u32, n: u32) -> f64 {
    *seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
    f64::from((*seed >> 8) % n)
}

fn budget() -> Fuel {
    Fuel::new(512 << 20, usize::MAX, 64)
}

fn stroke(name: &str, size: u32, path: &[Command], scale: f64, width: f64) {
    let mut f = budget();
    let start = Instant::now();
    let mask = Mask::stroke(
        (size, size),
        path,
        Affine::scale(scale, scale),
        Stroke {
            width,
            ..Stroke::default()
        },
        &mut f,
    )
    .unwrap();
    let ms = start.elapsed().as_secs_f64() * 1000.;
    let sum: u64 = mask
        .rows()
        .flat_map(|(_, _, row)| row)
        .map(|&v| u64::from(v))
        .sum();
    assert!(sum > 0);
    if name.starts_with("ring") {
        let expected = std::f64::consts::TAU * 200. * width * scale * scale;
        assert!((sum as f64 / 255. / expected - 1.).abs() < 0.0001);
    }
    println!("{name} {ms:.3} {} {sum}", usize::MAX - f.steps_left());
}

fn gradient(space: Space) {
    let mut c = Canvas::new(1000, 1000, &mut budget()).unwrap();
    let mut f = budget();
    let paint = Paint::Gradient {
        kind: Gradient::Linear(Point(0., 0.), Point(1000., 0.)),
        stops: &[Stop(0., Color::BLACK), Stop(1., Color::WHITE)],
        space,
        spread: Spread::Pad,
    };
    let start = Instant::now();
    c.fill(
        &rectangle(0., 0., 1000., 1000.),
        Affine::IDENTITY,
        FillRule::NonZero,
        paint,
        Composite::default(),
        &mut f,
    )
    .unwrap();
    let ms = start.elapsed().as_secs_f64() * 1000.;
    let mid = if space == Space::Srgb { 128 } else { 188 };
    assert_eq!(c.pixel(500, 500), Some([mid, mid, mid, 255]));
    println!(
        "{space:?} {ms:.3} {} {}",
        usize::MAX - f.steps_left(),
        weavon_base::hash::Sha256::digest(c.pixels())
    );
}

fn polygons() {
    let mut seed = 78;
    for join in [Join::Miter, Join::Bevel, Join::Round] {
        let (mut inexact, mut errors, mut max_delta) = (0, 0, 0);
        for _ in 0..2000 {
            let point =
                |s: &mut u32| Point((100. + random(s, 600)) / 10., (100. + random(s, 600)) / 10.);
            let start = point(&mut seed);
            let mut p = start;
            let mut path = vec![MoveTo(start)];
            for i in 0..6 {
                let next = if i == 5 { start } else { point(&mut seed) };
                let d = next - p;
                p = p + Point((d.0 * 10.).round() / 10., (d.1 * 10.).round() / 10.);
                path.push(LineTo(p));
            }
            if p != start {
                inexact += 1;
            }
            path.push(Close);
            let draw = |path: &[Command]| {
                Mask::stroke(
                    (80, 80),
                    path,
                    Affine::IDENTITY,
                    Stroke {
                        width: 10.,
                        join,
                        ..Stroke::default()
                    },
                    &mut budget(),
                )
                .unwrap()
            };
            let actual = draw(&path);
            path[6] = LineTo(start);
            let exact = draw(&path);
            let mut worst = 0;
            for y in 0..80 {
                for x in 0..80 {
                    worst = worst.max(actual.at(x, y).abs_diff(exact.at(x, y)));
                }
            }
            max_delta = max_delta.max(worst);
            if worst > 64 {
                errors += 1;
            }
        }
        println!("{join:?} inexact={inexact} errors={errors} max_delta={max_delta}");
        assert!(inexact > 1000);
    }
}
fn edges() {
    let mut seed = 78;
    let mut point = || Point(random(&mut seed, 900), random(&mut seed, 900));
    let mut path = vec![MoveTo(point())];
    for count in [2000, 4000] {
        while path.len() < count {
            path.push(LineTo(point()));
        }
        let mut f = budget();
        let start = Instant::now();
        let mask = Mask::fill(
            (900, 900),
            &path,
            Affine::IDENTITY,
            FillRule::NonZero,
            &mut f,
        )
        .unwrap();
        let ms = start.elapsed().as_secs_f64() * 1000.;
        let sum: u64 = mask
            .rows()
            .flat_map(|(_, _, row)| row)
            .map(|&v| u64::from(v))
            .sum();
        assert!(sum > 0);
        println!("edges{count} {ms:.3} {} {sum}", usize::MAX - f.steps_left());
    }
}

fn main() {
    if std::env::args().nth(1).as_deref() == Some("edges") {
        return edges();
    }
    if std::env::args().nth(1).as_deref() == Some("polygons") {
        return polygons();
    }
    let ring = circle(Point(450., 450.), 200.);
    stroke("ring150", 1875, &ring, 150. / 72., 100.);
    stroke("ring300", 3750, &ring, 300. / 72., 100.);
    gradient(Space::Srgb);
    gradient(Space::Linear);
    let mut seed = 78;
    let mut point = || Point(random(&mut seed, 900), random(&mut seed, 900));
    let mut curves = vec![MoveTo(point())];
    for n in [5, 10, 20, 40] {
        while curves.len() <= n {
            curves.push(CubicTo(point(), point(), point()));
        }
        stroke(&format!("cubic{n}"), 900, &curves, 1., 30.);
    }
    let plot: Vec<_> = (0..4000)
        .map(|i| {
            let p = Point(6. + f64::from(i) * 0.15, 10. + random(&mut seed, 300));
            if i == 0 { MoveTo(p) } else { LineTo(p) }
        })
        .collect();
    stroke("plot", 612, &plot, 1., 1.);
}

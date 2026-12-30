#![forbid(unsafe_code)]
mod page;
#[cfg(not(target_arch = "wasm32"))]
fn main() {
    use std::time::Instant;
    use weavon_base::hash::Sha256;
    let faces = page::Faces::load();
    let repeats = std::env::args()
        .nth(1)
        .map(|s| s.parse::<usize>().unwrap())
        .unwrap_or(5);
    let mut expected = [None; 3];
    for round in 0..=repeats {
        for (i, dpi) in [72, 150, 300].into_iter().enumerate() {
            let mut fuel = page::fuel();
            let start = Instant::now();
            let c = page::render(dpi, &faces, &mut fuel).unwrap();
            let split = Instant::now();
            let png = c.png(&mut fuel).unwrap();
            let end = Instant::now();
            let render = (split - start).as_secs_f64() * 1000.;
            let encode = (end - split).as_secs_f64() * 1000.;
            let hashes = (Sha256::digest(c.pixels()), Sha256::digest(&png));
            if let Some(prev) = expected[i] {
                assert_eq!(prev, hashes);
            } else {
                expected[i] = Some(hashes);
                if let Some(dir) = std::env::var_os("RASTER_OUTPUT") {
                    let path = std::path::PathBuf::from(dir);
                    std::fs::write(path.join(format!("{dpi}.png")), &png).unwrap();
                    std::fs::write(path.join(format!("{dpi}.rgba")), c.pixels()).unwrap();
                }
            }
            let mp = c.pixels().len() as f64 / 4e3 / render;
            println!(
                "{round} {dpi} {render:.3} {encode:.3} {mp:.3} {} {} {} {}",
                png.len(),
                hashes.0,
                hashes.1,
                fuel.steps_left()
            );
        }
    }
}
#[cfg(target_arch = "wasm32")]
fn main() {
    let faces = page::Faces::load();
    for dpi in [72, 150, 300] {
        let mut fuel = page::fuel();
        let canvas = page::render(dpi, &faces, &mut fuel).unwrap();
        let png = canvas.png(&mut fuel).unwrap().leak();
        let raw = canvas.into_pixels().leak();
        let record = Box::leak(Box::new([
            0x72564557u32,
            0x31524741,
            dpi,
            raw.as_ptr() as u32,
            raw.len() as u32,
            png.as_ptr() as u32,
            png.len() as u32,
            0x21444e45,
        ]));
        std::hint::black_box(record);
    }
}

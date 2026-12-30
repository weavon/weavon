#![forbid(unsafe_code)]
use std::{fs, path::Path, process};
use weavon_vector_raster::{Command::*, *};

fn long(bytes: &[u8], at: usize) -> usize {
    u32::from_be_bytes(bytes[at..at + 4].try_into().unwrap()) as usize
}

fn left(font: &Font<'_>, id: u16, f: &mut Fuel) -> Option<f64> {
    let mut min = f64::INFINITY;
    let mut drawn = false;
    for command in font.outline(id, f).unwrap() {
        match command {
            MoveTo(a) => min = min.min(a.0),
            LineTo(a) => {
                drawn = true;
                min = min.min(a.0);
            }
            QuadTo(a, b) => {
                drawn = true;
                min = min.min(a.0).min(b.0);
            }
            Close => (),
            _ => panic!("expected TrueType"),
        }
    }
    drawn.then_some(min)
}

fn main() {
    let root = Path::new("/System/Library/Fonts");
    let mut mismatches = 0;
    for (name, cases) in [
        ("Arial Bold", &[(16, 115.), (116, 126.), (206, -10.)][..]),
        ("Times New Roman Bold", &[(104, 48.), (210, 48.)]),
        ("Times New Roman Italic", &[(14, 190.), (32, 200.)]),
        ("Courier New Bold Italic", &[(140, 200.)]),
        ("Farisi", &[(593, -243.)]),
    ] {
        let bytes = fs::read(root.join("Supplemental").join(format!("{name}.ttf"))).unwrap();
        let mut f = Fuel::new(128 << 20, 100_000_000, 64);
        let font = Font::parse(&bytes, &mut f).unwrap();
        for &(id, expected) in cases {
            let min = left(&font, id, &mut f).unwrap();
            println!("{name} glyph {id} outline={min} CoreText={expected}");
            mismatches += usize::from(min != expected);
        }
    }
    assert_eq!(mismatches, 0);
    let mut files: Vec<_> = [root.to_owned(), root.join("Supplemental")]
        .into_iter()
        .flat_map(|dir| fs::read_dir(dir).unwrap())
        .map(|e| e.unwrap().path())
        .filter(|p| {
            matches!(
                p.extension().and_then(|v| v.to_str()),
                Some("ttc" | "ttf" | "otf")
            )
        })
        .collect();
    files.sort();
    let text: String = ('!'..='~').chain("é™€あ字한مאअก".chars()).collect();
    let (mut faces, mut glyphs, mut errors) = (0, 0, 0);
    for path in files {
        let mut data = fs::read(&path).unwrap();
        let name = path.file_name().unwrap().to_str().unwrap();
        let offsets = if data.starts_with(b"ttcf") {
            (0..long(&data, 8))
                .map(|i| long(&data, 12 + 4 * i))
                .collect()
        } else {
            vec![0]
        };
        for (index, start) in offsets.into_iter().enumerate() {
            let n = usize::from(u16::from_be_bytes([data[start + 4], data[start + 5]]));
            let end = 12 + 16 * n;
            let tables = &data[start + 12..start + end];
            let has = |tag: &[u8]| {
                tables
                    .as_chunks::<16>()
                    .0
                    .iter()
                    .any(|t| t.starts_with(tag))
            };
            if !has(b"glyf") || has(b"fvar") {
                continue;
            }
            assert!(
                tables
                    .as_chunks::<16>()
                    .0
                    .iter()
                    .all(|t| long(t, 8) >= end || long(t, 12) == 0)
            );
            let saved = data[..end].to_vec();
            data.copy_within(start..start + end, 0);
            let mut f = Fuel::new(128 << 20, 100_000_000, 64);
            let font = Font::parse(&data, &mut f).unwrap();
            let output = process::Command::new("hb-shape")
                .args(["--show-extents", "--no-glyph-names", "--output-format=text"])
                .arg(format!("--face-index={index}"))
                .arg(&path)
                .arg(&text)
                .output()
                .unwrap();
            assert!(output.status.success());
            let stdout = String::from_utf8(output.stdout).unwrap();
            faces += 1;
            for item in stdout.trim().trim_matches(['[', ']']).split('|') {
                let id: u16 = item.split_once('=').unwrap().0.parse().unwrap();
                if id == 0 {
                    continue;
                }
                let xb: f64 = item
                    .split_once('<')
                    .unwrap()
                    .1
                    .split(',')
                    .next()
                    .unwrap()
                    .parse()
                    .unwrap();
                let Some(min) = left(&font, id, &mut f) else {
                    continue;
                };
                glyphs += 1;
                if min.round() != xb {
                    errors += 1;
                    if errors <= 12 {
                        println!("difference {name} #{index} glyph {id} outline={min} hb={xb}");
                    }
                }
            }
            data[..end].copy_from_slice(&saved);
        }
    }
    println!("{faces} faces, {glyphs} drawable glyph occurrences, {errors} differences");
    assert!(faces > 0 && glyphs > 0);
    assert_eq!(errors, 0);
}

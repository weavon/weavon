//! Compare the bidirectional and line break rules with the Unicode test files.
//! The first argument is a local copy of the Unicode 18.0 `ucd` folder.
extern crate alloc;
#[path = "../src/unicode/mod.rs"]
mod unicode;
use std::{collections::BTreeMap, fs, path::Path};
use unicode::{Bidi, bidi, bidi_class, lines};
use weavon_base::Fuel;

fn character(code: &str) -> char {
    char::from_u32(u32::from_str_radix(code, 16).unwrap()).unwrap_or('\u{fffd}')
}
fn rows(root: &Path, name: &str) -> Vec<String> {
    let text = fs::read_to_string(root.join(name)).unwrap();
    text.lines()
        .map(|line| line.split('#').next().unwrap().trim().to_owned())
        .filter(|line| !line.is_empty())
        .collect()
}
fn levels_match(chars: &[char], base: Option<bool>, levels: &str, order: &str) -> (u8, bool) {
    let mut fuel = Fuel::new(8 << 20, 5_000_000, 32);
    let classes: Vec<Bidi> = chars.iter().copied().map(bidi_class).collect();
    let (paragraph, mut got) = bidi::resolve(chars, &classes, base, &mut fuel).unwrap();
    bidi::reset_line(chars.len(), |i| classes[i], |i| got[i] = paragraph);
    let mut line: Vec<usize> = (0..chars.len())
        .filter(|&i| !bidi::removed(classes[i]))
        .collect();
    bidi::reorder(&mut line, &got, &mut fuel).unwrap();
    let same = levels
        .split_whitespace()
        .enumerate()
        .all(|(i, want)| match want {
            "x" => bidi::removed(classes[i]),
            level => level.parse() == Ok(got[i]),
        });
    let order = order
        .split_whitespace()
        .map(|i| i.parse::<usize>().unwrap());
    (paragraph, same && order.eq(line.iter().copied()))
}
fn report(name: &str, count: usize, failed: usize) -> usize {
    println!("{name} {count} cases, {failed} failed");
    failed
}
fn main() {
    let root = std::env::args().nth(1).expect("the ucd folder");
    let root = Path::new(&root);
    let base = |field: &str| match field {
        "0" => Some(false),
        "1" => Some(true),
        _ => None,
    };
    let (mut count, mut failed) = (0, 0);
    for row in rows(root, "BidiCharacterTest.txt") {
        let fields: Vec<&str> = row.split(';').collect();
        let chars: Vec<char> = fields[0].split_whitespace().map(character).collect();
        let (paragraph, same) = levels_match(&chars, base(fields[1]), fields[3], fields[4]);
        count += 1;
        failed += usize::from(!same || fields[2].parse() != Ok(paragraph));
    }
    let mut errors = report("BidiCharacterTest", count, failed);

    let sample = [
        ("L", 'a'),
        ("R", 'א'),
        ("AL", 'ب'),
        ("EN", '1'),
        ("AN", '١'),
        ("ES", '+'),
        ("ET", '$'),
        ("CS", ','),
        ("ON", '!'),
        ("NSM", '\u{300}'),
        ("B", '\u{2029}'),
        ("S", '\t'),
        ("WS", ' '),
        ("LRO", '\u{202d}'),
        ("RLO", '\u{202e}'),
        ("LRE", '\u{202a}'),
        ("RLE", '\u{202b}'),
        ("PDF", '\u{202c}'),
        ("BN", '\u{ad}'),
        ("LRI", '\u{2066}'),
        ("RLI", '\u{2067}'),
        ("FSI", '\u{2068}'),
        ("PDI", '\u{2069}'),
    ];
    let sample: BTreeMap<_, _> = sample.into_iter().collect();
    let (mut levels, mut order) = (String::new(), String::new());
    (count, failed) = (0, 0);
    let mut skipped = 0;
    for row in rows(root, "BidiTest.txt") {
        if let Some(value) = row.strip_prefix("@Levels:") {
            levels = value.to_owned();
        } else if let Some(value) = row.strip_prefix("@Reorder:") {
            order = value.to_owned();
        } else {
            let (classes, bits) = row.split_once(';').unwrap();
            let chars: Vec<char> = classes.split_whitespace().map(|c| sample[c]).collect();
            if chars[..chars.len() - 1].contains(&'\u{2029}') {
                skipped += 1;
                continue;
            }
            let bits: u8 = bits.trim().parse().unwrap();
            for (bit, base) in [(1, None), (2, Some(false)), (4, Some(true))] {
                if bits & bit != 0 {
                    count += 1;
                    failed += usize::from(!levels_match(&chars, base, &levels, &order).1);
                }
            }
        }
    }
    println!("BidiTest rows with an inner paragraph separator {skipped}");
    errors += report("BidiTest", count, failed);

    (count, failed) = (0, 0);
    for row in rows(root, "auxiliary/LineBreakTest.txt") {
        let (mut chars, mut want) = (Vec::new(), Vec::new());
        for item in row.split_whitespace() {
            match item {
                "÷" => want.push(chars.len()),
                "×" => {}
                code => chars.push(character(code)),
            }
        }
        let joints = lines::joints(&chars, true, &mut Fuel::new(8 << 20, 5_000_000, 32)).unwrap();
        let got = joints
            .iter()
            .enumerate()
            .filter(|(_, joint)| **joint >= lines::Joint::Open)
            .map(|(i, _)| i)
            .chain([chars.len()]);
        count += 1;
        if !got.eq(want.iter().copied()) {
            failed += 1;
            if failed < 5 {
                println!("{row} gives {joints:?}");
            }
        }
    }
    errors += report("LineBreakTest", count, failed);
    assert_eq!(errors, 0);
}

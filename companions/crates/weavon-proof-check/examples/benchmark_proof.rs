//! Time one workload over the output of `emit_rfc7_fixtures`.
//!
//! The arguments are the fixture directory, a workload and the number of rounds.
//! The timed region holds the replay only. Each answer is compared with the
//! expected one, so a round without work fails.

use std::{fs, hint::black_box, path::Path, time::Instant};
use weavon_base::{
    Fuel,
    json::{JsonKind, JsonValue},
};
use weavon_proof_check::{
    glyph::distance,
    wire::{CheckerResult, replay_certificate},
};

const BYTES: usize = 1 << 32;
const STEPS: usize = 1 << 40;

fn fuel() -> Fuel {
    Fuel::new(BYTES, STEPS, 64)
}

/// 1,024 distinct certificates, 64 for each valid file.
fn batch(root: &Path) -> Vec<String> {
    let mut files: Vec<_> = fs::read_dir(root.join("valid"))
        .unwrap()
        .map(|x| x.unwrap().path())
        .collect();
    files.sort();
    let mut out = vec![];
    for path in files {
        let text = fs::read_to_string(path).unwrap();
        let at = text.find("\"cert_").unwrap() + "\"cert_".len();
        for n in 0..64 {
            out.push(format!("{}{n:032x}{}", &text[..at], &text[at + 32..]));
        }
    }
    out
}

/// Each altered certificate that this crate refuses.
fn refused(root: &Path) -> Vec<String> {
    let text = fs::read_to_string(root.join("altered.jsonl")).unwrap();
    let mut out = vec![];
    for line in text.lines() {
        let doc = JsonValue::parse(line, &mut fuel()).unwrap();
        let field = |key| doc.root().get(key).unwrap().kind();
        if let (JsonKind::Bool(false), JsonKind::String("certificate"), JsonKind::String(text)) =
            (field("accepted"), field("kind"), field("text"))
        {
            out.push(text.into());
        }
    }
    out
}

/// Each drawn outline with each reference and the known distance, one per line.
fn glyphs() -> Vec<String> {
    let rows = include_str!("../tests/data/glyph.jsonl").lines();
    let rows = rows.map(|x| x.trim_end_matches('}').split_once(",\"outline\":").unwrap());
    let (drawn, references): (Vec<_>, Vec<_>) = rows.partition(|x| x.0.contains("distances"));
    let mut out = vec![];
    for (facts, drawing) in drawn {
        for (name, reference) in &references {
            let name = name.split('"').nth(3).unwrap();
            let expected = facts.split_once(&format!("\"{name}\":")).unwrap().1;
            if let Some((parts, _)) = expected.split_once(']')
                && parts.starts_with('[')
            {
                out.push(format!("{drawing}\n{reference}\n{parts}]"));
            }
        }
    }
    out
}

fn accepts(text: &str, f: &mut Fuel) -> bool {
    if text.starts_with('{') {
        let answer = replay_certificate(text.as_bytes(), f);
        return matches!(
            answer,
            Ok(CheckerResult::Verified | CheckerResult::Inapplicable)
        );
    }
    let [drawn, reference, parts] = text.split('\n').collect::<Vec<_>>()[..] else {
        return false;
    };
    let answer = distance(drawn.as_bytes(), reference.as_bytes(), f);
    answer.is_ok_and(|x| format!("{x:?}").replace(' ', "") == parts)
}

fn main() {
    let args: Vec<_> = std::env::args().collect();
    let [_, root, workload, rounds] = &args[..] else {
        panic!("usage: benchmark DIRECTORY batch|refused|farkas|split|glyph ROUNDS")
    };
    let root = Path::new(root);
    let large = |name: &str| vec![fs::read_to_string(root.join("large").join(name)).unwrap()];
    let texts = match workload.as_str() {
        "batch" => batch(root),
        "refused" => refused(root),
        "farkas" => large("farkas_dense_64.json"),
        "split" => large("split_4096_leaves.json"),
        "glyph" => glyphs(),
        _ => panic!("unknown workload {workload}"),
    };
    let rounds: usize = rounds.parse().unwrap();
    let valid = workload != "refused";
    let (mut wrong, mut steps, mut bytes, mut most) = (0, 0, 0, 0);
    let start = Instant::now();
    for _ in 0..rounds {
        for text in &texts {
            let mut f = fuel();
            wrong += usize::from(accepts(black_box(text), &mut f) != valid);
            steps += STEPS - f.steps_left();
            bytes += BYTES - f.bytes_left();
            most = most.max(BYTES - f.bytes_left());
        }
    }
    let time = start.elapsed();
    let count = rounds * texts.len();
    let size: usize = texts.iter().map(String::len).sum();
    println!(
        "{workload}: {count} replays of {} texts ({size} bytes), {wrong} wrong answers, \
         {:.3} ms, {:.0} per second, {} steps and {} bytes per replay, at most {most} bytes",
        texts.len(),
        time.as_secs_f64() * 1e3,
        count as f64 / time.as_secs_f64(),
        steps / count,
        bytes / count,
    );
    assert_eq!(wrong, 0);
}

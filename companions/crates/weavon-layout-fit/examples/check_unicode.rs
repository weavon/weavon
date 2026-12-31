use std::{env, fs, path::PathBuf};
use weavon_layout_fit::{Fuel, TextDirection, grapheme_boundaries, visual_runs};
fn scalar(hex: &str) -> char {
    char::from_u32(u32::from_str_radix(hex, 16).unwrap()).unwrap()
}
fn main() {
    let root = PathBuf::from(env::args_os().nth(1).unwrap());
    check_kinsoku(&root);
    let mut graphemes = 0;
    for line in fs::read_to_string(root.join("GraphemeBreakTest.txt"))
        .unwrap()
        .lines()
    {
        let mut text = String::new();
        let mut expected = Vec::new();
        for part in line.split('#').next().unwrap().split_whitespace() {
            match part {
                "÷" => expected.push(text.len()),
                "×" => {}
                hex => text.push(scalar(hex)),
            }
        }
        if expected.is_empty() {
            continue;
        }
        assert_eq!(
            grapheme_boundaries(&text).collect::<Vec<_>>(),
            expected,
            "{line}"
        );
        graphemes += 1;
    }
    assert!(graphemes > 0);
    let (mut bidi, mut skipped, mut errors) = (0, 0, 0);
    for line in fs::read_to_string(root.join("BidiCharacterTest.txt"))
        .unwrap()
        .lines()
    {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let v: Vec<_> = line.split(';').collect();
        let text: String = v[0].split_whitespace().map(scalar).collect();
        if text.contains(['\u{202a}', '\u{202b}', '\u{202c}', '\u{202d}', '\u{202e}']) {
            skipped += 1;
            continue;
        }
        let dir = match v[1] {
            "0" => TextDirection::Ltr,
            "1" => TextDirection::Rtl,
            _ => TextDirection::MixedBidi,
        };
        let mut f = Fuel::new(1 << 24, 1 << 24, 128);
        let runs = visual_runs(&text, dir, &mut f).unwrap();
        let levels: Vec<_> = v[3].split_whitespace().collect();
        let offsets: Vec<_> = text.char_indices().map(|(i, _)| i).collect();
        let visible = |i: &usize| {
            levels[*i] != "x"
                && !matches!(
                    text[offsets[*i]..].chars().next(),
                    Some('\u{2066}'..='\u{2069}')
                )
        };
        let expected: Vec<usize> = v[4]
            .split_whitespace()
            .map(|i| i.parse().unwrap())
            .filter(visible)
            .collect();
        let mut order = Vec::new();
        let mut correct_levels = true;
        for r in runs {
            let start = offsets.partition_point(|&i| i < r.start);
            let stop = offsets.partition_point(|&i| i < r.end);
            let from = order.len();
            for idx in (start..stop).filter(visible) {
                order.push(idx);
                correct_levels &= levels[idx].parse::<u8>().unwrap() == r.level;
            }
            if r.direction() == TextDirection::Rtl {
                order[from..].reverse();
            }
        }
        if order != expected || !correct_levels {
            errors += 1;
            if errors <= 5 {
                eprintln!("{line} got {order:?} levels_match={correct_levels}");
            }
        }
        bidi += 1;
    }
    println!(
        "graphemes={graphemes} bidi={bidi} excluded_embeddings={skipped} bidi_errors={errors}"
    );
    assert!(bidi > 0);
    assert_eq!(errors, 0);
}

fn check_kinsoku(root: &std::path::Path) {
    use weavon_flow::{KinsokuMode, can_break_between};
    let mut tested = 0;
    for line in fs::read_to_string(root.join("LineBreak.txt"))
        .unwrap()
        .lines()
    {
        let Some((range, kind)) = line.split('#').next().unwrap().split_once(';') else {
            continue;
        };
        let kind = kind.trim();
        if !matches!(kind, "OP" | "CP" | "CL" | "CJ" | "EX" | "IS" | "NS" | "IN") {
            continue;
        }
        let (start, end) = range
            .trim()
            .split_once("..")
            .unwrap_or((range.trim(), range.trim()));
        for ch in scalar(start)..=scalar(end) {
            let (a, b) = if kind == "OP" {
                (ch, '山')
            } else {
                ('山', ch)
            };
            assert!(
                !can_break_between(a, b, KinsokuMode::Strict),
                "{kind} {ch:?}"
            );
            tested += 1;
        }
    }
    assert!(tested > 0);
    println!("strict_kinsoku_edges={tested}");
}

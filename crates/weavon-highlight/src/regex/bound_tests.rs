use std::time::{Duration, Instant};

use super::match_set::SIZE_LIMIT;
use super::{Compiled, Failed, Key, LineMemory, match_budgeted};
use crate::tokenizer::REGEX_STEPS_PER_BYTE;

fn scan(compiled: &Compiled, text: &str, memory: &mut LineMemory) -> (Vec<usize>, usize) {
    let mut budget = REGEX_STEPS_PER_BYTE * (text.len() + 1);
    let full = budget;
    let (mut lengths, mut at) = (Vec::new(), 0);
    while let Some(c) = text[at..].chars().next() {
        let (found, used) =
            compiled.search_after_prefix_with(&text[at..], budget, memory, at, match_budgeted);
        budget = budget.saturating_sub(used);
        let len = found.map_or(0, |m| m.len);
        lengths.push(len);
        at += len.max(c.len_utf8());
    }
    (lengths, full - budget)
}

#[test]
fn a_loop_with_more_than_one_end_is_linear() {
    let cases = [
        (r"(?:x|xx)+y|x", "x"),
        (r"(?:x|xx)*?y|x", "x"),
        (r"(?:m*)*n|m", "m"),
        (r"(?:m+)+n|m", "m"),
        (r"(?:(?:m+|mm),?)+n|m", "m"),
        (r"(?:(?:x|xx)+,?)+y|x", "x"),
        (r"(?:x|xx)+(?:xx|x)+y|x", "x"),
        (r"((?:x|xx)+)y|x", "x"),
        (r"(?=(?:x|xx)+y)x|x", "x"),
        (r"(?:x|xx)+[^y]*y|x", "x"),
        (r"q+b|q+c|q+d|q+e|q+f|q+g|q+h|q+i|q", "q"),
    ];
    let count = 3 * SIZE_LIMIT;
    for (pattern, unit) in cases {
        let compiled = super::compile(pattern, true, false).expect(pattern);
        let text = unit.repeat(count);
        let (lengths, steps) = scan(&compiled, &text, &mut LineMemory::default());
        assert!(
            steps <= 200 * text.len(),
            "{pattern}: {steps} steps for {} bytes",
            text.len()
        );
        assert_eq!(lengths, vec![1; count], "{pattern}");
    }
}

#[test]
fn branches_of_an_alternation_do_not_share_a_size_limit() {
    let pattern = r"(?:q+b|q+c|q+d|q+e|q+f|q+g|q+h|q+i|q+?q)";
    let compiled = super::compile(pattern, true, false).expect(pattern);
    let count = 2 * SIZE_LIMIT;
    let (lengths, steps) = scan(&compiled, &"q".repeat(count), &mut LineMemory::default());
    assert_eq!(lengths, vec![2; count / 2]);
    assert!(steps <= 200 * count, "{steps}");
}

#[test]
fn a_string_with_double_quotes_inside_is_linear() {
    let pattern = r#""(?:[^"]|"")*".*"#;
    let compiled = super::compile(pattern, true, false).expect(pattern);
    let text = format!("\"{}\" rest", "a \"\" b".repeat(20_000));
    let (lengths, steps) = scan(&compiled, &text, &mut LineMemory::default());
    assert_eq!(lengths, [text.len()]);
    assert!(steps <= 8 * text.len(), "{steps} for {}", text.len());
}

#[test]
fn each_tried_end_of_a_repetition_counts_as_a_step() {
    let compiled = super::compile(r"(.)[^!]+y\1", true, false).expect("compiles");
    let text = "\u{2540}".repeat(1_000);
    let mut memory = LineMemory::default();
    let (found, steps) =
        compiled.search_after_prefix_with(&text, usize::MAX, &mut memory, 0, match_budgeted);
    assert_eq!(found, None);
    assert!(steps >= 2 * 998, "{steps}");
}

#[test]
fn many_texts_of_a_back_reference_are_linear() {
    let compiled = super::compile(r"(.)[^!]+y\1|.", true, false).expect("compiles");
    let texts: String = ('\u{2500}'..'\u{2600}').collect();
    let text = texts + &"\u{3040}".repeat(2 * SIZE_LIMIT);
    let units = text.chars().count();
    let (lengths, steps) = scan(&compiled, &text, &mut LineMemory::default());
    assert_eq!(lengths, vec![3; units]);
    assert!(steps <= 400 * units, "{steps} for {units}");
}

#[test]
fn a_set_search_stops_at_a_near_deadline() {
    let patterns = [
        r"(?i)(x|xx)+\1y",
        r"(?=((?:x|xx)+))\1y|(?i)(x+)+\2y",
        r"(?:(x)|(xx))+\1y",
    ];
    let text = "x".repeat(200_000);
    for pattern in patterns {
        let compiled = super::compile(pattern, true, false).expect(pattern);
        let start = Instant::now();
        let mut memory = LineMemory {
            deadline: Some(start + Duration::from_millis(20)),
            ..LineMemory::default()
        };
        for at in 0..100 {
            let input = &text[at..];
            compiled.search_after_prefix_with(input, 300_000_000, &mut memory, at, match_budgeted);
        }
        let elapsed = start.elapsed();
        if std::env::var_os("WEAVON_TIMING").is_some() {
            assert!(elapsed < Duration::from_secs(5), "{pattern}: {elapsed:?}");
        }
    }
}

#[test]
fn a_full_memory_loses_no_match() {
    let pattern = r"(?:xx|xxx)+y";
    let compiled = super::compile(pattern, true, false).expect(pattern);
    for count in [7, 150, 151, 1_001] {
        let text = format!("{}y", "x".repeat(count));
        let mut memory = LineMemory::default();
        let mut block = 0;
        while memory.learn(
            Key::Heads {
                id: u64::MAX,
                context: 0,
                block,
            },
            Failed::default(),
        ) {
            block += 1;
        }
        let (found, _) =
            compiled.search_after_prefix_with(&text, 300_000_000, &mut memory, 0, match_budgeted);
        assert_eq!(found.map(|m| m.len), Some(text.len()), "{count}");
    }
}

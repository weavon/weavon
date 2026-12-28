use super::fast::*;
use std::collections::BTreeMap;
use std::time::Instant;

use weavon_highlight_core::regex::DEADLINE_STEPS;

use super::match_set::SIZE_LIMIT;
use super::{Compiled, Limit, LineMemory, match_budgeted, ordered};
use crate::registry::Registry;
use crate::syntax::{Matcher, Rule};

const SAMPLES: &str = include_str!("../../data/samples.txt");

/// A match: its length and its captures.
type Found = (usize, BTreeMap<usize, (usize, usize)>);

/// The result of the set search alone, with a large budget.
fn set_search(c: &Compiled, input: &str) -> Option<Found> {
    let (found, _) = super::set_search(&c.groups, &c.expression, input, 10_000_000);
    found.map(|m| (m.len, m.captures.into_iter().collect()))
}

fn quick_search(c: &Compiled, input: &str) -> Result<Option<Option<Found>>, ()> {
    if let Some(f) = &c.fast {
        return Ok(fast_search(f, input));
    }
    let program = ordered::program(&c.program, &c.expression).ok_or(())?;
    let (found, _) = program.run(input, 10_000_000, &mut LineMemory::default(), 0);
    Ok(found
        .ok()
        .map(|found| found.map(|m| (m.len, m.captures.into_iter().collect()))))
}

fn fast_search(f: &Fast, input: &str) -> Option<Option<Found>> {
    let mut slots = [None; GROUPS];
    let (found, _) = f
        .run(input, &mut slots, Limit::new(usize::MAX, None))
        .ok()?;
    Some(found.map(|len| {
        let caps = (0..)
            .zip(slots)
            .filter_map(|(g, s)| Some((g, s?)))
            .collect();
        (len, caps)
    }))
}

/// A small deterministic generator of test inputs.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) as usize % n.max(1)
    }
}

fn compare_on_short_texts<'p>(patterns: &[&'p str], alphabet: &[char]) -> Vec<(&'p str, usize)> {
    let mut texts = vec![String::new()];
    let mut level = vec![String::new()];
    for _ in 0..6 {
        level = level
            .iter()
            .flat_map(|t| alphabet.iter().map(move |c| format!("{t}{c}")))
            .collect();
        texts.extend(level.iter().cloned());
    }
    let mut failures = Vec::new();
    let mut accepted = Vec::new();
    for &pattern in patterns {
        let Ok(compiled) = super::compile(pattern, true, false) else {
            failures.push(format!("{pattern:?} does not compile"));
            continue;
        };
        if quick_search(&compiled, "").is_err() {
            continue;
        }
        let mut bails = 0;
        for text in &texts {
            let Ok(Some(got)) = quick_search(&compiled, text) else {
                bails += 1;
                continue;
            };
            let want = set_search(&compiled, text);
            if got != want && failures.len() < 20 {
                failures.push(format!("{pattern:?} on {text:?}: {got:?}, set {want:?}"));
            }
        }
        accepted.push((pattern, bails));
    }
    assert_eq!(failures, Vec::<String>::new());
    accepted
}

#[test]
fn fast_matcher_agrees_on_all_short_texts() {
    let patterns = [
        r"(?:|a)\w*",
        r"a??\w*",
        r"(?:a|aa)+",
        r"a?a*",
        r"a?\w*b",
        r"[ab]*a*b",
        r"[0-9][0-9_]*\.[0-9_]*(?:[eE][+-]?[0-9]+)?",
        r"(?:[0-9][0-9_]*(?:\.[0-9_]*)?|\.[0-9][0-9_]*)(?:[eE][+-]?[0-9]+)?[jJ]",
        r"a*(?:\.a*)?(?:e[+-]?a+)?",
        r"(a*)(b?)(?=a)\w*",
        r"(?:ab|a)b*",
        r"(?>a*)a",
        r"a*?b",
        r"(?:a|b)?[ab]+",
        r"\b\w+\b",
        r"e?\.?e+",
        r"(?!a)\w+|a",
        r"[^a]*a",
        r"(?:a+)?b",
    ];
    let found = compare_on_short_texts(&patterns, &['a', 'b', '1', '.', 'e', '_', '\u{e9}']);
    let accepted: Vec<&str> = found.into_iter().map(|(pattern, _)| pattern).collect();
    // The number patterns of the clean-room languages are accepted;
    // the patterns with a worse kept state are not.
    assert!(accepted.contains(&patterns[6]) && accepted.contains(&patterns[7]));
    for pattern in &patterns[..2] {
        let compiled = super::compile(pattern, true, false);
        assert!(compiled.is_ok_and(|c| c.fast.is_none()), "{pattern:?}");
    }
}

#[test]
fn ordered_matcher_agrees_on_all_short_texts() {
    let patterns = [
        r"(?:(?!ab|b_).)++",
        r"(?:[^a_]|(?!\b(?:ab|b)\b)[a_])*+",
        r"(?:a(?!b)|(?!_|ab).)+",
        r"(?<=^|[ab])_\w*?_(?!\w)",
        r"(?<![ab])b+|_(?<=a_)b",
        r"(?<=^|\W)([_*]{1,2})\w.*?\1(?!\w)",
        r"(a|b)(_?)\1\2",
        r"(?:(a)|b_)+\1",
        r"(?:ab|a_|b)+?_",
        r"(?:a[ab]*_)*b",
        r"(?:(?!_).)*?b|a",
        r"(?>(?:ab|a)+)b",
        r"(?=(a+))(?:\1b)+",
        r"(?!(?:a|ab)+_).+",
        r"(?:a|b(?=(_)))+\1",
        r"(?:\*\w|(?<=a)b|a)+$",
        r"\b(?:ab?)+\b",
        r"(?:a?_?)+b",
        r"(?:[^_*]|_.)*a(?:[^_*]|_.)*",
        r"a(?:\w|[^\x00-\x7f])*(?!b)",
        r"(?:(?!_a).)+a",
    ];
    let found = compare_on_short_texts(&patterns, &['a', 'b', '_', '*', ' ', '\u{e9}']);
    for pattern in &patterns[..4] {
        assert!(found.contains(&(pattern, 0)), "{pattern:?} of {found:?}");
    }
}

#[test]
fn ordered_matcher_agrees_at_each_offset_of_a_line() {
    let patterns = [
        r"_(?=[^\s_])(?:\\.|[^_\\]|__)*_(?!\w)",
        r"(?:a|b_)+\b",
        r"(?:a|(?<=^|_)b|_)+_a",
        r"(?:(a)|_|bb)+(?:a|_b)",
        r"(?:ab?|_)*?_b",
        r"(?:(?:a|b)+_)+b",
        r"(?:a_|a|_)*(?=(?:a|_)*b)",
        r"[ab]+(?:_|b_)*(?!\w)",
        r"(?>(?:ab|a)+|_)[ab]*_\b",
        r"_[^_ ]*_(?:a|b)*(?!\w)",
        r"(?:a|bb)*.*?__",
        r"(?:a|b)?.*?(?<=a_)b",
        r"(?=[ab_]*?__)(?:a|b)*",
        r"(?:a|b)*[ab_]*(?:__|\b_a)",
        r"(?:^|[ab])_*?(?:a_)+",
        r"(a|b)[ab_]*\1_",
        r"(?:(?<=[_ ]|^)(?=[ab]))[ab][ab_]*b?(?=\\|_a )",
        r"(?:^|_)[ab_]*(?:(?<=^a|_b)b|\b_)",
        r"(?<![ab])[ab]*?(?:_|(?<=^a|bb)a\\)",
        r"(?<=^|[ _])(_{1,2})[ab](?:.*?[ab])??\1(?=\W|$)",
        r"([ab_]).*?\1\1",
        r"(a|b|_)(?:a|b_|_)*\1 ",
        r"(?:(a)|(b)|_)+?(?:\1b|\2_) ?",
        r"([ab]+)_.*\1",
        r"(a|_)(?=[ab_]*\1b)(?:b|(_))*\2",
        r"\w*(?:_*?)+?(?:^|a)(?:$|a)",
    ];
    let mut texts = vec![String::new()];
    let mut level = vec![String::new()];
    for _ in 0..5 {
        level = level
            .iter()
            .flat_map(|t| ['a', 'b', '_', ' ', '\u{e9}'].map(|c| format!("{t}{c}")))
            .collect();
        texts.extend(level.iter().cloned());
    }
    let mut rng = Lcg(11);
    texts.extend((0..500).map(|_| {
        (0..40)
            .map(|_| ['a', 'b', '_', 'a', '_', '\\', '\u{e9}'][rng.next(7)])
            .collect::<String>()
    }));
    for pattern in patterns {
        let compiled = super::compile(pattern, true, false).expect(pattern);
        let program = ordered::program(&compiled.program, &compiled.expression).expect(pattern);
        for text in &texts {
            assert_agrees_at_each_offset(&compiled, program, text);
        }
    }
}

fn assert_agrees_at_each_offset(compiled: &Compiled, program: &ordered::Program, text: &str) {
    let mut memory = LineMemory::default();
    for (at, _) in text.char_indices().take(40) {
        let (found, _) = program.run(&text[at..], 10_000_000, &mut memory, at);
        let Ok(found) = found else {
            continue;
        };
        let found = found.map(|m| (m.len, m.captures.into_iter().collect()));
        let want = set_search(compiled, &text[at..]);
        let re = &compiled.expression;
        let shown: String = text.chars().take(60).collect();
        assert_eq!(found, want, "{re:?} on {shown:?} at {at}");
    }
}

fn random_pattern(rng: &mut Lcg, depth: usize) -> String {
    const ATOMS: [&str; 16] = [
        "a", "b", "_", ".", "[ab]", "[^_]", r"\w", "a", "b", r"\b", "^", "$", "(?<=a)", "(?<!b)",
        r"\1", r"\2",
    ];
    const REPEATS: [&str; 9] = ["*", "+", "?", "*?", "+?", "??", "*+", "++", "{1,2}"];
    if depth == 0 {
        return ATOMS[rng.next(ATOMS.len())].to_string();
    }
    let part = |rng: &mut Lcg| random_pattern(rng, depth - 1);
    match rng.next(12) {
        0..5 => (0..2 + rng.next(3)).map(|_| part(rng)).collect(),
        5..7 => format!("(?:{}|{})", part(rng), part(rng)),
        7 => {
            let open = ["(?=", "(?!", "(?>"][rng.next(3)];
            format!("{open}{})", part(rng))
        }
        8 => format!("({})", part(rng)),
        9 => format!("{}{}", ATOMS[rng.next(9)], REPEATS[rng.next(9)]),
        _ => format!("(?:{}){}", part(rng), REPEATS[rng.next(9)]),
    }
}

#[test]
fn random_patterns_agree_with_the_set_search() {
    let mut rng = Lcg(5);
    let (mut fast, mut ordered, mut found) = (0, 0, 0);
    for _ in 0..4_000 {
        let pattern = random_pattern(&mut rng, 3);
        let Ok(compiled) = super::compile(&pattern, true, false) else {
            continue;
        };
        if ordered::program(&compiled.program, &compiled.expression).is_none() {
            continue;
        }
        fast += usize::from(compiled.fast.is_some());
        ordered += usize::from(compiled.fast.is_none());
        for _ in 0..4 {
            let text: String = (0..24)
                .map(|_| ['a', 'b', '_', 'a', 'b', '\u{e9}'][rng.next(6)])
                .collect();
            let mut memory = LineMemory::default();
            for (at, _) in text.char_indices() {
                let search = compiled.search_after_prefix_with(
                    &text[at..],
                    10_000_000,
                    &mut memory,
                    at,
                    match_budgeted,
                );
                let got = search.0.map(|m| (m.len, m.captures.into_iter().collect()));
                let want = set_search(&compiled, &text[at..]);
                found += usize::from(want.is_some());
                assert_eq!(got, want, "{pattern:?} on {text:?} at {at}");
            }
        }
    }
    eprintln!("{fast} fast patterns, {ordered} ordered patterns, {found} matches");
    assert!(fast > 300 && ordered > 500 && found > 10_000);
}

#[test]
fn ordered_matcher_loses_the_matches_that_the_set_search_loses() {
    let patterns = [
        r"\*(?:[^*]|\*\*)*\*(?!\w)",
        r"\*(?:[^*]|\*\*)*?c\b",
        r"\*.*?c\b|(?:a|bb)+c",
        r"\*(?:bb|aa)+z|\*.*\*(?!\w)",
    ];
    for pattern in patterns {
        let compiled = super::compile(pattern, true, false).expect(pattern);
        let program = ordered::program(&compiled.program, &compiled.expression).expect(pattern);
        for offset in [-1_100, -20, -10, -6, -3, 0, 3, 10, 3_000] {
            let run = "a".repeat(SIZE_LIMIT.saturating_add_signed(offset));
            let text = format!("*a** \u{e9}*a** *a** {run}c");
            assert_agrees_at_each_offset(&compiled, program, &text);
        }
    }
}

#[test]
fn ordered_matcher_loses_a_match_behind_a_failed_long_run() {
    let patterns = [
        r"(?:acb|)a+c",
        r"(?:acb|)(?:a|bb)+c",
        r"(?:acb|)(?:a|bb)*c",
        r"(?:acb|)(?:a+|a)c",
        r"(?:acb|)a+?c",
    ];
    for pattern in patterns {
        let compiled = super::compile(pattern, true, false).expect(pattern);
        let program = ordered::program(&compiled.program, &compiled.expression).expect(pattern);
        for length in [20, SIZE_LIMIT - 1, SIZE_LIMIT, SIZE_LIMIT + 1, 3_000] {
            let text = format!("acb{}x", "a".repeat(length));
            assert_agrees_at_each_offset(&compiled, program, &text);
        }
    }
}

#[test]
fn a_short_alternative_after_a_long_failure_is_linear() {
    let cases = [
        (r"[de]+de|d", "d"),
        (r"[fg]*fg|f", "f"),
        (r"(?:xy)+z|[de]+de|d", "d"),
        (r"(?:a|b)+c|a", "a"),
        (r"(?:d|e)+de|d", "d"),
        (r"(?:d|e)*?de|d", "d"),
        (r"(?:[de]+de|d)(?=d|$)", "d"),
        (r"x*(?:[de]+de|(?:e|d)+e|d)(?=d|$)", "d"),
        (r"([de]+)de|(d)", "d"),
        (r"d+c|d", "d"),
        (r"[de]++c|d", "d"),
        (r"(?:[de]+?c|(?=(d+))\2c|d)", "d"),
    ];
    let count = 3 * SIZE_LIMIT;
    for (pattern, unit) in cases {
        let compiled = super::compile(pattern, true, false).expect(pattern);
        let text = unit.repeat(count);
        let mut memory = LineMemory::default();
        let mut steps = 0;
        for at in 0..count {
            let (found, used) = compiled.search_after_prefix_with(
                &text[at..],
                10_000_000,
                &mut memory,
                at,
                match_budgeted,
            );
            steps += used;
            assert_eq!(found.map(|m| m.len), Some(1), "{pattern} at {at}");
            assert!(
                steps <= 200 * count,
                "{pattern}: {steps} steps for {at} characters"
            );
        }
    }
}

#[test]
fn a_repeated_failure_keeps_little_memory() {
    let cases = [
        (r"\[\^[^\]]+\]", "[^a "),
        (r"!\[[^\]]*\]\(", "![a "),
        (r"\[[^\]]*\]", "[a "),
    ];
    for (pattern, unit) in cases {
        let compiled = super::compile(pattern, true, false).expect(pattern);
        let text = unit.repeat(SIZE_LIMIT);
        let mut memory = LineMemory::default();
        for (at, _) in text.match_indices(unit) {
            let (found, _) = compiled.search_after_prefix_with(
                &text[at..],
                10_000_000,
                &mut memory,
                at,
                match_budgeted,
            );
            assert_eq!(found, None, "{pattern} at {at}");
        }
        let entries = memory.probe.len() + memory.len();
        assert!(
            entries <= text.len() / 32,
            "{pattern}: {entries} for {} bytes",
            text.len()
        );
    }
}

#[test]
fn a_passed_deadline_stops_the_fast_matcher() {
    let patterns = [
        r"[ab]+",
        r"a[ab]*",
        r"a[ab]*c?",
        r"aa[ab]+",
        r"[ab]++c",
        r"([ab]+)",
        r"a(?:[ab]+|c)",
    ];
    let text = "a".repeat(20 * DEADLINE_STEPS);
    for pattern in patterns {
        let compiled = super::compile(pattern, true, false).expect(pattern);
        assert!(compiled.fast.is_some(), "{pattern}");
        let search = |deadline| {
            let mut memory = LineMemory {
                deadline,
                ..LineMemory::default()
            };
            compiled.search_after_prefix_with(&text, usize::MAX, &mut memory, 0, match_budgeted)
        };
        let (found, steps) = search(Some(Instant::now()));
        assert_eq!(found, None, "{pattern}");
        assert!(
            (DEADLINE_STEPS..3 * DEADLINE_STEPS).contains(&steps),
            "{pattern}: {steps}"
        );
        let (_, all) = search(None);
        assert!(all >= text.len(), "{pattern}: {all}");
    }
}

#[test]
fn matchers_agree_with_the_set_search() {
    let registry = Registry::embedded();
    let mut by_lang: BTreeMap<String, Vec<&str>> = BTreeMap::new();
    for part in SAMPLES.split('\u{c}').skip(1) {
        let (lang, code) = part.split_once('\n').unwrap_or((part, ""));
        by_lang
            .entry(lang.to_string())
            .or_default()
            .extend(code.lines());
    }
    let (mut patterns, mut fast, mut ordered, mut runs, mut bails) = (0, 0, 0, 0, 0);
    let mut failures = Vec::new();
    let mut rng = Lcg(7);
    for (lang, lines) in &by_lang {
        let Some(syntax) = registry.lookup(lang) else {
            continue;
        };
        let alphabet: Vec<char> = {
            let mut cs: Vec<char> = lines.iter().flat_map(|l| l.chars()).collect();
            cs.sort_unstable();
            cs.dedup();
            cs.extend([' ', 'a', '0', '_', '\u{e9}', '\u{3b1}', '"', '\'']);
            cs
        };
        let mut rules: Vec<&Rule> = registry
            .all_contexts(syntax)
            .into_iter()
            .flat_map(|c| &c.rules)
            .collect();
        while let Some(rule) = rules.pop() {
            rules.extend(&rule.children);
            let Matcher::RegExpr(re) = &rule.matcher else {
                continue;
            };
            let Ok(compiled) = re.compiled_with(crate::regex::compile) else {
                continue;
            };
            patterns += 1;
            if quick_search(compiled, "").is_err() {
                continue;
            }
            fast += usize::from(compiled.fast.is_some());
            ordered += usize::from(compiled.fast.is_none());
            let mut inputs: Vec<String> = Vec::new();
            for line in lines {
                for (i, c) in line.char_indices() {
                    if compiled.can_start_with(c) && inputs.len() < 400 {
                        inputs.push(line[i..].to_string());
                    }
                }
            }
            for _ in 0..150 {
                let n = rng.next(12);
                inputs.push((0..n).map(|_| alphabet[rng.next(alphabet.len())]).collect());
            }
            for input in &inputs {
                runs += 1;
                let Ok(Some(got)) = quick_search(compiled, input) else {
                    bails += 1;
                    continue;
                };
                let want = set_search(compiled, input);
                if got != want && failures.len() < 20 {
                    failures.push(format!(
                        "{lang}: {:?} on {input:?}: {got:?}, set {want:?}",
                        re.source
                    ));
                }
            }
        }
    }
    eprintln!("patterns {patterns}, fast {fast}, ordered {ordered}, runs {runs}, bails {bails}");
    assert_eq!(failures, Vec::<String>::new());
    assert!(fast * 2 > patterns, "{fast} of {patterns}");
    assert!(ordered > 0);
}

#[test]
fn greedy_scan_stops_at_step_budget_and_fallback_uses_remaining_budget() {
    let greedy = super::compile("a+b", true, false).expect("compile a+b");
    let fast = greedy.fast.as_ref().expect("a+b uses fast matcher");
    let long_a = "a".repeat(100_000);
    let budget = 25;

    let mut slots = [None; GROUPS];
    let bail = fast
        .run(&long_a, &mut slots, Limit::new(budget, None))
        .expect_err("small budget should exhaust during greedy scan");
    assert!(bail.budget_exhausted);
    assert_eq!(bail.steps, budget);

    let (found, steps) = greedy
        .search_with(
            &long_a,
            budget,
            &mut LineMemory::default(),
            0,
            match_budgeted,
        )
        .expect("search should run");
    assert!(found.is_none());
    assert!(steps <= budget, "steps {steps} exceeded budget {budget}");

    // Force a non-budget bail (MAX_TRIES) so Compiled::search falls back to
    // the set matcher with only the remaining budget.
    let alt = super::compile("a+b|a", true, false).expect("compile a+b|a");
    let alt_fast = alt.fast.as_ref().expect("a+b|a uses fast matcher");
    let input = "a".repeat(MAX_TRIES + 50);
    let mut slots = [None; GROUPS];
    let limit_bail = alt_fast
        .run(&input, &mut slots, Limit::new(100_000, None))
        .expect_err("should hit MAX_TRIES and bail to fallback");
    assert!(!limit_bail.budget_exhausted);
    assert!(limit_bail.steps > MAX_TRIES);

    // With only 2 steps left for fallback, the set matcher cannot finish
    // and total steps must stay within budget.
    let tight_budget = limit_bail.steps + 2;
    let (found_tight, steps_tight) = alt
        .search_with(
            &input,
            tight_budget,
            &mut LineMemory::default(),
            0,
            match_budgeted,
        )
        .expect("tight search should run");
    assert!(found_tight.is_none());
    assert!(
        steps_tight <= tight_budget,
        "steps {steps_tight} exceeded tight budget {tight_budget}"
    );

    // With enough remaining budget, fallback finds the match and reports
    // fast_steps + fallback_steps.
    let generous_budget = limit_bail.steps + 50_000;
    let (found_ok, steps_ok) = alt
        .search_with(
            &input,
            generous_budget,
            &mut LineMemory::default(),
            0,
            match_budgeted,
        )
        .expect("generous search should run");
    assert_eq!(found_ok.map(|m| m.len), Some(1));
    assert!(steps_ok > limit_bail.steps);
    assert!(steps_ok <= generous_budget);
}

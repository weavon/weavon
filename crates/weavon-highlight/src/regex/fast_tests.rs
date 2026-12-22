use super::fast::*;
use std::collections::BTreeMap;

use super::{Compiled, DeadEnds, Search, match_budgeted, ordered};
use crate::registry::Registry;
use crate::syntax::{Matcher, Rule};

const SAMPLES: &str = include_str!("../../data/samples.txt");

/// A match: its length and its captures.
type Found = (usize, BTreeMap<usize, (usize, usize)>);

/// The result of the set search alone, with a large budget.
fn set_search(c: &Compiled, input: &str) -> Option<Found> {
    let (found, _) = match_budgeted(
        &c.groups,
        &c.expression,
        input,
        Search {
            max_steps: 10_000_000,
            ordered: false,
            probe: false,
            dead_ends: &mut DeadEnds::default(),
            base: 0,
        },
    );
    found.map(|m| (m.len, m.captures.into_iter().collect()))
}

/// The result of the fast matcher, or of the depth-first matcher for a
/// pattern that the fast one rejects. `Err` when no matcher applies, and
/// `Ok(None)` when the matcher gives up.
fn quick_search(c: &Compiled, input: &str) -> Result<Option<Option<Found>>, ()> {
    if let Some(f) = &c.fast {
        return Ok(fast_search(f, input));
    }
    let program = ordered::program(&c.groups, &c.expression).ok_or(())?;
    let (found, _) = program.run(input, 10_000_000);
    Ok(found
        .ok()
        .map(|found| found.map(|m| (m.len, m.captures.into_iter().collect()))))
}

fn fast_search(f: &Fast, input: &str) -> Option<Option<Found>> {
    let mut slots = [None; GROUPS];
    let (found, _) = f.run(input, &mut slots, usize::MAX).ok()?;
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

/// Compares the matchers with the set search on each text of up to six
/// characters over an alphabet, and gives the patterns that a matcher
/// accepts with the number of texts where it gives up.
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

/// The patterns are near the limits of [`check`]. Some of them must give
/// `None`: there the set search keeps a state of a worse path.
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

/// The patterns have look-behind assertions, back references, and
/// repetitions of more than one character, as in the definitions of Log File
/// and AsciiDoc.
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
    // The Log File and AsciiDoc shapes never need the set search.
    for pattern in &patterns[..4] {
        assert!(found.contains(&(pattern, 0)), "{pattern:?} of {found:?}");
    }
}

/// Compares the matchers with the set search for each pattern of the
/// embedded definitions, at each position of the sample lines of the
/// language and on generated text.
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
        let mut rules: Vec<&Rule> = syntax.contexts.values().flat_map(|c| &c.rules).collect();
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
        .run(&long_a, &mut slots, budget)
        .expect_err("small budget should exhaust during greedy scan");
    assert!(bail.budget_exhausted);
    assert_eq!(bail.steps, budget);

    let (found, steps) = greedy
        .search_with(&long_a, budget, &mut DeadEnds::default(), 0, match_budgeted)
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
        .run(&input, &mut slots, 100_000)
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
            &mut DeadEnds::default(),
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
            &mut DeadEnds::default(),
            0,
            match_budgeted,
        )
        .expect("generous search should run");
    assert_eq!(found_ok.map(|m| m.len), Some(1));
    assert!(steps_ok > limit_bail.steps);
    assert!(steps_ok <= generous_budget);
}

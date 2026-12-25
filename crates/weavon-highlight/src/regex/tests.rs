use super::characters::{
    CC, LETTER, LL, LU, PC, WORD, ZS, bit, category, category_by_search, in_categories,
};
use super::compile::{alt, some};
use super::compile_expression as compile;
use super::match_set::{MAX_EXEC_STACK, MatchStats, Path, run_match_stats};
use super::*;

pub(super) const MAX_STEPS: usize = 1_000_000;

/// Runs the set search alone, and then the probe and the ordered search
/// where they apply, and checks that both ways give the same match. Checks
/// each "no match" of the probe with the set search too.
pub(super) fn run_match(
    groups: &HashMap<usize, Regex>,
    re: &Regex,
    input: &str,
    max_steps: usize,
) -> Option<RegexMatch> {
    let (set, _, wrong) = with_probe_check(|| {
        let set = run_plain(groups, re, input, max_steps, false).0;
        let fast = run_match_stats(
            groups,
            re,
            input,
            Search {
                max_steps,
                ordered: Some(ordered_search_applies(re)),
                probe: Some(probe_applies(re)),
                program: None,
                memory: &mut LineMemory::default(),
                base: 0,
            },
        )
        .0;
        assert_eq!(set, fast, "fast search differs for {re:?} on {input:?}");
        set
    });
    assert_eq!(wrong, 0, "the probe differs for {re:?} on {input:?}");
    set
}

/// A match call without the probe of the whole pattern, with a new memory.
fn run_plain(
    groups: &HashMap<usize, Regex>,
    re: &Regex,
    input: &str,
    max_steps: usize,
    ordered: bool,
) -> (Option<RegexMatch>, MatchStats) {
    let search = Search {
        max_steps,
        ordered: Some(ordered),
        probe: Some(false),
        program: None,
        memory: &mut LineMemory::default(),
        base: 0,
    };
    run_match_stats(groups, re, input, search)
}

/// The length of the match of `pattern` at the start of `input`.
fn category_match(pattern: &str, input: &str) -> Option<usize> {
    let re = compile(pattern, true, false).ok()?;
    match_regex(&re, input).map(|m| m.len)
}

#[test]
fn general_category_groups() {
    let cases: [(&str, &str, bool); 20] = [
        ("\\p{M}", "\u{301}", true),
        ("\\p{M}", "a", false),
        ("\\p{S}", "+", true),
        ("\\p{S}", "$", true),
        ("\\p{S}", "^", true),
        ("\\p{S}", "a", false),
        ("\\p{Z}", " ", true),
        ("\\p{Z}", "\u{2028}", true),
        ("\\p{Z}", "\u{2029}", true),
        ("\\p{Z}", "_", false),
        ("\\p{C}", "\u{1}", true),
        ("\\p{C}", "\u{ad}", true),
        ("\\p{C}", "a", false),
        ("[[:print:]]", "a", true),
        ("[[:print:]]", " ", true),
        ("[[:print:]]", "\u{2028}", false),
        ("[[:print:]]", "\u{2029}", false),
        ("[[:print:]]", "\u{1}", false),
        ("[[:print:]]", "\u{ad}", false),
        ("[[:print:]]", "\u{e000}", false),
    ];
    for (pattern, input, matches) in cases {
        assert_eq!(
            category_match(pattern, input).is_some(),
            matches,
            "{pattern} on {input:?}"
        );
    }
    assert_eq!(category_match("[[:print:]]", "\u{378}"), None);
    assert_eq!(category_match("[[:graph:]]", "\u{378}"), None);
    assert_eq!(category_match("[[:graph:]]", "x"), Some(1));
}

type Outcome = Result<Option<String>, String>;

fn run(pat: &str, cs: bool, minimal: bool, input: &str) -> Outcome {
    let re = compile(pat, cs, minimal)?;
    Ok(match_regex(&re, input).and_then(|m| input.get(..m.len).map(str::to_string)))
}

fn m(pat: &str, input: &str) -> Outcome {
    run(pat, true, false, input)
}

fn mi(pat: &str, input: &str) -> Outcome {
    run(pat, false, false, input)
}

fn yes(s: &str) -> Outcome {
    Ok(Some(s.to_string()))
}

fn caps(pat: &str, input: &str) -> Result<Option<Vec<(usize, String)>>, String> {
    let re = compile(pat, true, false)?;
    Ok(match_regex(&re, input).map(|m| {
        m.captures
            .iter()
            .map(|(k, (off, len))| {
                let text = input.get(*off..off + len).unwrap_or("?");
                (*k, text.to_string())
            })
            .collect()
    }))
}

fn cap_list(items: &[(usize, &str)]) -> Result<Option<Vec<(usize, String)>>, String> {
    Ok(Some(
        items.iter().map(|(k, s)| (*k, s.to_string())).collect(),
    ))
}

#[test]
fn literal_is_anchored_at_start() {
    assert_eq!(m("abc", "abcd"), yes("abc"));
    assert_eq!(m("bc", "abc"), Ok(None));
}

#[test]
fn alternation_prefers_left() {
    assert_eq!(m("a|ab", "ab"), yes("a"));
    assert_eq!(m("ab|a", "ab"), yes("ab"));
    assert_eq!(m("(?:|a)b", "ab"), yes("ab"));
}

#[test]
fn greedy_and_lazy_star() {
    assert_eq!(m("a*", "aaab"), yes("aaa"));
    assert_eq!(m("a*?", "aaa"), yes(""));
    assert_eq!(m("a*?b", "aaab"), yes("aaab"));
    assert_eq!(m("a+?", "aaa"), yes("a"));
}

#[test]
fn optional_quantifier() {
    assert_eq!(m("ab?", "ab"), yes("ab"));
    assert_eq!(m("ab??", "ab"), yes("a"));
}

#[test]
fn counted_repetition() {
    assert_eq!(m("a{2}", "aaa"), yes("aa"));
    assert_eq!(m("a{2,}", "aaaa"), yes("aaaa"));
    assert_eq!(m("a{,2}", "aaa"), yes("aa"));
    assert_eq!(m("a{1,2}?", "aaa"), yes("a"));
    assert_eq!(m("a{2,3}", "a"), Ok(None));
}

#[test]
fn brace_literals_and_errors() {
    assert_eq!(m("a{}", "a{}"), yes("a{}"));
    assert_eq!(m("x{,}", "x{,}"), yes("x{,}"));
    assert_eq!(m("a{b}", "a{b}"), yes("a{b}"));
    assert!(compile("a{3,1}", true, false).is_err());
    assert!(compile("{2}", true, false).is_err());
    assert!(compile("a{70000}", true, false).is_err());
}

#[test]
fn quantifier_after_anchor_is_error() {
    assert!(compile("^*", true, false).is_err());
    assert!(compile("\\b+", true, false).is_err());
    assert!(compile("a**", true, false).is_err());
    assert!(compile("\\B*", true, false).is_ok());
}

#[test]
fn possessive_quantifiers() {
    assert_eq!(m("a*+a", "aaa"), Ok(None));
    assert_eq!(m("a++b", "aab"), yes("aab"));
    assert_eq!(m("a?+a", "a"), Ok(None));
}

#[test]
fn atomic_group() {
    assert_eq!(m("(?>a|ab)c", "abc"), Ok(None));
    assert_eq!(m("(?:a|ab)c", "abc"), yes("abc"));
}

#[test]
fn capture_offsets() {
    assert_eq!(caps("(a)(b)", "ab"), cap_list(&[(1, "a"), (2, "b")]));
    let re = compile("x(a+)", true, false);
    let got = re.ok().and_then(|re| match_regex(&re, "xaa!"));
    assert_eq!(
        got.map(|g| (
            g.len,
            g.captures.iter().find_map(|&(k, v)| (k == 1).then_some(v))
        )),
        Some((3, Some((1, 2))))
    );
}

#[test]
fn preferred_path_decides_captures() {
    assert_eq!(
        caps("(a|ab)(c|bcd)(d*)", "abcd"),
        cap_list(&[(1, "a"), (2, "bcd"), (3, "")])
    );
}

#[test]
fn back_references() {
    assert_eq!(m("(a+)b\\1", "aabaa"), yes("aabaa"));
    assert_eq!(m("(a+)b\\1", "aaba"), Ok(None));
    assert_eq!(m("(a)\\g1\\g{1}\\{1}", "aaaa"), yes("aaaa"));
    assert_eq!(mi("(a)\\1", "aA"), yes("aA"));
    assert_eq!(m("(a)\\1", "aA"), Ok(None));
    assert_eq!(m("\\1", "a"), Ok(None));
}

#[test]
fn case_insensitive_mode() {
    assert_eq!(mi("abc", "ABC"), yes("ABC"));
    assert_eq!(mi("[a-c]+", "ABCd"), yes("ABC"));
    assert_eq!(mi("[^a-c]", "B"), Ok(None));
    assert_eq!(mi("\\x41", "a"), yes("a"));
}

#[test]
fn simple_case_mapping() {
    assert_eq!(mi("i", "\u{130}"), yes("\u{130}"));
    assert_eq!(mi("\u{1c5}", "\u{1c4}"), yes("\u{1c4}"));
    assert_eq!(mi("ss", "\u{df}"), Ok(None));
}

#[test]
fn inline_modifiers() {
    assert_eq!(m("(?i)abc", "ABC"), yes("ABC"));
    assert_eq!(m("a(?i)b", "aB"), yes("aB"));
    assert_eq!(m("a(?i)b", "AB"), Ok(None));
    assert_eq!(m("(?i:a)b", "Ab"), yes("Ab"));
    assert_eq!(m("(?i:a)b", "AB"), Ok(None));
    assert_eq!(m("(?i)a(?-i)b", "Ab"), yes("Ab"));
    assert_eq!(m("(?i)a(?-i)b", "AB"), Ok(None));
    assert_eq!(m("(?:(?i)a)b", "AB"), Ok(None));
    assert_eq!(m("(?ms)a", "a"), yes("a"));
    assert!(compile("(?x)a", true, false).is_err());
}

#[test]
fn minimal_mode() {
    assert_eq!(run("a+", true, true, "aaa"), yes("a"));
    assert_eq!(run("a+?", true, true, "aaa"), yes("aaa"));
    assert_eq!(m("(?U)a+", "aaa"), yes("a"));
    assert_eq!(m("(?U:a+)", "aaa"), yes("a"));
    assert_eq!(m("(?U:x)a+", "xaaa"), yes("xaaa"));
    assert_eq!(run("a++", true, true, "aaa"), yes("aaa"));
}

#[test]
fn look_ahead() {
    assert_eq!(m("a(?=b)", "ab"), yes("a"));
    assert_eq!(m("a(?=b)", "ac"), Ok(None));
    assert_eq!(m("a(?!b)", "ac"), yes("a"));
    assert_eq!(m("a(?!b)", "ab"), Ok(None));
}

#[test]
fn look_behind() {
    assert_eq!(m("a(?<=a)b", "ab"), yes("ab"));
    assert_eq!(m("a(?<!a)b", "ab"), Ok(None));
    assert_eq!(m("(?<!a)b", "b"), yes("b"));
    assert_eq!(m("(?<=x)a", "a"), Ok(None));
    assert_eq!(m("é(?<=é)", "é"), yes("é"));
    assert_eq!(m("(a)b(?<=\\1b)", "ab"), yes("ab"));
}

#[test]
fn capture_inside_look_behind_is_empty() {
    assert_eq!(caps("a(?<=(a))", "a"), cap_list(&[(1, "")]));
}

#[test]
fn word_boundary() {
    assert_eq!(m("\\bfoo\\b", "foo bar"), yes("foo"));
    assert_eq!(m("foo\\b", "foobar"), Ok(None));
    assert_eq!(m("foo\\b", "foo"), yes("foo"));
    assert_eq!(m("a\\B", "ab"), yes("a"));
    // skylighting treats the end of the input as a boundary.
    assert_eq!(m("-\\b", "-"), yes("-"));
    assert_eq!(m("-\\b", "--"), Ok(None));
}

#[test]
fn anchors() {
    assert_eq!(m("a$", "a"), yes("a"));
    assert_eq!(m("a$", "ab"), Ok(None));
    assert_eq!(m("^a", "a"), yes("a"));
    assert_eq!(m("\\Aa\\G", "a"), Ok(None));
    assert_eq!(m("\\Ga", "a"), yes("a"));
}

#[test]
fn any_char_is_utf8_aware() {
    let re = compile("..", true, false);
    let got = re.ok().and_then(|re| match_regex(&re, "éa!"));
    assert_eq!(got.map(|g| g.len), Some(3));
}

#[test]
fn unicode_classes() {
    assert_eq!(m("\\p{Lu}+", "ÄBc"), yes("ÄB"));
    assert_eq!(m("\\p{^Lu}", "a"), yes("a"));
    assert_eq!(m("\\P{Lu}", "A"), Ok(None));
    assert_eq!(m("\\pL", "ж"), yes("ж"));
    assert_eq!(m("\\p{N}+", "٣Ⅳ½x"), yes("٣Ⅳ½"));
    assert_eq!(m("\\p{So}", "\u{1f600}"), yes("\u{1f600}"));
    assert_eq!(m("\\p{Greek}", "α"), Ok(None));
    assert_eq!(m("\\P{Greek}", "α"), yes("α"));
    assert_eq!(m("[\\p{Nd}x]+", "1x2"), yes("1x2"));
}

#[test]
fn posix_classes() {
    assert_eq!(m("[[:digit:]]+", "123a"), yes("123"));
    assert_eq!(m("[[:^alpha:]]", "1"), yes("1"));
    assert_eq!(m("[[:^alpha:]]", "a"), Ok(None));
    assert_eq!(m("[[:word:]]+", "a_1-"), yes("a_1"));
    assert_eq!(m("[[:upper:]]", "\u{1c5}"), yes("\u{1c5}"));
    assert_eq!(m("[[:blank:]]", "\n"), Ok(None));
    assert_eq!(m("[[:xdigit:]]+", "fF0g"), yes("fF0"));
    assert_eq!(m("[[:graph:]]", " "), Ok(None));
}

#[test]
fn bracket_classes() {
    assert_eq!(m("[^a-c]+", "xyzab"), yes("xyz"));
    assert_eq!(m("[]a]+", "]a]b"), yes("]a]"));
    assert_eq!(m("[]-a]+", "^a"), yes("^a"));
    assert_eq!(m("[a-]+", "a-a"), yes("a-a"));
    assert_eq!(m("[\\d.]+", "1.5x"), yes("1.5"));
    assert_eq!(m("[\\Qa]\\E]+", "a]a"), yes("a]a"));
    assert_eq!(m("[\\101]", "A"), yes("A"));
    assert_eq!(m("[\\b]", "\u{8}"), yes("\u{8}"));
    assert!(compile("[abc", true, false).is_err());
}

#[test]
fn escapes() {
    assert_eq!(m("\\x41", "A"), yes("A"));
    assert_eq!(m("\\x{263A}", "☺"), yes("☺"));
    assert_eq!(m("\\z0041", "A"), yes("A"));
    assert_eq!(m("\\t\\n", "\t\n"), yes("\t\n"));
    assert_eq!(m("\\0101", "\u{8}1"), yes("\u{8}1"));
    assert_eq!(m("\\.\\-\\ ", ".- "), yes(".- "));
    assert_eq!(m("\\{", "{"), yes("{"));
    assert!(compile("\\q", true, false).is_err());
    assert!(compile("\\x4g", true, false).is_err());
    assert!(compile("\\x{110000}", true, false).is_err());
}

#[test]
fn white_space_classes() {
    assert_eq!(m("\\h+", " \t\u{3000}x"), yes(" \t\u{3000}"));
    assert_eq!(m("\\s", "\u{85}"), Ok(None));
    assert_eq!(m("\\s", "\u{2028}"), Ok(None));
    assert_eq!(m("\\s+", " \u{a0}\u{2003}"), yes(" \u{a0}\u{2003}"));
    assert_eq!(m("\\S", "x"), yes("x"));
}

#[test]
fn word_class_and_is_word_char() {
    assert_eq!(m("\\w+", "é_1\u{203f}-"), yes("é_1\u{203f}"));
    assert_eq!(m("\\W", "-"), yes("-"));
    assert!(is_word_char('_'));
    assert!(is_word_char('\u{ff3f}'));
    assert!(is_word_char('Ⅳ'));
    assert!(is_word_char('٣'));
    assert!(!is_word_char('-'));
    assert!(!is_word_char('\u{301}'));
}

#[test]
fn subroutines() {
    assert_eq!(m("(a|b(?1))", "bba"), yes("bba"));
    assert_eq!(m("a(?R)?b", "aabb"), yes("aabb"));
    assert_eq!(m("x|(?R)", "y"), Ok(None));
    assert_eq!(m("(?2)a", "a"), yes("a"));
}

#[test]
fn branch_reset_groups() {
    assert_eq!(m("(?|(a)|(b))\\1", "bb"), yes("bb"));
    assert_eq!(
        caps("(?|(a)|(b)(c))(d)", "ad"),
        cap_list(&[(1, "a"), (3, "d")])
    );
}

#[test]
fn dynamic_placeholders() {
    let re = compile("%1x", true, false);
    assert_eq!(
        re.as_ref()
            .ok()
            .and_then(|r| match_regex(r, "%1x"))
            .map(|g| g.len),
        Some(3)
    );
    let capture = |n: usize| (n == 1).then_some("a.b");
    let sub = re
        .ok()
        .and_then(|r| substitute_dynamic(&r, &capture).ok())
        .flatten();
    let lens = sub.map(|s| {
        (
            match_regex(&s, "a.bx").map(|g| g.len),
            match_regex(&s, "aXbx"),
        )
    });
    assert_eq!(lens, Some((Some(4), None)));
    let missing = compile("%2", true, false).and_then(|r| substitute_dynamic(&r, &capture));
    assert_eq!(missing, Ok(None));
    assert_eq!(m("%a", "%a"), yes("%a"));
}

#[test]
fn dynamic_budget_counts_repeated_captures_and_group_copies() -> Result<(), String> {
    let re = compile("(%1%1)", true, false)?;
    let tag = "x".repeat(MAX_TREE_NODES / 6);
    assert!(substitute_dynamic(&re, &|_| Some(&tag)).is_err());

    // A multibyte capture can exceed the byte budget within the node budget.
    let re = compile("%1", true, false)?;
    let tag = "界".repeat(MAX_TREE_NODES / 5);
    assert!(substitute_dynamic(&re, &|_| Some(&tag)).is_err());
    Ok(())
}

#[test]
fn dynamic_inside_lazy_is_not_substituted() {
    let capture = |_: usize| Some("z");
    let sub = compile("%1+?", true, false)
        .ok()
        .and_then(|r| substitute_dynamic(&r, &capture).ok())
        .flatten();
    let got = sub.and_then(|s| match_regex(&s, "%1%1"));
    assert_eq!(got.map(|g| g.len), Some(2));
}

#[test]
fn nesting_limit() {
    let deep = format!("{}a{}", "(".repeat(65), ")".repeat(65));
    assert!(compile(&deep, true, false).is_err());
    let ok = format!("{}a{}", "(".repeat(64), ")".repeat(64));
    let got = compile(&ok, true, false)
        .ok()
        .and_then(|r| match_regex(&r, "a"));
    assert_eq!(got.map(|g| (g.len, g.captures.len())), Some((1, 64)));
}

#[test]
fn tree_size_limit() {
    assert!(compile("a{1,60000}", true, false).is_err());
    assert!(compile("(?:a{100}){100}{100}", true, false).is_err());
    assert!(compile("a{0,30}", true, false).is_ok());
}

#[test]
fn step_budget_stops_matching() {
    let re = compile("(a|b)*c", true, false);
    let got = re.ok().map(|r| {
        let groups = capturing_groups(&r);
        let input = "ab".repeat(50) + "c";
        (
            run_match(&groups, &r, &input, MAX_STEPS).map(|g| g.len),
            run_match(&groups, &r, &input, 50),
        )
    });
    assert_eq!(got, Some((Some(101), None)));
}

#[test]
fn depth_bound_stops_recursion() {
    let re = compile("a(?R)?", true, false);
    let got = re.ok().map(|r| {
        (
            match_regex(&r, &"a".repeat(50)).map(|g| g.len),
            match_regex(&r, &"a".repeat(5000)),
        )
    });
    assert_eq!(got, Some((Some(50), None)));
}

/// Worst cases for the stack: the deepest group nesting, the deepest
/// tree, the longest alternation and unbounded subroutine recursion.
fn stack_cases() -> Vec<(String, String)> {
    let nested = format!("{}a{}", "(?:(".repeat(32), ")?)?".repeat(32));
    let alts: Vec<String> = (0..511).map(|i| format!("w{i}")).collect();
    let behind = format!("a{}", "(?<=a".repeat(63) + &")".repeat(63));
    vec![
        (nested, "a".to_string()),
        ("a{0,250}".to_string(), "a".repeat(250)),
        (alts.join("|"), "w510".to_string()),
        ("a(?R)?".to_string(), "a".repeat(5000)),
        ("(a|b(?1))".to_string(), "b".repeat(5000) + "a"),
        (behind, "a".to_string()),
    ]
}

#[test]
fn worst_cases_fit_a_small_stack() {
    // 512 KiB is a quarter of the default 2 MiB thread stack.
    let worker = std::thread::Builder::new()
        .stack_size(512 * 1024)
        .spawn(|| {
            let mut peaks = Vec::new();
            for (pat, input) in stack_cases() {
                let Ok(re) = compile(&pat, true, false) else {
                    return Err(pat);
                };
                let groups = capturing_groups(&re);
                let (_, stats) = run_plain(&groups, &re, &input, MAX_STEPS, false);
                let copy = re.clone();
                let text = format!("{copy:?}");
                let capture = |_: usize| Some("");
                let same = substitute_dynamic(&re, &capture) == Ok(Some(copy));
                if !same || text.is_empty() {
                    return Err(pat);
                }
                peaks.push(stats.peak_stack);
            }
            Ok(peaks)
        });
    let peaks = worker.ok().and_then(|h| h.join().ok());
    let within = peaks
        .as_ref()
        .and_then(|p| p.as_ref().ok())
        .is_some_and(|p| p.iter().all(|&b| b <= MAX_EXEC_STACK + 4096));
    assert!(within, "{peaks:?}");
}

#[test]
fn steps_grow_linearly() {
    let steps = |pat: &str, input: &str| {
        compile(pat, true, false).ok().map(|re| {
            let groups = capturing_groups(&re);
            run_plain(&groups, &re, input, MAX_STEPS, false).1.steps
        })
    };
    for n in [500, 1000, 2000] {
        let word = "a".repeat(n);
        let line = "x = ".repeat(n / 4);
        let cases = [
            ("[a-z]+", word.clone()),
            ("\\b\\w+\\b", word.clone()),
            ("(?:x|=| )*", line.clone()),
            (".*?;", line.clone()),
        ];
        for (pat, input) in cases {
            let got = steps(pat, &input);
            assert!(got.is_some_and(|s| s <= 20 * n + 64), "{pat} {n} {got:?}");
        }
    }
}

#[test]
fn repetition_shares_seen_states() {
    // skylighting's `someLoop` shares one set of seen states for all
    // matches that enter the loop. Offset 3 is first reached from the
    // less preferred two-character prefix, so the preferred route to
    // offset 3 is dropped. PCRE would match "aaa".
    assert_eq!(m("a+?a*", "aaa"), yes("aa"));
}

#[test]
fn many_alternatives() {
    let words: Vec<String> = (0..300).map(|i| format!("w{i}x")).collect();
    let pat = words.join("|");
    assert_eq!(m(&pat, "w299x"), yes("w299x"));
}

#[test]
fn path_order_matches_haskell() {
    let root = Path::root();
    let path = |bits: &[bool]| {
        let mut p = root.clone();
        for b in bits {
            p.push(*b);
        }
        p
    };
    assert!(path(&[false]) < path(&[false, false]));
    assert!(path(&[false, true]) < path(&[true]));
    assert!(path(&[false, true]) > path(&[false, false, true]));
    assert!(path(&[true, false]) == path(&[true, false]));
    let long: Vec<bool> = (0..70).map(|i| i == 69).collect();
    let longer: Vec<bool> = (0..71).map(|i| i == 64).collect();
    assert!(path(&long) < path(&longer));
    // Compare with the old packed order on many pairs of bit strings.
    let bits = |n: u32, len: u32| -> Vec<bool> { (0..len).map(|i| n >> i & 1 == 1).collect() };
    let mut all = Vec::new();
    for len in 0..9 {
        for n in 0..(1u32 << len) {
            all.push(bits(n, len));
        }
    }
    let paths: Vec<Path> = all.iter().map(|b| path(b)).collect();
    for (a, pa) in all.iter().zip(&paths) {
        for (b, pb) in all.iter().zip(&paths) {
            assert_eq!(pa.cmp(pb), a.cmp(b), "{a:?} {b:?}");
        }
    }
    // A deep path: the order of two long paths that differ early.
    let deep_a: Vec<bool> = (0..5000).map(|i| i == 3).collect();
    let deep_b: Vec<bool> = (0..4000).map(|i| i == 2).collect();
    assert_eq!(path(&deep_a).cmp(&path(&deep_b)), deep_a.cmp(&deep_b));
}

#[test]
fn groups_take_first_definition() {
    let groups = compile("(?|(a)|(b))(?1)", true, false).map(|r| capturing_groups(&r));
    let first = groups.ok().and_then(|g| g.get(&1).cloned());
    assert_eq!(
        first,
        Some(super::compile::mconcat(vec![Regex::MatchChar(
            CharPred::is('a')
        )]))
    );
}

/// The speed of one class test and of one matcher step, for an ASCII
/// text and for a text outside ASCII. "Search" is the class test before
/// the ASCII table: a binary search for each character. Run it in a
/// release build:
/// `cargo test --release -p weavon-highlight --lib class_steps_per_second -- --ignored --nocapture`.
#[test]
#[ignore = "a speed measurement, 43 s in a debug build"]
fn class_steps_per_second() {
    let rate = |f: &dyn Fn(char) -> bool, c: char| {
        let tests = 20_000_000u32;
        let t = std::time::Instant::now();
        let hits = (0..tests).filter(|_| f(std::hint::black_box(c))).count();
        (f64::from(tests) / t.elapsed().as_secs_f64(), hits)
    };
    for (pattern, mask, unit) in [
        ("\\w+", WORD, "a"),
        ("\\w+", WORD, "é"),
        ("\\p{L}+", LETTER, "a"),
        ("\\p{L}+", LETTER, "é"),
    ] {
        let Ok(re) = compile(pattern, true, false) else {
            unreachable!("the pattern compiles");
        };
        let c = unit.chars().next().unwrap_or('a');
        let (search, search_hits) = rate(&|c| mask & bit(category_by_search(c)) != 0, c);
        let (table, table_hits) = rate(&|c| in_categories(c, mask), c);
        assert_eq!(search_hits, table_hits);
        let input = unit.repeat(20_000);
        let groups = capturing_groups(&re);
        let t = std::time::Instant::now();
        let mut steps = 0;
        for _ in 0..20 {
            steps += run_plain(&groups, &re, &input, usize::MAX, false).1.steps;
        }
        let step_rate = steps as f64 / t.elapsed().as_secs_f64();
        eprintln!(
            "{pattern} on {unit:?}: class tests per second {search:.0} (search) \
                 {table:.0} (table); matcher steps per second {step_rate:.0}"
        );
    }
}

/// The probe answers "no match" only where the set search gives the
/// empty set (`run_match` checks each answer), and it answers for
/// these assertions.
#[test]
fn probe_agrees_with_the_set_search() {
    let cases = [
        ("(?:(?!\\w[\\w.]*@x).)+", "ab.cd ef@x gh", "ab.cd "),
        ("(?:(?!(?:a?)+b).)+", "aaacab", "aaac"),
        ("(?:(?!(?:\\w+\\s)*x).)+", "ab cd x", ""),
        ("(?:(?!(?:\\w+\\s)*=).)+", "ab cd, =e", "ab cd, "),
        (
            "(?:(?!a*?b|(c)d|(?>e+)f|\\bg$).)+",
            "aacxeeh gaab",
            "aacxeeh g",
        ),
        ("(?=.*z)a+", "aaa", ""),
        ("(?=.*z)a+", "aaaz", "aaa"),
        ("(?!(?=a)b|(?<=a)c)..", "ab", "ab"),
        ("[^ ]*!?(?=\\.?\\()", "++++ f(", ""),
        ("[^ ]*!?(?=\\.?\\()", "f!.(x", "f!."),
        ("(?:(?=(?:a?)+b)a|c)+", "caabc", "caa"),
        ("(a)(?!\\1)..", "aab", ""),
        ("(a)(?!\\1)..", "abb", "abb"),
    ];
    let mut checked = 0;
    for (pattern, input, expected) in cases {
        let ((), n, wrong) = with_probe_check(|| {
            let found = m(pattern, input);
            let expected = (!expected.is_empty()).then(|| expected.to_string());
            assert_eq!(found, Ok(expected), "{pattern} on {input:?}");
        });
        assert_eq!(wrong, 0, "{pattern} on {input:?}");
        checked += n;
    }
    assert!(checked >= 20, "{checked}");
}

/// A look-ahead that scans a long word from each start position uses a
/// number of steps that grows linearly with the word.
#[test]
fn repeated_look_ahead_scans_are_linear() {
    let steps = |n: usize| {
        let Ok(re) = compile(
            "(?:(?!\\w[\\w.%+-]*@[a-z]+\\.[a-z]{2,4}\\b|\\.\\.\\.).)++",
            true,
            false,
        ) else {
            unreachable!("the pattern compiles");
        };
        let input = "é".repeat(n);
        let (found, stats) = run_plain(&capturing_groups(&re), &re, &input, usize::MAX, false);
        assert_eq!(found.map(|m| m.len), Some(input.len()));
        stats.steps
    };
    let (small, large) = (steps(500), steps(2000));
    assert!(large <= small * 9 / 2, "{small} {large}");
    assert!(large <= 2000 * 100, "{large}");
}

/// The ordered search applies to a spine of 64 levels and not to a
/// spine of 65 levels, for each node kind that makes a level. The
/// deeper pattern goes to the set search, which gives the same match
/// with few steps.
#[test]
fn spine_depth_guard_is_exact() {
    let leaf = || Regex::MatchChar(CharPred::is('a'));
    // Each alternative starts with its own character, so that an
    // alternation gives one state.
    let other = |level: usize| Regex::MatchChar(CharPred::Is(0x100 + level as u32));
    type Wrapper<'a> = (&'a str, &'a dyn Fn(Regex, usize) -> Regex);
    let wrappers: [Wrapper<'_>; 5] = [
        ("sequence", &|r, _| Regex::MatchConcat(vec![r])),
        ("left alternative", &|r, level| alt(r, other(level))),
        ("right alternative", &|r, level| alt(other(level), r)),
        ("lazy", &|r, _| Regex::Lazy(Box::new(r))),
        ("capture", &|r, _| Regex::MatchCapture(1, Box::new(r))),
    ];
    for (name, wrap) in wrappers {
        // The outer sequence is level 0, so the leaf is at level
        // `levels + 1`. The repetition after it needs one state.
        let pattern = |levels: usize| {
            let nested = (0..levels).fold(leaf(), wrap);
            Regex::MatchConcat(vec![nested, some(leaf())])
        };
        let (at_limit, above) = (pattern(MAX_FIRST_DEPTH - 1), pattern(MAX_FIRST_DEPTH));
        assert!(ordered_search_applies(&at_limit), "{name}");
        assert!(!ordered_search_applies(&above), "{name}");
        for re in [&at_limit, &above] {
            let groups = capturing_groups(re);
            let (set, set_stats) = run_plain(&groups, re, "aaab", MAX_STEPS, false);
            let (ordered, _) = run_plain(&groups, re, "aaab", MAX_STEPS, true);
            assert_eq!(set.as_ref().map(|m| m.len), Some(3), "{name}");
            assert_eq!(set, ordered, "{name}");
            assert!(set_stats.steps < 400, "{name}: {}", set_stats.steps);
        }
    }
}

/// The ASCII table holds the category that the range table gives.
#[test]
fn ascii_table_equals_the_range_table() {
    for c in '\0'..='\u{ff}' {
        assert_eq!(category(c), category_by_search(c), "{c:?}");
    }
    assert_eq!(category('a'), LL);
    assert_eq!(category('A'), LU);
    assert_eq!(category('_'), PC);
    assert_eq!(category(' '), ZS);
    assert_eq!(category('\u{7f}'), CC);
}

#[test]
fn unmatched_parenthesis_is_error() {
    assert!(compile("(a", true, false).is_err());
    assert!(compile("a)", true, false).is_err());
    assert_eq!(m("a]", "a]"), yes("a]"));
}

/// Each bit of [`CharPred::ascii_bits`] equals the test of its character.
#[test]
fn ascii_bits_match_each_ascii_character() {
    use super::characters::{CategorySet, CharClass};
    fn brute(p: &CharPred) -> u128 {
        (0..128u8)
            .filter(|&b| p.matches(char::from(b)))
            .fold(0, |bits, b| bits | 1 << b)
    }
    let classes = [
        CharClass::Digit,
        CharClass::Space,
        CharClass::HorizSpace,
        CharClass::Ascii,
        CharClass::Blank,
        CharClass::Graph,
        CharClass::HexDigit,
        CharClass::Categories(CategorySet(WORD)),
        CharClass::Categories(CategorySet(LETTER)),
        CharClass::Categories(CategorySet(bit(PC) | bit(ZS) | bit(CC))),
        CharClass::Categories(CategorySet(u32::MAX)),
    ];
    let mut preds: Vec<CharPred> = classes.iter().map(|c| CharPred::Class(*c)).collect();
    // The code points around ASCII and the non-ASCII characters with an
    // ASCII case mapping (U+0130, U+0131, U+017F, U+212A, U+212B).
    for cp in (0..300).chain([0x130, 0x131, 0x17f, 0x212a, 0x212b, 0x10ffff]) {
        preds.push(CharPred::Is(cp));
        preds.push(CharPred::IsFold(cp));
    }
    for (lo, hi) in [
        (0, 0),
        (0, 127),
        (5, 4),
        (48, 57),
        (65, 200),
        (127, 127),
        (128, 300),
        (100, 0x10ffff),
    ] {
        preds.push(CharPred::Range(lo, hi));
    }
    preds.push(CharPred::AnyOf(vec![9, 65, 97, 127, 128, 0x212a]));
    let leaves = preds.clone();
    for p in &leaves {
        preds.push(CharPred::Not(Box::new(p.clone())));
    }
    for (i, chunk) in leaves.chunks(7).enumerate() {
        preds.push(CharPred::Set {
            items: chunk.to_vec(),
            fold: i % 2 == 0,
        });
        preds.push(CharPred::Set {
            items: chunk.to_vec(),
            fold: i % 2 == 1,
        });
    }
    for pattern in [
        "[a-f_]",
        "(?i)[k-m\\d]",
        "(?i)x",
        "[^\\w\\s]",
        "[[:graph:]]",
        "(?i)[^a-z]",
    ] {
        let mut out = Vec::new();
        if let Ok(re) = compile(pattern, true, false) {
            collect_preds(&re, &mut out);
        }
        assert!(!out.is_empty(), "no predicate in {pattern}");
        preds.extend(out);
    }
    for p in &preds {
        assert_eq!(p.ascii_bits(), brute(p), "ascii_bits differs for {p:?}");
    }
}

fn collect_preds(re: &Regex, out: &mut Vec<CharPred>) {
    match re {
        Regex::MatchChar(p) => out.push(p.clone()),
        Regex::MatchConcat(items) => items.iter().for_each(|r| collect_preds(r, out)),
        Regex::MatchAlt(a, b) => {
            collect_preds(a, out);
            collect_preds(b, out);
        }
        Regex::MatchSome(r)
        | Regex::Lazy(r)
        | Regex::Possessive(r)
        | Regex::MatchCapture(_, r)
        | Regex::AssertPositive(_, r)
        | Regex::AssertNegative(_, r) => collect_preds(r, out),
        _ => {}
    }
}

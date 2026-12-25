use crate::regex;
use crate::syntax::{Matcher, Rule};
use std::collections::BTreeSet;

use super::*;

const SAMPLE: &str = r#"fn main() { let x = 0x1F + 1.5e3; // comment with words
    /* block */ println!("a {} b\n", x); if a == b && c != d { return; }
    <div class="x" id='y'>Text &amp; <b>bold</b> <!-- c --></div>
    # Heading *emph* **strong** `code` [link](http://x.y/z) - item
    SELECT a, b FROM t WHERE c = 'd' AND e > 10; -- sql
    def f(x): return x ** 2  # py; import os.path; @decorator
    key: value, list: [1, 2, 3], "json": {"a": null, "b": true}
    $var = "string $interp ${expr}"; echo $HOME | grep -E '^a.*b$' > /dev/null
"#;

fn steps_for(contexts: &str, lists: &str, text: &str) -> Option<usize> {
    let reg = registry(lists, contexts).ok()?;
    let syntax = reg.get("Tiny")?;
    let mut tk = Tokenizer::new(&reg, crate::regex::COLD_HOOKS, syntax, text, 64).ok()?;
    tk.run(text).ok()?;
    Some(tk.steps)
}

/// One input class: the rules of the context "Normal" (and more
/// contexts), the keyword lists, and the unit that the input repeats.
struct Construct {
    name: &'static str,
    lists: &'static str,
    contexts: &'static str,
    unit: &'static str,
}

fn constructs() -> Vec<Construct> {
    let c = |name, contexts, unit| Construct {
        name,
        lists: "",
        contexts,
        unit,
    };
    vec![
        c("normal text", "</context>", "abc é "),
        c(
            "DetectChar push and line end",
            r##"<DetectChar char="#" attribute="Comment" context="Comment"/></context>
                <context name="Comment" attribute="Comment" lineEndContext="#pop"/>"##,
            "x #c\n",
        ),
        c(
            "Detect2Chars push and pop",
            r##"<Detect2Chars char="/" char1="*" attribute="Comment" context="Block"/></context>
                <context name="Block" attribute="Comment"><Detect2Chars char="*" char1="/" attribute="Comment" context="#pop"/></context>"##,
            "/*x*/",
        ),
        c(
            "AnyChar",
            r#"<AnyChar String="$@" attribute="Alert"/></context>"#,
            "$@ ",
        ),
        c(
            "RangeDetect closed",
            r#"<RangeDetect char="&quot;" char1="&quot;" attribute="String"/></context>"#,
            "\"s\" ",
        ),
        c(
            "RangeDetect never closed",
            r#"<RangeDetect char="{" char1="}" attribute="String"/></context>"#,
            "{ ",
        ),
        c(
            "StringDetect",
            r#"<StringDetect String="begin" attribute="Keyword"/>
                <StringDetect String="END" insensitive="true" attribute="Keyword"/></context>"#,
            "begin end ",
        ),
        c(
            "WordDetect",
            r#"<WordDetect String="word" attribute="Keyword"/></context>"#,
            "word words ",
        ),
        c(
            "RegExpr",
            r#"<RegExpr String="[A-Z]+[0-9]" attribute="BaseN"/></context>"#,
            "AB1 AB ",
        ),
        c(
            "RegExpr dynamic",
            r##"<RegExpr String="&lt;&lt;(\w+)" attribute="Keyword" context="Here"/></context>
                <context name="Here" attribute="String" dynamic="true">
                <StringDetect String="%1" dynamic="true" attribute="Keyword" context="#pop"/>
                <RegExpr String="x%1" dynamic="true" attribute="Alert"/></context>"##,
            "<<E xE E ",
        ),
        c(
            "numbers",
            r#"<HlCHex attribute="BaseN"/><Float attribute="Float"/>
                <HlCOct attribute="BaseN"/><Int attribute="Dec"/></context>"#,
            "0x1F 1.5 017 42 1.5e ",
        ),
        c(
            "C characters",
            r#"<HlCChar attribute="Char"/><HlCStringChar attribute="String"/></context>"#,
            "'a' \\n '\\t' ",
        ),
        c(
            "DetectSpaces and DetectIdentifier",
            r#"<DetectSpaces/><DetectIdentifier attribute="Keyword"/></context>"#,
            "  ab_1\t",
        ),
        c(
            "IncludeRules and lookahead",
            r##"<IncludeRules context="Inc" includeAttrib="true" attribute="Alert"/></context>
                <context name="Inc" attribute="Normal Text"><DetectChar char="!"/>
                <DetectChar char="?" lookAhead="true" context="Look"/></context>
                <context name="Look" attribute="Keyword"><DetectChar char="?" attribute="Keyword" context="#pop"/></context>"##,
            "! ? ",
        ),
        c(
            "fallthrough",
            r##"<DetectChar char="[" attribute="Keyword" context="Fall"/></context>
                <context name="Fall" attribute="String" fallthrough="true" fallthroughContext="#pop">
                <DetectChar char="]" attribute="Alert"/></context>"##,
            "[]]x ",
        ),
        c(
            "line continuation",
            r##"<DetectChar char="#" attribute="Comment" context="Comment"/></context>
                <context name="Comment" attribute="Comment" lineEndContext="#pop"><LineContinue attribute="Comment"/></context>"##,
            "#a\\\nb\n",
        ),
        c(
            "empty lines",
            r##"<DetectChar char="#" attribute="Comment" context="Comment"/></context>
                <context name="Comment" attribute="Comment" lineEndContext="#pop"/>"##,
            "#\n\n",
        ),
        c(
            "child rules",
            r#"<DetectChar char="a" attribute="Keyword"><DetectChar char="b" attribute="Alert"/></DetectChar></context>"#,
            "ab ac ",
        ),
        Construct {
            name: "keyword",
            lists: "<list name=\"kw\"><item>if</item><item>then</item></list>",
            contexts: r#"<keyword String="kw" attribute="Keyword"/>
                    <keyword String="kw" insensitive="true" attribute="Alert"/></context>"#,
            unit: "if THEN iff x@y ",
        },
    ]
}

fn construct_steps(k: &Construct, reps: usize) -> Option<(usize, usize)> {
    let text = k.unit.repeat(reps);
    let contexts = format!("{NORMAL}{}", k.contexts);
    let steps = steps_for(&contexts, k.lists, &text)?;
    Some((steps, text.len()))
}

/// Each construct repeated 5,000 and 10,000 times (measured once at 25,000 and
/// 50,000); the step count grows linearly.
fn check_linear(range: std::ops::Range<usize>) {
    for k in constructs().get(range).unwrap_or(&[]) {
        let small = construct_steps(k, 5_000);
        let large = construct_steps(k, 10_000);
        eprintln!("STEPS {}: {small:?} {large:?}", k.name);
        let linear = match (small, large) {
            (Some((a, _)), Some((b, bytes))) => b <= a * 21 / 10 && b <= 40 * bytes,
            _ => false,
        };
        assert!(linear, "{}: {small:?} {large:?}", k.name);
    }
}

#[test]
fn constructs_are_linear_part_1() {
    check_linear(0..7);
}

#[test]
fn constructs_are_linear_part_2() {
    check_linear(7..14);
}

#[test]
fn constructs_are_linear_part_3() {
    check_linear(14..usize::MAX);
}

#[test]
fn many_range_detect_rules_are_linear() {
    let run_rules = |n: u32| {
        let rules: String = (0..n)
            .filter_map(|i| char::from_u32(0x4e00 + i))
            .map(|c| {
                format!(
                    "<RangeDetect char=\"a\" char1=\"{c}\" attribute=\"String\" context=\"#stay\"/>"
                )
            })
            .collect();
        let contexts = format!("{NORMAL}{rules}</context>");
        let text = "a\n".repeat(10);
        steps_for(&contexts, "", &text)
    };
    let small = run_rules(2_000);
    let large = run_rules(8_000);
    assert!(
        matches!((small, large), (Some(a), Some(b)) if b <= a * 45 / 10),
        "range_memo scaling was not linear: {small:?} vs {large:?}"
    );
    let max = run_rules(20_000);
    assert!(
        matches!((small, max), (Some(a), Some(c)) if c <= a * 11),
        "20k range_memo scaling was not linear: {small:?} vs {max:?}"
    );
}

/// The work of the tokenizer on a here document with a delimiter of
/// `d` characters and `l` body lines, and the token of the last line.
fn here_document_steps(syntax: &str, d: usize, l: usize) -> Option<(usize, usize, Token)> {
    let reg = Registry::embedded();
    let syntax = reg.get(syntax)?;
    let word = "D".repeat(d);
    let text = format!("x <<{word}\n{}{word}\n", "a\n".repeat(l));
    let mut tk = Tokenizer::new(reg, crate::regex::COLD_HOOKS, syntax, &text, 128).ok()?;
    let lines = tk.run(&text).ok()?;
    let last = lines.last()?.first()?.clone();
    Some((tk.steps, text.len(), last))
}

/// The frame of a here document substitutes its delimiter once. The
/// work then grows with the input, not with the product of the
/// delimiter length and the number of body lines.
#[test]
fn here_document_delimiters_are_linear() {
    for (syntax, end) in [("Bash", TokenType::Operator), ("Ruby", TokenType::Constant)] {
        let small = here_document_steps(syntax, 2_000, 2_000);
        let large = here_document_steps(syntax, 4_000, 4_000);
        let linear = match (&small, &large) {
            (Some((a, _, s)), Some((b, bytes, t))) => {
                *b <= a * 21 / 10 && *b <= 40 * bytes && s.0 == end && t.0 == end
            }
            _ => false,
        };
        let short = |r: Option<(usize, usize, Token)>| r.map(|(s, b, t)| (s, b, t.0));
        assert!(linear, "{syntax}: {:?} {:?}", short(small), short(large));
    }
}

/// The best of three wall times of the tokenizer on `text`.
fn best_time(syntax: &Syntax, text: &str) -> std::time::Duration {
    let reg = Registry::embedded();
    (0..3)
        .map(|_| {
            let start = std::time::Instant::now();
            let _ = tokenize(reg, syntax, text, 128);
            start.elapsed()
        })
        .min()
        .unwrap_or_default()
}

/// A delimiter of 20,000 characters and 10,000 body lines take about
/// the time of a control text of the same size, where the long text is
/// a body line. One substitution per line took about a minute. The
/// comparison under the same machine load replaces a fixed time limit.
#[test]
fn long_here_documents_are_fast() {
    let (d, l) = (20_000, 10_000);
    let word = "D".repeat(d);
    let text = format!("x <<{word}\n{}{word}\n", "a\n".repeat(l));
    let control = format!("x <<D\n{}\n{}D\n", "a".repeat(2 * d), "a\n".repeat(l));
    let reg = Registry::embedded();
    let syntaxes: Vec<&Syntax> = ["Bash", "Ruby"]
        .iter()
        .filter_map(|name| reg.get(name))
        .collect();
    assert_eq!(syntaxes.len(), 2);
    for syntax in syntaxes {
        let (time, base) = (best_time(syntax, &text), best_time(syntax, &control));
        let limit = base * 4 + std::time::Duration::from_millis(50);
        if std::env::var_os("WEAVON_TIMING").is_some() {
            assert!(time <= limit, "{}: {time:?}, control {base:?}", syntax.name);
        }
    }
}

/// A pattern that scans the rest of the line at each position costs
/// O(n²) steps without the line budget; with it, the work is linear.
#[test]
fn regex_budget_keeps_scans_linear() {
    let contexts = format!(
        "{NORMAL}{}",
        r#"<RegExpr String="[a-z ]*;" attribute="Alert"/></context>"#
    );
    let steps = |n: usize| {
        let reg = registry("", &contexts).ok()?;
        let syntax = reg.get("Tiny")?;
        let text = "ab ".repeat(n);
        let mut tk = Tokenizer::new(&reg, crate::regex::COLD_HOOKS, syntax, &text, 128).ok()?;
        tk.regex_steps_per_byte = 4;
        let lines = tk.run(&text).ok()?;
        let plain = lines == vec![line(&[(Normal, &text)])];
        Some((plain, tk.regex_steps, text.len()))
    };
    let (small, large) = (steps(5_000), steps(10_000));
    let linear = match (small, large) {
        (Some((true, a, _)), Some((true, b, bytes))) => b <= a * 21 / 10 && b <= 5 * bytes,
        _ => false,
    };
    assert!(linear, "{small:?} {large:?}");
}

/// The tokens and the regular expression steps of `text`. `rules` start after a
/// `y` or a `z`, which is `%1`.
fn run_after_letter(rules: &str, text: &str) -> (Result<Lines, String>, usize) {
    let contexts = format!(
        r##"{NORMAL}<RegExpr String="(y|z)" attribute="Keyword" context="In"/></context>
        <context name="In" attribute="Normal Text">{rules}</context>"##
    );
    let reg = registry("", &contexts).expect("the syntax");
    let syntax = reg.get("Tiny").expect("the syntax");
    let mut tk = Tokenizer::new(&reg, crate::regex::COLD_HOOKS, syntax, text, 64).expect("");
    (tk.run(text), tk.regex_steps)
}

#[test]
fn a_dynamic_pattern_has_the_cost_of_a_static_one() {
    for (fixed, dynamic) in [
        ("(?&gt;(?:x|xx)+)y|x", "(?&gt;(?:x|xx)+)%1|x"),
        ("(?:x|xx)+y|x", "(?:x|xx)+%1|x"),
        ("(x+?){1,3}|y", "(x+?){1,3}|%1"),
    ] {
        let fixed = format!(r#"<RegExpr String="{fixed}" attribute="Alert"/>"#);
        let dynamic = format!(r#"<RegExpr String="{dynamic}" dynamic="true" attribute="Alert"/>"#);
        let text = format!("y{}", "x".repeat(4_000));
        let (fixed_tokens, limit) = run_after_letter(&fixed, &text);
        let (tokens, steps) = run_after_letter(&dynamic, &text);
        assert_eq!(tokens, fixed_tokens);
        assert!(steps.abs_diff(limit) <= limit / 10, "{steps} {limit}");
    }
}

/// Pandoc gives the same tokens for 1,000 letters.
#[test]
fn a_dynamic_pattern_reads_all_of_a_long_line_in_linear_time() {
    let rule = r#"<RegExpr String="(?:x|xx)+%1|x" dynamic="true" attribute="Alert"/>"#;
    for count in [1_000, 4_096, 8_192, 16_384] {
        for end in ["", "y"] {
            let rest = "x".repeat(count) + end;
            let (tokens, steps) = run_after_letter(rule, &format!("y{rest}"));
            assert_eq!(tokens, Ok(vec![line(&[(Kw, "y"), (Alert, &rest)])]));
            assert!(steps <= 100 * count, "{steps} steps for {count} letters");
        }
    }
}

/// The pattern with `y` learns that no letter gives a match. The pattern with
/// `z` then matches the same letters.
#[test]
fn dynamic_patterns_of_one_line_do_not_share_what_they_learn() {
    let rules = r##"<RegExpr String="(?:x|xx)+%1" dynamic="true" attribute="Alert"/>
          <DetectChar char="x" attribute="String" context="#pop!Next"/>
        </context>
        <context name="Next" attribute="Normal Text">
          <RegExpr String="x+(z)" lookAhead="true" context="#pop!In"/>"##;
    let letters = "x".repeat(100);
    let (tokens, _) = run_after_letter(rules, &format!("yx{letters}z"));
    let rest = format!("{letters}z");
    let expected = line(&[(Kw, "y"), (Str, "x"), (Alert, &rest)]);
    assert_eq!(tokens, Ok(vec![expected]));
}

#[test]
fn regex_budget_has_a_margin() {
    let reg = Registry::embedded();
    let mut rows = Vec::new();
    for syntax in reg.syntaxes() {
        // A mix of code, comments, strings and markup.
        let text = SAMPLE;
        let Ok(mut tk) = Tokenizer::new(reg, crate::regex::COLD_HOOKS, syntax, text, 128) else {
            continue;
        };
        let mut pieces = Vec::new();
        let mut worst = 0f64;
        let mut ok = true;
        for (i, l) in lines(text).enumerate() {
            let before = tk.regex_steps;
            if tk.scan_line(l, i + 1, &mut pieces).is_err() {
                ok = false;
                break;
            }
            worst = worst.max((tk.regex_steps - before) as f64 / (l.len() + 1) as f64);
        }
        if ok {
            rows.push((worst, syntax.name().to_string()));
        }
    }
    // The most regular expression work of one line, per byte, is far
    // below the budget (measured: 328 for AsciiDoc).
    rows.sort_by(|a, b| b.0.total_cmp(&a.0));
    let limit = (REGEX_STEPS_PER_BYTE / 4) as f64;
    assert!(
        rows.len() > 50 && rows.iter().all(|r| r.0 <= limit),
        "{:?}",
        rows.get(..5)
    );
}

#[test]
#[ignore = "a profile that prints the slowest rules, 38 s in a debug build"]
fn profile_rules() {
    let reg = Registry::embedded();
    let cases: Vec<(&str, String)> = vec![
        ("asciidoc", "é".repeat(2000)),
        ("asciidoc", "[".repeat(2000)),
        ("julia", "+".repeat(2000)),
        ("odin", "0".repeat(2000)),
        ("mustache", "%".repeat(2000)),
        (
            "asciidoc",
            "Lorem ipsum dolor sit amet, see `code` and *strong* text. ".repeat(40),
        ),
        (
            "asciidoc",
            "Lorem ipsum dolor sit amet, see `code` and *strong* text. ".repeat(80),
        ),
        (
            "julia",
            format!("values = [{}0]", "123,456,789,".repeat(300)),
        ),
        (
            "julia",
            format!("values = [{}0]", "123,456,789,".repeat(600)),
        ),
        (
            "rust",
            format!("let data = [{}0];", "123,456,789,".repeat(300)),
        ),
        (
            "rust",
            format!("let data = [{}0];", "123,456,789,".repeat(600)),
        ),
        (
            "julia",
            format!(
                "function f();x=0;y=0;{}end",
                "x=foo(12,34);y=x+1;".repeat(300)
            ),
        ),
        (
            "logfile",
            "2024-01-01 12:00:00 INFO the quick brown fox jumps over the lazy dog ".repeat(100),
        ),
        (
            "orgmode",
            "Lorem ipsum dolor sit amet, see =code= and *strong* text. ".repeat(100),
        ),
        (
            "nix",
            "Lorem ipsum dolor sit amet, see `code` and *strong* text. ".repeat(100),
        ),
    ];
    for (lang, text) in cases {
        let Some(syntax) = reg.lookup(lang) else {
            continue;
        };
        let Ok(mut tk) = Tokenizer::new(reg, crate::regex::COLD_HOOKS, syntax, &text, 128) else {
            continue;
        };
        tk.regex_steps_per_byte = usize::MAX / 4;
        let _ = tk.run(&text);
        let mut rows: Vec<_> = tk
            .regex_profile
            .iter()
            .map(|(k, v)| (v.0, v.1, *k))
            .collect();
        rows.sort_by(|a, b| b.cmp(a));
        eprintln!(
            "== {lang} {} bytes, {} steps/byte",
            text.len(),
            tk.regex_steps / text.len().max(1)
        );
        for r in rows.iter().take(4) {
            eprintln!(
                "  {:>10} steps {:>6} calls  {}",
                r.0,
                r.1,
                r.2.chars().take(150).collect::<String>()
            );
        }
    }
}

fn compare_engines_on(reg: &Registry, lang: &str, text: &str) -> Option<(usize, usize)> {
    let syntax = reg.lookup(lang)?;
    let mut tk = Tokenizer::new(reg, crate::regex::COLD_HOOKS, syntax, text, 128).ok()?;
    tk.compare_engines = Some(EngineCheck {
        set_search: regex::set_search,
        calls: 0,
        diffs: 0,
    });
    let _ = tk.run(text);
    tk.compare_engines.map(|check| (check.calls, check.diffs))
}

/// The ordered search gives the match of the set search for each
/// regular expression call of the replay samples and of long lines.
/// In the same calls, each "no match" of the probe for an assertion is
/// an empty set of the set search.
#[test]
fn ordered_search_equals_set_search() {
    let reg = Registry::embedded();
    let samples = include_str!("../../../data/samples.txt");
    let mut long = Vec::new();
    for unit in [
        "Lorem ipsum dolor sit amet, see `code` and *strong* text. ",
        "Lorem ipsum, see =code= and *strong* and ~x~ and /it/ text. ",
        "x=foo(12,34);y=x+1;",
        "123,456,789,",
        "\"a\\\"b\" 'c' `d` <e> [f] {g} (h) /*i*/ #j ",
    ] {
        for lang in [
            "asciidoc", "orgmode", "julia", "rust", "nix", "logfile", "typst", "zig",
        ] {
            long.push((lang.to_string(), unit.repeat(40)));
        }
    }
    let parts = samples.split('\u{c}').skip(1).filter_map(|part| {
        let (lang, code) = part.split_once('\n')?;
        Some((lang.to_string(), code.to_string()))
    });
    let (total, probes, wrong) = regex::with_probe_check(|| {
        let mut total = (0, 0);
        for (lang, code) in parts.chain(long) {
            if let Some((calls, diffs)) = compare_engines_on(reg, &lang, &code) {
                total.0 += calls;
                total.1 += diffs;
            }
        }
        total
    });
    assert!(total.0 > 10_000 && total.1 == 0, "{total:?}");
    assert!(
        probes > 1_000 && wrong == 0,
        "{probes} probe answers, {wrong} wrong"
    );
}

fn regex_steps_of(lang: &str, text: &str) -> Option<(usize, Lines)> {
    let reg = Registry::embedded();
    let syntax = reg.lookup(lang)?;
    let mut tk = Tokenizer::new(reg, crate::regex::COLD_HOOKS, syntax, text, 128).ok()?;
    let lines = tk.run(text).ok()?;
    Some((tk.regex_steps, lines))
}

const PROSE: &str = "Lorem ipsum dolor sit amet, see `code` and *strong* text. ";

#[test]
fn bash_words_are_linear() {
    let words = [
        ("x ", "{a"),
        ("x ", "a\\ "),
        ("x ", "a/b\\ c{d}"),
        ("x ", "x{a,b}"),
        ("x ${x:-", "{a\\ "),
    ];
    for (start, unit) in words {
        let steps = |reps: usize| {
            regex_steps_of("bash", &format!("{start}{}", unit.repeat(reps))).map(|(steps, _)| steps)
        };
        let (Some(small), Some(large)) = (steps(500), steps(1_000)) else {
            unreachable!("bash tokenizes");
        };
        let bytes = unit.len() * 1_000;
        eprintln!("STEPS {unit}: {small} {large} for {bytes} bytes");
        assert!(large <= small * 21 / 10, "{unit}: {small} {large}");
        assert!(
            large * 4 <= REGEX_STEPS_PER_BYTE * bytes,
            "{unit}: {large} steps for {bytes} bytes"
        );
    }
}

#[test]
fn lines_without_an_end_are_linear() {
    let cases = [
        ("markdown", "", "__a ", "", 16),
        ("asciidoc", "", "\u{e9}", "", 12),
        ("asciidoc", "", "\u{e9}", "@\u{e9}", 12),
        ("asciidoc", "", "+\u{e9} ", "", 100),
        ("asciidoc", "", "+e\u{301} ", "", 100),
        ("asciidoc", "", "+a ", "", 100),
        ("asciidoc", "", "[\u{e9}]#\u{e9} ", "", 100),
        ("asciidoc", "", "+a ++b +++c ", "", 100),
        ("asciidoc", "", "[a]#b [c]*d `e _f ", "", 100),
        ("markdown", "", "[^a ", "", 16),
        ("markdown", "", "![a ", "", 16),
        ("markdown", "", "[a ", "", 16),
        ("rust", "", "\u{e9}", "", 24),
        ("julia", "", "\u{e9}", "", 16),
        ("sass", "", "\\\\", "", 48),
        ("scss", "", "-", "", 48),
        ("cpp", "\"", "{0:", "\"", 4),
        ("cpp", "u8\"", "a", "", 4),
        ("csv", "", "<a href=\"b\">c</a>, ", "", 16),
    ];
    let reg = Registry::embedded();
    for (lang, start, unit, end, limit) in cases {
        let units = unit.repeat(4_000);
        let text = format!("{start}{units}{end}{units}");
        let steps = reg.lookup(lang).and_then(|syntax| {
            let hooks = crate::regex::COLD_HOOKS;
            let mut tk = Tokenizer::new(reg, hooks, syntax, &text, 128).ok()?;
            tk.regex_steps_per_byte = 2 * limit;
            tk.run(&text).ok()?;
            Some(tk.regex_steps)
        });
        let Some(steps) = steps else {
            unreachable!("{lang} tokenizes");
        };
        let bytes = text.len();
        assert!(
            steps <= limit * bytes,
            "{lang} {unit:?}: {steps} steps for {bytes} bytes"
        );
    }
}

#[test]
fn a_context_with_many_patterns_is_linear() {
    let rule = |pattern: &str| {
        let pattern = pattern.replace('<', "&lt;");
        format!(r#"<RegExpr String="{pattern}" attribute="Alert"/>"#)
    };
    let others = (1..256).map(|i| rule(&format!("(?<=^|.)q{i}x+y")));
    let rules: String = [NORMAL.to_string(), rule("(?<=^|.)!+z")]
        .into_iter()
        .chain(others)
        .chain([rule("(?<=^|.)!+y"), "</context>".to_string()])
        .collect();
    let text = format!("a!\n{}", ("!".repeat(130) + " ").repeat(40));
    let reg = registry("", &rules).expect("the definition is valid");
    let syntax = reg.get("Tiny").expect("the syntax exists");
    let hooks = crate::regex::COLD_HOOKS;
    let mut tk = Tokenizer::new(&reg, hooks, syntax, &text, 64).expect("a tokenizer");
    tk.run(&text).expect("tokenizes");
    let bytes = text.len();
    assert!(
        tk.regex_steps <= 24 * bytes,
        "{} for {bytes}",
        tk.regex_steps
    );
}

#[test]
fn long_ordinary_lines_keep_their_steps_per_byte() {
    for (lang, unit) in [
        ("asciidoc", "a "),
        ("asciidoc", "The method reads each word. "),
        ("csv", "<a href=\"b\">c</a> "),
        ("logfile", "a.b.c(d)->e::f "),
        ("logfile", "\u{e9} mot \u{4e2d}\u{6587} "),
    ] {
        let steps = |bytes: usize| {
            regex_steps_of(lang, &unit.repeat(bytes / unit.len())).map(|(steps, _)| steps)
        };
        let (Some(small), Some(large)) = (steps(20_000), steps(320_000)) else {
            unreachable!("{lang} tokenizes");
        };
        assert!(large <= small * 17, "{lang} {unit:?}: {small} {large}");
    }
}

/// The regular expression work of an AsciiDoc paragraph line grows
/// linearly with the line, and stays far below the line budget.
#[test]
fn asciidoc_paragraph_lines_are_linear() {
    let steps = |reps: usize| regex_steps_of("asciidoc", &PROSE.repeat(reps));
    let (Some((small, _)), Some((large, lines))) = (steps(25), steps(100)) else {
        unreachable!("asciidoc tokenizes");
    };
    let bytes = PROSE.len() * 100;
    assert!(large <= small * 9 / 2, "{small} {large}");
    assert!(
        large * 4 <= REGEX_STEPS_PER_BYTE * bytes,
        "{large} steps for {bytes} bytes"
    );
    let code = lines.first().map_or(0, |l| {
        l.iter()
            .filter(|t| t.1 == "`code`" && t.0 != TokenType::Normal)
            .count()
    });
    assert_eq!(code, 100);
}

/// The paragraphs of a long AsciiDoc text all get the tokens of the
/// first one, so the text has the oracle tokens of one paragraph.
#[test]
fn asciidoc_paragraphs_repeat_their_tokens() {
    let text = vec![PROSE.repeat(100); 20].join("\n\n");
    let Some((steps, lines)) = regex_steps_of("asciidoc", &text) else {
        unreachable!("asciidoc tokenizes");
    };
    assert!(steps * 4 <= REGEX_STEPS_PER_BYTE * text.len(), "{steps}");
    let first = lines.first().cloned();
    let same = lines.iter().step_by(2).all(|l| Some(l) == first.as_ref());
    assert!(same && lines.len() == 39);
}

fn start_strings(rules: &[Rule], out: &mut BTreeSet<String>) {
    for rule in rules {
        let s = match &rule.matcher {
            Matcher::DetectChar(c) | Matcher::RangeDetect(c, _) | Matcher::LineContinue(c) => {
                c.to_string()
            }
            Matcher::Detect2Chars(c, d) => format!("{c}{d}"),
            Matcher::StringDetect(s) | Matcher::WordDetect(s) => s.clone(),
            Matcher::AnyChar(set) => set.iter().next().map(String::from).unwrap_or_default(),
            Matcher::RegExpr(re) => {
                for c in re.source.chars().filter(|c| !c.is_alphanumeric()).take(3) {
                    out.insert(c.to_string());
                }
                String::new()
            }
            _ => String::new(),
        };
        if !s.is_empty() && s.chars().count() <= 8 {
            out.insert(s);
        }
        start_strings(&rule.children, out);
    }
}

/// Prints the slowest 50,000-character line made of one start string for each
/// embedded language definition.
/// Run it in a release build with
/// `cargo test --release -p weavon-highlight --lib worst_lines -- --ignored --nocapture`.
#[test]
#[ignore = "prints the slowest lines, 746 s in a debug build"]
fn worst_lines() {
    let reg = Registry::embedded();
    let mut rows = Vec::new();
    for syntax in reg.syntaxes() {
        let mut starts = BTreeSet::new();
        for context in reg.all_contexts(syntax) {
            start_strings(&context.rules, &mut starts);
        }
        for s in [
            "a", " ", "0", "\"", "'", "(", "[", "{", "<", "\\", "`", "#", "é",
        ] {
            starts.insert(s.to_string());
        }
        let mut worst = (0f64, String::new(), 0usize);
        let language_start = std::time::Instant::now();
        let mut skipped = 0;
        for start in &starts {
            // A language that needs more than 60 seconds is a finding;
            // the other strings would only make the run longer.
            if language_start.elapsed().as_secs() > 60 {
                skipped += 1;
                continue;
            }
            let reps = 50_000 / start.chars().count().max(1);
            let line = start.repeat(reps);
            let t = std::time::Instant::now();
            let Ok(mut tk) = Tokenizer::new(reg, crate::regex::COLD_HOOKS, syntax, &line, 1000)
            else {
                continue;
            };
            let _ = tk.run(&line);
            let secs = t.elapsed().as_secs_f64();
            if secs > worst.0 {
                worst = (secs, start.clone(), tk.regex_steps / line.len().max(1));
            }
        }
        eprintln!(
            "{} {:.3} {:?} {} {} {skipped}",
            syntax.short_name(),
            worst.0,
            worst.1,
            worst.2,
            starts.len()
        );
        rows.push((
            worst.0,
            syntax.short_name().to_string(),
            worst.1,
            worst.2,
            starts.len(),
            skipped,
        ));
    }
    rows.sort_by(|a, b| b.0.total_cmp(&a.0));
    eprintln!("| Language | Worst start string | Seconds | Steps per byte | Strings | Skipped |");
    for (secs, name, start, spb, n, skipped) in &rows {
        eprintln!("| {name} | `{start:?}` | {secs:.3} | {spb} | {n} | {skipped} |");
    }
}

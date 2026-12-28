use weavon_highlight_core::regex::DEADLINE_STEPS;

use super::*;

mod scaling;

const NORMAL: &str = r##"<context name="Normal" attribute="Normal Text" lineEndContext="#stay">"##;

const ITEMS: &str = r#"<itemDatas>
      <itemData name="Normal Text" defStyleNum="dsNormal"/>
      <itemData name="Comment" defStyleNum="dsComment"/>
      <itemData name="Keyword" defStyleNum="dsKeyword"/>
      <itemData name="String" defStyleNum="dsString"/>
      <itemData name="Alert" defStyleNum="dsAlert"/>
      <itemData name="Dec" defStyleNum="dsDecVal"/>
      <itemData name="Float" defStyleNum="dsFloat"/>
      <itemData name="BaseN" defStyleNum="dsBaseN"/>
      <itemData name="Char" defStyleNum="dsChar"/>
    </itemDatas>"#;

fn registry(lists: &str, contexts: &str) -> Result<Registry, String> {
    let xml = format!(
        r#"<language name="Tiny" extensions="*.tiny"><highlighting>{lists}
            <contexts>{contexts}</contexts>{ITEMS}</highlighting></language>"#
    );
    let mut reg = Registry::new();
    reg.add_definition("tiny.xml", &xml)?;
    Ok(reg)
}

type Lines = Vec<Vec<(TokenType, String)>>;

fn run_depth(lists: &str, contexts: &str, text: &str, depth: usize) -> Result<Lines, String> {
    let reg = registry(lists, contexts)?;
    let syntax = reg.get("Tiny").ok_or("no syntax")?;
    tokenize(&reg, syntax, text, depth)
}

fn run(contexts: &str, text: &str) -> Result<Lines, String> {
    run_depth("", contexts, text, 64)
}

fn line(tokens: &[(TokenType, &str)]) -> Vec<(TokenType, String)> {
    tokens.iter().map(|(t, s)| (*t, s.to_string())).collect()
}

use TokenType::{
    Alert, BaseN, Char, Comment, DecVal, Float as FloatTok, Keyword as Kw, Normal, String as Str,
};

const COMMENT: &str = r##"
      <context name="Normal" attribute="Normal Text" lineEndContext="#stay">
        <DetectChar char="#" attribute="Comment" context="Comment"/>
      </context>
      <context name="Comment" attribute="Comment" lineEndContext="#pop">
        <LineContinue attribute="Comment"/>
      </context>"##;

#[test]
fn context_push_and_line_end_pop() {
    assert_eq!(
        run(COMMENT, "a #x\nb"),
        Ok(vec![
            line(&[(Normal, "a "), (Comment, "#x")]),
            line(&[(Normal, "b")])
        ])
    );
}

#[test]
fn lines_like_bytestring_lines() {
    assert_eq!(run(COMMENT, ""), Ok(vec![]));
    assert_eq!(run(COMMENT, "a\n"), Ok(vec![line(&[(Normal, "a")])]));
    assert_eq!(
        run(COMMENT, "a\n\nb\r"),
        Ok(vec![
            line(&[(Normal, "a")]),
            vec![],
            line(&[(Normal, "b\r")])
        ])
    );
}

#[test]
fn line_continuation_keeps_context() {
    assert_eq!(
        run(COMMENT, "#a\\\nb\nc"),
        Ok(vec![
            line(&[(Comment, "#a\\")]),
            line(&[(Comment, "b")]),
            line(&[(Normal, "c")])
        ])
    );
    // An empty line applies the line-empty switches (here the default:
    // the line-end switches).
    assert_eq!(
        run(COMMENT, "#a\\\n\nc"),
        Ok(vec![
            line(&[(Comment, "#a\\")]),
            vec![],
            line(&[(Normal, "c")])
        ])
    );
}

#[test]
fn keywords_need_delimiters() {
    let lists = "<list name=\"kw\"><item>if</item><item>then</item></list>";
    let ctx = r#"<context name="Normal" attribute="Normal Text">
            <keyword String="kw" attribute="Keyword"/></context>"#;
    assert_eq!(
        run_depth(lists, ctx, "if x then", 64),
        Ok(vec![line(&[(Kw, "if"), (Normal, " x "), (Kw, "then")])])
    );
    assert_eq!(
        run_depth(lists, ctx, "xif", 64),
        Ok(vec![line(&[(Normal, "xif")])])
    );
}

#[test]
fn range_detect() {
    let ctx = r#"<context name="Normal" attribute="Normal Text">
            <RangeDetect char="&quot;" char1="&quot;" attribute="String"/></context>"#;
    assert_eq!(
        run(ctx, "a \"b\" c \"d"),
        Ok(vec![line(&[
            (Normal, "a "),
            (Str, "\"b\""),
            (Normal, " c \"d")
        ])])
    );
}

#[test]
fn lookahead_switches_without_consuming() {
    let ctx = r##"<context name="Normal" attribute="Normal Text">
            <RegExpr String="x" lookAhead="true" context="X"/></context>
            <context name="X" attribute="Keyword">
            <DetectChar char="x" attribute="Keyword" context="#pop"/></context>"##;
    assert_eq!(
        run(ctx, "-x-"),
        Ok(vec![line(&[(Normal, "-"), (Kw, "x"), (Normal, "-")])])
    );
}

#[test]
fn dynamic_rules_use_captures() {
    let ctx = r##"<context name="Normal" attribute="Normal Text">
            <RegExpr String="&lt;&lt;(\w+)" attribute="Keyword" context="Here"/></context>
            <context name="Here" attribute="String" dynamic="true">
            <StringDetect String="%1" dynamic="true" attribute="Keyword" context="#pop"/>
            <RegExpr String="=(%1)" dynamic="true" attribute="Alert"/>
            <DetectChar char="1" dynamic="true" attribute="Char"/>
            </context>"##;
    assert_eq!(
        run(ctx, "<<END a=END b E END x"),
        Ok(vec![line(&[
            (Kw, "<<END"),
            (Str, " a"),
            (Alert, "=END"),
            (Str, " b "),
            (Char, "E"),
            (Str, " "),
            (Kw, "END"),
            (Normal, " x")
        ])])
    );
}

#[test]
fn include_rules_with_include_attrib() {
    let ctx = r#"<context name="Normal" attribute="Normal Text">
            <IncludeRules context="Inc" includeAttrib="true" attribute="Alert"/></context>
            <context name="Inc" attribute="Normal Text">
            <DetectChar char="@" attribute="Normal Text"/>
            <DetectChar char="!" attribute="Keyword"/></context>"#;
    assert_eq!(
        run(ctx, "@!a"),
        Ok(vec![line(&[(Alert, "@"), (Kw, "!"), (Normal, "a")])])
    );
}

#[test]
fn include_cycles_end() {
    let ctx = r#"<context name="Normal" attribute="Normal Text">
            <IncludeRules context="B"/><IncludeRules context="B"/></context>
            <context name="B" attribute="Normal Text">
            <IncludeRules context="Normal"/><IncludeRules context="B"/>
            <DetectChar char="!" attribute="Keyword"/></context>"#;
    assert_eq!(run(ctx, "x!"), Ok(vec![line(&[(Normal, "x"), (Kw, "!")])]));
}

#[test]
fn errors_have_skylighting_text() {
    let unknown_include = r#"<context name="Normal" attribute="Normal Text">
            <IncludeRules context="Nope"/></context>"#;
    assert_eq!(
        run(unknown_include, "x"),
        Err("IncludeRules in Tiny requires undefined context Nope##Tiny".to_string())
    );
    let unknown_push = r#"<context name="Normal" attribute="Normal Text">
            <DetectChar char="x" context="Nope"/></context>"#;
    assert_eq!(
        run(unknown_push, "x"),
        Err("Unknown syntax or context: (\"Tiny\",\"Nope\")".to_string())
    );
    let bad_regex = r#"<context name="Normal" attribute="Normal Text">
            <RegExpr String="a(" attribute="Keyword"/></context>"#;
    assert!(run(bad_regex, "b").is_err_and(|e| e.starts_with("Error compiling regex a(:")));
    // The rule is tried only on a non-empty line.
    assert_eq!(run(bad_regex, "\n"), Ok(vec![vec![]]));
}

#[test]
fn push_loop_hits_loop_limit_or_depth_limit() {
    let ctx = r#"<context name="Normal" attribute="Normal Text">
            <DetectChar char="x" lookAhead="true" context="Normal"/></context>"#;
    assert_eq!(
        run_depth("", ctx, "xy", 2000),
        Ok(vec![line(&[(Normal, "xy")])])
    );
    assert!(run_depth("", ctx, "xy", 100).is_err_and(|e| e.starts_with("Context stack deeper")));
}

#[test]
fn numbers() {
    let ctx = r#"<context name="Normal" attribute="Normal Text">
            <HlCHex attribute="BaseN"/><Float attribute="Float"/>
            <HlCOct attribute="BaseN"/><Int attribute="Dec"/></context>"#;
    assert_eq!(
        run(ctx, "0x1F 1.5e3 017 42 a1 1.5e .5"),
        Ok(vec![line(&[
            (BaseN, "0x1F"),
            (Normal, " "),
            (FloatTok, "1.5e3"),
            (Normal, " "),
            (BaseN, "017"),
            (Normal, " "),
            (DecVal, "42"),
            (Normal, " a1 "),
            (FloatTok, "1.5"),
            (Normal, "e "),
            (FloatTok, ".5")
        ])])
    );
}

#[test]
fn c_chars() {
    let ctx = r#"<context name="Normal" attribute="Normal Text">
            <HlCChar attribute="Char"/><HlCStringChar attribute="String"/></context>"#;
    assert_eq!(
        run(ctx, "'a' '\\n' \\x41 'ab'"),
        Ok(vec![line(&[
            (Char, "'a'"),
            (Normal, " "),
            (Char, "'\\n'"),
            (Normal, " "),
            (Str, "\\x41"),
            (Normal, " 'ab'")
        ])])
    );
}

#[test]
fn word_and_string_detect() {
    let ctx = r#"<context name="Normal" attribute="Normal Text">
            <WordDetect String="end" attribute="Keyword"/>
            <StringDetect String="BEGIN" insensitive="true" attribute="Alert"/></context>"#;
    assert_eq!(
        run(ctx, "end endx begin"),
        Ok(vec![line(&[
            (Kw, "end"),
            (Normal, " endx "),
            (Alert, "begin")
        ])])
    );
}

#[test]
fn column_and_first_non_space() {
    let ctx = r##"<context name="Normal" attribute="Normal Text">
            <DetectChar char="#" firstNonSpace="true" attribute="Comment"/>
            <RegExpr String="^!" attribute="Alert"/></context>"##;
    assert_eq!(
        run(ctx, "  #x\na #\n!!"),
        Ok(vec![
            line(&[(Normal, "  "), (Comment, "#"), (Normal, "x")]),
            line(&[(Normal, "a #")]),
            line(&[(Alert, "!"), (Normal, "!")])
        ])
    );
}

#[test]
fn word_boundary_prefix_check() {
    let ctx = r#"<context name="Normal" attribute="Normal Text">
            <RegExpr String="\bfoo" attribute="Keyword"/></context>"#;
    assert_eq!(run(ctx, "_foo"), Ok(vec![line(&[(Normal, "_foo")])]));
    assert_eq!(
        run(ctx, "-foo"),
        Ok(vec![line(&[(Normal, "-"), (Kw, "foo")])])
    );
}

#[test]
fn child_rules_extend_the_token() {
    let ctx = r#"<context name="Normal" attribute="Normal Text">
            <DetectChar char="a" attribute="Keyword"><DetectChar char="b" attribute="Alert"/></DetectChar>
            </context>"#;
    assert_eq!(
        run(ctx, "ab ac"),
        Ok(vec![line(&[
            (Kw, "ab"),
            (Normal, " "),
            (Kw, "a"),
            (Normal, "c")
        ])])
    );
}

#[test]
fn fallthrough_context() {
    let ctx = r##"<context name="Normal" attribute="Normal Text">
            <DetectChar char="(" attribute="Keyword" context="Inner"/></context>
            <context name="Inner" attribute="String" fallthrough="true" fallthroughContext="#pop">
            <DetectChar char="x" attribute="Alert"/></context>"##;
    assert_eq!(
        run(ctx, "(xxy"),
        Ok(vec![line(&[(Kw, "("), (Alert, "xx"), (Normal, "y")])])
    );
}

#[test]
fn normalize_joins_only_direct_neighbours() {
    let tokens = [(Normal, 0, 1), (Normal, 1, 2), (Kw, 2, 2), (Normal, 2, 3)];
    assert_eq!(
        normalize("abc", &tokens),
        line(&[(Normal, "ab"), (Normal, "c")])
    );
    // A dropped text between two pieces stays out of the joined token.
    let gap = [(Normal, 0, 1), (Normal, 2, 3)];
    assert_eq!(normalize("abc", &gap), line(&[(Normal, "ac")]));
}

/// Runs `f` on a thread with the default 2 MiB stack.
fn on_default_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> Option<T> {
    std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(f)
        .ok()?
        .join()
        .ok()
}

fn is_depth_error(r: &Result<Lines, String>) -> bool {
    r.as_ref()
        .is_err_and(|e| e.contains("deeper than") || e.contains("nested too deeply"))
}

const NESTING: &str = r##"<context name="Normal" attribute="Normal Text" lineEndContext="#stay">
        <DetectChar char="(" attribute="Keyword" context="Normal"/>
        <DetectChar char=")" attribute="Keyword" context="#pop"/></context>"##;

/// Standing order 21b: deep input gives the depth error or a correct
/// result on a 2 MiB stack.
#[test]
fn deep_context_stacks() {
    let got = on_default_stack(|| {
        let mut ok = true;
        for n in [10_000, 100_000] {
            ok &= is_depth_error(&run_depth("", NESTING, &"(".repeat(n), 128));
            ok &= is_depth_error(&run_depth("", NESTING, &"(\n".repeat(n), 128));
        }
        // The default limit itself: 127 pushes on the starting context.
        let text = format!("{}{}", "(".repeat(127), ")".repeat(127));
        ok &= run_depth("", NESTING, &text, 128) == Ok(vec![line(&[(Kw, &text)])]);
        ok
    });
    assert_eq!(got, Some(true));
}

fn include_chain(n: usize) -> String {
    let mut xml = String::new();
    for i in 0..n {
        let name = if i == 0 {
            "Normal".to_string()
        } else {
            format!("C{i}")
        };
        xml.push_str(&format!(
                "<context name=\"{name}\" attribute=\"Normal Text\"><IncludeRules context=\"C{}\"/></context>",
                i + 1
            ));
    }
    xml.push_str(&format!(
            "<context name=\"C{n}\" attribute=\"Normal Text\"><DetectChar char=\"x\" attribute=\"Keyword\"/>\
             <RegExpr String=\"a(?R)?\" attribute=\"Alert\"/></context>"
        ));
    xml
}

#[test]
fn deep_include_chains() {
    let got = on_default_stack(|| {
        let mut ok = true;
        for n in [10_000, 40_000] {
            ok &= is_depth_error(&run_depth("", &include_chain(n), "x", 128));
        }
        // 31 includes and the rule of the last context: depth 32.
        let deep_ok = run_depth("", &include_chain(31), "x", 128);
        ok &= deep_ok == Ok(vec![line(&[(Kw, "x")])]);
        // The regular expression at the end of the chain recurses as
        // deep as its own bound allows.
        let long = "a".repeat(5000);
        ok &= run_depth("", &include_chain(31), &long, 128) == Ok(vec![line(&[(Normal, &long)])]);
        ok
    });
    assert_eq!(got, Some(true));
}

#[test]
fn include_cycles_between_definitions() {
    let got = on_default_stack(|| {
        let def = |name: &str, other: &str, extra: &str| {
            format!(
                r###"<language name="{name}"><highlighting><contexts>
                    <context name="Normal" attribute="Normal Text">
                    <IncludeRules context="##{other}"/>{extra}</context></contexts>{ITEMS}
                    </highlighting></language>"###
            )
        };
        let mut reg = Registry::new();
        let a = reg.add_definition("a.xml", &def("A", "B", ""));
        let b = reg.add_definition(
            "b.xml",
            &def("B", "A", r#"<DetectChar char="!" attribute="Keyword"/>"#),
        );
        let syntax = reg.get("A")?;
        let lines = tokenize(&reg, syntax, "x!", 128);
        Some((a, b, lines))
    });
    assert_eq!(
        got,
        Some(Some((
            Ok(()),
            Ok(()),
            Ok(vec![line(&[(Normal, "x"), (Kw, "!")])])
        )))
    );
}

#[test]
fn deep_child_rules() {
    let got = on_default_stack(|| {
        let nested = |n: usize| {
            format!(
                "{}{}</context>",
                "<DetectChar char=\"a\" attribute=\"Keyword\">".repeat(n),
                "</DetectChar>".repeat(n)
            )
        };
        let mut ok = true;
        for n in [200, 10_000, 100_000] {
            let r = run_depth("", &format!("{NORMAL}{}", nested(n)), &"a".repeat(n), 128);
            ok &= is_depth_error(&r);
        }
        let r = run_depth("", &format!("{NORMAL}{}", nested(32)), &"a".repeat(32), 128);
        ok &= r == Ok(vec![line(&[(Kw, &"a".repeat(32))])]);
        ok
    });
    assert_eq!(got, Some(true));
}

#[test]
fn every_embedded_definition_runs() {
    let code = "x = 1 + 2.5 // c\n\t\"s\" 'c' /* d */ <a> # e\n\n";
    let mut failures = Vec::new();
    for syntax in Registry::embedded().syntaxes() {
        if let Err(e) = tokenize(Registry::embedded(), syntax, code, 64) {
            failures.push(format!("{}: {e}", syntax.name()));
        }
    }
    assert_eq!(failures, Vec::<String>::new());
}

#[test]
fn embedded_definitions_tokenize() {
    let reg = Registry::embedded();
    let samples = [
        (
            "rust",
            "fn main() {\n    let x = 0x1F; // y\n    println!(\"{x} \\n\");\n}\n",
        ),
        ("swift", "let s: String = \"v\\(x)\" /* c */ + 1.5e3\n"),
        (
            "zig",
            "const std = @import(\"std\");\npub fn main() void {}\n",
        ),
        ("nix", "{ pkgs ? import <nixpkgs> {} }:\npkgs.hello # c\n"),
        ("dart", "var x = 'a$b'; // c\n"),
        ("zsh", "cat <<EOF\nhello $X\nEOF\necho done\n"),
    ];
    for (lang, code) in samples {
        let syntax = reg.lookup(lang);
        assert!(syntax.is_some(), "no syntax {lang}");
        let Some(syntax) = syntax else { continue };
        let got = tokenize(reg, syntax, code, 64);
        let joined: Option<Vec<String>> = got.as_ref().ok().map(|ls| {
            ls.iter()
                .map(|l| l.iter().map(|t| t.1.as_str()).collect())
                .collect()
        });
        let expected: Vec<String> = lines(code).map(str::to_string).collect();
        assert_eq!(joined, Some(expected), "{lang}: {got:?}");
    }
}

#[test]
fn a_passed_deadline_stops_before_the_first_line() {
    let reg = registry("", &format!("{NORMAL}</context>")).unwrap();
    let syntax = reg.get("Tiny").unwrap();
    let passed = Some(Instant::now());
    assert_eq!(
        highlight_with_deadline(&reg, syntax, "a\nb", 64, passed),
        Err(HighlightError::DeadlinePassed)
    );
    let later = Instant::now().checked_add(std::time::Duration::from_secs(3600));
    assert_eq!(
        highlight_with_deadline(&reg, syntax, "a\nb", 64, later),
        tokenize(&reg, syntax, "a\nb", 64).map_err(HighlightError::Failed)
    );
}

fn in_time(rule: &str, text: &str, millis: u64) -> Result<Lines, HighlightError> {
    let reg = registry("", &format!("{NORMAL}{rule}</context>")).unwrap();
    let syntax = reg.get("Tiny").unwrap();
    let deadline = Instant::now().checked_add(std::time::Duration::from_millis(millis));
    highlight_with_deadline(&reg, syntax, text, 64, deadline)
}

#[test]
fn a_deadline_stops_inside_a_line() {
    let cases = [
        (
            r#"<DetectChar char="a" attribute="Alert"/>"#,
            "a ",
            1_000_000,
        ),
        (
            r#"<RegExpr String="a+b" attribute="Alert"/>"#,
            "ab ",
            1_000_000,
        ),
        (
            r#"<RegExpr String="(a*)(?1)(?1)c" attribute="Alert"/>"#,
            "a",
            5_000,
        ),
    ];
    for (rule, unit, count) in cases {
        let result = in_time(rule, &unit.repeat(count), 1);
        assert!(result == Err(HighlightError::DeadlinePassed), "{rule}");
    }
}

#[test]
fn a_later_deadline_keeps_a_long_match() {
    let text = format!("{}c", "ab".repeat(3 * DEADLINE_STEPS));
    for pattern in ["(?:a|b)*c", "(a|b)*c", "[ab]*c"] {
        let rule = format!(r#"<RegExpr String="{pattern}" attribute="Alert"/>"#);
        assert!(
            in_time(&rule, &text, 3_600_000) == Ok(vec![line(&[(Alert, &text)])]),
            "{pattern}"
        );
    }
}

#[test]
fn dynamic_string_detect_highlights_long_lines_past_loop_limit() {
    let contexts = r##"
      <context name="Normal" attribute="Normal Text" lineEndContext="#stay">
        <RegExpr String="(x)" attribute="Keyword" context="Repeat"/>
      </context>
      <context name="Repeat" attribute="Normal Text" lineEndContext="#pop">
        <StringDetect String="%1" dynamic="true" attribute="Keyword" context="#stay"/>
      </context>"##;
    let input = "x".repeat(1_100);
    assert_eq!(run(contexts, &input), Ok(vec![line(&[(Kw, &input)])]));
}

#[test]
fn fortran_unicode_case_fold_highlights_dotted_i_data_types() {
    let reg = Registry::embedded();
    let fortran = reg.lookup("fortran").expect("fortran syntax");
    let got = tokenize(reg, fortran, "İNTEGER*4\nDİMENSION(a)\n", 64).unwrap();
    assert_eq!(
        got,
        vec![
            line(&[(TokenType::DataType, "İNTEGER*4")]),
            line(&[(TokenType::DataType, "DİMENSION(a)")]),
        ]
    );
}

#[test]
fn indexed_case_insensitive_regex_matches_unicode_wide_folds_in_first_and_second_byte() {
    // 2+ rules so FirstCharIndex and SecondFilter are active.
    // Literals (`IsFold`) use simple_lower (İ->i, K->k); bracket classes (`Set{fold:true}`)
    // also use simple_upper (ı->I, ſ->S).
    let contexts = r##"
      <context name="Normal" attribute="Normal Text" lineEndContext="#stay">
        <RegExpr String="in|di|ka|dk|[I]n|d[I]|[S]a|d[S]" insensitive="true" attribute="Keyword" context="#stay"/>
        <DetectChar char="!" attribute="Comment" context="#stay"/>
      </context>"##;
    assert_eq!(
        run(contexts, "İn Dİ Ka dK ın dı ſa dſ"),
        Ok(vec![line(&[
            (Kw, "İn"),
            (TokenType::Normal, " "),
            (Kw, "Dİ"),
            (TokenType::Normal, " "),
            (Kw, "Ka"),
            (TokenType::Normal, " "),
            (Kw, "dK"),
            (TokenType::Normal, " "),
            (Kw, "ın"),
            (TokenType::Normal, " "),
            (Kw, "dı"),
            (TokenType::Normal, " "),
            (Kw, "ſa"),
            (TokenType::Normal, " "),
            (Kw, "dſ"),
        ])])
    );
}

#[test]
fn indexed_case_insensitive_non_ascii_escapes_match_ascii_folds() {
    for (pattern, insensitive, input, expected) in [
        (
            r"\x{212a}",
            "1",
            "a k K \u{212a} s",
            vec![line(&[
                (Normal, "a "),
                (Kw, "k"),
                (Normal, " "),
                (Kw, "K"),
                (Normal, " "),
                (Kw, "\u{212a}"),
                (Normal, " s"),
            ])],
        ),
        (
            r"\x{130}",
            "1",
            "S i I \u{130}",
            vec![line(&[
                (Normal, "S "),
                (Kw, "i"),
                (Normal, " "),
                (Kw, "I"),
                (Normal, " "),
                (Kw, "\u{130}"),
            ])],
        ),
        (
            r"\x{17f}",
            "1",
            "a \u{17f} s S",
            vec![line(&[(Normal, "a "), (Kw, "\u{17f}"), (Normal, " s S")])],
        ),
        (
            r"[S]",
            "1",
            "a s S \u{17f}",
            vec![line(&[
                (Normal, "a "),
                (Kw, "s"),
                (Normal, " "),
                (Kw, "S"),
                (Normal, " "),
                (Kw, "\u{17f}"),
            ])],
        ),
        (
            r"(?i)\x{212a}",
            "0",
            "a k K s",
            vec![line(&[
                (Normal, "a "),
                (Kw, "k"),
                (Normal, " "),
                (Kw, "K"),
                (Normal, " s"),
            ])],
        ),
    ] {
        let indexed = format!(
            r##"
      <context name="Normal" attribute="Normal Text" lineEndContext="#stay">
        <RegExpr String="{pattern}" insensitive="{insensitive}" attribute="Keyword" context="#stay"/>
        <DetectChar char="!" attribute="Comment" context="#stay"/>
      </context>"##
        );
        let unindexed = format!(
            r##"
      <context name="Normal" attribute="Normal Text" lineEndContext="#stay">
        <RegExpr String="{pattern}" insensitive="{insensitive}" attribute="Keyword" context="#stay"/>
      </context>"##
        );
        let got_indexed = run(&indexed, input);
        let got_unindexed = run(&unindexed, input);
        assert_eq!(got_indexed, Ok(expected), "{pattern}");
        assert_eq!(got_indexed, got_unindexed, "{pattern}");
    }
}

#[test]
fn static_regex_prefix_agrees_with_compiled_on_generated_patterns() {
    struct Rng(u64);
    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            self.0
        }
        fn below(&mut self, n: usize) -> usize {
            (self.next() % n.max(1) as u64) as usize
        }
    }
    let atoms = [
        "a",
        "k",
        "K",
        "s",
        "S",
        "i",
        "b",
        "1",
        "_",
        " ",
        "\\w",
        "\\W",
        "\\d",
        "\\D",
        "\\s",
        "\\S",
        "\\b",
        "\\B",
        ".",
        "[a-c]",
        "[^a]",
        "[k-s]",
        "[[:alpha:]]",
        "[^[:digit:]_]",
        "[[:upper:]x]",
        "[[:^space:]]",
        "[\\x41-\\x{e9}]",
        "[\\0-\\101]",
        "\\x61",
        "\\x{17f}",
        "\\x{130}",
        "\\x{212a}",
        "[\\x{212a}]",
        "[\\x{130}]",
        "[\\x{17f}]",
        "\\060",
        "\\{",
        "{",
        "\\.",
        "(?i)",
        "(?-i)",
        "(?i:ks)",
        "(?=a)",
        "(?!b)",
        "(?<=a)",
        "(?<!k)",
        "^",
        "$",
        "[[:punct:]]",
        "\\t",
        "[]a]",
        "[a\\]]",
        "\\h",
        "\\n",
        "[\\w-]",
        "(?|a|b)",
        "(?s-i:K)",
        "\\1",
    ];
    let quant = [
        "", "", "", "", "*", "+", "?", "{2}", "{0,2}", "*?", "+?", "{1,}", "++",
    ];
    fn build_pat(r: &mut Rng, atoms: &[&str], quant: &[&str], d: usize) -> String {
        let mut o = String::new();
        for _ in 0..1 + r.below(4) {
            if d < 3 && r.below(5) == 0 {
                let g = ["(", "(?:", "(?i:", "(?>"][r.below(4)];
                o.push_str(g);
                o.push_str(&build_pat(r, atoms, quant, d + 1));
                if r.below(2) == 0 {
                    o.push('|');
                    o.push_str(&build_pat(r, atoms, quant, d + 1));
                }
                o.push(')');
            } else {
                o.push_str(atoms[r.below(atoms.len())]);
            }
            o.push_str(quant[r.below(quant.len())]);
            if r.below(8) == 0 {
                o.push('|');
            }
        }
        o
    }
    let mut rng = Rng(0x5eed_cafe_1234_5678);
    let probes = [
        '\u{e9}', '\u{130}', '\u{131}', '\u{17f}', '\u{212a}', '\u{3b1}', '\u{4e2d}',
    ];
    let texts = [
        "aks K1_ é\u{17f}S i",
        "a",
        "\u{212a}s ı\u{130}I",
        "bab 01 {}.k",
        "\tKk- ]a[",
        "SS aé1",
        "1a_ Zz",
        "ks",
        "k\u{17f}K",
        "  a  b",
    ];
    for _ in 0..6_000 {
        let cs = rng.below(2) == 0;
        let pat = build_pat(&mut rng, &atoms, &quant, 0);
        let Some((first, allow_non_ascii, second)) =
            crate::tokenizer::static_prefix::static_regex_prefix_full(&pat, cs)
        else {
            continue;
        };
        let compiled = crate::regex::compile(&pat, cs, false)
            .unwrap_or_else(|e| panic!("static accepted invalid regex {pat:?} cs={cs}: {e}"));
        let exact_first = compiled.ascii_start_mask();
        assert_eq!(
            exact_first & !first,
            0,
            "first-byte miss on {pat:?} cs={cs}: exact={exact_first:#x} static={first:#x}"
        );
        if !allow_non_ascii {
            for ch in probes {
                assert!(
                    !compiled.can_start_with(ch),
                    "non-ASCII miss on {pat:?} cs={cs} for {ch:?}"
                );
            }
        }
        let mut memory = weavon_highlight_core::regex::LineMemory::default();
        for text in texts {
            for (pos, _) in text.char_indices() {
                let rest = &text[pos..];
                let bytes = rest.as_bytes();
                let (m, _) = compiled
                    .search_with(rest, 10_000, &mut memory, pos, crate::regex::match_budgeted)
                    .unwrap_or((None, 0));
                if m.is_some() {
                    let b0 = bytes[0];
                    if b0 < 128 {
                        assert_ne!(
                            (first >> b0) & 1,
                            0,
                            "missed first byte {b0:?} on {pat:?} cs={cs} rest={rest:?}"
                        );
                    } else {
                        assert!(
                            allow_non_ascii,
                            "missed non-ASCII start on {pat:?} cs={cs} rest={rest:?}"
                        );
                    }
                    assert!(
                        second.allows(bytes.get(1).copied()),
                        "missed second byte on {pat:?} cs={cs} rest={rest:?}"
                    );
                }
            }
            memory.clear();
        }
    }
}

#[test]
fn indexed_regex_backreference_with_escaped_braces_matches() {
    let contexts = r##"
      <context name="Normal" attribute="Normal Text" lineEndContext="#stay">
        <RegExpr String="(a)\{1}" attribute="Keyword" context="#stay"/>
        <DetectChar char="z" attribute="Comment" context="#stay"/>
      </context>"##;
    assert_eq!(run(contexts, "aa"), Ok(vec![line(&[(Kw, "aa")])]));
}

#[test]
fn indexed_invalid_regex_bounds_reports_compile_error() {
    let contexts = r##"
      <context name="Normal" attribute="Normal Text" lineEndContext="#stay">
        <RegExpr String="a{3,2}" attribute="Keyword" context="#stay"/>
        <DetectChar char="z" attribute="Comment" context="#stay"/>
      </context>"##;
    assert!(
        run(contexts, "b").is_err(),
        "invalid regex a{{3,2}} must report its compile error even on non-matching input"
    );
    assert!(
        run(contexts, "ax").is_err(),
        "invalid regex a{{3,2}} must report its compile error on partial-prefix input"
    );
}

fn assert_tokens(language: &str, code: &str, expected: &[&[(TokenType, &str)]]) {
    let reg = Registry::embedded();
    let syntax = reg.lookup(language).expect("embedded syntax");
    assert_eq!(
        tokenize(reg, syntax, code, 64).unwrap(),
        expected
            .iter()
            .map(|tokens| line(tokens))
            .collect::<Vec<_>>(),
        "{language}: {code}"
    );
}

#[test]
fn bash_highlights_hyphens_inside_glob_classes() {
    use TokenType::{Extension, Preprocessor, SpecialString};
    for lang in ["sh", "bash"] {
        assert_tokens(
            lang,
            "tool run [--quick] [^a-z]",
            &[&[
                (Extension, "tool"),
                (Normal, " run "),
                (Preprocessor, "[--"),
                (SpecialString, "quick"),
                (Preprocessor, "]"),
                (Normal, " "),
                (Preprocessor, "[^"),
                (SpecialString, "a"),
                (Preprocessor, "-"),
                (SpecialString, "z"),
                (Preprocessor, "]"),
            ]],
        );
    }
}

#[test]
fn bash_keeps_punctuation_inside_options() {
    use TokenType::{Attribute, Extension, Operator};
    for lang in ["sh", "bash"] {
        assert_tokens(
            lang,
            "lsof -ti:3001 --foo.bar,+@%=x -I/path",
            &[&[
                (Extension, "lsof"),
                (Normal, " "),
                (Attribute, "-ti:3001"),
                (Normal, " "),
                (Attribute, "--foo.bar,+@%"),
                (Operator, "="),
                (Normal, "x "),
                (Attribute, "-I"),
                (Normal, "/path"),
            ]],
        );
        assert_tokens(
            lang,
            "declare -a:b=-foo var",
            &[&[
                (TokenType::BuiltIn, "declare"),
                (Normal, " "),
                (Attribute, "-a:b"),
                (Operator, "="),
                (Normal, "-foo "),
                (TokenType::Variable, "var"),
            ]],
        );
    }
}

#[test]
fn bash_marks_paths_redirections_and_brackets_like_the_oracle() {
    use TokenType::{Attribute, Extension, Operator, Variable};
    for lang in ["sh", "bash"] {
        assert_tokens(
            lang,
            r"x --f ~/a\ b",
            &[&[
                (Extension, "x"),
                (Normal, " "),
                (Attribute, "--f"),
                (Normal, r" ~/a\ b"),
            ]],
        );
        assert_tokens(
            lang,
            "X=<dir> y",
            &[&[
                (Variable, "X"),
                (Operator, "=<"),
                (Normal, "dir"),
                (Operator, ">"),
                (Normal, " y"),
            ]],
        );
        assert_tokens(
            lang,
            "x <you> --bind 0",
            &[&[
                (Extension, "x"),
                (Normal, " "),
                (Operator, "<"),
                (Normal, "you"),
                (Operator, ">"),
                (Normal, " --bind 0"),
            ]],
        );
        assert_tokens(
            lang,
            "t [--hours N]",
            &[&[(Extension, "t"), (Normal, " [--hours N]")]],
        );
    }
}

#[test]
fn haskell_functions_take_precedence_at_the_start_of_a_signature() {
    use TokenType::{DataType, Function, Keyword, Other};
    assert_tokens(
        "haskell",
        "reverse :: [a] -> [a]\nfoo, bar :: Int -> Int\nfoo,reverse :: Int\nclass C a where\n  reverse :: Int",
        &[
            &[
                (Function, "reverse"),
                (Other, " ::"),
                (Normal, " [a] "),
                (Other, "->"),
                (Normal, " [a]"),
            ],
            &[
                (Normal, "foo,"),
                (Other, " bar ::"),
                (Normal, " "),
                (DataType, "Int"),
                (Normal, " "),
                (Other, "->"),
                (Normal, " "),
                (DataType, "Int"),
            ],
            &[
                (Normal, "foo,"),
                (Function, "reverse"),
                (Other, " ::"),
                (Normal, " "),
                (DataType, "Int"),
            ],
            &[
                (Keyword, "class"),
                (Normal, " "),
                (DataType, "C"),
                (Normal, " a "),
                (Keyword, "where"),
            ],
            &[(Other, "  reverse ::"), (Normal, " "), (DataType, "Int")],
        ],
    );
}

#[test]
fn lua_identifies_library_methods_by_name() {
    use TokenType::{Function, Keyword, Operator, Variable};
    assert_tokens(
        "lua",
        "local s = name:match(\"x\")\nobj.match() match() obj:match obj:field obj:method()",
        &[
            &[
                (Keyword, "local"),
                (Normal, " "),
                (Variable, "s"),
                (Normal, " "),
                (Operator, "="),
                (Normal, " "),
                (Variable, "name"),
                (Operator, ":"),
                (Function, "match"),
                (Operator, "("),
                (Str, "\"x\""),
                (Operator, ")"),
            ],
            &[
                (Variable, "obj"),
                (Operator, "."),
                (Normal, "match"),
                (Operator, "()"),
                (Normal, " "),
                (Function, "match"),
                (Operator, "()"),
                (Normal, " "),
                (Variable, "obj"),
                (Operator, ":"),
                (Function, "match"),
                (Normal, " "),
                (Variable, "obj"),
                (Operator, ":"),
                (Variable, "field"),
                (Normal, " "),
                (Variable, "obj"),
                (Operator, ":"),
                (Normal, "method"),
                (Operator, "()"),
            ],
        ],
    );
}

#[test]
fn zsh_variable_assignment_values_highlight_consistently_across_lengths() {
    use TokenType::{Operator, Variable};
    let reg = Registry::embedded();
    let syntax = reg.lookup("zsh").expect("zsh syntax");
    let lengths = (1..=130).chain([200, 256, 512, 800, 1024, 2048, 4096]);
    for n in lengths {
        let value = "a".repeat(n);
        let code = format!("S={value}");
        let mut tk = Tokenizer::new(reg, crate::regex::COLD_HOOKS, syntax, &code, 64).unwrap();
        let lines = tk.run(&code).unwrap();
        assert_eq!(
            lines,
            vec![line(&[(Variable, "S"), (Operator, "="), (Normal, &value)])],
            "zsh length {n}"
        );
        assert!(
            tk.regex_steps <= 128 * code.len(),
            "zsh length {n} used {} regex steps",
            tk.regex_steps
        );
    }
    let braces = "}}";
    for value in [
        format!("{}{braces}{}", "a".repeat(55), "a".repeat(55)),
        format!("{}{braces}{}", "a".repeat(1024), "a".repeat(1024)),
        format!("{}a", "}".repeat(1024)),
    ] {
        let code = format!("S={value}");
        let mut tk = Tokenizer::new(reg, crate::regex::COLD_HOOKS, syntax, &code, 64).unwrap();
        let lines = tk.run(&code).unwrap();
        assert!(
            !lines
                .iter()
                .flatten()
                .any(|(kind, _)| *kind == TokenType::Extension),
            "zsh value len {} fell back to Extension: {:?}",
            value.len(),
            lines
        );
    }
}

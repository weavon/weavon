//! Oracle-verified output for flags of `\newif` and for conditionals in options.

#[path = "support/asserts.rs"]
mod asserts;
mod support;

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;
    use std::time::{Duration, Instant};

    use weavon_core::{
        CancelToken, CompatMode, Context, Error, FormatSpec, Reader, ReaderOptions, Sources,
    };

    use crate::asserts::{assert_err, assert_ok};
    use crate::support::eval;

    fn flag_name(mut number: usize) -> String {
        let mut name = String::from("flag");
        for _ in 0..3 {
            name.push(char::from(b'a' + (number % 26) as u8));
            number /= 26;
        }
        name
    }

    fn flags(count: usize) -> String {
        (0..count).fold(String::new(), |mut text, number| {
            let name = flag_name(number);
            let _ = write!(text, "\\newif\\if{name}\\if{name} x\\fi ");
            text
        })
    }

    #[test]
    fn only_conditionals_of_tex_and_flags_need_a_fi() {
        let cases = [
            (
                "\\iftrue \\ifthenelse{a}{b}{c}d\\else e\\fi f",
                "[ Para [ Str \"df\" ] ]\n",
            ),
            (
                "\\iffalse \\ifpdf d\\else e\\fi f\\fi g",
                "[ Para [ Str \"efg\" ] ]\n",
            ),
            (
                "\\foo[a \\iffalse \\ifpdf ]\\fi b]c",
                "[ Para [ Str \"c\" ] ]\n",
            ),
            (
                "\\iftrue \\ifflagaaa d\\else e\\fi f\\else g\\fi h",
                "[ Para [ Str \"efh\" ] ]\n",
            ),
        ];
        for count in [1, 35, 1_000] {
            for (text, expected) in cases {
                assert_ok("latex", &format!("{}{text}\n", flags(count)), expected);
            }
        }
    }

    #[test]
    fn a_macro_in_an_option_opens_a_conditional() {
        let span = |text: &str, rest: &str| {
            format!(
                "[ Para\n    [ Span ( \"\" , [] , [ ( \"lang\" , \"fr\" ) ] ) [ Str \"{text}\" ]\n{rest}    , Space\n    , Str \"z\"\n    ]\n]\n"
            )
        };
        let after = "    , Str \"]\"\n    , Span ( \"\" , [] , [] ) [ Str \"d\" ]\n";
        for words in ["a", &"a ".repeat(300)] {
            for (text, expected) in [
                (
                    format!("\\def\\t{{\\iftrue}}\\textfrench[\\t {words}\\else ]\\fi b]{{d}} z"),
                    span("d", ""),
                ),
                (
                    format!(
                        "\\def\\t{{\\iffalse}}\\textfrench[\\t {words}] \\else b]\\fi c]{{d}} z"
                    ),
                    span("c", after),
                ),
                (
                    format!(
                        "\\def\\t{{\\iftrue}}\\def\\u{{\\t}}\\foo[\\u {words}\\else ]\\fi b]{{d}}z"
                    ),
                    "[ Para [ Str \"z\" ] ]\n".to_owned(),
                ),
                (
                    format!("\\def\\t{{\\iffalse}}\\foo[\\t {words}]\\else c\\fi b]{{d}}z"),
                    "[ Para [ Str \"z\" ] ]\n".to_owned(),
                ),
            ] {
                assert_ok("latex", &format!("{text}\n"), &expected);
            }
        }
    }

    #[test]
    fn a_conditional_without_a_fi_in_an_option_keeps_the_next_ones() {
        for open in ["\\iffalse", "\\t", "\\t \\t"] {
            for option in [
                "\\iffalse ]\\fi a",
                "\\iftrue x\\else ]\\fi a",
                "\\iffalse b\\fi a",
            ] {
                let section = format!("\\section[{open} {option}]{{d}}");
                for text in [
                    format!("\\def\\t{{\\iffalse}}{section} c\n"),
                    format!("\\def\\t{{\\iffalse}}\\def\\v{{{section}}}\\v c\n"),
                ] {
                    assert_ok(
                        "latex",
                        &text,
                        "[ Header 1 ( \"d\" , [] , [] ) [ Str \"d\" ]\n, Para [ Str \"c\" ]\n]\n",
                    );
                }
            }
        }
    }

    #[test]
    fn a_flag_in_an_option_of_a_citation_takes_effect_after_the_option() {
        for (text, column) in [
            ("\\newif\\ifq \\cite[\\qtrue \\ifq a \\else ]\\fi b]{k}", 43),
            ("\\newif\\ifq \\cite[\\ifq a \\else ]\\fi b]{k}", 36),
            (
                "\\newif\\ifq \\section[\\qtrue \\ifq a \\else ]\\fi b]{k}",
                46,
            ),
        ] {
            let mark = " ".repeat(column - 1);
            assert_err(
                "latex",
                &format!("{text}\n"),
                &format!("Error at (line 1, column {column}):\nunexpected b\n{text}\n{mark}^\n"),
            );
        }
    }

    #[test]
    fn a_word_that_changes_in_each_group_opens_a_conditional_there() {
        for group in [
            "{\\let\\t\\iffalse \\iffalse \\t a\\fi x\\fi z}",
            "{\\let\\t\\iffalse \\iffalse \\t a\\fi x\\fi z}\\t ",
            "{\\def\\t{\\iffalse}\\iffalse \\t a\\fi x\\fi z}",
        ] {
            for count in [1, 2, 4_000, 6_000] {
                let text = format!("{}\n", group.repeat(count));
                let (code, tree, messages) = eval("latex", &text, false, false, &[]);
                assert_eq!((code, messages.as_str()), (0, ""), "{group} {count}");
                let letters = |letter: char| tree.matches(letter).count();
                assert_eq!((letters('z'), letters('x')), (count, 0), "{group} {count}");
            }
        }
    }

    #[test]
    fn spaces_before_the_end_of_a_branch_come_before_the_argument() {
        for (text, line, column, what) in [
            ("\\cite[\\qtrue \\ifq a \\else ] \\fi b]{k}", 1, 44, "b"),
            ("\\cite[\\iftrue a ] \\else x\\fi b]{k}", 1, 41, "b"),
            ("\\section[\\qtrue \\ifq a \\else ] \\fi b]{k}", 1, 47, "b"),
            (
                "\\cite[\\iftrue \\iftrue a ] \\fi  \\else x \\fi b",
                1,
                55,
                "b",
            ),
            ("\\cite[\\ifq a \\else ] \\fi [c] b", 1, 41, "b"),
            ("\\cite[\\ifq a \\else ]\n\\fi b", 2, 5, "b"),
            ("\\cite[\\ifq a \\else ] %c\n \\fi b", 2, 6, "b"),
            ("\\cite[\\ifq a \\else ]\n\\fi\n{k}", 3, 1, "()"),
            ("\\section[\\ifq a \\else ]\n\\fi\nb", 3, 1, "()"),
            ("\\textcolor[\\iftrue a ] \\fi b{c}", 1, 39, "b"),
            ("\\def\\t{\\iftrue}\\section[a]\\fi {k}", 1, 38, "\\fi "),
            ("\\section[\\iffalse ]\\else a", 1, 31, "\\else "),
            (
                "\\section[\\iffalse \\else ]\\else \\fi a",
                1,
                37,
                "\\else ",
            ),
        ] {
            let text = format!("\\newif\\ifq {text}\n");
            let shown = text.lines().nth(line - 1).unwrap_or_default();
            let mark = " ".repeat(column - 1);
            assert_err(
                "latex",
                &text,
                &format!(
                    "Error at (line {line}, column {column}):\nunexpected {what}\n{shown}\n{mark}^\n"
                ),
            );
        }
        let header = "[ Header 1 ( \"k\" , [] , [] ) [ Str \"k\" ] ]\n";
        for text in [
            "\\section[\\ifq a \\else ] \\fi {k}",
            "\\section[\\ifq a \\else ]\n\\fi {k}",
            "\\section[\\iftrue \\iftrue a ] \\fi \\fi {k}",
            "\\section[\\iftrue \\iftrue a ] \\else x\\fi [c]\n\\fi {k}",
            "\\section[\\iftrue a]\n\\fi %c\n{k}",
            "\\section[a]\n%c\n{k}",
            "\\def\\t{\\ifq}\\section[\\t \\else ]\\fi {k}",
            "\\def\\m{\\section[\\ifq a \\else ]\\fi {k}}\\m",
            "\\def\\m{\\section[\\ifq a \\else ] \\fi {k}}\\m",
            "\\def\\m{\\section[\\iftrue a ] \\else x\\fi {k}}\\m",
        ] {
            assert_ok("latex", &format!("\\newif\\ifq {text}\n"), header);
        }
    }

    #[test]
    fn a_macro_for_a_conditional_word_needs_its_own_fi() {
        let french = "[ Para\n    [ Span ( \"\" , [] , [ ( \"lang\" , \"fr\" ) ] ) [ Str \"y\" ]\n    , Str \"]\"\n    , Span ( \"\" , [] , [] ) [ Str \"d\" ]\n    , Space\n    , Str \"z\"\n    ]\n]\n";
        for (text, expected) in [
            (
                "\\foo[\\t a ] \\textfrench[\\t x \\else ]\\fi y]{d} z",
                french,
            ),
            (
                "\\def\\m{\\foo[\\t a ] \\textfrench[\\t x \\else ]\\fi y]{d} z}\\m",
                french,
            ),
        ] {
            assert_ok("latex", &format!("\\def\\t{{\\iffalse}}{text}\n"), expected);
        }
        for (text, expected) in [
            ("\\t a \\t b \\else c\\fi d\\else f\\fi e", "fe"),
            ("\\iffalse a \\t b \\else c\\fi d\\else f\\fi e", "fe"),
            ("\\def\\m{\\t a \\t b \\else c\\fi d}\\m \\fi e", "e"),
            ("\\def\\m{\\t a \\t b \\else c\\fi d\\fi e}\\m", "e"),
            ("\\foo[\\iffalse a \\t ]\\else c\\fi d\\fi b", "[b"),
            ("\\foo[\\iffalse a \\t ]\\else c\\fi d\\fi ] e", "e"),
            ("\\def\\u{\\t}\\t a \\u b \\else c\\fi d\\fi e", "cde"),
            ("\\def\\t{x}\\iffalse \\t a\\fi b\\fi c", "bc"),
            ("{\\global\\let\\q\\t}\\iffalse \\q a\\fi b\\fi c", "c"),
            ("{\\let\\q\\t}\\iffalse \\q a\\fi b\\fi c", "bc"),
            ("\\t a \\verb|x| \\else c\\fi b", "cb"),
            (
                "\\def\\v{\\iftrue \\iftrue x}\\v \\fi a\\fi \\t b\\fi c",
                "xac",
            ),
        ] {
            let text = format!("\\def\\t{{\\iffalse}}{text}\n");
            let blocks = format!("[ Para [ Str \"{expected}\" ] ]\n");
            assert_ok("latex", &text, &blocks);
        }
    }

    #[test]
    fn a_fi_of_a_macro_on_its_own_line_ends_a_paragraph() {
        assert_ok(
            "latex",
            "\\def\\t{\\iftrue}a\\t x\n\\fi\nc\n",
            "[ Para [ Str \"ax\" ] , Para [ Str \"c\" ] ]\n",
        );
    }

    #[test]
    fn the_text_after_a_fi_in_a_verb_command_stays() {
        for (text, expected) in [
            (
                "\\newif\\ifq \\iffalse \\verb|\\fi| a \\fi b",
                "[ Para [ Str \"|\" , Space , Str \"a\" , Space , Str \"b\" ] ]\n",
            ),
            (
                "\\def\\t{\\iffalse}\\t \\verb|\\fi xy z| a",
                "[ Para [ Str \"xy\" , Space , Str \"z|\" , Space , Str \"a\" ] ]\n",
            ),
            (
                "\\iffalse \\verb|\\fi xy z| a",
                "[ Para [ Str \"xy\" , Space , Str \"z|\" , Space , Str \"a\" ] ]\n",
            ),
            (
                "\\iffalse \\verb|\\fi xy|\\iffalse \\verb|\\fi xy| a",
                "[ Para [ Str \"xy|xy|\" , Space , Str \"a\" ] ]\n",
            ),
            (
                "\\iffalse \\verb|\\else xy z| a\\fi b",
                "[ Para [ Str \"xy\" , Space , Str \"z|\" , Space , Str \"ab\" ] ]\n",
            ),
        ] {
            assert_ok("latex", &format!("{text}\n"), expected);
        }
    }

    #[test]
    fn a_branch_that_a_macro_skips_holds_all_its_conditionals() {
        for (text, expected) in [
            (
                "\\def\\m{\\ifq} \\m \\ifq A \\else SKIP \\fi B \\fi C \\fi D",
                "[ Para [ Str \"D\" ] ]\n",
            ),
            (
                "\\def\\m{\\ifq} \\m \\ifq A \\else SKIP \\fi B \\else C \\fi D \\else E \\fi F",
                "[ Para [ Str \"E\" , Space , Str \"F\" ] ]\n",
            ),
            (
                "\\def\\m{\\ifq\\ifq} \\m \\ifq A \\else SKIP \\fi B \\fi C \\fi D \\fi E",
                "[ Para [ Str \"E\" ] ]\n",
            ),
            (
                "{\\def\\m{\\ifq}\\m \\ifq A \\else SKIP \\fi B \\fi C \\fi D}",
                "[ Para [ Span ( \"\" , [] , [] ) [ Str \"D\" ] ] ]\n",
            ),
            (
                "\\def\\m{\\ifq} \\foo[\\m \\ifq ] \\else SKIP \\fi a ] \\fi b ] \\fi c",
                "[ Para [ Str \"[c\" ] ]\n",
            ),
        ] {
            assert_ok(
                "latex",
                &format!("\\iftrue \\newif\\ifq {text}\n"),
                expected,
            );
        }
    }

    #[test]
    fn a_fi_that_ended_a_conditional_ends_no_other_conditional() {
        for (text, expected) in [
            ("\\def\\m{\\ifq}\\m \\ifq A\\fi B\\ifq C\\fi D\\fi E", "E"),
            ("\\ifq a\\else b\\fi c\\fi d", "d"),
            ("\\ifq \\iffalse A\\fi B\\iffalse C\\fi D\\fi E", "BDE"),
            ("\\foo[\\ifq ]\\iftrue A\\fi B\\fi C", "ABC"),
            ("\\ifq \\foo[\\iffalse A\\fi ]\\iffalse C\\fi D\\fi E", "DE"),
        ] {
            assert_ok(
                "latex",
                &format!("\\iftrue \\newif\\ifq {text}\n"),
                &format!("[ Para [ Str \"{expected}\" ] ]\n"),
            );
        }
    }

    #[test]
    fn a_word_in_a_verb_command_ends_before_the_first_character_that_is_no_letter() {
        for letter in ["é", "α", "中", "ª"] {
            assert_ok(
                "latex",
                &format!("\\iffalse \\verb|\\fi{letter}| a \\fi b\n"),
                "[ Para [ Str \"b\" ] ]\n",
            );
        }
        for (character, shown) in [("1", "1"), ("@", "@"), ("Ⅷ", "\\8551"), ("ि", "\\2367")] {
            assert_ok(
                "latex",
                &format!("\\iffalse \\verb|\\fi{character}| \\fi\n"),
                &format!("[ Para [ Str \"{shown}|\" ] ]\n"),
            );
        }
    }

    #[test]
    fn an_error_after_a_fi_in_a_verb_command_has_its_position() {
        for (text, column) in [
            ("\\iffalse \\verb|\\fi \\section x| \\fi", 29),
            ("\\iffalse \\verb|\\fi  \\section x| \\fi", 30),
            ("\\iffalse \\verb|\\fi é\\section x| \\fi", 30),
            ("\\iffalse \\verb|\\else \\section x| \\fi", 31),
            ("\\def\\t{\\iffalse}\\t \\verb|\\fi \\section x| \\fi", 39),
        ] {
            let mark = " ".repeat(column - 1);
            assert_err(
                "latex",
                &format!("q\n\n{text}\n"),
                &format!("Error at (line 3, column {column}):\nunexpected x\n{text}\n{mark}^\n"),
            );
        }
    }

    #[test]
    fn a_stop_before_the_start_ends_a_short_document() {
        for text in ["a", "\\foo[a] b", "\\foo\n\n"] {
            assert_eq!(read_until(text, 0), Err(Error::Timeout), "{text}");
            assert!(read_until(text, 600_000).is_ok(), "{text}");
            let token = CancelToken::new();
            token.cancel();
            let cancelled = read_with(text, |context| context.set_cancel_token(Some(token)));
            assert_eq!(cancelled, Err(Error::Cancelled), "{text}");
        }
    }

    fn read_with(input: &str, stop: impl FnOnce(&mut Context)) -> Result<usize, Error> {
        read_format("latex", input, stop)
    }

    fn read_format(
        format: &str,
        input: &str,
        stop: impl FnOnce(&mut Context),
    ) -> Result<usize, Error> {
        let Some(Reader::Text(reader)) = weavon_latex_reader::reader("latex") else {
            unreachable!("the reader exists");
        };
        let mut options = ReaderOptions::default();
        options.extensions = FormatSpec::parse(format)
            .extensions()
            .expect("the extensions of the format");
        let mut context = Context::pure();
        stop(&mut context);
        let doc = reader.read(&Sources::from_text(input), &options, &mut context)?;
        Ok(doc.blocks.len())
    }

    fn read_until(input: &str, millis: u64) -> Result<usize, Error> {
        let deadline = Instant::now().checked_add(Duration::from_millis(millis));
        read_with(input, |context| context.set_deadline(deadline))
    }

    #[test]
    fn a_search_for_the_end_of_math_does_not_use_the_step_budget() {
        let mut text = String::from("\\def\\ma{\\mb\\mb}");
        for (name, next) in ('b'..='j').zip('c'..='k') {
            let _ = write!(text, "\\def\\m{name}{{\\m{next}\\m{next}}}");
        }
        text.push_str("\\def\\mk{x}\n");
        text.push_str(&"{$$\\let\\q\\ma}".repeat(100));
        assert_eq!(read_until(&text, 600_000).ok(), Some(1));
    }

    #[test]
    fn a_deadline_stops_the_reader_inside_a_paragraph() {
        // The text is not only letters, so each search reads the expansion.
        let body = "x- ".repeat(8_000);
        let text = format!(
            "\\def\\big{{{body}}}\n{}\n",
            "{$$\\let\\q\\big}".repeat(8_000)
        );
        let start = Instant::now();
        assert_eq!(read_until(&text, 1), Err(Error::Timeout));
        assert!(start.elapsed() < Duration::from_secs(5));
    }

    #[test]
    fn a_stop_ends_a_long_document_at_once() {
        const SIZE: usize = 1 << 20;
        for part in [
            "word ",
            "word word\n",
            "word\n\n",
            "1.",
            "é ",
            "\\emph{a} ",
            "\\foo ",
            "\\foo[a]{b} ",
            "\\verb|a| ",
            "$a$ ",
            "a% b\n",
            "{a}",
            "\\section{a}\n",
            "\\begin{quote}a\\end{quote}\n",
            "\\begin{tabular}{ll}a & b\\\\ c & d\\end{tabular}\n",
        ] {
            let text = part.repeat(SIZE / part.len());
            let time = |_| {
                let start = Instant::now();
                assert_eq!(read_until(&text, 1), Err(Error::Timeout), "{part:?}");
                start.elapsed()
            };
            let least = (0..20).map(time).min();
            assert!(least < Some(Duration::from_millis(5)), "{part:?} {least:?}");
        }
    }

    fn late_stops<'t>(
        size: usize,
        margin: Duration,
        deadlines: &[u64],
        shapes: &[(&'t str, &'t str, &'t str)],
    ) -> Vec<(&'t str, &'t str, &'t str, u64)> {
        let mut late = Vec::new();
        for &(start, part, end) in shapes {
            let text = format!("{start}{}{end}", part.repeat(size / part.len()));
            for &millis in deadlines {
                let limit = Duration::from_millis(millis);
                let stops_in_time = (0..20).any(|_| {
                    let begin = Instant::now();
                    let result = read_until(&text, millis);
                    let time = begin.elapsed();
                    let in_time =
                        time < limit || time < limit + margin && result == Err(Error::Timeout);
                    if !in_time {
                        // The next try comes later, because other programs can
                        // hold the processor for some time.
                        std::thread::sleep(Duration::from_millis(100));
                    }
                    in_time
                });
                if !stops_in_time {
                    late.push((start, part, end, millis));
                }
            }
        }
        late
    }

    #[test]
    fn a_stop_ends_one_long_token_at_once() {
        let shapes = [
            ("", "a", ""),
            ("", "é", ""),
            ("", " ", ""),
            ("", "\n", ""),
            ("%", "a", "\n"),
            ("\\", "a", " b"),
            ("\\a", "é", " b"),
            ("\\verb|", "a", "|"),
            ("\\begin{verbatim}\n", "a", "\\end{verbatim}"),
            ("\\begin{verbatim}\n", "\\", "\\end{verbatim}"),
            ("\\begin{lstlisting}\n", "a b\n", ""),
            ("\\begin{minted}{rs}\n", "a b\n", ""),
        ];
        let late = late_stops(8 << 20, Duration::from_millis(5), &[1, 10, 20, 40], &shapes);
        assert!(late.is_empty(), "{late:#?}");
    }

    #[test]
    fn a_stop_ends_one_long_argument_soon() {
        let shapes = [
            ("\\begin{tabular}{l}", "a ", "\\end{tabular}"),
            ("\\begin{tabular}{l}", "a.", "\\end{tabular}"),
            ("\\begin{tabular}{l}", "%\n", "\\end{tabular}"),
            ("\\emph{", "a.", "}"),
            ("\\texttt{", "a.", "}"),
            ("\\foo[", "a ", "]"),
            ("\\foo[", "a.", ""),
            ("\\foo[", "[", ""),
            ("\\foo[", "{", ""),
            ("\\section[", "a.", "]{a}"),
            ("\\newcommand{\\x}{", "a.", "}"),
            ("\\foo{", "a.", "}"),
            ("\\foo", "{a}", ""),
            ("b \\foo{", "a.", "}"),
        ];
        let late = late_stops(
            4 << 20,
            Duration::from_millis(10),
            &[1, 30, 40, 50, 60, 70, 80],
            &shapes,
        );
        assert!(late.is_empty(), "{late:#?}");
    }

    fn first_late_sixteenth(format: &str, text: &str) -> Option<u32> {
        let time = |deadline: Option<Duration>| {
            let begin = Instant::now();
            let result = read_format(format, text, |context| {
                context.set_compat_mode(CompatMode::Pandoc3_14);
                context.set_deadline(deadline.and_then(|limit| begin.checked_add(limit)));
            });
            (begin.elapsed(), result)
        };
        let full = (0..3).map(|_| time(None).0).min().unwrap_or_default();
        let margin = (full / 16).max(Duration::from_millis(5));
        let stops_in_time = |limit| {
            (0..15).any(|_| {
                let (elapsed, result) = time(Some(limit));
                let in_time =
                    elapsed < limit || elapsed < limit + margin && result == Err(Error::Timeout);
                if !in_time {
                    // The next try comes later, because other programs can
                    // hold the processor for some time.
                    std::thread::sleep(Duration::from_millis(50));
                }
                in_time
            })
        };
        (1..16).find(|&part| !stops_in_time(full * part / 16))
    }

    #[test]
    fn a_stop_ends_each_long_scan_soon() {
        let spaces = " ".repeat(16_380) + "\n";
        let tabs = "\t".repeat(16_380) + "\n";
        let raw = "latex+raw_tex-latex_macros";
        let shapes = [
            ("latex", 32, "\n", spaces.as_str(), ""),
            ("latex", 32, "\n", tabs.as_str(), ""),
            ("latex", 4, "\\foo", "%\n", "[a]"),
            (
                "latex",
                8,
                "\\begin{tabular}{l}\n\\cmidrule(",
                "a ",
                ")\\\\\n\\end{tabular}",
            ),
            (
                "latex",
                8,
                "\\begin{itemize}\n\\begin{document}\n",
                "a ",
                "\\end{itemize}",
            ),
            (raw, 8, "\\def\\x ", "a ", "{}"),
        ];
        let mut late = Vec::new();
        for (format, megabytes, start, unit, end) in shapes {
            let text = format!(
                "{start}{}{end}",
                unit.repeat((megabytes << 20) / unit.len())
            );
            if let Some(part) = first_late_sixteenth(format, &text) {
                late.push((start, &unit[..unit.len().min(4)], part));
            }
        }
        assert!(late.is_empty(), "{late:#?}");
    }

    #[test]
    fn a_stop_ends_an_option_with_open_conditionals_soon() {
        let text = format!("\\foo[{}]\\fi", "\\iftrue ".repeat(1 << 20));
        let late = late_stops(
            text.len(),
            Duration::from_millis(5),
            &[10, 15, 20, 25, 30, 35, 40, 50, 60],
            &[("", &text, "")],
        );
        assert!(late.is_empty(), "{} deadlines", late.len());
    }

    #[test]
    fn an_option_of_conditionals_reads_in_linear_time() {
        let time = |reads: usize| {
            let count = 80_000 / reads;
            let text = format!("\\foo[{}]\n", "\\iftrue a\\fi ".repeat(count));
            let start = Instant::now();
            for _ in 0..reads {
                assert_eq!(read_with(&text, |_| {}), Ok(0));
            }
            start.elapsed()
        };
        let mut times = Vec::new();
        let linear = (0..5).any(|_| {
            let (short, long) = (time(80), time(1));
            times.push((short, long));
            long < short * 4
        });
        assert!(linear, "{times:?}");
    }

    #[test]
    fn a_stop_ends_an_option_of_conditionals() {
        let text = format!("\\foo[{}]\n", "\\iftrue a\\fi ".repeat(20_000));
        let (sender, results) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for millis in 1..=20 {
                let _ = sender.send(read_until(&text, millis));
            }
        });
        for millis in 1..=20 {
            let result = results.recv_timeout(Duration::from_secs(60));
            assert_eq!(result, Ok(Err(Error::Timeout)), "{millis} ms");
        }
    }

    #[test]
    fn a_stop_ends_the_text_of_a_long_option() {
        let plain = format!("\\foo[{}]\n", "a ".repeat(500_000));
        assert_eq!(read_until(&plain, 1), Err(Error::Timeout));

        let body = "a ".repeat(119);
        let calls = "\\big ".repeat(120_000);
        let expanded = format!("\\def\\big{{{body}\\iftrue}}\n\\foo[{calls}]\n");
        for millis in [1, 20, 40] {
            assert_eq!(read_until(&expanded, millis), Err(Error::Timeout));
        }
        let token = CancelToken::new();
        let cancelled = std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(1));
                token.cancel();
            });
            read_with(&expanded, |context| {
                context.set_cancel_token(Some(token.clone()));
            })
        });
        assert_eq!(cancelled, Err(Error::Cancelled));
    }
}

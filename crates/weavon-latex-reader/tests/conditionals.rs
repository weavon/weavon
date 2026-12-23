//! Oracle-verified output for flags of `\newif` and for conditionals in options.

#[path = "support/asserts.rs"]
mod asserts;
mod support;

#[cfg(test)]
mod tests {
    use std::fmt::Write as _;
    use std::time::{Duration, Instant};

    use weavon_core::{Context, Error, FormatSpec, Reader, ReaderOptions, Sources};

    use crate::asserts::{assert_err, assert_ok};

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

    fn read_until(input: &str, millis: u64) -> Result<usize, Error> {
        let Some(Reader::Text(reader)) = weavon_latex_reader::reader("latex") else {
            unreachable!("the reader exists");
        };
        let mut options = ReaderOptions::default();
        options.extensions = FormatSpec::parse("latex")
            .extensions()
            .expect("the extensions of the format");
        let mut context = Context::pure();
        context.set_deadline(Instant::now().checked_add(Duration::from_millis(millis)));
        let doc = reader.read(&Sources::from_text(input), &options, &mut context)?;
        Ok(doc.blocks.len())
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
}

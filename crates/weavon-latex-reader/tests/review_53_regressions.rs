//! Regression tests for LaTeX reader correctness, parity, and resilience.

mod support;

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use weavon_core::{
        CompatMode, Context, Error, FormatSpec, Reader, ReaderOptions, Sources,
    };

    use crate::support::{eval, eval_in};

    fn read_latex(
        compat: CompatMode,
        from: &str,
        input: &str,
        configure: impl FnOnce(&mut Context),
    ) -> Result<usize, Error> {
        let Reader::Text(reader) = weavon_latex_reader::reader("latex").expect("latex reader")
        else {
            panic!("expected text reader");
        };
        let mut options = ReaderOptions::default();
        options.extensions = FormatSpec::parse(from).extensions().expect("extensions");
        options.native_features = compat == CompatMode::Native;
        let mut context = Context::pure().with_compat(compat);
        configure(&mut context);
        reader
            .read(&Sources::from_text(input), &options, &mut context)
            .map(|doc| doc.blocks.len())
    }

    #[test]
    fn description_list_with_late_non_plain_label_runs_item_body_once() {
        let cases: &[(&str, &str, &str)] = &[
            (
                "\\iffalse a\\else b\\fi c",
                concat!(
                    "Pandoc\n",
                    "  Meta { unMeta = fromList [] }\n",
                    "  [ DefinitionList\n",
                    "      [ ( [ Str \"a\" ] , [ [ Para [ Str \"bc\" ] ] ] )\n",
                    "      , ( [ Math InlineMath \"x\" ] , [ [ Para [ Str \"y\" ] ] ] )\n",
                    "      ]\n",
                    "  ]\n",
                ),
                "",
            ),
            (
                "\\ifmmode a\\else b\\fi",
                concat!(
                    "Pandoc\n",
                    "  Meta { unMeta = fromList [] }\n",
                    "  [ DefinitionList\n",
                    "      [ ( [ Str \"a\" ] , [ [ Para [ Str \"b\" ] ] ] )\n",
                    "      , ( [ Math InlineMath \"x\" ] , [ [ Para [ Str \"y\" ] ] ] )\n",
                    "      ]\n",
                    "  ]\n",
                ),
                "",
            ),
            (
                "x \\nocite{k}",
                concat!(
                    "Pandoc\n",
                    "  Meta\n",
                    "    { unMeta =\n",
                    "        fromList\n",
                    "          [ ( \"nocite\"\n",
                    "            , MetaInlines\n",
                    "                [ Cite\n",
                    "                    [ Citation\n",
                    "                        { citationId = \"k\"\n",
                    "                        , citationPrefix = []\n",
                    "                        , citationSuffix = []\n",
                    "                        , citationMode = NormalCitation\n",
                    "                        , citationNoteNum = 0\n",
                    "                        , citationHash = 0\n",
                    "                        }\n",
                    "                    ]\n",
                    "                    [ RawInline (Format \"latex\") \"\\\\nocite{k}\" ]\n",
                    "                ]\n",
                    "            )\n",
                    "          ]\n",
                    "    }\n",
                    "  [ DefinitionList\n",
                    "      [ ( [ Str \"a\" ] , [ [ Para [ Str \"x\" ] ] ] )\n",
                    "      , ( [ Math InlineMath \"x\" ] , [ [ Para [ Str \"y\" ] ] ] )\n",
                    "      ]\n",
                    "  ]\n",
                ),
                "",
            ),
            (
                "x \\title{T}\\author{B}",
                concat!(
                    "Pandoc\n",
                    "  Meta\n",
                    "    { unMeta =\n",
                    "        fromList\n",
                    "          [ ( \"author\" , MetaList [ MetaInlines [ Str \"B\" ] ] )\n",
                    "          , ( \"title\" , MetaInlines [ Str \"T\" ] )\n",
                    "          ]\n",
                    "    }\n",
                    "  [ DefinitionList\n",
                    "      [ ( [ Str \"a\" ] , [ [ Para [ Str \"x\" ] ] ] )\n",
                    "      , ( [ Math InlineMath \"x\" ] , [ [ Para [ Str \"y\" ] ] ] )\n",
                    "      ]\n",
                    "  ]\n",
                ),
                "",
            ),
            (
                "\\q\\gdef\\q{r}",
                concat!(
                    "Pandoc\n",
                    "  Meta { unMeta = fromList [] }\n",
                    "  [ DefinitionList\n",
                    "      [ ( [ Str \"a\" ] , [ [] ] )\n",
                    "      , ( [ Math InlineMath \"x\" ] , [ [ Para [ Str \"y\" ] ] ] )\n",
                    "      ]\n",
                    "  ]\n",
                ),
                concat!(
                    "[INFO] Skipped '\\q' at line 2 column 12\n",
                    "[INFO] Skipped '\\gdef' at line 2 column 17\n",
                    "[INFO] Skipped '\\q{r}' at line 2 column 22\n",
                ),
            ),
            (
                "x \\input{missing}",
                concat!(
                    "Pandoc\n",
                    "  Meta { unMeta = fromList [] }\n",
                    "  [ DefinitionList\n",
                    "      [ ( [ Str \"a\" ] , [ [ Para [ Str \"x\" ] ] ] )\n",
                    "      , ( [ Math InlineMath \"x\" ] , [ [ Para [ Str \"y\" ] ] ] )\n",
                    "      ]\n",
                    "  ]\n",
                ),
                "[WARNING] Could not load include file missing.tex at line 2 column 27\n",
            ),
        ];
        for &(body, expected_native, expected_logs) in cases {
            let input = format!(
                "\\begin{{description}}\n\\item[a] {body}\n\\item[$x$] y\n\\end{{description}}\n"
            );
            let (code, native, logs) = eval("latex", &input, true, true, &[]);
            assert_eq!(code, 0, "body: {body}");
            assert_eq!(native, expected_native, "body: {body}");
            assert_eq!(logs, expected_logs, "body: {body}");
        }

        // Also cover plain labels when an earlier item introduces a conditional skip.
        let plain_labels_with_cond = concat!(
            "\\begin{description}\n",
            "\\item[a] \\iffalse hidden\\else shown\\fi \\title{T}\n",
            "\\item[b] y\n",
            "\\end{description}\n",
        );
        let (code, native, logs) = eval("latex", plain_labels_with_cond, true, false, &[]);
        assert_eq!((code, logs.as_str()), (0, ""));
        assert_eq!(
            native,
            concat!(
                "Pandoc\n",
                "  Meta { unMeta = fromList [ ( \"title\" , MetaInlines [ Str \"T\" ] ) ] }\n",
                "  [ DefinitionList\n",
                "      [ ( [ Str \"a\" ] , [ [ Para [ Str \"shown\" ] ] ] )\n",
                "      , ( [ Str \"b\" ] , [ [ Para [ Str \"y\" ] ] ] )\n",
                "      ]\n",
                "  ]\n",
            )
        );
    }

    #[test]
    fn nested_unclosed_quote_and_quotation_stay_linear_with_pandoc_error() {
        let (code, _, logs) = eval("latex", "\\begin{quote}\\a", false, true, &[]);
        assert_eq!(code, 64);
        assert_eq!(
            logs,
            concat!(
                "[INFO] Skipped '\\a' at line 1 column 16\n",
                "Error at (line 2, column 2):\n",
                "unexpected end of input\n",
                "expecting \\end{quote}\n\n ^\n",
            )
        );

        for env in ["quote", "quotation"] {
            let nested_cmd = format!("{}\\a", format!("\\begin{{{env}}}").repeat(16));
            let (code, _, logs) = eval("latex", &nested_cmd, false, false, &[]);
            assert_eq!(code, 64, "{env}");
            assert_eq!(
                logs,
                format!(
                    "Error at (line 2, column 2):\nunexpected end of input\nexpecting \\end{{{env}}}\n\n ^\n"
                ),
                "{env}"
            );

            let nested_text = format!(
                "{}{}",
                format!("\\begin{{{env}}}").repeat(20),
                "word ".repeat(2_050)
            );
            let result = read_latex(CompatMode::Pandoc3_14, "latex", &nested_text, |ctx| {
                ctx.set_deadline(Some(Instant::now() + Duration::from_secs(2)));
            });
            match result {
                Err(Error::Parse(msg)) => {
                    assert!(
                        msg.contains(&format!("expecting \\end{{{env}}}")),
                        "unexpected parse error for {env}: {msg}"
                    );
                }
                other => panic!("expected parse error for unclosed {env}, got {other:?}"),
            }
        }

        let mixed = format!(
            "{}{}",
            "\\begin{quote}\\begin{itemize}".repeat(12),
            "word ".repeat(300)
        );
        let result = read_latex(CompatMode::Pandoc3_14, "latex", &mixed, |ctx| {
            ctx.set_deadline(Some(Instant::now() + Duration::from_secs(2)));
        });
        assert!(
            matches!(result, Err(Error::Parse(ref msg)) if msg.contains("expecting \\end{")),
            "expected fast parse error for mixed quote+itemize, got {result:?}"
        );
    }

    #[test]
    fn preamble_unknown_command_matches_pandoc_for_definitions_and_logs() {
        let after_unknown = concat!(
            "\\documentclass{article}\n",
            "\\foo\\newcommand{\\x}{y}\n",
            "\\begin{document}\n",
            "a\n",
            "\\end{document}\n",
        );
        let (code, native, logs) = eval("latex-latex_macros", after_unknown, false, true, &[]);
        assert_eq!(code, 0);
        assert_eq!(native, "[ Para [ Str \"a\" ] ]\n");
        assert_eq!(
            logs,
            concat!(
                "[INFO] Skipped '\\foo' at line 2 column 5\n",
                "[INFO] Skipped '\\newcommand{\\x}{y}' at line 2 column 23\n",
            )
        );

        let separate_line = concat!(
            "\\documentclass{article}\n",
            "\\foo\n",
            "\\newcommand{\\x}{y}\n",
            "\\begin{document}\n",
            "a\n",
            "\\end{document}\n",
        );
        let (code, native, logs) = eval("latex-latex_macros", separate_line, false, true, &[]);
        assert_eq!(code, 0);
        assert_eq!(
            native,
            concat!(
                "[ RawBlock (Format \"latex\") \"\\\\newcommand{\\\\x}{y}\"\n",
                ", Para [ Str \"a\" ]\n",
                "]\n",
            )
        );
        assert_eq!(logs, "[INFO] Skipped '\\foo' at line 2 column 5\n");

        let single_unknown_with_text = concat!(
            "\\documentclass{article}\n",
            "\\foo bar\n",
            "\\begin{document}\n",
            "a\n",
            "\\end{document}\n",
        );
        let (code, native, logs) = eval("latex", single_unknown_with_text, false, true, &[]);
        assert_eq!(code, 0);
        assert_eq!(native, "[ Para [ Str \"a\" ] ]\n");
        assert_eq!(logs, "[INFO] Skipped '\\foo ' at line 2 column 6\n");

        let two_unknowns_with_text = concat!(
            "\\documentclass{article}\n",
            "\\foo\\baz bar\n",
            "\\begin{document}\n",
            "a\n",
            "\\end{document}\n",
        );
        let (code, native, logs) = eval("latex", two_unknowns_with_text, false, true, &[]);
        assert_eq!(code, 0);
        assert_eq!(native, "[ Para [ Str \"a\" ] ]\n");
        assert_eq!(
            logs,
            concat!(
                "[INFO] Skipped '\\foo' at line 2 column 5\n",
                "[INFO] Skipped '\\baz ' at line 2 column 10\n",
                "[INFO] Skipped '\\baz ' at line 2 column 10\n",
            )
        );
    }

    #[test]
    fn guarded_block_commands_fall_through_under_raw_tex() {
        let cases: &[(&str, &str)] = &[
            (
                "\\write{a}",
                "[ RawBlock (Format \"latex\") \"\\\\write{a}\" ]\n",
            ),
            (
                "\\write18{a}",
                "[ RawBlock (Format \"latex\") \"\\\\write18{a}\" ]\n",
            ),
            ("\\ExplSyntaxOn", "[]\n"),
            ("\\ExplSyntaxOff", "[]\n"),
            (
                "\\hskip 1pt",
                "[ RawBlock (Format \"latex\") \"\\\\hskip 1pt\" ]\n",
            ),
            (
                "\\kern 1pt",
                "[ RawBlock (Format \"latex\") \"\\\\kern 1pt\" ]\n",
            ),
            (
                "\\kern foo",
                "[ Para [ RawInline (Format \"latex\") \"\\\\kern \" , Str \"foo\" ] ]\n",
            ),
            (
                "\\textcolor{red}{hi}",
                "[ Para\n    [ Span\n        ( \"\" , [] , [ ( \"style\" , \"color: red\" ) ] ) [ Str \"hi\" ]\n    ]\n]\n",
            ),
            (
                "\\colorbox{red}{hi}",
                "[ Para\n    [ Span\n        ( \"\" , [] , [ ( \"style\" , \"background-color: red\" ) ] )\n        [ Str \"hi\" ]\n    ]\n]\n",
            ),
            (
                "\\label{a}",
                "[ Para [ RawInline (Format \"latex\") \"\\\\label{a}\" ] ]\n",
            ),
        ];
        for &(input, expected) in cases {
            let (code, native, logs) = eval("latex+raw_tex", input, false, false, &[]);
            assert_eq!((code, logs.as_str()), (0, ""), "input: {input}");
            assert_eq!(native, expected, "input: {input}");
        }
    }

    #[test]
    fn fast_env_rollback_keeps_bumps_and_unread_balanced() {
        for input in [
            "\\begin{description}\\item[]\\begin{tabular}&\\multicolumn{}{}{u[x]",
            "\\begin{itemize}\\item \\begin{tabular}&\\multicolumn{}{}{u[x]",
        ] {
            let _ = eval("latex", input, false, false, &[]);
        }
    }

    #[test]
    fn fast_table_option_chain_uses_constant_stack() {
        let handle = std::thread::Builder::new()
            .name("f8-small-stack".into())
            .stack_size(2 * 1024 * 1024)
            .spawn(|| {
                let input = format!(
                    "\\begin{{tabular}}{}{{l}}a\\end{{tabular}}",
                    "[t]".repeat(50_000)
                );
                let result = read_latex(CompatMode::Pandoc3_14, "latex", &input, |_| {});
                assert_eq!(result, Ok(1));
            })
            .expect("spawn small stack thread");
        handle.join().expect("no stack overflow");
    }

    #[test]
    fn textquotesingle_and_textasciigrave_match_pandoc_314() {
        let cases: &[(&str, &str, &str, &str)] = &[
            ("latex", "it\\textquotesingle{}s", "[ Para [ Str \"it's\" ] ]\n", ""),
            (
                "latex",
                "x \\textquotesingle{hello} y",
                concat!(
                    "[ Para\n",
                    "    [ Str \"x\"\n",
                    "    , Space\n",
                    "    , Str \"'\"\n",
                    "    , Span ( \"\" , [] , [] ) [ Str \"hello\" ]\n",
                    "    , Space\n",
                    "    , Str \"y\"\n",
                    "    ]\n",
                    "]\n",
                ),
                "",
            ),
            (
                "latex",
                "x \\textquotesingle y",
                "[ Para [ Str \"x\" , Space , Str \"'y\" ] ]\n",
                "",
            ),
            (
                "latex",
                "it\\textquotesingle*s",
                "[ Para [ Str \"it's\" ] ]\n",
                "",
            ),
            (
                "latex",
                "\\texttt{a\\textquotesingle{}b}",
                "[ Para [ Code ( \"\" , [] , [] ) \"a'b\" ] ]\n",
                "",
            ),
            (
                "latex",
                "\\textquotesingle[a]{b}",
                "[ Para [ Str \"'[a]\" , Span ( \"\" , [] , [] ) [ Str \"b\" ] ] ]\n",
                "",
            ),
            (
                "latex+raw_tex",
                "it\\textquotesingle{}s",
                "[ Para [ Str \"it's\" ] ]\n",
                "",
            ),
            (
                "latex+raw_tex",
                "x \\textquotesingle{hello} y",
                concat!(
                    "[ Para\n",
                    "    [ Str \"x\"\n",
                    "    , Space\n",
                    "    , Str \"'\"\n",
                    "    , Span ( \"\" , [] , [] ) [ Str \"hello\" ]\n",
                    "    , Space\n",
                    "    , Str \"y\"\n",
                    "    ]\n",
                    "]\n",
                ),
                "",
            ),
            (
                "latex",
                "it\\textasciigrave{}s",
                "[ Para [ Str \"its\" ] ]\n",
                "[INFO] Skipped '\\textasciigrave{}' at line 1 column 20\n",
            ),
            (
                "latex",
                "x \\textasciigrave{hello} y",
                "[ Para [ Str \"x\" , Space , Str \"y\" ] ]\n",
                "[INFO] Skipped '\\textasciigrave{hello}' at line 1 column 25\n",
            ),
            (
                "latex",
                "\\textasciigrave[a]{b}",
                "[]\n",
                "[INFO] Skipped '\\textasciigrave[a]{b}' at line 1 column 22\n",
            ),
            (
                "latex+raw_tex",
                "x \\textasciigrave{hello} y",
                concat!(
                    "[ Para\n",
                    "    [ Str \"x\"\n",
                    "    , Space\n",
                    "    , RawInline (Format \"latex\") \"\\\\textasciigrave{hello}\"\n",
                    "    , Space\n",
                    "    , Str \"y\"\n",
                    "    ]\n",
                    "]\n",
                ),
                "",
            ),
        ];
        for &(from, input, expected_native, expected_logs) in cases {
            let (code, native, logs) = eval(from, input, false, true, &[]);
            assert_eq!(code, 0, "[{from}] {input}");
            assert_eq!(native, expected_native, "[{from}] {input}");
            assert_eq!(logs, expected_logs, "[{from}] {input}");
        }

        let (code, native, logs) =
            eval_in(CompatMode::Native, "latex", "it\\textquotesingle{}s", false, false, &[]);
        assert_eq!((code, logs.as_str()), (0, ""));
        assert_eq!(native, "[ Para [ Str \"it's\" ] ]\n");
    }
}

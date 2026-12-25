//! Regression tests for LaTeX reader fast paths, preamble handling, and symbols.

mod support;

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use weavon_core::{CompatMode, Context, Error, FormatSpec, Reader, ReaderOptions, Sources};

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
                "",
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
            let (code, native, logs) = eval("latex", &input, true, false, &[]);
            assert_eq!(code, 0, "body: {body}");
            assert_eq!(native, expected_native, "body: {body}");
            assert_eq!(logs, expected_logs, "body: {body}");
        }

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
                "  Meta\n",
                "    { unMeta =\n",
                "        fromList [ ( \"title\" , MetaInlines [ Str \"T\" ] ) ]\n",
                "    }\n",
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
                    "Error at (line 2, column 2):\nunexpected end of input\nexpecting \\end{{{env}}} or \\begin{{{env}}}\n\n ^\n"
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
                "[ Para [ RawInline (Format \"latex\") \"\\\\kern \" , Str \"foo\" ]\n]\n",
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
            (
                "latex",
                "it\\textquotesingle{}s",
                "[ Para [ Str \"it's\" ] ]\n",
                "",
            ),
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

        let (code, native, logs) = eval_in(
            CompatMode::Native,
            "latex",
            "it\\textquotesingle{}s",
            false,
            false,
            &[],
        );
        assert_eq!((code, logs.as_str()), (0, ""));
        assert_eq!(native, "[ Para [ Str \"it's\" ] ]\n");
    }

    #[test]
    fn write18_unclosed_block_errors_and_valid_logs_skipped() {
        let unclosed_block = "Intro.\n\n\\write18{ls\n\nChapter one has text.\n";
        for from in ["latex", "latex+raw_tex"] {
            let (code, _, logs) = eval(from, unclosed_block, false, true, &[]);
            assert_eq!(code, 64, "unclosed block [{from}] logs: {logs}");
            assert!(
                logs.contains("unexpected end of input"),
                "unclosed block [{from}] logs: {logs}"
            );
        }

        let unclosed_after_text = "Intro \\write18{ls\n\nLost text.\n";
        let (code, _, logs) = eval("latex", unclosed_after_text, false, false, &[]);
        assert_eq!(code, 64, "unclosed after text logs: {logs}");
        assert!(
            logs.contains("unexpected end of input"),
            "unclosed after text logs: {logs}"
        );

        let (code, _, logs) = eval("latex", "\\write18\\bgroup a\\egroup\n", false, false, &[]);
        assert_eq!(code, 64, "bgroup logs: {logs}");

        let (code, native, logs) = eval("latex", "\\write18{a}\n", false, true, &[]);
        assert_eq!(code, 0);
        assert_eq!(native, "[]\n");
        assert_eq!(logs, "[INFO] Skipped '\\write18{a}' at line 1 column 12\n");

        let (code, native, logs) = eval("latex+raw_tex", "\\write18{a}\n", false, true, &[]);
        assert_eq!((code, logs.as_str()), (0, ""));
        assert_eq!(
            native,
            "[ RawBlock (Format \"latex\") \"\\\\write18{a}\" ]\n"
        );

        let (code, native, logs) = eval("latex", "Intro \\write18{a}\n", false, true, &[]);
        assert_eq!(code, 0);
        assert_eq!(native, "[ Para [ Str \"Intro\" ] ]\n");
        assert_eq!(logs, "[INFO] Skipped '\\write18{a}' at line 1 column 18\n");

        let (code, native, logs) = eval("latex", "\\write{a}\n", false, true, &[]);
        assert_eq!(code, 0);
        assert_eq!(native, "[]\n");
        assert_eq!(logs, "[INFO] Skipped '\\write{a}' at line 1 column 10\n");

        let (code, native, logs) = eval(
            "latex",
            "\\begin{quote}\\write18{a\\end{quote}\n",
            false,
            false,
            &[],
        );
        assert_eq!((code, logs.as_str()), (0, ""));
        assert_eq!(native, "[]\n");
    }

    #[test]
    fn write18_in_inline_argument_errors() {
        for input in [
            "\\emph{\\write18{a}}\n",
            "\\textbf{\\write18{a}}\n",
            "\\section{\\write18{a}}\n",
        ] {
            for from in ["latex", "latex+raw_tex"] {
                let (code, _, logs) = eval(from, input, false, false, &[]);
                assert_eq!(code, 64, "inline [{from}] {input} logs: {logs}");
                assert!(
                    logs.contains("unexpected 18"),
                    "inline [{from}] {input} logs: {logs}"
                );
            }
        }
    }

    #[test]
    fn failed_unknown_block_option_does_not_poison_later_raw_blocks() {
        let cases: &[(&str, &str)] = &[
            (
                "\\qed [0,1)\n\n\\newpagex\n\nText [1] end.\n",
                concat!(
                    "[ Para [ RawInline (Format \"latex\") \"\\\\qed \" , Str \"[0,1)\" ]\n",
                    ", RawBlock (Format \"latex\") \"\\\\newpagex\"\n",
                    ", Para\n",
                    "    [ Str \"Text\" , Space , Str \"[1]\" , Space , Str \"end.\" ]\n",
                    "]\n",
                ),
            ),
            (
                "\\noindent [0,1) is a half-open interval.\n\n\\clearpage\n\nSee reference [1] for details.\n",
                concat!(
                    "[ Para\n",
                    "    [ RawInline (Format \"latex\") \"\\\\noindent \"\n",
                    "    , Str \"[0,1)\"\n",
                    "    , Space\n",
                    "    , Str \"is\"\n",
                    "    , Space\n",
                    "    , Str \"a\"\n",
                    "    , Space\n",
                    "    , Str \"half-open\"\n",
                    "    , Space\n",
                    "    , Str \"interval.\"\n",
                    "    ]\n",
                    ", RawBlock (Format \"latex\") \"\\\\clearpage\"\n",
                    ", Para\n",
                    "    [ Str \"See\"\n",
                    "    , Space\n",
                    "    , Str \"reference\"\n",
                    "    , Space\n",
                    "    , Str \"[1]\"\n",
                    "    , Space\n",
                    "    , Str \"for\"\n",
                    "    , Space\n",
                    "    , Str \"details.\"\n",
                    "    ]\n",
                    "]\n",
                ),
            ),
            (
                "\\qed [0,1)\n\n\\smallskip\n\nText [1] end.\n",
                concat!(
                    "[ Para [ RawInline (Format \"latex\") \"\\\\qed \" , Str \"[0,1)\" ]\n",
                    ", RawBlock (Format \"latex\") \"\\\\smallskip\"\n",
                    ", Para\n",
                    "    [ Str \"Text\" , Space , Str \"[1]\" , Space , Str \"end.\" ]\n",
                    "]\n",
                ),
            ),
        ];
        for &(input, expected) in cases {
            let (code, native, logs) = eval("latex+raw_tex", input, false, false, &[]);
            assert_eq!((code, logs.as_str()), (0, ""), "input: {input}");
            assert_eq!(native, expected, "input: {input}");
        }

        let long_opt = format!(
            "\\unknowncmd [{} \\section{{S}}\\newpagex\\section{{T}}] end.\n",
            "1,".repeat(140)
        );
        let (code, native, logs) = eval("latex+raw_tex", &long_opt, false, false, &[]);
        assert_eq!((code, logs.as_str()), (0, ""));
        assert!(
            native.contains("RawBlock (Format \"latex\") \"\\\\newpagex\""),
            "long option poisoned later raw block: {native}"
        );

        let comment_gap = "\\unknowncmd% comment\n[0,1)\n\n\\newpagex\n\nText [1] end.\n";
        let (code, native, logs) = eval("latex+raw_tex", comment_gap, false, false, &[]);
        assert_eq!((code, logs.as_str()), (0, ""));
        assert!(
            native.contains("RawBlock (Format \"latex\") \"\\\\newpagex\""),
            "comment-gap option poisoned later raw block: {native}"
        );

        let newline_opt_with_inner_block = "\\foo[a\n\\section{S}\n\\newpagex\n] text\n";
        let (code, native, logs) = eval(
            "latex+raw_tex",
            newline_opt_with_inner_block,
            false,
            false,
            &[],
        );
        assert_eq!((code, logs.as_str()), (0, ""));
        assert!(
            native.contains("RawBlock (Format \"latex\") \"\\\\newpagex\""),
            "newline bracket option with inner command poisoned later raw block: {native}"
        );

        let long_chain = format!(
            "\\documentclass{{article}}\n{} text\n\\begin{{document}}\nhi\n\\end{{document}}\n",
            "\\unknowncmd ".repeat(5_000)
        );
        let result = read_latex(
            CompatMode::Pandoc3_14,
            "latex+raw_tex",
            &long_chain,
            |ctx| {
                ctx.set_deadline(Some(Instant::now() + Duration::from_secs(2)));
            },
        );
        assert_eq!(result, Ok(1));

        let preamble_chains: &[(&str, &str, &str, usize)] = &[
            ("noindent_latex", "latex", "\\foo\\noindent ", 400),
            ("noindent_raw", "latex+raw_tex", "\\foo\\noindent ", 400),
            ("bgroup_latex", "latex", "\\foo\\bgroup \\egroup ", 500),
            (
                "bgroup_raw",
                "latex+raw_tex",
                "\\foo\\bgroup \\egroup ",
                500,
            ),
            ("opt_nl_space_raw", "latex+raw_tex", "\\foo[a\nb] ", 1_000),
            ("opt_nl_tight_raw", "latex+raw_tex", "\\foo[a\nb]", 1_000),
            ("grp_nl_space_raw", "latex+raw_tex", "\\foo{a\nb} ", 1_200),
            ("grp_nl_tight_raw", "latex+raw_tex", "\\foo{a\nb}", 1_200),
        ];
        for &(label, from, unit, repeats) in preamble_chains {
            let input = format!(
                "\\documentclass{{article}}\n{} text\n\\begin{{document}}\nhi\n\\end{{document}}\n",
                unit.repeat(repeats)
            );
            for compat in [CompatMode::Pandoc3_14, CompatMode::Native] {
                let result = read_latex(compat, from, &input, |ctx| {
                    ctx.set_deadline(Some(Instant::now() + Duration::from_secs(5)));
                });
                assert_eq!(
                    result,
                    Ok(1),
                    "preamble chain {label} ({from}, {compat:?}) failed: {result:?}"
                );
            }
        }
    }

    #[test]
    fn description_fast_path_bails_when_delimiters_can_hide_end() {
        let math_dollar = concat!(
            "\\begin{description}",
            "\\item[a] \\title{T} $x\\end{description} y$ ",
            "\\item[$q$] z",
            "\\end{description}\n",
        );
        let (code, native, logs) = eval("latex", math_dollar, true, false, &[]);
        assert_eq!((code, logs.as_str()), (0, ""));
        assert_eq!(
            native,
            concat!(
                "Pandoc\n",
                "  Meta\n",
                "    { unMeta =\n",
                "        fromList [ ( \"title\" , MetaInlines [ Str \"T\" ] ) ]\n",
                "    }\n",
                "  [ DefinitionList\n",
                "      [ ( [ Str \"a\" ]\n",
                "        , [ [ Para [ Math InlineMath \"x\\\\end{description} y\" ] ] ]\n",
                "        )\n",
                "      , ( [ Math InlineMath \"q\" ] , [ [ Para [ Str \"z\" ] ] ] )\n",
                "      ]\n",
                "  ]\n",
            )
        );

        let math_paren = concat!(
            "\\begin{description}",
            "\\item[a] \\title{T} \\(x\\end{description} y\\) ",
            "\\item[$q$] z",
            "\\end{description}\n",
        );
        let (code, native, logs) = eval("latex", math_paren, true, false, &[]);
        assert_eq!((code, logs.as_str()), (0, ""));
        assert_eq!(
            native,
            concat!(
                "Pandoc\n",
                "  Meta\n",
                "    { unMeta =\n",
                "        fromList [ ( \"title\" , MetaInlines [ Str \"T\" ] ) ]\n",
                "    }\n",
                "  [ DefinitionList\n",
                "      [ ( [ Str \"a\" ]\n",
                "        , [ [ Para [ Math InlineMath \"x\\\\end{description} y\" ] ] ]\n",
                "        )\n",
                "      , ( [ Math InlineMath \"q\" ] , [ [ Para [ Str \"z\" ] ] ] )\n",
                "      ]\n",
                "  ]\n",
            )
        );

        let math_bracket = concat!(
            "\\begin{description}",
            "\\item[a] \\title{T} \\[x\\end{description} y\\] ",
            "\\item[$q$] z",
            "\\end{description}\n",
        );
        let (code, native, logs) = eval("latex", math_bracket, true, false, &[]);
        assert_eq!((code, logs.as_str()), (0, ""));
        assert_eq!(
            native,
            concat!(
                "Pandoc\n",
                "  Meta\n",
                "    { unMeta =\n",
                "        fromList [ ( \"title\" , MetaInlines [ Str \"T\" ] ) ]\n",
                "    }\n",
                "  [ DefinitionList\n",
                "      [ ( [ Str \"a\" ]\n",
                "        , [ [ Para [ Math DisplayMath \"x\\\\end{description} y\" ] ] ]\n",
                "        )\n",
                "      , ( [ Math InlineMath \"q\" ] , [ [ Para [ Str \"z\" ] ] ] )\n",
                "      ]\n",
                "  ]\n",
            )
        );

        let bracket_option = concat!(
            "\\begin{description}",
            "\\item[a] \\title{T} \\foo[ \\end{description} ] w ",
            "\\item[$q$] z",
            "\\end{description}\n",
        );
        let (code, native, logs) = eval("latex", bracket_option, true, false, &[]);
        assert_eq!((code, logs.as_str()), (0, ""));
        assert_eq!(
            native,
            concat!(
                "Pandoc\n",
                "  Meta\n",
                "    { unMeta =\n",
                "        fromList [ ( \"title\" , MetaInlines [ Str \"T\" ] ) ]\n",
                "    }\n",
                "  [ DefinitionList\n",
                "      [ ( [ Str \"a\" ] , [ [ Para [ Str \"w\" ] ] ] )\n",
                "      , ( [ Math InlineMath \"q\" ] , [ [ Para [ Str \"z\" ] ] ] )\n",
                "      ]\n",
                "  ]\n",
            )
        );

        let verb_end = concat!(
            "\\begin{description}",
            "\\item[a] \\title{T} \\verb|\\end{description}| ",
            "\\item[$q$] z",
            "\\end{description}\n",
        );
        let (code, native, logs) = eval("latex", verb_end, true, false, &[]);
        assert_eq!((code, logs.as_str()), (0, ""));
        assert_eq!(
            native,
            concat!(
                "Pandoc\n",
                "  Meta\n",
                "    { unMeta =\n",
                "        fromList [ ( \"title\" , MetaInlines [ Str \"T\" ] ) ]\n",
                "    }\n",
                "  [ DefinitionList\n",
                "      [ ( [ Str \"a\" ]\n",
                "        , [ [ Para [ Code ( \"\" , [] , [] ) \"\\\\end{description}\" ] ]\n",
                "          ]\n",
                "        )\n",
                "      , ( [ Math InlineMath \"q\" ] , [ [ Para [ Str \"z\" ] ] ] )\n",
                "      ]\n",
                "  ]\n",
            )
        );

        let native_unclosed_math =
            "\\begin{description}\\item[a] x \\title{T} $\\end{description} z\n";
        let (code, native, logs) = eval_in(
            CompatMode::Native,
            "latex",
            native_unclosed_math,
            true,
            false,
            &[],
        );
        assert_eq!((code, logs.as_str()), (0, ""));
        assert!(
            native.contains("\"title\" , MetaInlines [ Str \"T\" ]"),
            "native mode doubled title: {native}"
        );
        assert!(
            !native.contains("MetaList"),
            "native mode doubled title: {native}"
        );

        let accent_before_end_title = "\\begin{description}\\item[a] \\'\\end{description}\\title{T}\\item[$q$] z\\end{description}\n";
        let (code, native, logs) = eval("latex", accent_before_end_title, true, false, &[]);
        assert_eq!((code, logs.as_str()), (0, ""));
        assert!(
            native.contains("\"title\" , MetaInlines [ Str \"T\" ]"),
            "accent before \\end doubled title: {native}"
        );
        assert!(
            !native.contains("MetaList"),
            "accent before \\end doubled title: {native}"
        );

        let accent_before_end_bib =
            "\\begin{description}\\item[a] \\bibliography{b}\\'\\end{description}\n";
        let (code, native, logs) = eval("latex", accent_before_end_bib, true, false, &[]);
        assert_eq!((code, logs.as_str()), (0, ""));
        assert!(
            native.matches("\"b.bib\"").count() <= 2,
            "accent before \\end ran description body three times: {native}"
        );
    }
}

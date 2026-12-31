//! Native mode tests for `weavon-latex-reader`.
//!
//! Where Pandoc stops with a parse error, native mode reads on as
//! LaTeX does. The expected results come from LaTeX semantics, not from the
//! Pandoc oracle.

#[cfg(test)]
mod tests {
    use weavon_core::{
        CompatMode, Context, FormatSpec, PureHost, Reader, ReaderOptions, Sources, Writer,
        WriterOptions,
    };

    /// The native output of INPUT in native mode, or the error text. FILES
    /// are the files that the input can include.
    fn native(input: &str, files: &[(&str, &str)]) -> Result<String, String> {
        let Reader::Text(reader) = weavon_latex_reader::reader("latex").expect("latex reader")
        else {
            panic!("expected text reader");
        };
        let Writer::Text(writer) = weavon_native::writer("native").expect("native writer") else {
            panic!("expected text writer");
        };
        let mut host = PureHost::default();
        for &(name, content) in files {
            host.files.insert(name.into(), content.as_bytes().to_vec());
        }
        let mut context = Context::new(Box::new(host)).with_compat(CompatMode::Native);
        let mut options = ReaderOptions::default();
        options.extensions = FormatSpec::parse("latex").extensions().expect("extensions");
        options.native_features = true;
        let doc = reader
            .read(&Sources::from_text(input), &options, &mut context)
            .map_err(|error| error.to_string())?;
        let rendered = writer
            .write(&doc, &WriterOptions::default(), &mut context)
            .expect("native write");
        Ok(rendered.into_string() + "\n")
    }

    fn assert_native(input: &str, expected: &str) {
        assert_eq!(
            native(input, &[]).as_deref(),
            Ok(expected),
            "input: {input:?}"
        );
    }

    #[test]
    fn norsk_is_bokmal() {
        for input in ["\\textnorsk{x}\n", "\\foreignlanguage{norsk}{x}\n"] {
            assert_native(
                input,
                "[ Para\n    [ Span ( \"\" , [] , [ ( \"lang\" , \"nb\" ) ] ) [ Str \"x\" ] ]\n]\n",
            );
        }
    }

    #[test]
    fn a_character_after_an_option_with_a_conditional_is_no_citation_key() {
        assert_native(
            "\\newif\\ifq \\cite[\\qtrue \\ifq a \\else ]\\fi b]{k}",
            "[ Para [ Str \"b]\" , Span ( \"\" , [] , [] ) [ Str \"k\" ] ] ]\n",
        );
        let cites = |text: &str| {
            let output = native(&format!("\\newif\\ifq {text}\n"), &[]);
            output.expect(text).contains("citationId")
        };
        for text in [
            "\\cite[\\qtrue \\ifq a \\else ] \\fi b]{k}",
            "\\cite[\\iftrue a ] \\else x\\fi b]{k}",
            "\\def\\m{\\cite[\\qtrue \\ifq a \\else ]\\fi b]{k}} \\m",
            "\\def\\m{\\cite[\\qtrue \\ifq a \\else ] \\fi b]{k}} \\m",
            "\\cite[\\ifq a \\else ]\n\\fi\nb",
            "\\cite[\\ifq a \\else ]\\fi\nb",
            "\\cite[\\ifq a \\else ] \\fi [c] b",
            "\\cite[\\iftrue \\iftrue a\\fi ] \\fi b",
            "\\iftrue \\cite[a] \\fi b",
            "\\def\\m{\\iftrue \\cite[a]\\fi b}\\m",
            "\\def\\m{\\iftrue\\cite\\fi b}\\m",
            "\\def\\m{\\cite[\\iftrue a ]\\fi}\\m b",
            "\\def\\m{\\cite[\\iftrue a ]}\\m \\fi b",
        ] {
            assert!(!cites(text), "{text}");
        }
        for text in [
            "\\cite[a] b",
            "\\def\\m{\\cite[a]b}\\m",
            "\\cite[\\iftrue a\\fi ] b",
            "\\iftrue x\\fi \\cite b",
            "\\def\\m{\\iftrue x\\fi \\cite[a]b}\\m",
            "\\cite[\\iftrue a ]\\fi {b}",
            "\\def\\m{\\cite[\\iftrue a ] \\fi {b}}\\m",
            "\\cites[\\iftrue a ] \\else x\\fi {b}[\\iftrue a ] \\fi {c}",
        ] {
            assert!(cites(text), "{text}");
        }
    }

    #[test]
    fn open_groups_and_stray_closers_end_as_in_latex() {
        let cases = [
            (
                "\\begin{document}\nwith {$a$, c\n\\end{document}\n",
                "[ Para\n    [ Str \"with\"\n    , Space\n    , Span\n        ( \"\" , [] , [] )\n        [ Math InlineMath \"a\"\n        , Str \",\"\n        , Space\n        , Str \"c\"\n        , SoftBreak\n        ]\n    ]\n]\n",
            ),
            (
                "\\begin{quote}\na {b\n\\end{quote}\nc\n",
                "[ BlockQuote\n    [ Para\n        [ Str \"a\"\n        , Space\n        , Span ( \"\" , [] , [] ) [ Str \"b\" , SoftBreak ]\n        ]\n    ]\n, Para [ Str \"c\" ]\n]\n",
            ),
            (
                "\\textit{ a:\n\\begin{itemize}\n\\item x\n\\end{itemize}\n}\nz\n",
                "[ Para [ Emph [ Str \"a:\" ] ]\n, BulletList [ [ Para [ Emph [ Str \"x\" ] ] ] ]\n, Para [ Str \"z\" ]\n]\n",
            ),
            (
                "\\begin{figure}\n\\caption{a\n \n b}\n\\end{figure}\n",
                "[ Figure\n    ( \"\" , [] , [] )\n    (Caption Nothing [ Para [ Str \"a\" ] , Para [ Str \"b\" ] ])\n    []\n]\n",
            ),
            (
                "\\emph{a \\section{S} b}\n",
                "[ Para [ Emph [ Str \"a\" ] ]\n, Header 1 ( \"s\" , [] , [] ) [ Str \"S\" ]\n, Para [ Emph [ Str \"b\" ] ]\n]\n",
            ),
            ("a}b\n", "[ Para [ Str \"ab\" ] ]\n"),
            (
                "\\begin{quote}\na\\end{x}b\n\\end{quote}\nc\n",
                "[ BlockQuote [ Para [ Str \"a\" ] , Para [ Str \"b\" ] ]\n, Para [ Str \"c\" ]\n]\n",
            ),
            (
                "\\begin{document}\n\\begin{quote}\na\n\\end{document}\n",
                "[ BlockQuote [ Para [ Str \"a\" ] ] ]\n",
            ),
            (
                "\\begin{proof}\nabc\n",
                "[ Div\n    ( \"\" , [ \"proof\" ] , [] )\n    [ Para\n        [ Emph [ Str \"Proof.\" ]\n        , Space\n        , Str \"abc\"\n        , Str \"\\160\\9723\"\n        ]\n    ]\n]\n",
            ),
            (
                "a $b\n",
                "[ Para [ Str \"a\" , Space , Math InlineMath \"b\\n\" ] ]\n",
            ),
            (
                "\\foo{abc\n",
                "[ Para [ Span ( \"\" , [] , [] ) [ Str \"abc\" , SoftBreak ] ] ]\n",
            ),
        ];
        for (input, expected) in cases {
            assert_native(input, expected);
        }
        assert_eq!(
            native("\\input{a}\nb\n", &[("a.tex", "\\emph{x")]).as_deref(),
            Ok("[ Para [ Emph [ Str \"x\" , SoftBreak , Str \"b\" ] ] ]\n")
        );
    }

    #[test]
    fn definition_prefixes_are_read_as_in_tex() {
        let cases = [
            ("\\global\\long\\def\\a{x}\\a\n", "[ Para [ Str \"x\" ] ]\n"),
            (
                "{\\global\\protected\\def\\a{x}}\\a\n",
                "[ Para [ Str \"x\" ] ]\n",
            ),
            ("\\global\\foo b\n", "[ Para [ Str \"b\" ] ]\n"),
        ];
        for (input, expected) in cases {
            assert_native(input, expected);
        }
    }

    #[test]
    fn a_definition_reads_on_where_pandoc_stops() {
        for input in ["\\def\\y#1%\n{x#1}\\y{b}\n", "\\def\\y%\n#1{x#1}\\y{b}\n"] {
            assert_native(input, "[ Para [ Str \"xb\" ] ]\n");
        }
        for input in ["a\\def\\y", "a\\def", "a\\let\\y=", "a\\newcommand{\\y"] {
            assert_native(input, "[ Para [ Str \"a\" ] ]\n");
        }
    }

    #[test]
    fn arguments_are_read_as_in_tex() {
        assert_eq!(
            native("a \\input table.tex b\n", &[("table.tex", "T")]).as_deref(),
            Ok("[ Para [ Str \"a\" , Space , Str \"T\" , Space , Str \"b\" ] ]\n")
        );
        assert_native(
            "See \\ref%\n{x}.\n",
            "[ Para\n    [ Str \"See\"\n    , Space\n    , Link\n        ( \"\"\n        , []\n        , [ ( \"reference-type\" , \"ref\" ) , ( \"reference\" , \"x\" ) ]\n        )\n        [ Str \"[x]\" ]\n        ( \"#x\" , \"\" )\n    , Str \".\"\n    ]\n]\n",
        );
        assert_native(
            "\\nocite*\n\\renewcommand{\\m}{M}\\m\n",
            "[ Para [ Str \"M\" ] ]\n",
        );
    }

    #[test]
    fn package_code_that_loops_gives_no_text() {
        let size = ("p.sty", "\\def\\tiny{\\@setfontsize\\tiny\\@vipt{7}}\n");
        assert_eq!(
            native("\\usepackage{p}\nx {\\tiny M} b\n", &[size]).as_deref(),
            Ok(
                "[ Para\n    [ Str \"x\"\n    , Space\n    , Span ( \"\" , [] , [] ) [ Str \"M\" ]\n    , Space\n    , Str \"b\"\n    ]\n]\n"
            )
        );
        let pair = ("q.sty", "\\def\\a{\\b}\\def\\b{\\a}\\a\n");
        assert_eq!(
            native("\\usepackage{q}\nc\n", &[pair]).as_deref(),
            Ok("[ Para [ Str \"c\" ] ]\n")
        );
    }

    #[test]
    fn a_package_macro_takes_its_own_call_as_an_argument() {
        let wrap = ("wrap.sty", "\\newcommand\\wrap[1]{[#1]}\n");
        assert_eq!(
            native("\\usepackage{wrap}\nA \\wrap{a \\wrap{b} c} D\n", &[wrap]).as_deref(),
            Ok(
                "[ Para\n    [ Str \"A\"\n    , Space\n    , Str \"[a\"\n    , Space\n    , Str \"[b]\"\n    , Space\n    , Str \"c]\"\n    , Space\n    , Str \"D\"\n    ]\n]\n"
            )
        );
        let norm = ("mymath.sty", "\\newcommand\\norm[1]{\\lVert #1\\rVert}\n");
        assert_eq!(
            native("\\usepackage{mymath}\n$\\norm{\\norm{x}+y}$\n", &[norm]).as_deref(),
            Ok(
                "[ Para\n    [ Math InlineMath \"\\\\lVert \\\\lVert x\\\\rVert+y\\\\rVert\" ]\n]\n"
            )
        );
    }

    #[test]
    fn an_environment_named_like_a_package_macro_expands() {
        let file = ("loop.sty", "\\def\\x{\\x}\n");
        let environment = "\\newenvironment{x}{[}{]}\n\\begin{x}a\\end{x}\n";
        assert_eq!(
            native(&format!("\\usepackage{{loop}}\n{environment}"), &[file]),
            native(environment, &[])
        );
    }

    #[test]
    fn an_input_file_named_like_a_package_is_not_a_package() {
        let file = ("selfsty.sty", "\\def\\x{\\x}\n");
        assert_eq!(
            native("\\input selfsty.sty \\x\n", &[file]),
            native("\\def\\x{\\x}\\x\n", &[])
        );
        assert!(native("\\def\\x{\\x}\\x\n", &[]).is_err());
    }

    #[test]
    fn glue_registers_are_glue() {
        for input in [
            "a\\vskip\\baselineskip b\n",
            "a\\vskip -\\parskip b\n",
            "a\\hskip\\fill b\n",
        ] {
            assert_native(input, "[ Para [ Str \"ab\" ] ]\n");
        }
    }

    #[test]
    fn counter_commands_with_spaces_in_newenvironment_parse_in_native_mode() {
        assert_native(
            "\\documentclass{article}\n\\newenvironment{b}{\\setcounter {figure} {0}}{\\addtocounter {figure} {1}}\n\\begin{document}\nBefore.\n\\begin{b}\nText.\n\\end{b}\nAfter.\n\\end{document}\n",
            "[ Para [ Str \"Before.\" ]\n, Para\n    [ Span ( \"\" , [] , [] ) [ Str \"0\" ]\n    , SoftBreak\n    , Str \"Text.\"\n    ]\n, Para [ Str \"After.\" ]\n]\n",
        );
    }

    #[test]
    fn unclosed_brace_in_included_file_does_not_swallow_following_body() {
        use weavon_core::shared::stringify_blocks;

        let Reader::Text(reader) = weavon_latex_reader::reader("latex").expect("latex reader")
        else {
            panic!("expected text reader");
        };
        let main = "\\documentclass{article}\n\\begin{document}\nBefore.\n\n\\input{part}\n\nAfter.\n\n\\section{Next}\nMore body text.\n\\end{document}\n";
        let part = "\\abstract{Unclosed abstract text.\n";
        for mode in [CompatMode::Native, CompatMode::Pandoc] {
            let mut host = PureHost::default();
            host.files
                .insert("part.tex".into(), part.as_bytes().to_vec());
            let mut context = Context::new(Box::new(host));
            context.set_compat_mode(mode);
            let mut opts = ReaderOptions::default();
            opts.extensions = FormatSpec::parse("latex").extensions().expect("extensions");
            opts.native_features = mode.is_native();
            let doc = reader
                .read(&Sources::from_text(main), &opts, &mut context)
                .unwrap_or_else(|err| panic!("mode={mode:?} failed: {err}"));
            let text = stringify_blocks(&doc.blocks);
            for expected in [
                "Before.",
                "Unclosed abstract text.",
                "After.",
                "Next",
                "More body text.",
            ] {
                assert!(
                    text.contains(expected),
                    "mode={mode:?} missing {expected:?} in: {text:?}"
                );
            }
        }
    }

    #[test]
    fn endinput_in_included_file_keeps_parent_document() {
        use weavon_core::shared::stringify_blocks;

        let Reader::Text(reader) = weavon_latex_reader::reader("latex").expect("latex reader")
        else {
            panic!("expected text reader");
        };
        let cases = [
            "\\begingroup\n\\def\\x{1}\n\\endinput\nignored tail\n",
            "\\def\\stopinc{\\endinput}\n\\stopinc\nignored tail\n",
        ];
        let main = "\\documentclass{article}\n\\input{defs}\n\\begin{document}\n\\section{Intro}\nBody text after include.\n\\end{document}\n";
        for included in cases {
            for mode in [CompatMode::Native, CompatMode::Pandoc] {
                let mut host = PureHost::default();
                host.files
                    .insert("defs.tex".into(), included.as_bytes().to_vec());
                let mut context = Context::new(Box::new(host));
                context.set_compat_mode(mode);
                let mut opts = ReaderOptions::default();
                opts.extensions = FormatSpec::parse("latex").extensions().expect("extensions");
                opts.native_features = mode.is_native();
                let doc = reader
                    .read(&Sources::from_text(main), &opts, &mut context)
                    .unwrap_or_else(|err| panic!("mode={mode:?} failed: {err}"));
                let text = stringify_blocks(&doc.blocks);
                assert!(text.contains("Intro"), "mode={mode:?} text={text:?}");
                assert!(
                    text.contains("Body text after include."),
                    "mode={mode:?} text={text:?}"
                );
                assert!(
                    !text.contains("ignored tail"),
                    "mode={mode:?} text={text:?}"
                );
            }
        }
    }

    #[test]
    fn substantive_skipped_latex_warns_in_native_mode_only() {
        use weavon_core::Severity;

        let Reader::Text(reader) = weavon_latex_reader::reader("latex").expect("latex reader")
        else {
            panic!("expected text reader");
        };
        let substantive = "\\documentclass{article}\n\\begin{document}\n\\section{Intro}\nOpening paragraph.\n\n\\customsection{This entire section carries real substantive prose that must not vanish without a warning.}\n\\end{document}\n";
        let mut native_ctx = Context::pure();
        native_ctx.set_compat_mode(CompatMode::Native);
        let mut native_opts = ReaderOptions::default();
        native_opts.extensions = FormatSpec::parse("latex").extensions().expect("extensions");
        native_opts.native_features = true;
        reader
            .read(
                &Sources::from_text(substantive),
                &native_opts,
                &mut native_ctx,
            )
            .expect("native read");
        assert!(
            native_ctx.diagnostics().iter().any(|d| {
                d.severity == Severity::Warning
                    && d.code == weavon_latex_reader::CONTENT_SKIPPED_DIAGNOSTIC_CODE
            }),
            "expected W_LATEX_CONTENT_SKIPPED warning, got: {:?}",
            native_ctx.diagnostics()
        );

        let mut compat_ctx = Context::pure();
        compat_ctx.set_compat_mode(CompatMode::Pandoc);
        let mut compat_opts = ReaderOptions::default();
        compat_opts.extensions = FormatSpec::parse("latex").extensions().expect("extensions");
        reader
            .read(
                &Sources::from_text(substantive),
                &compat_opts,
                &mut compat_ctx,
            )
            .expect("compat read");
        assert!(
            compat_ctx
                .diagnostics()
                .iter()
                .all(|d| d.severity != Severity::Warning),
            "compat mode must not emit skipped-content warnings: {:?}",
            compat_ctx.diagnostics()
        );

        for clean in [
            "% only a comment\n",
            "\\documentclass{article}\n% preamble comment\n\\begin{document}\n% empty body\n\\end{document}\n",
            "\\documentclass{article}\n\\begin{document}\n\\noindent\\tightlist Hello \\customflag{} world.\n\\end{document}\n",
        ] {
            let mut ctx = Context::pure();
            ctx.set_compat_mode(CompatMode::Native);
            reader
                .read(&Sources::from_text(clean), &native_opts, &mut ctx)
                .expect("clean read");
            assert!(
                ctx.diagnostics()
                    .iter()
                    .all(|d| d.severity != Severity::Warning),
                "unexpected warning on {clean:?}: {:?}",
                ctx.diagnostics()
            );
        }
    }
}

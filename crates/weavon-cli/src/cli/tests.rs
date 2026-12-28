use super::*;

#[test]
fn integers_follow_haskell_read() {
    // Each value is the result of `--shift-heading-level-by` in <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->.
    let cases: [(&str, Option<i64>); 26] = [
        (" 12 ", Some(12)),
        ("-3", Some(-3)),
        ("0x2", Some(2)),
        ("0X1F", Some(31)),
        ("0o2", Some(2)),
        ("0O17", Some(15)),
        ("(2)", Some(2)),
        ("((2))", Some(2)),
        ("( 2 )", Some(2)),
        ("(-2)", Some(-2)),
        ("- 2", Some(-2)),
        ("\t2\n", Some(2)),
        ("007", Some(7)),
        ("18446744073709551617", Some(1)),
        ("-18446744073709551615", Some(1)),
        ("999999999999999999999999", Some(2003764205206896639)),
        ("9223372036854775808", Some(i64::MIN)),
        ("-(2)", None),
        ("--2", None),
        ("+3", None),
        ("0b1", None),
        ("1.5", None),
        ("1e3", None),
        ("0x", None),
        ("(2", None),
        ("2 3", None),
    ];
    for (text, value) in cases {
        assert_eq!(read_int(text), value, "{text:?}");
    }
    assert_eq!(read_int(""), None);
    assert_eq!(read_int("-"), None);
    assert_eq!(read_int("2)"), None);
}

#[test]
fn metadata_values_are_booleans_or_strings() {
    assert_eq!(split_key_value("a=b:c"), ("a", Some("b:c")));
    assert_eq!(split_key_value("a:b=c"), ("a", Some("b=c")));
    assert_eq!(split_key_value("a"), ("a", None));
    assert_eq!(metadata_value(None), MetaValue::MetaBool(true));
    assert_eq!(metadata_value(Some("True")), MetaValue::MetaBool(true));
    assert_eq!(metadata_value(Some("FALSE")), MetaValue::MetaBool(false));
    assert_eq!(
        metadata_value(Some("yes")),
        MetaValue::MetaString("yes".into())
    );
}

#[test]
fn math_methods_take_an_optional_url() {
    assert_eq!(
        math_method("mathjax:u").ok(),
        Some(HtmlMathMethod::MathJax("u".into()))
    );
    // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> rejects `PLAIN` and `MathML`.
    assert!(math_method("MathML").is_err());
    assert!(math_method("PLAIN").is_err());
    assert_eq!(
        math_method("x").unwrap_err().to_string(),
        "Unknown math-method 'x'.  Expected one of: plain, mathml, webtex, mathjax, katex, gladtex."
    );
}

struct Recorder {
    warnings: Vec<String>,
}

impl Environment for Recorder {
    fn warn(&mut self, text: &str) {
        self.warnings.push(text.to_owned());
    }
    fn apply_defaults(&mut self, settings: &mut Settings, name: &str) -> weavon::Result<()> {
        settings.from = Some(name.to_owned());
        Ok(())
    }
}

fn run(opt: Opt, value: Option<&str>) -> (weavon::Result<Step>, Settings, Vec<String>) {
    let mut settings = Settings::default();
    let mut env = Recorder {
        warnings: Vec::new(),
    };
    let action = Action {
        opt,
        value: value.map(str::to_owned),
    };
    let step = apply(&mut settings, &action, &mut env);
    (step, settings, env.warnings)
}

fn error(opt: Opt, value: &str) -> String {
    match run(opt, Some(value)).0 {
        Err(error) => {
            assert_eq!(error.exit_code(), 6, "{opt:?}");
            error.to_string()
        }
        Ok(step) => panic!("{opt:?}={value} gave {step:?}"),
    }
}

#[test]
fn every_option_accepts_a_valid_value() {
    let valid: &[(Opt, Option<&str>)] = &[
        (Opt::From, Some("json")),
        (Opt::To, Some("json")),
        (Opt::Output, Some("o")),
        (Opt::DataDir, Some("d")),
        (Opt::Metadata, Some("a=b")),
        (Opt::MetadataFile, Some("m")),
        (Opt::Defaults, Some("d")),
        (Opt::FileScope, None),
        (Opt::Sandbox, Some("true")),
        (Opt::Standalone, None),
        (Opt::Template, Some("t")),
        (Opt::Variable, Some("a")),
        (Opt::VariableJson, Some("a:[1]")),
        (Opt::Wrap, Some("none")),
        (Opt::Ascii, None),
        (Opt::Toc, None),
        (Opt::TocDepth, Some("2")),
        (Opt::Lof, None),
        (Opt::Lot, None),
        (Opt::NumberSections, None),
        (Opt::NumberOffset, Some("1,2")),
        (Opt::TopLevelDivision, Some("part")),
        (Opt::ExtractMedia, Some("m")),
        (Opt::ResourcePath, Some("a:b")),
        (Opt::IncludeInHeader, Some("h")),
        (Opt::IncludeBeforeBody, Some("b")),
        (Opt::IncludeAfterBody, Some("a")),
        (Opt::NoHighlight, None),
        (Opt::HighlightStyle, Some("kate")),
        (Opt::SyntaxDefinition, Some("x.xml")),
        (Opt::SyntaxHighlighting, Some("none")),
        (Opt::Dpi, Some("300")),
        (Opt::Eol, Some("CRLF")),
        (Opt::Columns, Some("60")),
        (Opt::PreserveTabs, None),
        (Opt::TabStop, Some("8")),
        (Opt::PdfEngine, Some("/bin/typst")),
        (Opt::PdfEngineOpt, Some("-x")),
        (Opt::ReferenceDoc, Some("r")),
        (Opt::SelfContained, None),
        (Opt::EmbedResources, None),
        (Opt::LinkImages, None),
        (Opt::RequestHeader, Some("A: b")),
        (Opt::NoCheckCertificate, None),
        (Opt::Abbreviations, Some("a")),
        (Opt::TypstInput, Some("k=v")),
        (Opt::IndentedCodeClasses, Some("a, b")),
        (Opt::DefaultImageExtension, Some(".png")),
        (Opt::Filter, Some("f")),
        (Opt::LuaFilter, Some("f.lua")),
        (Opt::ShiftHeadingLevelBy, Some("-1")),
        (Opt::BaseHeaderLevel, Some("2")),
        (Opt::TrackChanges, Some("all")),
        (Opt::StripComments, None),
        (Opt::ReferenceLinks, None),
        (Opt::ReferenceLocation, Some("block")),
        (Opt::FigureCaptionPosition, Some("above")),
        (Opt::TableCaptionPosition, Some("below")),
        (Opt::MarkdownHeadings, Some("setext")),
        (Opt::ListTables, None),
        (Opt::Listings, None),
        (Opt::Incremental, None),
        (Opt::SlideLevel, Some("0")),
        (Opt::SectionDivs, None),
        (Opt::HtmlQTags, None),
        (Opt::EmailObfuscation, Some("javascript")),
        (Opt::IdPrefix, Some("p")),
        (Opt::TitlePrefix, Some("t")),
        (Opt::Css, Some("c")),
        (Opt::EpubSubdirectory, Some("E")),
        (Opt::EpubCoverImage, Some("c")),
        (Opt::EpubTitlePage, Some("false")),
        (Opt::EpubMetadata, Some("m")),
        (Opt::EpubEmbedFont, Some("f")),
        (Opt::SplitLevel, Some("6")),
        (Opt::ChunkTemplate, Some("%i")),
        (Opt::EpubChapterLevel, Some("2")),
        (Opt::IpynbOutput, Some("none")),
        (Opt::Citeproc, None),
        (Opt::Bibliography, Some("b")),
        (Opt::Csl, Some("c")),
        (Opt::CitationAbbreviations, Some("a")),
        (Opt::Natbib, None),
        (Opt::Biblatex, None),
        (Opt::MathMethod, Some("katex:u")),
        (Opt::Mathml, None),
        (Opt::Webtex, Some("u")),
        (Opt::Mathjax, None),
        (Opt::Katex, None),
        (Opt::Gladtex, None),
        (Opt::Trace, None),
        (Opt::DumpArgs, None),
        (Opt::IgnoreArgs, None),
        (Opt::Verbose, None),
        (Opt::Quiet, None),
        (Opt::FailIfWarnings, None),
        (Opt::Log, Some("l")),
    ];
    for (opt, value) in valid {
        let (step, _, _) = run(*opt, *value);
        assert_eq!(step, Ok(Step::Continue), "{opt:?}");
    }
    let (_, s, warnings) = run(Opt::SelfContained, None);
    assert!(s.is_standalone() && s.embed_resources && !s.standalone);
    assert_eq!(
        warnings,
        ["[WARNING] Deprecated: --self-contained. Use --embed-resources --standalone instead.\n"]
    );
    assert_eq!(
        run(Opt::BaseHeaderLevel, Some("3"))
            .1
            .shift_heading_level_by,
        2
    );
    assert_eq!(run(Opt::NumberOffset, Some("1,2")).1.number_offset, [1, 2]);
    assert!(run(Opt::NumberOffset, Some(" ")).1.number_offset.is_empty());
    assert_eq!(
        run(Opt::NumberOffset, Some("0x1,(2),- 3")).1.number_offset,
        [1, 2, -3]
    );
    assert_eq!(
        run(Opt::ResourcePath, Some("proj")).1.resource_path,
        ["proj", "."]
    );
    assert_eq!(
        run(Opt::IndentedCodeClasses, Some("a, b"))
            .1
            .indented_code_classes,
        ["a", "b"]
    );
    assert_eq!(
        run(Opt::RequestHeader, Some("A: b")).1.request_headers,
        [("A".to_owned(), "b".to_owned())]
    );
    assert!(run(Opt::TitlePrefix, Some("t")).1.standalone);
    assert!(run(Opt::IncludeInHeader, Some("h")).1.is_standalone());
    assert_eq!(run(Opt::Listings, None).1.syntax_highlighting, "idiomatic");
    assert_eq!(
        run(Opt::Listings, Some("false")).1.syntax_highlighting,
        "default"
    );
    assert_eq!(run(Opt::Quiet, None).1.verbosity, Verbosity::Error);
    assert_eq!(run(Opt::Defaults, Some("x")).1.from.as_deref(), Some("x"));
}

#[test]
fn invalid_values_give_the_pandoc_messages() {
    assert_eq!(
        error(Opt::Toc, "yes"),
        "Argument of --toc/--table-of-contents must be either true or false"
    );
    assert_eq!(
        error(Opt::TocDepth, "7"),
        "Argument of --toc-depth must be a number 1-6"
    );
    assert_eq!(
        error(Opt::Columns, "0"),
        "Argument of --columns must be a number greater than 0"
    );
    assert_eq!(
        error(Opt::Dpi, "x"),
        "Argument of --dpi must be a number greater than 0"
    );
    assert_eq!(
        error(Opt::TabStop, "-2"),
        "Argument of --tab-stop must be a number greater than 0"
    );
    assert_eq!(
        error(Opt::Wrap, "Auto"),
        "--wrap must be auto, none, or preserve"
    );
    assert_eq!(
        error(Opt::Eol, "x"),
        "Argument of --eol must be crlf, lf, or native"
    );
    assert_eq!(
        error(Opt::NumberOffset, "1,,2"),
        "could not parse argument of --number-offset"
    );
    assert_eq!(
        error(Opt::TopLevelDivision, "x"),
        "Argument of --top-level division must be section,  chapter, part, or default"
    );
    assert_eq!(
        error(Opt::ShiftHeadingLevelBy, "1.5"),
        "Argument of --shift-heading-level-by must be an integer"
    );
    assert_eq!(
        error(Opt::BaseHeaderLevel, "6"),
        "Argument of --base-header-level must be 1-5"
    );
    assert_eq!(
        error(Opt::TrackChanges, "x"),
        "Argument of --track-changes must be accept, reject, or all"
    );
    assert_eq!(
        error(Opt::ReferenceLocation, "page"),
        "Argument of --reference-location must be block, section, or document"
    );
    assert_eq!(
        error(Opt::TableCaptionPosition, "x"),
        "Argument of --table-caption-position must be above or below"
    );
    assert_eq!(
        error(Opt::MarkdownHeadings, "x"),
        "Argument of --markdown-headings must be setext or atx"
    );
    assert_eq!(
        error(Opt::SlideLevel, "7"),
        "Argument of --slide-level must be a number between 0 and 6"
    );
    assert_eq!(
        error(Opt::EmailObfuscation, "x"),
        "Argument of --email-obfuscation must be references, javascript, or none"
    );
    assert_eq!(
        error(Opt::SplitLevel, "0"),
        "Argument of --split-level must be a number between 1 and 6"
    );
    assert_eq!(
        error(Opt::EpubChapterLevel, "x"),
        "Argument of --epub-chapter-level must be a number between 1 and 6"
    );
    assert_eq!(
        error(Opt::IpynbOutput, "x"),
        "Argument of --ipynb-output must be all, none, or best"
    );
    assert_eq!(
        error(Opt::Completion, "x"),
        "Unknown completion shell 'x'.  Expected one of: bash, zsh, fish."
    );
    // The conversion checks the style, after all options and defaults files.
    assert_eq!(
        run(Opt::SyntaxHighlighting, Some("x")).0,
        Ok(Step::Continue)
    );
    assert!(
        error(Opt::PdfEngine, "x")
            .starts_with("Argument of --pdf-engine must be one of\n\tweasyprint\n")
    );
    for (value, message) in [
        (
            "{bad",
            r#"Unexpected "bad", expecting record key literal or }"#,
        ),
        (r#"{"a":}"#, r#"Unexpected "}", expecting JSON value"#),
        ("tru", r#"Unexpected "tru", expecting JSON value"#),
        (
            "\"x",
            "Unexpected end-of-input while parsing string literal",
        ),
        ("[1 2]", r#"Unexpected "2]", expecting , or ]"#),
        (r#"{"a" 1}"#, r#"Unexpected "1}", expecting :"#),
        ("01", "Number literal with leading zero"),
        ("[1,", "Unexpected end-of-input, expecting JSON value"),
    ] {
        assert_eq!(
            error(Opt::VariableJson, &format!("a:{value}")),
            format!("Could not parse '{value}' as JSON:\n{message}")
        );
    }
    assert_eq!(
        error(Opt::Standalone, "x"),
        "Argument of --standalone/-s must be either true or false"
    );
}

#[test]
fn each_enumerated_value_selects_its_variant() {
    let s = |opt, value: &str| {
        let (step, settings, _) = run(opt, Some(value));
        assert_eq!(step, Ok(Step::Continue), "{opt:?}={value}");
        settings
    };
    assert_eq!(math_method("plain").ok(), Some(HtmlMathMethod::PlainMath));
    assert_eq!(math_method("gladtex").ok(), Some(HtmlMathMethod::GladTex));
    // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->: `--math-method=webtex` uses the codecogs service,
    // `--math-method=katex:` the empty URL.
    assert_eq!(
        math_method("webtex").ok(),
        Some(HtmlMathMethod::WebTex(
            "https://latex.codecogs.com/png.latex?".into()
        ))
    );
    assert_eq!(
        math_method("katex:").ok(),
        Some(HtmlMathMethod::KaTex(Default::default()))
    );
    assert_eq!(s(Opt::Wrap, "auto").wrap, WrapOption::WrapAuto);
    assert_eq!(s(Opt::Wrap, "none").wrap, WrapOption::WrapNone);
    assert_eq!(s(Opt::Wrap, "preserve").wrap, WrapOption::WrapPreserve);
    for (value, division) in [
        ("section", TopLevelDivision::TopLevelSection),
        ("chapter", TopLevelDivision::TopLevelChapter),
        ("part", TopLevelDivision::TopLevelPart),
        ("default", TopLevelDivision::TopLevelDefault),
    ] {
        assert_eq!(s(Opt::TopLevelDivision, value).top_level_division, division);
    }
    for (value, eol) in [
        ("crlf", Eol::Crlf),
        ("lf", Eol::Lf),
        ("native", Eol::Native),
    ] {
        assert_eq!(s(Opt::Eol, value).eol, eol);
    }
    for (value, changes) in [
        ("accept", TrackChanges::AcceptChanges),
        ("reject", TrackChanges::RejectChanges),
        ("all", TrackChanges::AllChanges),
    ] {
        assert_eq!(s(Opt::TrackChanges, value).track_changes, changes);
    }
    for (value, location) in [
        ("block", ReferenceLocation::EndOfBlock),
        ("section", ReferenceLocation::EndOfSection),
        ("document", ReferenceLocation::EndOfDocument),
    ] {
        assert_eq!(
            s(Opt::ReferenceLocation, value).reference_location,
            location
        );
    }
    assert_eq!(
        s(Opt::FigureCaptionPosition, "above").figure_caption_position,
        CaptionPosition::CaptionAbove
    );
    assert_eq!(
        s(Opt::FigureCaptionPosition, "below").figure_caption_position,
        CaptionPosition::CaptionBelow
    );
    assert_eq!(
        s(Opt::TableCaptionPosition, "above").table_caption_position,
        CaptionPosition::CaptionAbove
    );
    assert!(s(Opt::MarkdownHeadings, "setext").setext_headings);
    assert!(!s(Opt::MarkdownHeadings, "atx").setext_headings);
    for (value, method) in [
        ("references", ObfuscationMethod::ReferenceObfuscation),
        ("javascript", ObfuscationMethod::JavascriptObfuscation),
        ("none", ObfuscationMethod::NoObfuscation),
    ] {
        assert_eq!(s(Opt::EmailObfuscation, value).email_obfuscation, method);
    }
    for (value, output) in [
        ("all", IpynbOutput::All),
        ("none", IpynbOutput::None),
        ("best", IpynbOutput::Best),
    ] {
        assert_eq!(s(Opt::IpynbOutput, value).ipynb_output, output);
    }
    assert_eq!(s(Opt::Natbib, "").cite_method, CiteMethod::Natbib);
    assert_eq!(run(Opt::Biblatex, None).1.cite_method, CiteMethod::Biblatex);
    assert_eq!(
        run(Opt::Mathml, None).1.html_math_method,
        HtmlMathMethod::MathMl
    );
    // <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->: `--mathjax` gives the default script, `--katex=` an empty one.
    assert_eq!(
        run(Opt::Mathjax, None).1.html_math_method,
        HtmlMathMethod::MathJax("https://cdn.jsdelivr.net/npm/mathjax@4/tex-chtml.js".into())
    );
    assert_eq!(
        run(Opt::Katex, Some("")).1.html_math_method,
        HtmlMathMethod::KaTex(Default::default())
    );
    assert_eq!(
        run(Opt::Gladtex, None).1.html_math_method,
        HtmlMathMethod::GladTex
    );
    assert_eq!(
        run(Opt::Katex, Some("u")).1.html_math_method,
        HtmlMathMethod::KaTex("u".into())
    );
    assert_eq!(
        run(Opt::Mathjax, Some("u")).1.html_math_method,
        HtmlMathMethod::MathJax("u".into())
    );
    assert_eq!(
        run(Opt::Webtex, Some("u")).1.html_math_method,
        HtmlMathMethod::WebTex("u".into())
    );
    assert_eq!(run(Opt::Verbose, None).1.verbosity, Verbosity::Info);
    assert_eq!(s(Opt::TocDepth, "6").toc_depth, 6);
    assert_eq!(s(Opt::SlideLevel, "6").slide_level, Some(6));
    assert_eq!(s(Opt::SplitLevel, "1").split_level, 1);
    assert_eq!(s(Opt::BaseHeaderLevel, "1").shift_heading_level_by, 0);
    assert_eq!(s(Opt::Columns, "1").columns, 1);
    assert!(!s(Opt::Toc, "FALSE").toc);
}

#[test]
fn information_commands_stop_the_options() {
    let cases = [
        (Opt::Help, None, InfoCommand::Help),
        (Opt::Version, None, InfoCommand::Version),
        (Opt::ListInputFormats, None, InfoCommand::ListInputFormats),
        (Opt::ListOutputFormats, None, InfoCommand::ListOutputFormats),
        (
            Opt::ListExtensions,
            Some("json"),
            InfoCommand::ListExtensions(Some("json".to_owned())),
        ),
        (
            Opt::ListHighlightLanguages,
            None,
            InfoCommand::ListHighlightLanguages,
        ),
        (
            Opt::ListHighlightStyles,
            None,
            InfoCommand::ListHighlightStyles,
        ),
        (
            Opt::Completion,
            Some("bash"),
            InfoCommand::Completion(Shell::Bash),
        ),
        (
            Opt::Completion,
            Some("zsh"),
            InfoCommand::Completion(Shell::Zsh),
        ),
        (
            Opt::Completion,
            Some("fish"),
            InfoCommand::Completion(Shell::Fish),
        ),
        (
            Opt::BashCompletion,
            None,
            InfoCommand::Completion(Shell::Bash),
        ),
        (
            Opt::PrintDefaultTemplate,
            Some("html"),
            InfoCommand::PrintDefaultTemplate("html".to_owned()),
        ),
        (
            Opt::PrintDefaultDataFile,
            Some("x"),
            InfoCommand::PrintDefaultDataFile("x".to_owned()),
        ),
        (
            Opt::PrintHighlightStyle,
            Some("kate"),
            InfoCommand::PrintHighlightStyle("kate".to_owned()),
        ),
    ];
    for (opt, value, command) in cases {
        assert_eq!(run(opt, value).0, Ok(Step::Info(command)));
    }
}

#[test]
fn lua_filters_are_known_by_the_extension() {
    assert_eq!(filter_for("a.LUA"), Filter::Json("a.LUA".to_owned()));
    assert_eq!(filter_for("a.lua"), Filter::Lua("a.lua".to_owned()));
    assert_eq!(filter_for("a.py"), Filter::Json("a.py".to_owned()));
}

#[test]
fn variable_json_sorts_keys_and_keeps_the_first_value() {
    let value = parse_json(r#"{"z":0,"a":{"z":true,"b":"first","b":"second"},"z":1}"#).unwrap();
    assert_eq!(
        value,
        VarJson::Object(vec![
            (
                "a".into(),
                VarJson::Object(vec![
                    ("b".into(), VarJson::String("first".into())),
                    ("z".into(), VarJson::Bool(true)),
                ])
            ),
            ("z".into(), VarJson::Number("0".into()))
        ])
    );
}

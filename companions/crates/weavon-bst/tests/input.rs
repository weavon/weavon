use weavon_bst::*;

fn fuel() -> Fuel {
    Fuel::new(1 << 20, 1 << 20, 32)
}

#[test]
fn includes_preserve_first_occurrence_and_case() -> Result<()> {
    let a = parse_aux_with(
        r"\relax
\citation{B,a,b}\@input{part.aux}\bibstyle{plain}\bibdata{a,b}",
        &[
            ("part.aux", r"\citation{A,c,*}\@input{last}"),
            ("last", r"\citation{x}%\citation{z}"),
        ],
        &mut fuel(),
    )?;
    assert_eq!(&*a.citations, ["B", "a", "c", "*", "x"]);
    assert_eq!(&*a.databases, ["a", "b"]);
    assert_eq!(a.style.as_deref(), Some("plain"));
    Ok(())
}

#[test]
fn malformed_and_recursive_inputs() {
    for s in [
        r"\citation{a,,c}",
        r"\bibstyle{}",
        r"\citation{x",
        r"\bibdata{a b}",
    ] {
        assert!(matches!(parse_aux(s, &mut fuel()), Err(Error::Aux(_))));
    }
    let mut f = fuel();
    let input = r"\@input{one}";
    assert!(matches!(parse_aux(input, &mut f), Err(Error::MissingInput)));
    assert!(matches!(
        parse_aux_with(input, &[("one", input)], &mut f),
        Err(Error::InputCycle)
    ));
    assert_eq!(f.depth(), 0);
    assert!(matches!(
        parse_aux_with(input, &[("one", "")], &mut Fuel::new(1000, 1000, 1)),
        Err(Error::Budget(BudgetError::DepthExceeded))
    ));
}

#[test]
fn database_syntax_and_expansion() -> Result<()> {
    let db = parse_bib(
        r#"ignored @COMMENT{ @article{fake} }
      @STRING(x = "Te" # {st}) @preamble{"one"} @PREAMBLE({two})
      @Article(Ab.C, TITLE=X # " {\"E} {a {b}}", YEAR=2024,)
      @book{b,title={  A
        B  }} "#,
        &mut fuel(),
    )?;
    assert_eq!(db.preamble, "onetwo");
    assert_eq!(db.entries().len(), 3);
    assert_eq!(db.entries()[0].key, "fake");
    let e = &db.entries()[1];
    assert_eq!(e.key, "Ab.C");
    assert_eq!(e.kind, "article");
    assert_eq!(e.field("TiTlE"), Some(r#"Test {\"E} {a {b}}"#));
    assert_eq!(e.field("year"), Some("2024"));
    assert_eq!(db.entries()[2].field("title"), Some("A B"));
    Ok(())
}

#[test]
fn rejects_bad_databases_and_releases_depth() {
    let mut f = fuel();
    for s in [
        "@article{a, title={hi}",
        r#"@misc{x,title="A \"quoted\" word"}"#,
        "@string{1st=2024}",
        "@misc{,}",
        "@misc(a,title=\"unterminated)",
        "@string{x=12z}",
        "@misc{a,year=}",
    ] {
        assert!(matches!(parse_bib(s, &mut f), Err(Error::Bib(_))), "{s}");
        assert_eq!(f.depth(), 0);
    }
    assert!(matches!(
        parse_bib("@a{A}@b{a}", &mut f),
        Err(Error::DuplicateKey(_))
    ));
    assert!(matches!(
        parse_bib("@a{x,t={{{x}}}}", &mut Fuel::new(1000, 1000, 1)),
        Err(Error::Budget(BudgetError::DepthExceeded))
    ));
    assert!(matches!(
        parse_bib("@a{x,t={hi}}", &mut Fuel::new(1, 1000, 32)),
        Err(Error::Budget(BudgetError::BytesExhausted))
    ));
}

#[test]
fn braced_quotes_and_parentheses_in_keys() -> Result<()> {
    let db = parse_bib(
        r#"@misc{Ref(2), title="A {\"quoted\"} word and {\"o}"}"#,
        &mut fuel(),
    )?;
    assert_eq!(db.entries()[0].key, "Ref(2)");
    assert_eq!(
        db.entries()[0].field("title"),
        Some(r#"A {\"quoted\"} word and {\"o}"#)
    );
    Ok(())
}

#[test]
fn visible_parent_in_an_existing_scope() -> Result<()> {
    let mut f = fuel();
    f.enter()?;
    let aux = parse_aux(r"\citation{*}", &mut f)?;
    let p = BstProgram::parse(
        r#"ENTRY{year}{}{} READ FUNCTION{show}{crossref missing$ 'skip$ {crossref write$ newline$} if$} ITERATE{show}"#,
        &mut f,
    )?;
    let output = BstVm::new(&p).run(&aux, "@misc{c,crossref={p}} @misc{p,year=2023}", &mut f)?;
    assert_eq!(output.bbl, "p\n");
    assert_eq!(f.depth(), 1);
    Ok(())
}

#[test]
fn directives_start_a_line_or_follow_an_aux_directive() -> Result<()> {
    let a = parse_aux(
        "\\@writefile{toc}{\\@input{absent}}\n \\citation{ignored}\n\\relax\\citation{ignored}\n\\citation{a} text \\citation{bad}\n\\citation{b}\\bibstyle{plain}\\bibdata{d}\n",
        &mut fuel(),
    )?;
    assert_eq!(&*a.citations, ["a", "b"]);
    assert_eq!(a.style.as_deref(), Some("plain"));
    assert_eq!(&*a.databases, ["d"]);
    Ok(())
}

#[test]
fn duplicate_field_and_undefined_macro_warnings_survive_database_reuse() -> Result<()> {
    let mut f = fuel();
    let p = BstProgram::parse(
        "ENTRY {title} {} {} FUNCTION {row} {cite$ top$ title top$} READ ITERATE {row}",
        &mut f,
    )?;
    let db = p.parse_bib(
        r#"@misc{z,title=unknown # "First",TITLE="Second"} @misc{k,title="Last"}"#,
        &mut f,
    )?;
    for (cites, key) in [
        (r"\citation{*,Z,missing}", "Z"),
        (r"\citation{z,*,missing}", "z"),
    ] {
        let aux = parse_aux(cites, &mut f)?;
        let out = BstVm::new(&p).run_parsed(&aux, &db, &mut f)?;
        assert_eq!(&*out.log, [key, "First", "k", "Last"]);
        assert_eq!(
            &*out.warnings,
            [
                "Undefined string macro unknown",
                "Duplicate field title in z",
                "Missing citation missing"
            ]
        );
    }
    Ok(())
}

#[test]
fn first_database_entry_wins_without_reordering_the_rest() -> Result<()> {
    let mut f = Fuel::new(4 << 20, 4 << 20, 128);
    let aux = parse_aux(
        r"\citation{*,B}\bibstyle{unsrt}\bibdata{first,second}",
        &mut f,
    )?;
    let result = aux.render(&[
        ("first", "@misc{z,title={Local}} @misc{a,title={Alpha}}"),
        ("second", "@misc{z,title={Shared}} @misc{b,title={Beta}} @misc{A,title={Other}} @misc{z,title={Last}}")
    ], &mut f)?;
    assert_eq!(result.entries, 3);
    assert_eq!(
        &*result.warnings,
        [
            "Duplicate entry z",
            "Duplicate entry A",
            "Duplicate entry z"
        ]
    );
    assert_eq!(
        result.bbl,
        "\\begin{thebibliography}{1}\n\n\\bibitem{z}\nLocal.\n\n\\bibitem{a}\nAlpha.\n\n\\bibitem{B}\nBeta.\n\n\\end{thebibliography}\n"
    );
    Ok(())
}

#[test]
fn repeated_keys_keep_the_first_value_for_direct_lookup() -> Result<()> {
    let mut f = fuel();
    let db = parse_bib(
        "@misc{z,title={Z}} @misc{z,title={Other}} @misc{x,title={X}} @misc{a,title={A}} @misc{x,title={Ignored}}",
        &mut f,
    )?;
    let aux = parse_aux(r"\citation{a,z,x}", &mut f)?;
    let p = BstProgram::parse(
        "ENTRY {title} {} {} FUNCTION {row} {title top$} READ ITERATE {row}",
        &mut f,
    )?;
    let out = BstVm::new(&p).run_parsed(&aux, &db, &mut f)?;
    assert_eq!(&*out.log, ["A", "Z", "X"]);
    assert_eq!(&*out.warnings, ["Duplicate entry z", "Duplicate entry x"]);
    Ok(())
}

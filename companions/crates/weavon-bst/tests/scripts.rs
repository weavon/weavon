use weavon_bst::*;

fn eval(style: &str, bib: &str, cites: &str, f: &mut Fuel) -> Result<Output> {
    let p = BstProgram::parse(style, f)?;
    let a = parse_aux(&format!("\\citation{{{cites}}}"), f)?;
    BstVm::new(&p).run(&a, bib, f)
}

fn execute(body: &str) -> Result<Output> {
    eval(
        &format!(
            "ENTRY {{title}} {{}} {{}} READ FUNCTION {{probe}} {{ {body} }} EXECUTE {{probe}}"
        ),
        "",
        "*",
        &mut Fuel::new(1 << 20, 1 << 20, 100),
    )
}

#[test]
fn control_flow_arithmetic_comparisons_and_log() -> Result<()> {
    let out = eval(
        r#"ENTRY {} {} {} INTEGERS {n} STRINGS {s}
        FUNCTION {positive} { n #0 > }
        FUNCTION {tick} { n int.to.str$ write$ n #1 - 'n := }
        FUNCTION {main} {
          #2 #1 + 'n := 'positive 'tick while$
          n #1 < { "ok" } { "bad" } if$ 's :=
          s "ok" = 'skip$ { "wrong" warning$ } if$
          "info" warning$ #1 #2 swap$ top$ quote$ duplicate$ pop$ stack$
          "A" chr.to.int$ #1 + int.to.chr$ s * add.period$ write$ newline$
        } READ EXECUTE {main}"#,
        "",
        "*",
        &mut Fuel::new(1 << 20, 1 << 20, 64),
    )?;
    assert_eq!(out.bbl, "321Bok.\n");
    assert_eq!(&*out.log, ["1", "\"", "2"]);
    assert_eq!(&*out.warnings, ["info"]);
    Ok(())
}

#[test]
fn custom_author_year_dispatch_and_macros() -> Result<()> {
    let style = r#"ENTRY {author year title note} {} {}
        MACRO {event} {"ACME"}
        FUNCTION {article} {
          "\bibitem[" write$ author #1 "{vv~}{ll}" format.name$ write$
          "(" year * ")]{" * cite$ * "}" * write$ newline$
          type$ ": " * title * add.period$ write$
          note missing$ 'skip$ { note write$ } if$ newline$
        }
        FUNCTION {default.type} { type$ empty$ { "other" write$ newline$ } 'skip$ if$ }
        READ FUNCTION {start} { preamble$ write$ newline$ }
        EXECUTE {start} ITERATE {call.type$}"#;
    let out = eval(
        style,
        r#"@preamble{"P"} @preamble{event} @ARTICLE{Case,author="Jean de Witt",year=2010,title=event # { One}} @unknown{x}"#,
        "case,*",
        &mut Fuel::new(1 << 20, 1 << 20, 64),
    )?;
    assert_eq!(
        out.bbl,
        "PACME\n\\bibitem[de~Witt(2010)]{case}\narticle: ACME One.\nother\n"
    );
    Ok(())
}

#[test]
fn custom_reverse_chronology_stable_sorts_and_entry_variables() -> Result<()> {
    let out = eval(
        r#"ENTRY {year} {counter} {saved}
       FUNCTION {key} { year 'sort.key$ := cite$ 'saved := #42 'counter := }
       FUNCTION {emit} { counter #42 = { saved write$ } 'skip$ if$ }
       FUNCTION {again} { "" 'sort.key$ := }
       READ ITERATE {key} SORT ITERATE {again} SORT REVERSE {emit}
       EXECUTE {newline$} ITERATE {emit} EXECUTE {newline$}"#,
        "@misc{a,year=2000}@misc{b,year=2022}@misc{c,year=1998}@misc{d,year=2000}",
        "d,*,a",
        &mut Fuel::new(1 << 20, 1 << 20, 64),
    )?;
    assert_eq!(out.bbl, "badc\ncdab\n");
    Ok(())
}

#[test]
fn inherits_fields_and_appends_parent_only_at_threshold() -> Result<()> {
    let mut f = Fuel::new(1 << 20, 1 << 20, 64);
    let p = BstProgram::parse(
        r#"ENTRY {year publisher} {} {}
      FUNCTION {out} {cite$ ":" * year * "/" * publisher * write$
        crossref missing$ 'skip$ { "=" crossref * write$ } if$ newline$}
      READ ITERATE {out}"#,
        &mut f,
    )?;
    let mut vm = BstVm::new(&p);
    let bib =
        "@misc{a,crossref={P}}@misc{b,crossref={p},year=2000}@book{P,year=1999,publisher={Club}}";
    let a = parse_aux(r"\citation{b,a}", &mut f)?;
    assert_eq!(
        vm.run(&a, bib, &mut f)?.bbl,
        "b:2000/Club=P\na:1999/Club=P\nP:1999/Club\n"
    );
    vm.min_crossrefs = 3;
    assert_eq!(vm.run(&a, bib, &mut f)?.bbl, "b:2000/Club\na:1999/Club\n");
    vm.min_crossrefs = 1;
    let single = parse_aux(r"\citation{a}", &mut f)?;
    assert_eq!(
        vm.run(&single, bib, &mut f)?.bbl,
        "a:1999/Club=P\nP:1999/Club\n"
    );
    assert!(matches!(
        vm.run(&a, "@x{a,crossref={b}}@y{b,crossref={a}}", &mut f),
        Err(Error::CrossrefCycle)
    ));
    Ok(())
}

#[test]
fn names_split_only_at_top_level_and_format_all_three_forms() -> Result<()> {
    let out = execute(
        r#"
      "Alice Wang AND {Lab and Co} and others" num.names$ top$
      "Alice Wang AND {Lab and Co} and others" #2 "{ll}" format.name$ top$
      "Alice Wang AND {Lab and Co} and others" #3 "{ll}" format.name$ top$
      "Jean-Pierre van der Waals" #1 "{f.~}{vv~}{ll}{, jj}" format.name$ top$
      "de la Cruz, Juana" #1 "{ff~}{vv~}{ll}" format.name$ top$
      "von B, Jr, H A" #1 "{ff~}{vv~}{ll}{, jj}" format.name$ top$
      "Charles Louis Xavier Joseph de la Vall{\'e}e Poussin" #1 "{vv~}{ll}{, jj}{, f.}" format.name$ top$
      "Jean {\aa}ke De La" #1 "{v{}}{l{}}" format.name$ top$
      "Jean {\AA}ke De La" #1 "{v{}}{l{}}" format.name$ top$
      "John de {La Rosa}" #1 "{ff~~}{vv~}{ll}" format.name$ top$
    "#,
    )?;
    assert_eq!(
        &*out.log,
        [
            "3",
            "{Lab and Co}",
            "others",
            "J.-P. van~der Waals",
            "Juana de~la Cruz",
            "H~A von B, Jr",
            r"de~la Vall{\'e}e~Poussin, C. L. X.~J.",
            r"{\aa}DL",
            "L",
            "John~de~{La Rosa}"
        ]
    );
    Ok(())
}

#[test]
fn tex_case_purification_width_and_text_units() -> Result<()> {
    let out = execute(
        r#"
        "{\ae}{\AE}{\oe}{\OE}{\aa}{\AA}{\ss}{\l}{\L}{\o}{\O}{\i}{\j}{\'e}-!~x" purify$ top$
        "A {GPU} NOTE:  The {\AE}GIS" "t" change.case$ top$
        "{\ae} {\ss} {\i} {\j} {ABC} xyz" "U" change.case$ top$
        "ALPHA {\L} {BETA}" "l" change.case$ top$
        "{\AE}a{{b}c}" text.length$ top$
        "{\AE}a{{b}c}" #3 text.prefix$ top$
        "{\AE" #1 text.prefix$ top$
        "12345" #-2 #3 substring$ top$
        "12345" #2 #2 substring$ top$
        "12345" #0 #2 substring$ top$
        "{\ss}{\ae}{\oe}{\AE}{\OE}" width$ top$
        "Wiii" width$ top$ "{\'e}" width$ top$ "{abc}" width$ top$
        "done{!}" add.period$ top$ "done{?}" add.period$ top$ "done{.}" add.period$ top$
    "#,
    )?;
    assert_eq!(
        &*out.log,
        [
            "aeAEoeOEaAsslLoOije  x",
            r"A {GPU} note:  The {\ae}gis",
            r"{\AE} {SS} {I} {J} {ABC} XYZ",
            r"alpha {\l} {BETA}",
            "4",
            r"{\AE}a{{b}}",
            r"{\AE}",
            "234",
            "23",
            "",
            "3917",
            "1862",
            "444",
            "2500",
            "done{!}",
            "done{?}",
            "done{.}"
        ]
    );
    Ok(())
}

#[test]
fn wraps_at_spaces_and_long_words_without_losing_bytes() -> Result<()> {
    let x = "x".repeat(78);
    let out = execute(&format!(
        r#""{x}" write$ " next" write$ newline$ "{x}ab" write$ newline$ newline$"#
    ))?;
    assert_eq!(out.bbl, format!("{x}\n  next\n{x}ab\n\n"));
    Ok(())
}

#[test]
fn bounded_steps_bytes_depth_and_invalid_programs() {
    for (body, bytes, steps, depth, err) in [
        (
            "{#1} {skip$} while$",
            1 << 20,
            2000,
            64,
            BudgetError::StepsExhausted,
        ),
        (
            r#""long" {#1} {duplicate$ *} while$"#,
            4096,
            1 << 20,
            64,
            BudgetError::BytesExhausted,
        ),
        (
            "{#1} {#1} while$",
            1 << 20,
            10000,
            16,
            BudgetError::DepthExceeded,
        ),
    ] {
        let mut f = Fuel::new(bytes, steps, depth);
        let out = eval(
            &format!("FUNCTION {{go}} {{ {body} }} EXECUTE {{go}}"),
            "",
            "*",
            &mut f,
        );
        assert_eq!(out.err(), Some(Error::Budget(err)));
        assert_eq!(f.depth(), 0);
    }
    for bad in [
        "FUNCTION {x} {",
        "FUNCTION {go} { go } EXECUTE {go}",
        "SORT",
        "READ READ",
        "ENTRY {a a} {} {}",
        "FUNCTION {x} {#99999999999}",
        "MACRO {foo} {\"oops}",
        "FUNCTION {f} {unknown}",
    ] {
        assert!(
            matches!(
                BstProgram::parse(bad, &mut Fuel::new(10000, 10000, 16)),
                Err(Error::Bst(_) | Error::Undefined(_))
            ),
            "{bad}"
        );
    }
    assert_eq!(execute("pop$").err(), Some(Error::StackUnderflow));
    assert_eq!(execute("#1 write$").err(), Some(Error::WrongType));
    assert_eq!(execute("cite$").err(), Some(Error::NoEntry));
    assert_eq!(execute("#1").err(), Some(Error::StackNotEmpty));
}

#[test]
fn maximum_nesting_and_expanding_macros_fail_without_native_recursion() {
    let mut f = Fuel::new(2 << 20, 2 << 20, 24);
    let style = format!(
        "function {{deep}} {{{}{}",
        "{".repeat(5000),
        "}".repeat(5001)
    );
    assert_eq!(
        BstProgram::parse(&style, &mut f).err(),
        Some(Error::Budget(BudgetError::DepthExceeded))
    );
    assert_eq!(f.depth(), 0);
    let mut bib = String::from("@string{s0={text}}");
    for i in 0..32 {
        bib.push_str(&format!("@string{{s{}=s{i}#s{i}}}", i + 1));
    }
    let mut f = Fuel::new(8192, 1 << 20, 64);
    assert_eq!(
        parse_bib(&bib, &mut f).err(),
        Some(Error::Budget(BudgetError::BytesExhausted))
    );
    assert_eq!(f.depth(), 0);
}

#[test]
fn exact_step_budget_is_repeatable() -> Result<()> {
    let style = StandardStyle::Alpha.source();
    let bib = include_str!("rich.bib");
    let mut f = Fuel::new(16 << 20, 16 << 20, 128);
    let want = eval(style, bib, "*", &mut f)?;
    let steps = (16 << 20) - f.steps_left();
    let mut exact = Fuel::new(16 << 20, steps, 128);
    assert_eq!(eval(style, bib, "*", &mut exact)?.bbl, want.bbl);
    assert_eq!(exact.steps_left(), 0);
    let mut short = Fuel::new(16 << 20, steps - 1, 128);
    assert_eq!(
        eval(style, bib, "*", &mut short).err(),
        Some(Error::Budget(BudgetError::StepsExhausted))
    );
    assert_eq!(short.depth(), 0);
    Ok(())
}

#[test]
fn name_separators_prefixed_ties_and_literal_groups() -> Result<()> {
    let out = execute(
        r#"
        "Jean~-Paul Smith" #1 "{ff}|{f.}" format.name$ top$
        "Jean - Paul Smith" #1 "{ff}|{f.}" format.name$ top$
        "Jean- Paul Smith" #1 "{ff}|{f.}" format.name$ top$
        "Al Smith" #1 "{, ff~}{ll}" format.name$ top$
        "John Smith" #1 "{}{ll}{, }" format.name$ top$
        "John Smith" #1 "{{text}}{ll}" format.name$ top$
        "Jean {\TeX a} Smith" #1 "{ff}|{vv}|{ll}" format.name$ top$
        "#,
    )?;
    assert_eq!(
        &*out.log,
        [
            "Jean~Paul|J.~P.",
            "Jean~Paul|J.~P.",
            "Jean-Paul|J.-P.",
            ", Al Smith",
            "Smith, ",
            "{text}Smith",
            r"Jean|{\TeX a}|Smith"
        ]
    );
    Ok(())
}

#[test]
fn name_warnings_reach_the_caller() -> Result<()> {
    let out = execute(
        r#"
        "A, B, C, D" #1 "{ff}|{vv}|{ll}|{jj}" format.name$ top$
        "Ada" #2 "{ll}" format.name$ top$
        "Ada" #0 "{ll}" format.name$ top$
        "#,
    )?;
    assert_eq!(&*out.log, ["C~D||A|B", "", ""]);
    assert_eq!(
        &*out.warnings,
        [
            "Too many commas in name A, B, C, D",
            "Name index out of range for Ada",
            "Name index out of range for Ada"
        ]
    );
    Ok(())
}

#[test]
fn long_tokens_break_only_at_following_whitespace() -> Result<()> {
    let key = "K".repeat(95);
    let out = execute(&format!(r#""\bibitem{{{key}}} tail" write$ newline$"#))?;
    assert_eq!(out.bbl, format!("\\bibitem{{{key}}}\n  tail\n"));
    Ok(())
}

#[test]
fn declarations_and_execution_respect_read() -> Result<()> {
    for style in [
        "READ",
        "ENTRY {crossref} {} {} READ",
        "ENTRY {title} {} {} EXECUTE {skip$} READ",
        "EXECUTE {skip$} ENTRY {} {} {} READ",
        "ENTRY {} {} {} FUNCTION {f} { 'f } READ",
        r#"MACRO {m} {"x"} MACRO {M} {"y"}"#,
    ] {
        assert!(
            BstProgram::parse(style, &mut Fuel::new(10000, 10000, 16)).is_err(),
            "{style}"
        );
    }
    assert_eq!(execute("'skip$ missing$").err(), Some(Error::WrongType));
    let out = eval(
        r#"ENTRY {title} {} {} MACRO {foo} {"abc"} STRINGS {foo}
        READ FUNCTION {misc} { "late" warning$ }
        FUNCTION {show} {type$ top$ title top$ call.type$}
        ITERATE {show}
        FUNCTION {default.type} {"fallback" warning$}
        ITERATE {show}"#,
        "@misc{k,title=foo}",
        "*",
        &mut Fuel::new(1 << 20, 1 << 20, 64),
    )?;
    assert_eq!(&*out.log, ["", "abc", "", "abc"]);
    assert_eq!(&*out.warnings, ["fallback"]);
    Ok(())
}

#[test]
fn crossrefs_use_the_selected_parent_spelling_and_only_its_own_fields() -> Result<()> {
    let bib = "@misc{c,crossref={middle}} @misc{Middle,crossref={g}} @misc{g,year=1998}";
    for cites in ["c,*,MIDDLE", "c,MIDDLE,*"] {
        let out = eval(
            r#"ENTRY {year} {} {} FUNCTION {row} {
                cite$ top$ crossref missing$ 'skip$ {crossref top$} if$
                year missing$ {"-"} {year} if$ top$
            } READ ITERATE {row}"#,
            bib,
            cites,
            &mut Fuel::new(1 << 20, 1 << 20, 64),
        )?;
        assert_eq!(
            &*out.log,
            ["c", "MIDDLE", "-", "MIDDLE", "g", "1998", "g", "1998"]
        );
    }
    Ok(())
}

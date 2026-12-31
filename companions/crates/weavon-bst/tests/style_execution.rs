use weavon_bst::*;

fn fuel() -> Fuel {
    Fuel::new(16 << 20, 32 << 20, 128)
}

fn eval_with_aux(style: &str, bib: &str, aux_src: &str) -> Result<Output> {
    let mut f = fuel();
    let p = BstProgram::parse(style, &mut f)?;
    let a = parse_aux(aux_src, &mut f)?;
    BstVm::new(&p).run(&a, bib, &mut f)
}

fn eval_expr(body: &str) -> Result<String> {
    let style = format!(
        "ENTRY {{title}} {{}} {{}} FUNCTION {{p}} {{ {body} write$ newline$ }} READ ITERATE {{p}}"
    );
    Ok(eval_with_aux(&style, "@misc{k,title={x}}\n", r"\citation{k}")?.bbl)
}

#[test]
fn mf01a_cite_preserves_aux_citation_case() {
    let style = "ENTRY {title} {} {}\nFUNCTION {p} { cite$ write$ newline$ }\nREAD ITERATE {p}\n";
    let out = eval_with_aux(
        style,
        "@misc{knuth84, title={Art}}\n",
        r"\citation{Knuth84}",
    )
    .unwrap();
    assert_eq!(out.bbl, "Knuth84\n");
}

#[test]
fn mf01b_crossref_preserves_cited_parent_case() {
    let style = "ENTRY {title} {} {}\nFUNCTION {p} { cite$ \"|\" * crossref missing$ { \"M\" } { crossref } if$ * write$ newline$ }\nREAD ITERATE {p}\n";
    let bib = "@misc{c1, crossref={parent}}\n@misc{Parent, title={P}}\n";
    let out = eval_with_aux(style, bib, "\\citation{c1}\n\\citation{pArEnT}\n").unwrap();
    assert_eq!(out.bbl, "c1|pArEnT\npArEnT|M\n");
}

#[test]
fn mf02a_aux_ignores_midline_newlabel_directives() {
    let mut f = fuel();
    let src = "\\newlabel{s}{{1}{1}{\\citation{bad}\\bibstyle{bad}}}\n\\citation{k}\n\\bibdata{d}\n\\bibstyle{plain}\n";
    let aux =
        parse_aux(src, &mut f).expect("mid-line directives inside \\newlabel must be ignored");
    assert_eq!(&*aux.citations, ["k"]);
}

#[test]
fn mf02b_aux_ignores_providecommand_citation() {
    let mut f = fuel();
    let src = "\\providecommand\\citation[1]{}\n\\citation{k}\n\\bibdata{d}\n\\bibstyle{plain}\n";
    let aux = parse_aux(src, &mut f).expect("\\providecommand\\citation must be ignored");
    assert_eq!(&*aux.citations, ["k"]);
}

#[test]
fn mf02c_aux_accepts_empty_citation_group() {
    let mut f = fuel();
    let src = "\\citation{}\n\\citation{k}\n\\bibdata{d}\n\\bibstyle{plain}\n";
    let aux = parse_aux(src, &mut f).expect("empty \\citation{} must be accepted");
    assert_eq!(&*aux.citations, ["k"]);
}

#[test]
fn mf03_standard_styles_preserve_pages_with_spaces() {
    let mut f = fuel();
    let aux = parse_aux(r"\citation{*}", &mut f).unwrap();
    let bib = "@article{a, author={Jane Doe}, title={Comma Pages}, journal={J}, volume=1, pages={10, 20}, year=2024}\n\
	           @article{b, author={Jane Doe}, title={Spaced Dash}, journal={J}, volume=2, pages={10 - 20}, year=2024}\n";
    let bbl = StandardStyle::Plain.render(&aux, bib, &mut f).unwrap().bbl;
    assert!(bbl.contains("1:10, 20, 2024."), "truncated pages:\n{bbl}");
}

#[test]
fn mf04_format_name_tie_includes_prefix_text() {
    let poussin = eval_expr(
		r#""Charles Louis Xavier Joseph de la Vall{\'e}e Poussin" #1 "{vv~}{ll}{, jj}{, f.}" format.name$"#,
	)
	.unwrap();
    assert_eq!(poussin, "de~la Vall{\\'e}e~Poussin, C. L. X.~J.\n");
}

#[test]
fn mf05_names_splitting_consecutive_trailing_and_whitespace() {
    let out = eval_expr(
        r#""Alice and and Bob" num.names$ int.to.str$ "|" *
		   "Alice and and Bob" #2 "{ll}" format.name$ * "|" *
		   "Alice and and Bob" #3 "{ll}" format.name$ * "|" *
		   "Alice and " num.names$ int.to.str$ * "|" *
		   "Alice and " #1 "{ll}" format.name$ * "|" *
		   "   " num.names$ int.to.str$ *"#,
    )
    .unwrap();
    assert_eq!(out, "3||Bob|2|Alice|1\n");
}

#[test]
fn mf06_name_connectors_space_hyphen_and_tie_precedence() {
    let a = eval_expr(r#""John Smith - Jones" #1 "{ff}|{vv}|{ll}" format.name$"#).unwrap();
    assert_eq!(a, "John~Smith||Jones\n");
}

#[test]
fn mf07_caseless_special_char_is_not_von() {
    let out = eval_expr(r#""Jean {\TeX}a Smith" #1 "{ff}|{vv}|{ll}" format.name$"#).unwrap();
    assert_eq!(out, "Jean~{\\TeX}a||Smith\n");
}

#[test]
fn mf08_format_name_allows_specifier_free_brace_groups() {
    let lit = eval_expr(r#""John Smith" #1 "{ll}{, }" format.name$"#).unwrap();
    assert_eq!(lit, "Smith,\n");
}

#[test]
fn mf09_bib_quoted_string_trailing_backslash_does_not_escape_quote() {
    let mut f = fuel();
    let db = parse_bib("@string{bs = \"\\\"}\n@misc{k, title=bs # \"x\"}\n", &mut f)
        .expect("BibTeX 0.99e allows trailing backslash before closing quote");
    assert_eq!(db.entries()[0].field("title"), Some(r"\x"));
}

#[test]
fn mf10a_bst_macro_and_function_may_share_name() {
    let style = "ENTRY {title} {} {}\nMACRO {foo} {\"bar\"}\nFUNCTION {foo} { title write$ newline$ }\nREAD ITERATE {foo}\n";
    let out = eval_with_aux(style, "@misc{k, title=foo}\n", r"\citation{k}")
        .expect("MACRO and FUNCTION may share a name in BibTeX 0.99e");
    assert_eq!(out.bbl, "bar\n");
}

#[test]
fn mf10b_bst_macro_is_not_callable_as_function() {
    let style = "ENTRY {title} {} {}\nMACRO {m} {\"hi\"}\nFUNCTION {p} { m write$ newline$ }\nREAD EXECUTE {p}\n";
    assert!(
        BstProgram::parse(style, &mut fuel()).is_err(),
        "MACRO must not be callable as a .bst function"
    );
}

#[test]
fn mf11a_missing_rejects_non_string_operands() {
    assert_eq!(
        eval_expr("#42 missing$ int.to.str$").err(),
        Some(Error::WrongType)
    );
}

#[test]
fn mf11b_call_type_ignores_non_function_default_type() {
    let style = "ENTRY {title} {} {}\nSTRINGS { default.type }\nREAD ITERATE {call.type$}\n";
    let out = eval_with_aux(style, "@misc{k, title={x}}\n", r"\citation{k}")
        .expect("non-function default.type must not push onto stack");
    assert_eq!(out.bbl, "");
}

#[test]
fn mf11c_entry_function_defined_after_read_does_not_dispatch() {
    let style = "ENTRY {title} {} {}\nREAD\nFUNCTION {misc} { \"M\" write$ newline$ }\nITERATE {call.type$}\n";
    let out = eval_with_aux(style, "@misc{k, title={x}}\n", r"\citation{k}").unwrap();
    assert_eq!(out.bbl, "");
}

#[test]
fn mf12_sort_discard_article_preserves_hyphenated_titles() {
    let mut f = fuel();
    let aux = parse_aux(r"\citation{*}", &mut f).unwrap();
    let bib = "@misc{k1, title={A-Team}, year=2024}\n\
	           @misc{k2, title={Beta}, year=2024}\n\
	           @misc{k3, title={An-225}, year=2024}\n";
    let bbl = StandardStyle::Plain.render(&aux, bib, &mut f).unwrap().bbl;
    let pos_a = bbl.find(r"\bibitem{k1}").unwrap();
    let pos_an = bbl.find(r"\bibitem{k3}").unwrap();
    let pos_b = bbl.find(r"\bibitem{k2}").unwrap();
    assert!(pos_a < pos_an && pos_an < pos_b, "wrong sort order:\n{bbl}");
}

#[test]
fn dr01a_bib_keeps_first_duplicate_field() {
    let mut f = fuel();
    let db = parse_bib("@misc{k, title={First}, title={Second}}\n", &mut f)
        .expect("BibTeX 0.99e keeps first duplicate field");
    assert_eq!(db.entries()[0].field("title"), Some("First"));
}

#[test]
fn dr01b_bib_skips_unbalanced_comment_brace() {
    let mut f = fuel();
    let db = parse_bib("@comment{ unbalanced brace\n@misc{k, title={ok}}\n", &mut f)
        .expect("BibTeX 0.99e skips @comment without requiring balanced braces");
    assert_eq!(db.entries().len(), 1);
}

#[test]
fn dr02_writer_hard_wrap_corrupts_long_url_with_percent() {
    let mut f = fuel();
    let aux = parse_aux(r"\citation{*}", &mut f).unwrap();
    let url = r"\url{https://example.org/very/long/path/that/exceeds/seventy/nine/bytes/in/total/index.html}";
    let bib = format!(
        "@misc{{u, author={{Alice Smith}}, title={{Web}}, howpublished={{{url}}}, year=2024}}\n"
    );
    let bbl = StandardStyle::Plain.render(&aux, &bib, &mut f).unwrap().bbl;
    assert!(bbl.contains(url), "long \\url was broken with %\\n:\n{bbl}");
}

#[test]
fn dr03a_bst_rejects_self_recursive_function() {
    assert!(
        BstProgram::parse(
            "ENTRY {title} {} {}\nFUNCTION {f} { f }\nREAD\n",
            &mut fuel()
        )
        .is_err()
    );
}

#[test]
fn dr03b_bst_rejects_plus_signed_int_and_execute_before_read() {
    assert!(
        BstProgram::parse(
            "ENTRY {title} {} {}\nFUNCTION {p} { #+5 pop$ }\nREAD\n",
            &mut fuel()
        )
        .is_err()
    );
    assert!(
        BstProgram::parse(
            "ENTRY {title} {} {}\nFUNCTION {p} { skip$ }\nEXECUTE {p}\nREAD\n",
            &mut fuel()
        )
        .is_err()
    );
}

#[test]
fn dr03c_writer_eof_discards_unflushed_line() {
    let out = eval_with_aux(
        "ENTRY {title} {} {}\nFUNCTION {p} { \"hello\" write$ }\nREAD EXECUTE {p}\n",
        "@misc{k}\n",
        r"\citation{k}",
    )
    .unwrap();
    assert_eq!(out.bbl, "");
}

#[test]
fn mn01_empty_treats_nbsp_as_non_empty() {
    let out = eval_with_aux(
		"ENTRY {title} {} {}\nFUNCTION {p} { title empty$ int.to.str$ write$ newline$ }\nREAD ITERATE {p}\n",
		"@misc{k, title=\"\u{00A0}\"}\n",
		r"\citation{k}",
	)
	.unwrap();
    assert_eq!(out.bbl, "0\n");
}

#[test]
fn mn02_aux_include_case_sensitive_distinct_files_not_cycle() {
    let mut f = fuel();
    let aux = parse_aux_with(
        r"\@input{A.aux}",
        &[("A.aux", r"\@input{a.aux}"), ("a.aux", r"\citation{k}")],
        &mut f,
    )
    .expect("distinct case-sensitive filenames must not report InputCycle");
    assert_eq!(&*aux.citations, ["k"]);
}

#[test]
fn mn03_format_name_short_check_is_linear_not_quadratic() {
    let big_name = format!("{}Smith", "A ".repeat(400));
    let style = format!(
        "FUNCTION {{go}} {{ \"{big_name}\" #1 \"{{ff~}}{{ll}}\" format.name$ pop$ }} EXECUTE {{go}}"
    );
    let mut f = Fuel::new(1 << 20, 20_000, 64);
    let p = BstProgram::parse(&style, &mut f).unwrap();
    let a = parse_aux(r"\citation{*}", &mut f).unwrap();
    BstVm::new(&p)
        .run(&a, "", &mut f)
        .expect("formatting an 805-byte name should not require >20k steps");
}

#[test]
fn mn04_bib_rejects_numeric_string_definition_name() {
    let mut f = fuel();
    assert!(parse_bib("@string{123 = \"abc\"}\n", &mut f).is_err());
}

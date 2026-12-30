use weavon_bst::{self as bst, StandardStyle};
use weavon_tex_semantic::{
    bibliography::{biblatex, bibtex},
    *,
};

fn fuel() -> Fuel {
    Fuel::new(128 << 20, 500_000_000, 64)
}
fn files(input: &[(&str, &str)]) -> Files {
    input.iter().map(|&(k, v)| (k.into(), v.into())).collect()
}
const BIB: &str = r#"@string{who="Lovelace, Ada"}
@book{z, author=who, title="Notes", publisher="Press", year=1843}
@book{a, author="Charles Babbage", title="Machines", publisher="Press", year=1834}"#;
const BCF: &str = include_str!("../fixtures/references.bcf");
const DATA: &str = include_str!("../fixtures/references.bib");

#[test]
fn four_styles_match_every_byte_and_warning() {
    for (name, style) in [
        ("plain", StandardStyle::Plain),
        ("unsrt", StandardStyle::Unsrt),
        ("alpha", StandardStyle::Alpha),
        ("abbrv", StandardStyle::Abbrv),
    ] {
        let mut f = fuel();
        let root = format!(r"\input{{ch.aux}}\bibstyle{{{name}}}\bibdata{{refs}}");
        let aux = files(&[
            ("job.aux", &root),
            ("ch.aux", r"\citation{z}\@input{sub.aux}"),
            ("sub.aux", r"\citation{*,a}"),
        ]);
        let expected = style
            .render(
                &bst::parse_aux(r"\citation{z,*,a}", &mut f).unwrap(),
                &format!("{BIB}\n"),
                &mut f,
            )
            .unwrap();
        let output = bibtex("job.aux", &aux, &files(&[("refs.bib", BIB)]), &mut f)
            .unwrap()
            .unwrap();
        assert_eq!(output.bbl.as_bytes(), expected.bbl.as_bytes(), "{name}");
        assert_eq!(output.warnings, expected.warnings);
        assert_eq!(output.entries, 2);
        assert_eq!(f.depth(), 0);
    }
}

#[test]
fn custom_bst_keeps_order_and_inherits_crossrefs() {
    let aux = files(&[(
        "x.aux",
        r"\citation{child,parent}\bibstyle{custom}\bibdata{one,two}",
    )]);
    let bib = files(&[
        ("one.bib", "@book{parent,year=1998}"),
        ("two.bib", "@inbook{child,crossref={parent}}"),
        (
            "custom.bst",
            r#"ENTRY{year}{}{} READ FUNCTION{emit}{cite$ ":" * year * write$ newline$ "notice" warning$} ITERATE{emit}"#,
        ),
    ]);
    let output = bibtex("x.aux", &aux, &bib, &mut fuel()).unwrap().unwrap();
    assert_eq!(output.bbl, "child:1998\nparent:1998\n");
    assert_eq!(&output.warnings[..], ["notice", "notice"]);
}

#[test]
fn rejects_invalid_aux_resolvers_and_byte_limits() {
    for source in [
        r"\@input{../escape.aux}",
        r"\@input{a.aux}",
        r"\@input{absent.aux}",
        r"\input{/a.aux}",
        r"\input{z.bib}",
    ] {
        let mut f = fuel();
        assert!(bibtex("a.aux", &files(&[("a.aux", source)]), &Files::new(), &mut f).is_err());
        assert_eq!(f.depth(), 0);
    }
    let deep = (0..34)
        .map(|n| (format!("{n}.aux"), format!("\\@input{{{}.aux}}", n + 1)))
        .collect();
    assert_eq!(
        bibtex("0.aux", &deep, &Files::new(), &mut fuel()).unwrap_err(),
        Error::Budget(BudgetError::DepthExceeded)
    );
    let repeated = (0..23)
        .map(|n| {
            (
                format!("{n}.aux"),
                if n == 22 {
                    "x".into()
                } else {
                    format!("\\@input{{{}.aux}}", n + 1).repeat(2)
                },
            )
        })
        .collect();
    assert!(matches!(
        bibtex("0.aux", &repeated, &Files::new(), &mut fuel()),
        Err(Error::Budget(_))
    ));
}

#[test]
fn missing_database_key_duplicate_crossref_cycle_and_bad_program() {
    let aux = files(&[("a.aux", r"\citation{z}\bibstyle{plain}\bibdata{r}")]);
    for db in [
        "@book{x,title={Missing}}",
        "@book{z,title={A}}@book{Z,title={B}}",
        "@book{z,crossref={a}}@book{a,crossref={z}}",
    ] {
        assert!(bibtex("a.aux", &aux, &files(&[("r.bib", db)]), &mut fuel()).is_err());
    }
    assert_eq!(
        bibtex("a.aux", &aux, &Files::new(), &mut fuel()).unwrap_err(),
        Error::Bibliography(bst::Error::MissingDatabase)
    );
    assert_eq!(
        bibtex(
            "a.aux",
            &aux,
            &files(&[("r.bib", "@book{x,title={Missing}}")]),
            &mut fuel()
        )
        .unwrap_err(),
        Error::MissingCitation
    );
    let custom = files(&[("a.aux", r"\citation{z}\bibstyle{bad}\bibdata{r}")]);
    assert!(
        bibtex(
            "a.aux",
            &custom,
            &files(&[("r.bib", BIB), ("bad.bst", "ENTRY {")]),
            &mut fuel()
        )
        .is_err()
    );
}

#[test]
fn bcf_has_independent_golden_and_ignores_poisoned_styles() {
    let files = files(&[
        ("references.bib", DATA),
        ("nty.bst", "INVALID"),
        ("plain.bst", "INVALID"),
    ]);
    let out = biblatex(BCF, &files, &mut fuel()).unwrap();
    assert_eq!(out.bbl, include_str!("../fixtures/references.bbl"));
    assert_eq!(out.entries, 3);
    for (sort, keys) in [
        ("nty", ["a", "b", "c"]),
        ("nyt", ["b", "a", "c"]),
        ("none", ["c", "b", "a"]),
    ] {
        let result = biblatex(&BCF.replace("nty", sort), &files, &mut fuel()).unwrap();
        let actual: Vec<_> = result
            .bbl
            .split("\\entry{")
            .skip(1)
            .map(|v| v.split('}').next().unwrap())
            .collect();
        assert_eq!(actual, keys);
    }
}

#[test]
fn bcf_fails_closed_on_unknown_xml_inputs_and_exhaustion() {
    let data = files(&[("references.bib", DATA)]);
    for bad in [
        BCF.replace("nty", "custom.bst"),
        BCF.replace("references.bib", "../references.bib"),
        BCF.replace("file\" datatype", "url\" datatype"),
        BCF.replace(">c<", ">absent<"),
        BCF.replace("bcf:section", "bcf:foreign"),
        BCF.replace("xmlns:bcf", "other"),
        format!("<!DOCTYPE x>{BCF}"),
        "\\bibstyle{plain}".into(),
    ] {
        let mut f = fuel();
        assert!(biblatex(&bad, &data, &mut f).is_err());
        assert_eq!(f.depth(), 0);
    }
    let mut f = Fuel::new(64, 256, 2);
    assert!(matches!(
        biblatex(BCF, &data, &mut f),
        Err(Error::Budget(_))
    ));
    assert_eq!(f.depth(), 0);
    assert!(
        biblatex(
            BCF,
            &files(&[("references.bib", &DATA.replace("Atlas", r"\input{bad}"))]),
            &mut fuel()
        )
        .is_err()
    );
}

#[test]
fn name_sort_uses_the_family_name_and_controls_obey_cite_order() {
    let source = DATA
        .replace("Aubert", "Zoe Adams")
        .replace("Zhou", "Ann Zorn");
    let data = files(&[("references.bib", &source)]);
    let sorted = biblatex(BCF, &data, &mut fuel()).unwrap();
    assert!(
        sorted.bbl.find("{a}{book}").unwrap() < sorted.bbl.find("{c}{book}").unwrap(),
        "name sort compared the given name first"
    );
    let control = BCF
        .replace("nty", "none")
        .replace("order=\"1\"", "order=\"4\"");
    let by_order = biblatex(&control, &data, &mut fuel()).unwrap();
    assert!(
        by_order.bbl.find("{b}{book}").unwrap() < by_order.bbl.find("{c}{book}").unwrap(),
        "cite order was ignored"
    );
}

/// Runs one BibLaTeX database. `keys` are the cited entries.
fn cited(keys: &[&str], bib: &str) -> Result<bst::Output> {
    let head = "<bcf:controlfile xmlns:bcf=\"https://sourceforge.net/projects/biblatex\"><bcf:bibdata section=\"0\"><bcf:datasource>r.bib</bcf:datasource></bcf:bibdata><bcf:sortingtemplate name=\"nty\"/><bcf:section number=\"0\">";
    let mut control = head.to_owned();
    for key in keys {
        control.push_str(&format!("<bcf:citekey>{key}</bcf:citekey>"));
    }
    control.push_str("</bcf:section></bcf:controlfile>");
    biblatex(&control, &files(&[("r.bib", bib)]), &mut fuel())
}

/// The lines of one entry without the indent.
fn entry<'a>(output: &'a bst::Output, key: &str) -> Vec<&'a str> {
    let lines = output.bbl.lines().map(str::trim);
    let start = format!("\\entry{{{key}}}");
    let lines = lines.skip_while(|line| !line.starts_with(&start)).skip(1);
    lines.take_while(|line| *line != "\\endentry").collect()
}

fn order(output: &bst::Output) -> Vec<&str> {
    let entries = output.bbl.split("\\entry{").skip(1);
    entries.map(|s| s.split_once('}').unwrap().0).collect()
}

#[test]
fn biblatex_fields_keep_their_names_values_and_kinds() {
    let bib = r#"@string{who = "Ludwig van Beethoven"}
@article{art_1, author = {Knuth, Donald E. and others}, title = {On $x_2$ & {DNA}_a}, date = {2024-02-29/2024-03-01},
  journal = {J. Tests}, volume = 3, pages = {1--9}, doi = {10.1007/978-3-540-1_7}, url = {https://example.org/a_b?c=1&d=50%25#e},
  urldate = {2025-01-02}, keywords = {a, b}, abstract = {}, editor = { }}
@book{old, author = who # { and de la Vall{\'e}e Poussin, Charles and King, Jr., Martin Luther and family=Gogh, given=Vincent, prefix=van},
  title = {Old}, publisher = {A and {C and D} and others}, address = {Paris}, year = 1999, month = mar, eprint = {2101.1}, archiveprefix = {arXiv}}
@phdthesis{t, author = {{World Health Organization}}, title = {T}, school = {MIT}, date = {1987/}}"#;
    let output = cited(&["art_1", "old", "t"], bib).unwrap();
    assert!(output.warnings.is_empty(), "{:?}", output.warnings);
    assert_eq!(order(&output), ["old", "art_1", "t"]);
    assert_eq!(
        entry(&output, "art_1"),
        [
            r"\name{author}{1}{}{{family={Knuth},given={Donald E.}}}",
            r"\true{moreauthor}",
            r"\field{day}{29}",
            r"\field{endday}{1}",
            r"\field{endmonth}{3}",
            r"\field{endyear}{2024}",
            r"\field{journaltitle}{J. Tests}",
            r"\field{month}{2}",
            r"\field{pages}{1--9}",
            r"\field{title}{On $x_2$ \& {DNA}\_a}",
            r"\field{urlday}{2}",
            r"\field{urlmonth}{1}",
            r"\field{urlyear}{2025}",
            r"\field{volume}{3}",
            r"\field{year}{2024}",
            r"\verb{doi}",
            r"\verb 10.1007/978-3-540-1_7",
            r"\endverb",
            r"\verb{url}",
            r"\verb https://example.org/a_b?c=1&d=50%25#e",
            r"\endverb",
            r"\keyw{a, b}",
        ]
    );
    assert_eq!(
        entry(&output, "old"),
        [
            r"\name{author}{4}{}{{family={Beethoven},given={Ludwig},prefix={van}}{family={Vall{\'e}e Poussin},given={Charles},prefix={de la}}{family={King},given={Martin Luther},suffix={Jr.}}{family={Gogh},given={Vincent},prefix={van}}}",
            r"\list{location}{1}{{Paris}}",
            r"\list{publisher}{2}{{A}{{C and D}}}",
            r"\true{morepublisher}",
            r"\field{eprinttype}{arXiv}",
            r"\field{month}{3}",
            r"\field{title}{Old}",
            r"\field{year}{1999}",
            r"\verb{eprint}",
            r"\verb 2101.1",
            r"\endverb",
        ]
    );
    assert_eq!(
        entry(&output, "t"),
        [
            r"\name{author}{1}{}{{family={{World Health Organization}}}}",
            r"\list{institution}{1}{{MIT}}",
            r"\field{endyear}{}",
            r"\field{title}{T}",
            r"\field{type}{phdthesis}",
            r"\field{year}{1987}",
        ]
    );
}

#[test]
fn biblatex_children_inherit_through_each_parent() {
    let bib = "@mvproceedings{series,title={All Tests},publisher={Other},location={Rome}}
@proceedings{conf,title={Proc.},editor={Doe, Jane},date={2001-05},publisher={ACM},crossref={series}}
@inproceedings{p1,author={A. One},title={First},crossref={conf}}
@inproceedings{p2,author={B. Two},title={Second},crossref={conf},year={2002}}";
    let one = cited(&["p1"], bib).unwrap();
    assert_eq!(order(&one), ["p1"]);
    assert_eq!(
        entry(&one, "p1"),
        [
            r"\name{author}{1}{}{{family={One},given={A.}}}",
            r"\name{editor}{1}{}{{family={Doe},given={Jane}}}",
            r"\list{location}{1}{{Rome}}",
            r"\list{publisher}{1}{{ACM}}",
            r"\field{booktitle}{Proc.}",
            r"\field{maintitle}{All Tests}",
            r"\field{month}{5}",
            r"\field{title}{First}",
            r"\field{year}{2001}",
        ]
    );
    let both = cited(&["p2", "p1"], bib).unwrap();
    assert_eq!(order(&both), ["conf", "p1", "p2"]);
    let second = entry(&both, "p2");
    assert!(second.contains(&r"\field{year}{2002}"));
    assert!(!second.iter().any(|line| line.starts_with(r"\field{month}")));
    let cycle = "@book{a,title={A},crossref={b}}@book{b,title={B},crossref={a}}";
    assert_eq!(
        cited(&["a"], cycle).unwrap_err(),
        Error::Bibliography(bst::Error::CrossrefCycle)
    );
}

#[test]
fn biblatex_warns_for_each_value_that_it_drops() {
    let bib = "@book{a,title={A},custom={1},Other_Field = 2,crossref={nobody},date={2023-02-29}}
@book{b,title={B},year={1998},month={Brumaire},date={2001},journal={J},journaltitle={K},third={}}
@book{c,title={x, note = y},fourth={not cited}}";
    let output = cited(&["a", "b"], bib).unwrap();
    assert_eq!(
        &output.warnings[..],
        [
            "Missing crossref parent nobody of a",
            "Dropped date 2023-02-29 in a",
            "Dropped field custom in a",
            "Dropped field other_field in a",
            "Dropped field journal in b because journaltitle is present",
            "Dropped month Brumaire in b",
            "The date of b replaces its year and month",
        ]
    );
}

#[test]
fn biblatex_sorts_names_accents_titles_and_sort_fields() {
    let bib = r#"@book{o, author = {{\"O}zg{\"u}r, A.}, title = {T}}
@book{p, author = {Parr, A.}, title = {T}}
@book{n, title = {{Nameless} book}}
@book{z, author = {Zorn, A.}, title = {T}, sortkey = {aaa}}
@book{y, author = {Young, A.}, title = {T}, presort = {a}}
@book{x, author = {Adams, A.}, title = {T}, sortname = {Quill, A.}}"#;
    let output = cited(&["*"], bib).unwrap();
    assert_eq!(order(&output), ["y", "z", "n", "o", "p", "x"]);
}

#[test]
fn biblatex_refuses_text_that_can_change_the_run_and_accepts_the_rest() {
    let title = |title: &str| cited(&["a"], &format!("@book{{a,title={{{title}}}}}")).map(|_| ());
    for bad in [
        r"\input{x}",
        r"\write18{x}",
        r"{\catcode`\%=12}",
        r"\csname x\endcsname",
        r"\def\x{y}",
        r"^^5cinput",
        r"$x",
        r"\begin{x}",
        r"{\url}{{}}",
        r"\url",
        r"\url\_{x}",
        r"\url{\input{x}}",
        r"\href{\directlua{x}}{y}",
        r"\url{^^5cinput x}",
        r"\url{\url{x}\input{x}}",
    ] {
        assert_eq!(title(bad), Err(Error::Control), "{bad}");
    }
    for c in ('\0'..='\u{9f}').filter(|c| c.is_control()) {
        for before in ["A", "A\\", "\\'"] {
            let value = format!("{before}{c}B");
            if c.is_ascii_whitespace() {
                let output = cited(&["a"], &format!("@book{{a,title={{{value}}}}}")).unwrap();
                let line = format!("\\field{{title}}{{{before} B}}");
                assert_eq!(entry(&output, "a"), [line], "{value:?}");
            } else {
                assert_eq!(title(&value), Err(Error::Control), "{value:?}");
                let address = format!("\\url{{{value}}}");
                assert_eq!(title(&address), Err(Error::Control), "{address:?}");
            }
        }
    }
    for bad in [
        "@book{a,title={A\\\0B}}",
        "@book{a,title={A\\\x1bB}}",
        "@book{a,title={A\\\x7fB}}",
    ] {
        let result = cited(&["a"], bad).map(|_| ());
        assert_eq!(result, Err(Error::Control), "{bad:?}");
    }
    for good in [
        r"\emph{A} \textbf{B}",
        r"100\% of $\alpha_i^2$",
        r"\inputs",
        r"{\'e}\ss{}",
        "日本",
    ] {
        assert_eq!(title(good), Ok(()), "{good}");
    }
    let url = cited(&["a"], r"@book{a,title={T},note={\url{https://a.b/c%20d}}}").unwrap();
    assert!(entry(&url, "a").contains(&r"\field{note}{\url{https://a.b/c\%20d}}"));
    let url = r"\href{https://a.b/~c_d?e={f}&g=$\%2\_}{A_B}";
    let url = cited(&["a"], &format!("@book{{a,title={{T}},note={{{url}}}}}")).unwrap();
    let note = r"\field{note}{\href{https://a.b/~c_d?e={f}&g=$\%2\_}{A\_B}}";
    assert!(entry(&url, "a").contains(&note), "{}", url.bbl);
    for key in ["a#b", "a~b", r"a\b", "a%b"] {
        assert!(cited(&[key], &format!("@book{{{key},title={{T}}}}")).is_err());
    }
}

#[test]
fn biblatex_names_split_at_each_unicode_space_and_refuse_controls() {
    let author = |author: &str| {
        cited(
            &["a"],
            &format!("@book{{a,title={{T}},author={{{author}}}}}"),
        )
    };
    let japanese = author("山田\u{3000}太郎").unwrap();
    let name = r"\name{author}{1}{}{{family={太郎},given={山田}}}";
    assert_eq!(entry(&japanese, "a")[0], name);
    let spaces: Vec<char> = ('\0'..=char::MAX)
        .filter(|c| c.is_whitespace() && (c.is_ascii_whitespace() || !c.is_control()))
        .collect();
    for c in ['\t', '\u{a0}', '\u{2003}', '\u{3000}'] {
        assert!(spaces.contains(&c), "{c:?}");
    }
    for c in spaces {
        let output = author(&format!("Doe, A{c}B{c}and{c}van{c}{c}Roe,{c}Jr.,{c}C")).unwrap();
        let name = r"\name{author}{2}{}{{family={Doe},given={A B}}{family={Roe},given={C},prefix={van},suffix={Jr.}}}";
        assert_eq!(entry(&output, "a")[0], name, "{c:?}");
    }
    for c in ('\0'..='\u{9f}').filter(|c| c.is_control() && !c.is_ascii_whitespace()) {
        for bad in [
            format!("Doe, A{c}B"),
            format!("Doe, A\\{c}B"),
            format!("Doe,{c}A"),
            format!("Doe, A{c}"),
            format!("A{c}Doe"),
            format!("{c}Doe, A"),
            format!("Doe, A{c}and{c}Roe, B"),
            format!("family=Doe, given={c}A"),
            format!("family=Doe, given=A{c}"),
            format!("{c}family=Doe, given=A"),
        ] {
            let result = author(&bad).map(|_| ());
            assert_eq!(result, Err(Error::Control), "{bad:?}");
            if !bad.contains('=') {
                let list = format!("@book{{a,title={{T}},publisher={{{bad}}}}}");
                let result = cited(&["a"], &list).map(|_| ());
                assert_eq!(result, Err(Error::Control), "{list:?}");
            }
        }
    }
}

#[test]
fn biblatex_reads_the_control_version() {
    let data = files(&[("references.bib", DATA)]);
    let with = |version: &str| {
        let control = BCF.replace("version=\"3.11\"", version);
        biblatex(&control, &data, &mut fuel()).map(|_| ())
    };
    let with = |version: &str| with(&format!("version=\"{version}\""));
    assert_eq!((with("3.0"), with("3.11")), (Ok(()), Ok(())));
    for unknown in ["99", "2.9", "3.12", "3", "", "3.-1"] {
        assert_eq!(with(unknown), Err(Error::Control), "{unknown}");
    }
}

#[test]
fn biblatex_fuel_grows_with_the_database_and_not_with_its_square() {
    let steps = |entries: usize| {
        let bib: String = (0..entries)
            .map(|n| format!("@article{{key{n},author={{Doe, Jane}},title={{Title {n}}},crossref={{}},custom={{x}}}}\n"))
            .collect();
        let mut f = fuel();
        let control = BCF.replace("references.bib", "r.bib");
        let (head, tail) = control.split_once("<bcf:citekey").unwrap();
        let (_, tail) = tail.rsplit_once("</bcf:citekey>").unwrap();
        let control = format!("{head}<bcf:citekey>*</bcf:citekey>{tail}");
        let output = biblatex(&control, &files(&[("r.bib", &bib)]), &mut f).unwrap();
        assert_eq!((output.entries, output.warnings.len()), (entries, entries));
        fuel().steps_left() - f.steps_left()
    };
    let (small, large) = (steps(250), steps(1000));
    assert!(large < 5 * small, "{small} then {large}");
}

#[test]
fn a_command_name_inside_an_auxiliary_line_is_text() {
    let line = r"\@writefile{toc}{\contentsline {section}{The \input {gone.aux}, \citation{gone} and \bibstyle{gone} commands}{1}{}}";
    let real = "\\citation{z}\n\\bibstyle{plain}\n\\bibdata{refs}\n";
    let run = |aux: &str| {
        let aux = files(&[("a.aux", aux)]);
        bibtex("a.aux", &aux, &files(&[("refs.bib", BIB)]), &mut fuel()).map(|o| o.unwrap().bbl)
    };
    let expected = run(real).unwrap();
    assert_eq!(run(&format!("{line}\n{real}")), Ok(expected.clone()));
    assert_eq!(
        run(&format!("\\inputencoding{{utf8}}\n{real}{line}\n")),
        Ok(expected)
    );
    assert!(run(&format!("\\input{{gone.aux}}\n{real}")).is_err());
}

#[test]
fn random_database_text_gives_an_error_or_balanced_tex() {
    const PARTS: &[&str] = &[
        "{", "}", "\\", " and ", ",", "=", "#", "$", "^", "_", "%", "&", "~", "é", "ß", "日",
        "\\'", "\\\"", "\\url", "{a}", "family=", "given=", "others", " ", "/", "..", "2001",
        "-02", "-31", "T", "von", "Doe", "b", "\t", "\u{1}", "\\input",
    ];
    let mut state = 7u64;
    let mut below = |n: usize| {
        state = state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        (state >> 33) as usize % n
    };
    let mut accepted = 0;
    for _ in 0..4000 {
        let mut bib = String::from("@article{b,title={B}}\n@book{a");
        for field in [
            "author",
            "title",
            "date",
            "crossref",
            "url",
            "publisher",
            "keywords",
            "month",
            "x",
        ] {
            if below(3) == 0 {
                let value: String = (0..below(6)).map(|_| PARTS[below(PARTS.len())]).collect();
                bib.push_str(&format!(",{field}={{{value}}}"));
            }
        }
        bib.push_str("}\n");
        let Ok(output) = cited(&["a"], &bib) else {
            continue;
        };
        accepted += 1;
        let control = |c: char| c.is_control() && c != '\n';
        assert!(!output.bbl.chars().any(control), "{bib:?}{:?}", output.bbl);
        let mut depth = 0i32;
        let lines = output
            .bbl
            .lines()
            .filter(|line| !line.trim().starts_with(r"\verb "));
        for line in lines {
            let mut escaped = false;
            for c in line.chars() {
                match c {
                    _ if escaped => escaped = false,
                    '\\' => escaped = true,
                    '{' => depth += 1,
                    '}' => depth -= 1,
                    _ => {}
                }
                assert!(depth >= 0, "{bib}{}", output.bbl);
            }
            assert_eq!(depth, 0, "{bib}{}", output.bbl);
        }
    }
    assert!(accepted > 1000, "{accepted}");
}

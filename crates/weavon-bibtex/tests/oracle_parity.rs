//! Black-box comparisons with <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact -->. The command catalog reads Markdown only.

#![allow(
    clippy::panic,
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

use std::env;
use std::fs;
use std::path::Path;

use weavon_ast::{MetaValue, Pandoc, json};
use weavon_citeproc::filter::{Hooks, process_citations};
use weavon_core::{
    Context, NativeHost, Reader, ReaderOptions, Sources, Verbosity, Writer, WriterOptions,
};
use weavon_testkit::parity::{
    self, CommandCase, assert_no_failures, assert_replay, command_cases, env_path, json_difference,
    oracle, oracle_document, recorded_cases, root, suite_dir,
};

fn read(input: &str, format: &str) -> weavon_core::Result<Pandoc> {
    let Reader::Text(reader) = weavon_bibtex::reader(format).unwrap() else {
        panic!()
    };
    reader.read(
        &Sources::from_text(input),
        &ReaderOptions::default(),
        &mut Context::pure(),
    )
}

fn write(doc: &Pandoc, format: &str) -> weavon_core::Result<String> {
    let factory = if format == "csljson" {
        weavon_citeproc::csljson::writer
    } else {
        weavon_bibtex::writer
    };
    let Writer::Text(writer) = factory(format).unwrap() else {
        panic!()
    };
    writer
        .write(doc, &WriterOptions::default(), &mut Context::pure())
        .map(|s| s.into_string())
}

fn check_read(input: &str, format: &str, target: &str, cwd: &Path) -> Option<String> {
    let output = oracle(&["-f", format, "-t", target, "-s"], input, cwd);
    match read(input, format) {
        Ok(doc) if output.status.success() => {
            let text = if target == "csljson" {
                write(&doc, target).unwrap()
            } else {
                json::to_json(&doc)
            };
            json_difference(
                &serde_json::from_slice(&output.stdout).unwrap(),
                &serde_json::from_str(&text).unwrap(),
            )
        }
        Err(error) if Some(error.exit_code()) == output.status.code() => {
            (format!("{error}\n").as_bytes() != output.stderr)
                .then(|| format!("{error} != {}", String::from_utf8_lossy(&output.stderr)))
        }
        result => Some(format!("{result:?} vs oracle exit {}", output.status)),
    }
}

fn discover() -> Vec<CommandCase> {
    let cases = command_cases(
        r#"re.search(r"(?<![\w-])(biblatex|bibtex|ris)(?![\w-])", case.command)
        or ("cite" in case.id and re.search(r"\.bib(?:tex|latex)?\b", case.command + case.stdin))"#,
    );
    assert_eq!(cases.len(), 145);
    cases
}

fn parse_markdown(input: &str, cwd: &Path) -> Pandoc {
    oracle_document("markdown", input, cwd).unwrap()
}

#[test]
#[ignore = "requires the Pandoc executable and command fixtures"]
fn bibliography_commands() {
    let (suite, cases) = (suite_dir(), discover());
    let mut count = 0;
    let mut failures = Vec::new();
    for case in &cases {
        let args = case.args();
        if args.contains(&"--citeproc") {
            continue;
        }
        count += 1;
        let input = case.stdin.as_str();
        let from = case.option("-f").unwrap_or("markdown");
        let to = case.option("-t").unwrap();
        let mismatch = if matches!(to, "bibtex" | "biblatex") {
            let expected = oracle(&args, input, &suite);
            assert!(expected.status.success());
            let doc = if from == "markdown" {
                Ok(parse_markdown(input, &suite))
            } else {
                read(input, from)
            };
            match doc.and_then(|doc| write(&doc, to)) {
                Ok(actual) => (actual.as_bytes() != expected.stdout).then(|| {
                    format!(
                        "{actual:?} != {:?}",
                        String::from_utf8_lossy(&expected.stdout)
                    )
                }),
                Err(error) => Some(error.to_string()),
            }
        } else {
            // Compare the reader's complete document before the Markdown writer runs.
            check_read(
                input,
                from,
                if to == "markdown" { "json" } else { to },
                &suite,
            )
        };
        if let Some(mismatch) = mismatch {
            failures.push(format!("{} {mismatch}", case.id));
        }
    }
    assert_eq!(count, 140);
    assert_no_failures("Command cases", count, &failures);
}

#[test]
#[ignore = "requires the Pandoc executable and the bibliography corpus"]
fn corpus() {
    let corpus = env_path("WEAVON_CORPUS");
    let mut failures = Vec::new();
    for (name, format) in [
        ("biblatex-biblatex-examples.bib", "biblatex"),
        ("inbo-packages.bib", "bibtex"),
        ("inbo-reproducible-research.bib", "bibtex"),
        ("cdc-citation.ris", "ris"),
    ] {
        let input = fs::read_to_string(corpus.join(name)).unwrap();
        if let Some(diff) = check_read(&input, format, "json", &corpus) {
            failures.push(format!("{name} {diff}"));
        }
    }
    assert_no_failures("Corpus", 4, &failures);
}

#[test]
#[ignore = "requires the Pandoc executable and the RIS conformance fixtures"]
fn ris_conformance() {
    let cases = recorded_cases("ris");
    let mut failures = Vec::new();
    for (id, input, recorded) in cases {
        let fresh = oracle(&["-f", "ris", "-t", "json"], &input, &root());
        if recorded["exit"].as_i64() != fresh.status.code().map(i64::from)
            || recorded["stdout"].as_str().unwrap().as_bytes() != fresh.stdout
            || recorded["stderr"].as_str().unwrap().as_bytes() != fresh.stderr
        {
            failures.push(format!("{id} oracle output differs from the recorded unit"));
        } else if let Some(diff) = check_read(&input, "ris", "json", &root()) {
            failures.push(format!("{id} {diff}"));
        }
    }
    assert_no_failures("RIS conformance units", 40, &failures);
}

#[test]
#[ignore = "requires the Pandoc executable, command fixtures and citation style data"]
fn citation_commands() {
    let (suite, cases) = (suite_dir(), discover());
    let data = env::var("WEAVON_CITEPROC_DATA").unwrap_or_else(|_| {
        env_path("WEAVON_ENV")
            .join("research/csl-locales")
            .to_string_lossy()
            .into_owned()
    });
    let mut count = 0;
    let mut failures = Vec::new();
    for case in &cases {
        let args = case.args();
        if !args.contains(&"--citeproc") {
            continue;
        }
        count += 1;
        let input = case.stdin.as_str();
        let mut doc = parse_markdown(input, &suite);
        if let Some(style) = case.option("--csl") {
            doc.meta.insert("csl", MetaValue::MetaString(style.into()));
        }
        let expected = oracle(&args, input, &suite);
        assert!(expected.status.success());
        if doc.meta.get("csl").is_none() && !Path::new(&data).join("default.csl").is_file() {
            let style = env_path("WEAVON_PANDOC_SRC").join("data/default.csl");
            doc.meta.insert(
                "csl",
                MetaValue::MetaString(style.to_string_lossy().as_ref().into()),
            );
        }
        let mut context = Context::new(Box::new(NativeHost));
        context.state.user_data_dir = Some(data.as_str().into());
        let mut resource = |_: &mut Context, path: &str| {
            let full = suite.join(path);
            full.is_file().then(|| full.to_string_lossy().into_owned())
        };
        let mut bib = weavon_bibtex::references;
        let hooks = Hooks {
            find_resource: &mut resource,
            yaml_references: &mut |_, _, _| panic!("No external YAML expected"),
            bib_references: Some(&mut bib),
        };
        match process_citations(&mut context, &mut doc, hooks) {
            Ok(()) => {
                let actual = oracle(
                    &["-f", "json", "-t", "markdown-citations"],
                    json::to_json(&doc),
                    &suite,
                );
                assert!(actual.status.success());
                let warnings = context
                    .log()
                    .iter()
                    .filter(|message| message.level() <= Verbosity::Warning)
                    .map(weavon_core::LogMessage::render)
                    .collect::<String>();
                if warnings.as_bytes() != expected.stderr {
                    failures.push(format!("{} warning text differs", case.id));
                    continue;
                }
                if actual.stdout != expected.stdout {
                    let actual = String::from_utf8_lossy(&actual.stdout);
                    let expected = String::from_utf8_lossy(&expected.stdout);
                    let diff = actual.lines().zip(expected.lines()).find(|(a, b)| a != b);
                    failures.push(format!(
                        "{} {diff:?} ({} vs {} lines)",
                        case.id,
                        actual.lines().count(),
                        expected.lines().count()
                    ));
                }
            }
            Err(error) => failures.push(format!("{} {error}", case.id)),
        }
    }
    assert_eq!(count, 5);
    assert_no_failures("Citation command Markdown output", count, &failures);
}

#[test]
#[ignore = "requires the Pandoc executable"]
fn syntax_and_type_probes() {
    let mut failures = Vec::new();
    let mut cases = vec![
        ("bibtex", "@book(k,)", "parenthesized entry"),
        ("bibtex", "@book{k}", "missing key delimiter"),
        ("bibtex", "@book{,title={T}}", "missing key"),
        ("bibtex", "@book{k,title=", "missing value"),
        (
            "biblatex",
            "@book{k,title={Missing brace}",
            "missing closing brace",
        ),
        (
            "biblatex",
            "@book{k,title={Title}}\n@book{k,title={Second}}",
            "duplicate entry keys",
        ),
        (
            "biblatex",
            "@book{k,title={A {lower} {ABC} Title},year={forthcoming}}",
            "protected title and date status",
        ),
        ("ris", "oops", "malformed tag"),
        ("ris", "TY-BOOK\nER  -", "tag without spaces"),
        ("ris", "TY  - BOOK\n", "missing record terminator"),
        (
            "ris",
            "TI  - Work\nER  -\nTI  - Work\nER  -",
            "generated identifiers",
        ),
        (
            "ris",
            "AU  - Jane Doe\nAU  - van der Doe, Joe\nPY  - 2020\nER  -",
            "generated names and date",
        ),
    ];
    let ris_types = "ABST ADVS AGGR ANCI ART BILL BLOG BOOK CASE CHAP CHART CLSWK COMP CONF CPAPER CTLG DATA DBASE DICT EBOOK ECHAP EDBOOK EJOUR ELEC ENCYC EQUA FIGURE GEN GOVDOC GRANT HEAR ICOMM INPR JFULL JOUR LEGAL MANSC MAP MGZN MPCT MULTI MUSIC NEWS PAMP PAT PCOMM RPRT SER SLIDE SOUND STAND STAT THES UNBILL UNPB VIDEO WEB";
    let types = ris_types
        .split_ascii_whitespace()
        .map(|ty| format!("TY  - {ty}\nID  - {ty}\nER  -\n"))
        .collect::<String>();
    cases.push(("ris", &types, "RIS entry types"));
    let duplicate_ids = "TY  - BOOK\nID  - x\nER  -\n".repeat(29);
    cases.extend([
        (
            "biblatex",
            r"@xdata{x,title={\def\Z{abab}\def\Y{\Z\Z}\def\X{\Y\Y}\X}}
@book{k,xdata=x,note={ok}} @book{l,xdata=x}",
            "inherited macro definitions",
        ),
        (
            "biblatex",
            r"@book{k,title={\def\a{xy}\def\b{\a\a}A \b{} \newcommand{\c}{zz}\c}}
@book{l,title={\textbf{\newcommand\x{QQ}}\x \renewcommand{\emph}[1]{Z}\emph{e}}}",
            "definitions after text and in groups",
        ),
        (
            "biblatex",
            r"@book{k,title={$x},subtitle={Sub},note={ok}}
@book{l,title={#1},author={$x and Doe, J.}}
@book{m,title={\begin{itemize}},publisher={Press and $x}}
@book{n,title={\verb\|a}}
@book{o,title={a \section\| b}}",
            "malformed fields",
        ),
        (
            "bibtex",
            "@book{a,year={forthcoming}} @book{b,year={Forthcoming}}
@book{c,year={1999a}} @book{d,year={n.d.}} @book{e,year={in press}}
@book{f,year={inpress}} @book{g,year={submitted}}
@book{h,year={inpreparation}} @book{i,year={c. 1900}}
@book{j,year={abc},pubstate={inpress}}",
            "year and publication status",
        ),
        (
            "biblatex",
            "@book{a,year={2020--2021},month=mar}
@book{b,year=2020,month={January}} @book{c,year=2020,month={September}}
@book{d,year=2020,month={Sept.}} @book{e,year=2020,month={Sep}}
@book{f,year=2020,month={jan}} @book{g,year=2020,month=feb}
@book{h,year=-44} @book{i,year=-5,month=mar} @book{j,year=-1} @book{k,year=0}",
            "legacy dates and months",
        ),
        (
            "biblatex",
            r#"@book{k,author={Jean de la Fontaine du Bois and Charles Louis de Secondat baron de Montesquieu and De la Cruz, Ana and {\"O}zg{\"u}r Smith and {\'e}tienne X and {\AA}ngstr{\"o}m Y and {d}e V and Ana {von}x Cruz and John {von} Neumann and {Mc}Donald W}}"#,
            "BibLaTeX name particles",
        ),
        (
            "bibtex",
            r#"@book{k(1)@x,title="Schr\"odinger" # { cat}} @book{a=b,} @book{a(b,}"#,
            "entry keys and escaped quotes",
        ),
        ("bibtex", "@book{a#b,}", "hash in key"),
        ("bibtex", "@book{a\"b,}", "quote in key"),
        ("bibtex", "@book{a%b,}", "percent in key"),
        ("bibtex", "@book{a}b,}", "brace in key"),
        ("bibtex", "@book{k,ti(t)le={T}}", "parenthesis in field name"),
        (
            "biblatex",
            "@book{a,crossref={p},author={van Gogh, Vincent}}
@book{b,xdata={x},author={van Gogh, Vincent}}
@book{c,options={useprefix=true},author={van Gogh, Vincent}}
@book{p,options={useprefix=true}} @xdata{x,options={useprefix=true}}",
            "BibLaTeX inheritance of options",
        ),
        (
            "bibtex",
            "@book{c,crossref={p},author={van Gogh, Vincent}} @book{p,options={useprefix=true}}",
            "BibTeX inheritance of options",
        ),
        (
            "ris",
            "AU  - Doe, John, Jr.\nAU  - Mary Ann van Dyke\nAU  - De la Cruz, Ana\nER  -",
            "RIS name parts",
        ),
        (
            "ris",
            "TY  - \nID  - a\nER  -\n\nID  - b\nER  -\n\n",
            "empty RIS type and blank lines between and after records",
        ),
        ("ris", &duplicate_ids, "RIS suffixes after z"),
        ("ris", "\nTY  - BOOK\nER  -", "leading blank RIS line"),
        ("ris", "   \nTY  - BOOK\nER  -", "leading RIS white space"),
        ("bibtex", "@string{a=\"x\",}", "trailing string comma"),
        ("bibtex", "@string{a=\"x\", b=\"y\"}", "multiple strings"),
        ("bibtex", "@comment junk", "comment without braces"),
    ]);
    let count = cases.len();
    for (format, input, label) in cases {
        if let Some(diff) = check_read(input, format, "json", &root()) {
            failures.push(format!("{label}: {diff}"));
        }
    }
    assert_no_failures("Syntax and type probes", count, &failures);
}

#[test]
#[ignore = "requires the Pandoc executable"]
fn writer_date_and_name_probes() {
    let entries = [
        serde_json::json!({"date-parts": [[800, 2, 3], [12345]]}),
        serde_json::json!({"date-parts": [[-5]]}),
        serde_json::json!({"date-parts": [[-44, 3]]}),
        serde_json::json!({"date-parts": [[2020, 21]]}),
        serde_json::json!({"date-parts": [[2020, 2], [2021, 3]]}),
        serde_json::json!({"raw": "2020-01-05/.."}),
        serde_json::json!("c. 1900"),
    ];
    let references = entries
        .into_iter()
        .enumerate()
        .map(|(i, issued)| {
            serde_json::json!({
                "id": i.to_string(),
                "type": "book",
                "issued": issued,
                "author": [{"given": "Plato"}],
            })
        })
        .collect::<Vec<_>>();
    let input = serde_json::to_string(&references).unwrap();
    let Reader::Text(reader) = weavon_citeproc::csljson::reader("csljson").unwrap() else {
        panic!()
    };
    let doc = reader
        .read(
            &Sources::from_text(input.as_str()),
            &ReaderOptions::default(),
            &mut Context::pure(),
        )
        .unwrap();
    let mut failures = Vec::new();
    for format in ["bibtex", "biblatex"] {
        let expected = oracle(&["-f", "csljson", "-t", format], &input, &root());
        assert!(expected.status.success());
        let actual = write(&doc, format).unwrap();
        if actual.as_bytes() != expected.stdout {
            failures.push(format!(
                "{format}:\n{actual}\nExpected:\n{}",
                String::from_utf8_lossy(&expected.stdout)
            ));
        }
    }
    assert_no_failures("Writer date and name probes", 2, &failures);
}

#[test]
#[ignore = "requires the conformance fixtures"]
fn endnote_conformance() {
    assert_replay(read, "endnotexml");
}

#[test]
#[ignore = "requires the Pandoc executable and the EndNote fixture"]
fn endnote_old_fixture() {
    let suite = suite_dir();
    let input = fs::read_to_string(suite.join("endnotexml-reader.xml")).unwrap();
    let native = fs::read_to_string(suite.join("endnotexml-reader.native")).unwrap();
    let expected = oracle(&["-f", "native", "-t", "json"], &native, &suite);
    assert!(expected.status.success());
    assert!(expected.stderr.is_empty());
    let diff = parity::check_read(read, "endnotexml", &input, 0, &expected.stdout, &[]);
    assert_eq!(diff, None);
    assert!(check_read(&input, "endnotexml", "csljson", &suite).is_none());
}

#[test]
#[ignore = "Requires the Pandoc oracle."]
fn braced_accents_in_fields() {
    let input = r"@book{x,title={{\'e}cole},author={Jos{\'e} Bob},
        note={caf{\'e} and {\'{e}}},annote={{\'e}},volume={{\'e}}}";
    for format in ["bibtex", "biblatex"] {
        assert_eq!(check_read(input, format, "json", &root()), None, "{format}");
    }
}

#[test]
#[ignore = "Requires the Pandoc oracle."]
fn longtail_bibliography_parity() {
    let csl = r#"[
      {"id":"web","type":"webpage","title":"Page","container-title":"Site"},
      {"id":"legal","type":"legal_case","title":"Case","container-title":"Reports"},
      {"id":"magazine","type":"article-magazine","title":"Title","container-title":"Magazine"},
      {"id":"news","type":"article-newspaper","title":"Title","container-title":"Newspaper"},
      {"id":"nocase","type":"book","title":"The <span class=\"nocase\">iPhone</span> Story"}
    ]"#;
    let bib = "@book{a, title={The {iPhone}}, author={Anne Smith and others}, date={1997/}}\n\
               @inbook{b, title={Chapter}, booktitle={Collection}, chapter={3}, date={1999//}}";
    let ris = "TY  - CHAP\nID  - one\nTI  - Chapter\nBT  - Collection\nPY  - 1999//\nER  -\n";
    for (from, to, input) in [
        ("csljson", "bibtex", csl),
        ("csljson", "biblatex", csl),
        ("biblatex", "biblatex", bib),
        ("bibtex", "bibtex", bib),
        ("ris", "csljson", ris),
        ("ris", "biblatex", ris),
    ] {
        let reader = if from == "csljson" {
            weavon_citeproc::csljson::reader
        } else {
            weavon_bibtex::reader
        };
        let Reader::Text(reader) = reader(from).unwrap() else {
            unreachable!();
        };
        let doc = reader
            .read(
                &Sources::from_text(input),
                &ReaderOptions::default(),
                &mut Context::pure(),
            )
            .unwrap();
        let expected = oracle(&["-f", from, "-t", to], input, &root());
        assert!(expected.status.success(), "{from} to {to}");
        assert_eq!(
            String::from_utf8(expected.stdout).unwrap(),
            write(&doc, to).unwrap(),
            "{from} to {to}",
        );
    }
}

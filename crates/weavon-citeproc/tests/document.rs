//! Whole documents through the citation filter against the oracle.
//! `tests/replay/document.txt` holds, for each case, a style, the input
//! document (Pandoc JSON from the oracle's Markdown reader) and the
//! document that <!-- fact:pandoc_version -->Pandoc 3.15<!-- /fact --> gave with `--citeproc`
//! (`tools/document_cases.py`). The cases cover sorting, disambiguation,
//! collapse, cite positions in a note style, the bibliography, links,
//! locators, `nocite` and inline references.

#![allow(
    clippy::unwrap_used,
    clippy::panic,
    reason = "a failed step stops the test with a panic"
)]

use weavon_citeproc::filter::{Hooks, process_citations};
use weavon_core::{Context, PureHost};

fn context(style: &str) -> Context {
    let mut host = PureHost::default();
    let file = |name: &str| std::fs::read(format!("tests/replay/{name}")).unwrap();
    host.files.insert("s.csl".into(), style.as_bytes().to_vec());
    host.files
        .insert("refs.json".into(), file("document-refs.json"));
    host.files
        .insert("ab.json".into(), file("document-abbreviations.json"));
    host.files.insert(
        "dd/csl/locales/locales-en-US.xml".into(),
        file("document-locale.xml"),
    );
    let mut context = Context::new(Box::new(host));
    context.state.user_data_dir = Some("dd".into());
    context
}

#[test]
fn each_document_gives_the_oracle_output() {
    let text = std::fs::read_to_string("tests/replay/document.txt").unwrap();
    let mut failures = Vec::new();
    let mut count = 0;
    for line in text.lines().filter(|l| !l.starts_with('#')) {
        let [id, style, input, expected] = line.split('\t').collect::<Vec<_>>()[..] else {
            panic!("bad line");
        };
        count += 1;
        let mut doc = weavon_ast::json::from_json(input).unwrap();
        let expected = weavon_ast::json::from_json(expected).unwrap();
        let mut context = context(style);
        let mut find = |context: &mut Context, name: &str| {
            context.host().file_exists(name).then(|| name.to_owned())
        };
        let mut yaml = |_: &mut Context, _: &str, _: &str| Ok(Vec::new());
        let hooks = Hooks {
            find_resource: &mut find,
            yaml_references: &mut yaml,
            bib_references: None,
        };
        process_citations(&mut context, &mut doc, hooks).unwrap();
        if doc != expected {
            failures.push(format!(
                "{id}\n  got:      {}\n  expected: {}",
                weavon_ast::json::to_json(&doc),
                weavon_ast::json::to_json(&expected)
            ));
        }
    }
    assert!(count >= 24);
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Runs the filter on a document of the replay style `ad` with the files
/// of `context`.
fn filter(context: &mut Context, markdown_json: &str) -> weavon_core::Result<weavon_ast::Pandoc> {
    let mut doc = weavon_ast::json::from_json(markdown_json).unwrap();
    let mut find = |context: &mut Context, name: &str| {
        context.host().file_exists(name).then(|| name.to_owned())
    };
    let mut yaml = |_: &mut Context, _: &str, _: &str| Ok(Vec::new());
    let hooks = Hooks {
        find_resource: &mut find,
        yaml_references: &mut yaml,
        bib_references: None,
    };
    process_citations(context, &mut doc, hooks)?;
    Ok(doc)
}

/// The style of the replay case `ad`.
fn replay_style() -> String {
    let text = std::fs::read_to_string("tests/replay/document.txt").unwrap();
    let line = text.lines().find(|l| l.starts_with("ad\t")).unwrap();
    line.split('\t').nth(1).unwrap().to_owned()
}

#[test]
fn invalid_document_language_is_reported_once() {
    let mut context = context(&replay_style());
    let input = r#"{"pandoc-api-version":[1,23,1],"meta":{
        "csl":{"t":"MetaString","c":"s.csl"},
        "lang":{"t":"MetaString","c":"!"}
    },"blocks":[]}"#;
    filter(&mut context, input).unwrap();
    assert_eq!(
        context
            .log()
            .iter()
            .filter(|message| { matches!(message, weavon_core::LogMessage::InvalidLang(_)) })
            .count(),
        1
    );
}

/// The JSON of one `Cite` of one key.
fn cite_json(id: &str, note: i64) -> String {
    format!(
        "{{\"t\":\"Cite\",\"c\":[[{{\"citationId\":\"{id}\",\"citationPrefix\":[],\
         \"citationSuffix\":[],\"citationMode\":{{\"t\":\"NormalCitation\"}},\
         \"citationNoteNum\":{note},\"citationHash\":0}}],[{{\"t\":\"Str\",\"c\":\"x\"}}]]}}"
    )
}

/// A document with the metadata fields and one paragraph of citations.
fn document(meta: &str, ids: &[&str], note_numbers: &[i64]) -> String {
    let cites: Vec<String> = ids
        .iter()
        .zip(note_numbers)
        .map(|(id, note)| cite_json(id, *note))
        .collect();
    format!(
        "{{\"pandoc-api-version\":[1,23,1,2],\"meta\":{{{meta}}},\
         \"blocks\":[{{\"t\":\"Para\",\"c\":[{}]}}]}}",
        cites.join(",")
    )
}

fn meta_string(key: &str, value: &str) -> String {
    format!("\"{key}\":{{\"t\":\"MetaString\",\"c\":\"{value}\"}}")
}

fn meta_list(key: &str, values: &[&str]) -> String {
    let items: Vec<String> = values
        .iter()
        .map(|v| format!("{{\"t\":\"MetaString\",\"c\":\"{v}\"}}"))
        .collect();
    format!(
        "\"{key}\":{{\"t\":\"MetaList\",\"c\":[{}]}}",
        items.join(",")
    )
}

#[test]
fn nordic_bibliography_order_matches_pandoc() {
    use weavon_ast::Block;

    let style = replay_style();
    for (language, expected) in [
        ("sv-SE", ["aahl", "ohl", "zed", "ring", "ae", "ouml"]),
        ("da", ["ohl", "zed", "ae", "ouml", "ring", "aahl"]),
        ("nb", ["ohl", "zed", "ae", "ouml", "ring", "aahl"]),
        ("nn", ["ohl", "zed", "ae", "ouml", "ring", "aahl"]),
    ] {
        let mut context = context(&style);
        context
            .host()
            .write_file(
                "nordic.json",
                br#"[
            {"id":"ouml","type":"book","author":[{"family":"\u00d6hl"}],"title":"Test"},
            {"id":"aahl","type":"book","author":[{"family":"Aahl"}],"title":"Test"},
            {"id":"zed","type":"book","author":[{"family":"Zed"}],"title":"Test"},
            {"id":"ae","type":"book","author":[{"family":"\u00c6hl"}],"title":"Test"},
            {"id":"ring","type":"book","author":[{"family":"\u00c5hl"}],"title":"Test"},
            {"id":"ohl","type":"book","author":[{"family":"Ohl"}],"title":"Test"}
        ]"#,
            )
            .unwrap();
        let input = document(
            &format!(
                "{},{},{}",
                meta_string("lang", language),
                meta_string("csl", "s.csl"),
                meta_string("bibliography", "nordic.json")
            ),
            &["ouml", "aahl", "zed", "ae", "ring", "ohl"],
            &[0; 6],
        );
        let output = filter(&mut context, &input).unwrap();
        let Some(Block::Div(bibliography)) = output.blocks.last() else {
            panic!("Missing bibliography for {language}");
        };
        let ids: Vec<_> = bibliography
            .1
            .iter()
            .filter_map(|block| match block {
                Block::Div(entry) => entry.0.id.as_str().strip_prefix("ref-"),
                _ => None,
            })
            .collect();
        assert_eq!(ids, expected, "{language}");
    }
}

/// A host that reads only with a limit, and records each limit.
struct LimitedHost {
    files: std::collections::BTreeMap<String, Vec<u8>>,
    reads: std::sync::Arc<std::sync::Mutex<Vec<(String, usize)>>>,
}

impl weavon_core::Host for LimitedHost {
    fn read_file(&mut self, path: &str) -> std::io::Result<Vec<u8>> {
        panic!("a read of {path} with no limit");
    }

    fn read_file_limited(&mut self, path: &str, max_bytes: usize) -> std::io::Result<Vec<u8>> {
        self.reads
            .lock()
            .unwrap()
            .push((path.to_owned(), max_bytes));
        let bytes = self
            .files
            .get(path)
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
        if bytes.len() > max_bytes {
            return Err(std::io::Error::from(std::io::ErrorKind::FileTooLarge));
        }
        Ok(bytes.clone())
    }

    fn file_exists(&mut self, path: &str) -> bool {
        self.files.contains_key(path)
    }
}

/// GPT 6.2 Sol r-b98611b-16bf516 finding 3: the style, the locale, the
/// bibliographies and the abbreviations are read with the limit
/// `max_resource_size`, and the bibliographies share one budget.
#[test]
fn each_file_is_read_with_the_resource_limit() {
    let refs = std::fs::read("tests/replay/document-refs.json").unwrap();
    let limit = 100_000usize;
    let mut padded = refs.clone();
    padded.resize(60_000, b' ');
    let mut files = std::collections::BTreeMap::new();
    files.insert("s.csl".to_owned(), replay_style().into_bytes());
    files.insert("refs1.json".to_owned(), padded.clone());
    files.insert("refs2.json".to_owned(), padded);
    files.insert("big.json".to_owned(), vec![b' '; limit + 1]);
    files.insert(
        "ab.json".to_owned(),
        std::fs::read("tests/replay/document-abbreviations.json").unwrap(),
    );
    files.insert(
        "dd/csl/locales/locales-en-US.xml".to_owned(),
        std::fs::read("tests/replay/document-locale.xml").unwrap(),
    );
    let run = |meta: String| {
        let reads = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let host = LimitedHost {
            files: files.clone(),
            reads: std::sync::Arc::clone(&reads),
        };
        let mut context = Context::new(Box::new(host));
        context.state.user_data_dir = Some("dd".into());
        context.limits.max_resource_size = u64::try_from(limit).unwrap();
        let result = filter(&mut context, &document(&meta, &["z"], &[1]))
            .map(|_| ())
            .map_err(|e| e.to_string());
        let reads = reads.lock().unwrap().clone();
        (result, reads)
    };
    let csl = meta_string("csl", "s.csl");
    let abbreviations = meta_string("citation-abbreviations", "ab.json");
    let (result, reads) = run(format!(
        "{csl},{abbreviations},{}",
        meta_list("bibliography", &["refs1.json"])
    ));
    assert_eq!(result, Ok(()));
    for file in [
        "s.csl",
        "dd/csl/locales/locales-en-US.xml",
        "refs1.json",
        "ab.json",
    ] {
        assert!(
            reads.contains(&(file.to_owned(), limit)),
            "{file}: {reads:?}"
        );
    }
    let (result, _) = run(format!(
        "{csl},{}",
        meta_list("bibliography", &["big.json"])
    ));
    assert_eq!(
        result,
        Err("big.json: the file is larger than 100000 bytes (a Weavon limit)".to_owned())
    );
    let (result, reads) = run(format!(
        "{csl},{}",
        meta_list("bibliography", &["refs1.json", "refs2.json"])
    ));
    assert_eq!(
        result,
        Err(
            "refs2.json: the bibliography files are larger than 100000 bytes in all (a Weavon limit)"
                .to_owned()
        )
    );
    assert!(reads.contains(&("refs2.json".to_owned(), limit - 60_000)));
}

/// Finding 9: a `nocite` key with no reference gives no warning; a cited
/// key with no reference does.
#[test]
fn only_a_cited_missing_key_gives_a_warning() {
    let warnings = |ids: &[&str]| {
        let mut context = context(&replay_style());
        let meta = format!(
            "{},{},\"nocite\":{{\"t\":\"MetaInlines\",\"c\":[{},{}]}}",
            meta_string("csl", "s.csl"),
            meta_string("bibliography", "refs.json"),
            cite_json("missing2", 0),
            cite_json("z", 0)
        );
        filter(&mut context, &document(&meta, ids, &[1, 2])).unwrap();
        context
            .log()
            .iter()
            .map(|m| m.render())
            .filter(|text| text.contains("not found"))
            .collect::<Vec<_>>()
    };
    assert_eq!(warnings(&["z"]), Vec::<String>::new());
    assert_eq!(warnings(&["missing2"]).len(), 1);
}

/// Finding 12: a missing absolute bibliography gives the I/O error of the
/// oracle (exit code 1), not the error of the resource path.
#[test]
fn a_missing_absolute_bibliography_is_an_io_error() {
    let mut context = context(&replay_style());
    let meta = format!(
        "{},{}",
        meta_string("csl", "s.csl"),
        meta_list("bibliography", &["/abs/missing.json"])
    );
    let error = filter(&mut context, &document(&meta, &["z"], &[1])).unwrap_err();
    assert_eq!(
        error.to_string(),
        "/abs/missing.json: withBinaryFile: does not exist (No such file or directory)"
    );
    assert_eq!(error.exit_code(), 1);
}

/// Finding 5: note numbers at the ends of the range of `Int` wrap as in
/// Haskell; the position test does not overflow.
#[test]
fn extreme_note_numbers_do_not_overflow() {
    let text = std::fs::read_to_string("tests/replay/document.txt").unwrap();
    let line = text.lines().find(|l| l.starts_with("note\t")).unwrap();
    let style = line.split('\t').nth(1).unwrap().to_owned();
    for notes in [
        [i64::MIN, i64::MAX],
        [i64::MAX, i64::MIN],
        [i64::MAX, i64::MAX],
    ] {
        let mut context = context(&style);
        let meta = format!(
            "{},{}",
            meta_string("csl", "s.csl"),
            meta_string("bibliography", "refs.json")
        );
        let doc = filter(&mut context, &document(&meta, &["z", "z"], &notes)).unwrap();
        assert!(
            weavon_ast::json::to_json(&doc).contains("Zeller"),
            "{notes:?}"
        );
    }
}

#[test]
fn a_document_without_citations_or_references_skips_the_default_style() {
    for metadata in [
        String::new(),
        format!(
            r#""link-citations":{{"t":"MetaBool","c":true}},"nocite":{{"t":"MetaInlines","c":[{}]}}"#,
            cite_json("*", 1)
        ),
        r#""references":{"t":"MetaList","c":[]},"bibliography":{"t":"MetaList","c":[]}"#.into(),
    ] {
        let input = document(&metadata, &[], &[]);
        let mut context = Context::pure();
        let expected = weavon_ast::json::from_json(&input).unwrap();
        assert_eq!(filter(&mut context, &input).unwrap(), expected);
        assert!(context.log().is_empty());
    }

    let mut context = Context::pure();
    let with_citation = document("", &["unknown"], &[1]);
    let output = filter(&mut context, &with_citation).unwrap();
    assert!(weavon_ast::json::to_json(&output).contains("unknown?"));
    assert_eq!(context.log().len(), 1);
    let with_style = document(r#""csl":{"t":"MetaString","c":"missing.csl"}"#, &[], &[]);
    assert!(
        matches!(filter(&mut context, &with_style), Err(weavon_core::Error::ResourceNotFound(name)) if name == "missing.csl")
    );
}

#[test]
fn an_external_bibliography_reader_can_recognize_biblatex_files() {
    let mut host = PureHost::default();
    host.files
        .insert("s.csl".into(), replay_style().into_bytes());
    host.files
        .insert("refs.BIBLATEX".into(), b"reference".to_vec());
    host.files.insert(
        "dd/csl/locales/locales-en-US.xml".into(),
        std::fs::read("tests/replay/document-locale.xml").unwrap(),
    );
    let mut context = Context::new(Box::new(host));
    context.state.user_data_dir = Some("dd".into());
    let input = document(
        r#""csl":{"t":"MetaString","c":"s.csl"},"bibliography":{"t":"MetaString","c":"refs.BIBLATEX"}"#,
        &[],
        &[],
    );
    let error = filter(&mut context, &input).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("does not support the bibliography format of refs.BIBLATEX")
    );

    let mut doc = weavon_ast::json::from_json(&input).unwrap();
    let mut find = |context: &mut Context, name: &str| {
        context.host().file_exists(name).then(|| name.to_owned())
    };
    let mut yaml = |_: &mut Context, _: &str, _: &str| Ok(Vec::new());
    let mut called = false;
    let mut bib = |_: &mut Context, text: &str, file: &str, format| {
        assert_eq!(text, "reference");
        assert_eq!(file, "refs.BIBLATEX");
        assert_eq!(format, weavon_citeproc::filter::BibFormat::BibLaTeX);
        called = true;
        Ok(Vec::new())
    };
    process_citations(
        &mut context,
        &mut doc,
        Hooks {
            find_resource: &mut find,
            yaml_references: &mut yaml,
            bib_references: Some(&mut bib),
        },
    )
    .unwrap();
    assert!(called);
}

#[test]
fn wave10_documents_match_the_oracle() {
    compare_documents(include_str!("replay/wave10-engine.txt"));
}

/// `tools/edge_engine.py` records the replay file.
#[test]
fn aliases_date_ranges_and_gbt_7714_match_the_oracle() {
    compare_documents(include_str!("replay/edge-engine.txt"));
}

fn compare_documents(replay: &str) {
    use weavon_ast::MetaValue;

    let mut failures = Vec::new();
    for line in replay.lines().filter(|line| !line.starts_with('#')) {
        let [id, style, input, files, metadata, expected] =
            line.split('\t').collect::<Vec<_>>()[..]
        else {
            panic!("Invalid replay row");
        };
        let parse_meta = |meta: &str| {
            let json = format!(r#"{{"pandoc-api-version":[1,23,1],"meta":{meta},"blocks":[]}}"#);
            weavon_ast::json::from_json(&json).unwrap().meta
        };
        let mut host = PureHost::default();
        for (name, value) in parse_meta(files).0 {
            let MetaValue::MetaString(contents) = value else {
                panic!("Invalid fixture file");
            };
            host.files.insert(name, contents.into_string().into_bytes());
        }
        host.files.insert("s.csl".into(), style.as_bytes().to_vec());
        host.files.insert(
            "dd/csl/locales/locales-en-US.xml".into(),
            include_bytes!("replay/document-locale.xml").to_vec(),
        );
        let mut context = Context::new(Box::new(host));
        context.state.user_data_dir = Some("dd".into());
        let metadata = parse_meta(metadata);
        let mut find = |context: &mut Context, name: &str| {
            context.host().file_exists(name).then(|| name.to_owned())
        };
        let mut yaml = |_: &mut Context, _: &str, _: &str| Ok(Vec::new());
        let mut bib = |_: &mut Context, _: &str, path: &str, _| {
            let Some(MetaValue::MetaList(references)) = metadata.get(path) else {
                panic!("Missing metadata for {path}");
            };
            Ok(references.clone())
        };
        let mut doc = weavon_ast::json::from_json(input).unwrap();
        let expected = weavon_ast::json::from_json(expected).unwrap();
        process_citations(
            &mut context,
            &mut doc,
            Hooks {
                find_resource: &mut find,
                yaml_references: &mut yaml,
                bib_references: Some(&mut bib),
            },
        )
        .unwrap();
        if doc != expected {
            let index = doc
                .blocks
                .iter()
                .zip(&expected.blocks)
                .position(|(a, b)| a != b);
            let got = index.map_or(doc.blocks.as_slice(), |n| &doc.blocks[n..=n]);
            let want = index.map_or(expected.blocks.as_slice(), |n| &expected.blocks[n..=n]);
            failures.push(format!("{id}\n  got: {got:?}\n  expected: {want:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn embedded_default_style_matches_pandoc_3_15_all_types_and_en_gb() {
    let refs = br#"[
        {"id":"a","type":"article-journal","title":"Title one","author":[{"family":"Doe","given":"Jane"},{"family":"Roe","given":"R. S."}],"issued":{"date-parts":[[2020]]},"container-title":"J","volume":"3","issue":"2","page":"1-10","DOI":"10.1/x"},
        {"id":"b","type":"book","title":"Book: sub","author":[{"family":"van Gogh","given":"V"}],"issued":{"date-parts":[[2019]]},"publisher":"P","publisher-place":"L"},
        {"id":"c","type":"chapter","title":"Chap","author":[{"family":"Li","given":"X"}],"editor":[{"family":"Ed","given":"E"}],"container-title":"Coll","issued":{"date-parts":[[2018]]},"page":"3-4","publisher":"Q"},
        {"id":"d","type":"webpage","title":"Web","URL":"http://x.org","accessed":{"date-parts":[[2021,2,3]]}},
        {"id":"e","type":"article-newspaper","title":"News","container-title":"NYT","issued":{"date-parts":[[2017,5,6]]}},
        {"id":"f","type":"thesis","title":"Th","author":[{"family":"Z","given":"Y"}],"genre":"PhD","publisher":"U","issued":{"date-parts":[[2016]]}},
        {"id":"g","type":"report","title":"Rep","author":[{"literal":"Org"}],"issued":{"date-parts":[[2015]]},"number":"7"},
        {"id":"h","type":"legal_case","title":"A v. B","issued":{"date-parts":[[1999]]},"volume":"1","container-title":"F.2d","page":"5","authority":"S.D.N.Y."}
    ]"#;
    let run_lang = |lang: Option<&str>| {
        let mut host = PureHost::default();
        host.files.insert("refs.json".into(), refs.to_vec());
        let mut context = Context::new(Box::new(host));
        let meta = match lang {
            Some(l) => format!(
                "{},{}",
                meta_string("bibliography", "refs.json"),
                meta_string("lang", l)
            ),
            None => meta_string("bibliography", "refs.json"),
        };
        let input = document(
            &meta,
            &["a", "b", "c", "d", "e", "f", "g", "h"],
            &[0, 0, 0, 0, 0, 0, 0, 0],
        );
        let doc = filter(&mut context, &input).unwrap();
        doc.blocks
            .iter()
            .map(|block| weavon_core::shared::stringify_blocks(std::slice::from_ref(block)))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let us = run_lang(None);
    assert!(us.contains("In Coll, edited by E. Ed. Q."), "{us}");
    assert!(us.contains("Org. 2015. Rep. No. 7."), "{us}");
    assert!(
        us.contains("“Web.” n.d. Accessed February 3, 2021. http://x.org."),
        "{us}"
    );
    let japanese = run_lang(Some("ja-JP"));
    assert!(japanese.contains("2019年"), "{japanese}");
    let gb = run_lang(Some("en-GB"));
    assert!(
        gb.contains("Li, X. 2018. ‘Chap’. In Coll, edited by E. Ed. Q."),
        "{gb}"
    );
    assert!(gb.contains("Org. 2015. Rep. No. 7."), "{gb}");
    assert!(
        gb.contains("‘Web’. n.d. Accessed 3 February 2021. http://x.org."),
        "{gb}"
    );
}

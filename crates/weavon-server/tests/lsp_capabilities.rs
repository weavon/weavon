//! Protocol tests of the document features of `weavon lsp`.

#![allow(
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

mod lsp_support;

use lsp_support::{Client, Folder, apply, position};
use serde_json::{Value, json};

const URI: &str = "untitled:doc.md";

const SAMPLE: &str = "---\ntitle: T\nlang: en\n---\n\n# One *big* `x`\n\nText **bold** and [a link](#two) with $x^2$.\nSee [@smith] and [^n].\n\n[^n]: The 😀 note.\n\n## Two\n\n- a\n- b\n\n  more\n\n::: {.callout-note}\nInside.\n:::\n\n```rust\nfn x() {}\n```\n\n# Three\n\nEnd.\n";

fn client() -> Client {
    Client::start(None, json!({}))
}

#[test]
fn lsp_capabilities_are_in_the_initialize_response() {
    let plain = client();
    let caps = &plain.capabilities;
    assert_eq!(caps["textDocumentSync"]["change"], 2);
    for provider in [
        "documentFormattingProvider",
        "workspaceSymbolProvider",
        "foldingRangeProvider",
        "inlayHintProvider",
        "renameProvider",
    ] {
        assert_eq!(caps[provider], true, "{provider}");
    }
    let tokens = &caps["semanticTokensProvider"];
    assert_eq!(tokens["full"], true);
    assert_eq!(tokens["legend"]["tokenTypes"][0], "heading");
    assert_eq!(tokens["legend"]["tokenModifiers"], json!([]));
    let prepare = Client::start(
        None,
        json!({"textDocument": {"rename": {"prepareSupport": true}}}),
    );
    assert_eq!(
        prepare.capabilities["renameProvider"],
        json!({"prepareProvider": true})
    );
}

/// Sends a request with only a document.
fn document(client: &mut Client, method: &str, uri: &str) -> Value {
    client.request(method, json!({"textDocument": {"uri": uri}}))
}

/// The features whose results depend on each character of the text.
fn state(client: &mut Client, uri: &str) -> Value {
    let symbols = document(client, "textDocument/documentSymbol", uri);
    let tokens = document(client, "textDocument/semanticTokens/full", uri);
    let folds = document(client, "textDocument/foldingRange", uri);
    let formatted = document(client, "textDocument/formatting", uri);
    json!([symbols, tokens, folds, formatted, client.diagnostics])
}

struct Random(u64);

impl Random {
    fn below(&mut self, limit: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % limit as u64).unwrap()
    }
}

/// The text as a client keeps it: UTF-16 units. The function changes a unit
/// index into a line and a column with no code of the server.
fn client_position(units: &[u16], at: usize) -> Value {
    let newline = u16::from(b'\n');
    let line = units[..at].iter().filter(|unit| **unit == newline).count();
    let start = units[..at].iter().rposition(|unit| *unit == newline);
    json!({"line": line, "character": at - start.map_or(0, |start| start + 1)})
}

#[test]
fn lsp_capabilities_random_incremental_edits_equal_a_full_sync() {
    const PARTS: &[&str] = &[
        "a",
        "é",
        "漢字",
        "😀",
        "👨‍👩‍👧",
        "\n",
        "\n\n",
        "\r\n",
        "# ",
        "*",
        "`",
        "[^n]",
        "$x$",
        " ",
        "@smith",
        "{#id}",
        "---\n",
        "",
    ];
    let mut random = Random(0x9E37_79B9_7F4A_7C15);
    let mut incremental = client();
    let mut full = client();
    for round in 0..12 {
        let mut units: Vec<u16> = SAMPLE.encode_utf16().collect();
        incremental.open(URI, "markdown", SAMPLE);
        full.open(URI, "markdown", SAMPLE);
        for step in 0..25 {
            let mut changes = Vec::new();
            for _ in 0..=random.below(4) {
                let mut index = || {
                    let mut at = random.below(units.len() + 1);
                    let low = |unit: &u16| (0xDC00..0xE000).contains(unit);
                    let after_cr = at > 0 && units[at - 1] == u16::from(b'\r');
                    if units.get(at).is_some_and(low) || after_cr {
                        at -= 1;
                    }
                    at
                };
                let (a, b) = (index(), index());
                let start = a.min(b);
                let end = a.max(b).min(start + 12);
                let split = units
                    .get(end)
                    .is_some_and(|unit| (0xDC00..0xE000).contains(unit) || *unit == 10);
                let end = if split && end > start { end - 1 } else { end };
                let text: String = (0..random.below(4))
                    .map(|_| PARTS[random.below(PARTS.len())])
                    .collect();
                if random.below(20) == 0 {
                    units = text.encode_utf16().collect();
                    changes.push(json!({"text": text}));
                    continue;
                }
                changes.push(json!({
                    "range": {
                        "start": client_position(&units, start),
                        "end": client_position(&units, end),
                    },
                    "text": text,
                }));
                units.splice(start..end, text.encode_utf16());
            }
            let text = String::from_utf16(&units).unwrap();
            incremental.change(URI, json!(changes));
            assert_tokens_in_lines(&mut incremental, URI, &text);
            full.change(URI, json!([{"text": text}]));
            assert_eq!(
                state(&mut incremental, URI),
                state(&mut full, URI),
                "round {round}, step {step}, text {text:?}"
            );
        }
    }
}

#[test]
fn lsp_capabilities_an_incremental_edit_uses_utf16_columns() {
    let mut client = client();
    client.open(URI, "markdown", "# 漢😀b\n\nx\n");
    // The column of `b` counts both halves of the surrogate pair of `😀`.
    let change = json!([{
        "range": {"start": {"line": 0, "character": 5}, "end": {"line": 2, "character": 1}},
        "text": "é\n\n## Second",
    }]);
    client.change(URI, change);
    let symbols = document(&mut client, "textDocument/documentSymbol", URI);
    assert_eq!(symbols[0]["name"], "漢😀é");
    assert_eq!(symbols[0]["children"][0]["name"], "Second");
    let change = json!([
        {"range": {"start": {"line": 0, "character": 99}, "end": {"line": 0, "character": 99}}, "text": "!"},
        {"range": {"start": {"line": 3, "character": 0}, "end": {"line": 3, "character": 0}}, "text": "# End\n"},
    ]);
    client.change(URI, change);
    let symbols = document(&mut client, "textDocument/documentSymbol", URI);
    assert_eq!(symbols[0]["name"], "漢😀é!");
    assert_eq!(symbols[1]["name"], "End");
}

#[test]
fn lsp_capabilities_utf8_columns_after_the_client_asks_for_them() {
    let mut client = Client::start(
        None,
        json!({"general": {"positionEncodings": ["utf-8", "utf-16"]}}),
    );
    assert_eq!(client.capabilities["positionEncoding"], "utf-8");
    client.open(URI, "markdown", "# 😀b\n");
    let range = json!({"start": {"line": 0, "character": 6}, "end": {"line": 0, "character": 7}});
    client.change(URI, json!([{"range": range, "text": "c"}]));
    let symbols = document(&mut client, "textDocument/documentSymbol", URI);
    assert_eq!(symbols[0]["name"], "😀c");
}

/// Returns `(depth, name, start line, end line)` of each symbol in text order.
fn outline(client: &mut Client, uri: &str) -> Vec<(usize, String, u64, u64)> {
    let symbols = document(client, "textDocument/documentSymbol", uri);
    let mut out = Vec::new();
    let mut open = vec![(1, symbols.as_array().unwrap().iter())];
    while let Some((depth, list)) = open.last_mut() {
        let depth = *depth;
        let Some(symbol) = list.next() else {
            open.pop();
            continue;
        };
        let line = |end: &str| symbol["range"][end]["line"].as_u64().unwrap();
        let name = symbol["name"].as_str().unwrap().to_owned();
        out.push((depth, name, line("start"), line("end")));
        open.push((depth + 1, symbol["children"].as_array().unwrap().iter()));
    }
    out
}

#[test]
fn lsp_capabilities_document_symbols_nest_by_heading_level() {
    let mut client = client();
    let cases = [
        ("org", "* A\n*** B\n** C\n* D\n"),
        ("asciidoc", "= T\n\n== A\n\n==== B\n\n=== C\n\n== D\n"),
        ("typst", "= A\n=== B\n== C\n= D\n"),
        ("mediawiki", "= A =\n=== B ===\n== C ==\n= D =\n"),
        ("markdown", "# A\n### B\n## C\n# D\n"),
        (
            "rst",
            "A\n=\n\nB\n-\n\nC\n-\n\nD\n=\n\nE\n-\n\nF\n~\n\nG\n^\n",
        ),
    ];
    for (format, text) in cases {
        let uri = format!("untitled:symbols.{format}");
        client.open(&uri, format, text);
        let found = outline(&mut client, &uri);
        let found: Vec<(usize, &str)> = found
            .iter()
            .map(|(depth, name, ..)| (*depth, name.as_str()))
            .collect();
        let expected: &[(usize, &str)] = match format {
            "rst" => &[
                (1, "A"),
                (2, "B"),
                (2, "C"),
                (1, "D"),
                (2, "E"),
                (3, "F"),
                (4, "G"),
            ],
            _ => &[(1, "A"), (2, "B"), (2, "C"), (1, "D")],
        };
        assert_eq!(found, expected, "{format}");
    }
}

#[test]
fn lsp_capabilities_document_symbols_have_a_limited_depth() {
    const COUNT: usize = 5000;
    let mut client = client();
    let text: String = (1..=COUNT)
        .map(|level| format!("{} H{level}\n", "*".repeat(level)))
        .collect();
    client.open("untitled:deep.org", "org", &text);
    let found = outline(&mut client, "untitled:deep.org");
    assert_eq!(found.len(), COUNT);
    let end = COUNT as u64;
    let first: Vec<(usize, &str, u64, u64)> = found[..7]
        .iter()
        .map(|(depth, name, start, end)| (*depth, name.as_str(), *start, *end))
        .collect();
    let expected = [
        (1, "H1", 0, end),
        (2, "H2", 1, end),
        (3, "H3", 2, end),
        (4, "H4", 3, end),
        (5, "H5", 4, end),
        (6, "H6", 5, 6),
        (6, "H7", 6, 7),
    ];
    assert_eq!(first, expected);
    assert_eq!(found[COUNT - 1], (6, format!("H{COUNT}"), end - 1, end));
}

#[test]
fn lsp_capabilities_folding_ranges_of_sections_and_blocks() {
    let mut client = client();
    client.open(URI, "markdown", SAMPLE);
    let folds = document(&mut client, "textDocument/foldingRange", URI);
    let folds: Vec<(u64, u64)> = folds
        .as_array()
        .unwrap()
        .iter()
        .map(|fold| {
            let line = |key: &str| fold[key].as_u64().unwrap();
            (line("startLine"), line("endLine"))
        })
        .collect();
    let expected = [
        (0, 3),   // front matter
        (5, 25),  // One
        (12, 25), // Two
        (27, 29), // Three
        (14, 17), // list
        (19, 21), // callout
        (23, 25), // code block
    ];
    assert_eq!(folds, expected);
}

#[test]
fn lsp_capabilities_line_ends_do_not_change_a_position() {
    let mut client = client();
    let html = "<h1 id=\"a\">A</h1>\n\n<p>b\n<em>c\nd</em></p>\n\n<h2>E</h2>\n";
    let text = SAMPLE.replace("# Three", "#### Three [x](#nope)");
    for (language, text) in [("markdown", text.as_str()), ("html", html)] {
        let mut results = Vec::new();
        for text in [text.to_owned(), text.replace('\n', "\r\n")] {
            for text in [text.clone(), format!("\u{feff}{text}")] {
                client.open(URI, language, &text);
                let mut found = state(&mut client, URI);
                found[3].take();
                results.push(found);
            }
        }
        assert_ne!(results[0][0], json!([]), "{language}");
        let problems = results[0][4].as_array().unwrap();
        assert_eq!(problems.is_empty(), language == "html", "{problems:?}");
        assert_eq!(results[0], results[2], "{language}");
        assert_eq!(results[1], results[3], "{language}, byte order mark");
    }
}

/// Decodes semantic tokens into `(type, text)`.
fn tokens(client: &mut Client, uri: &str, text: &str) -> Vec<(String, String)> {
    let legend = client.capabilities["semanticTokensProvider"]["legend"]["tokenTypes"].clone();
    let data = document(client, "textDocument/semanticTokens/full", uri);
    let data: Vec<usize> = data["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|number| number.as_u64().unwrap() as usize)
        .collect();
    let lines: Vec<Vec<u16>> = text.lines().map(|l| l.encode_utf16().collect()).collect();
    let (mut line, mut column) = (0, 0);
    data.chunks(5)
        .map(|token| {
            column = if token[0] == 0 {
                column + token[1]
            } else {
                token[1]
            };
            line += token[0];
            let word = String::from_utf16(&lines[line][column..column + token[2]]).unwrap();
            (legend[token[3]].as_str().unwrap().to_owned(), word)
        })
        .collect()
}

fn assert_tokens_in_lines(client: &mut Client, uri: &str, text: &str) {
    for (kind, word) in tokens(client, uri, text) {
        assert!(!word.is_empty(), "{kind}: {text:?}");
    }
}

#[test]
fn lsp_capabilities_semantic_tokens_name_each_part() {
    let mut client = client();
    client.open(URI, "markdown", SAMPLE);
    let found = tokens(&mut client, URI, SAMPLE);
    let found: Vec<(&str, &str)> = found
        .iter()
        .map(|(a, b)| (a.as_str(), b.as_str()))
        .collect();
    let expected = [
        ("heading", "# One "),
        ("emphasis", "*big*"),
        ("heading", " "),
        ("code", "`x`"),
        ("strong", "**bold**"),
        ("link", "[a link](#two)"),
        ("math", "$x^2$"),
        ("citation", "@smith"),
        ("footnote", "n"),
        ("footnote", "n"),
        ("heading", "## Two"),
        ("heading", "# Three"),
    ];
    assert_eq!(found, expected);
}

#[test]
fn lsp_capabilities_semantic_tokens_stay_in_their_lines() {
    let mut client = client();
    let cases: &[(&str, &[usize])] = &[
        (
            "*a\nhello world*\n\n*longer line\nb*\n",
            &[0, 0, 2, 1, 0, 1, 0, 12, 1, 0, 2, 0, 12, 1, 0, 1, 0, 2, 1, 0],
        ),
        // `é` is one UTF-16 unit and `😀` is two.
        (
            "é **😀é\n漢😀 `x\ny` z**\n",
            &[
                0, 2, 5, 2, 0, 1, 0, 4, 2, 0, 0, 4, 2, 3, 0, 1, 0, 2, 3, 0, 0, 2, 4, 2, 0,
            ],
        ),
        (
            "One 😀\n===\n\n$$\nx\n$$\n",
            &[
                0, 0, 6, 0, 0, 1, 0, 3, 0, 0, 2, 0, 2, 6, 0, 1, 0, 1, 6, 0, 1, 0, 2, 6, 0,
            ],
        ),
        ("*a\nb*", &[0, 0, 2, 1, 0, 1, 0, 2, 1, 0]),
    ];
    for (text, expected) in cases {
        for text in [(*text).to_owned(), text.replace('\n', "\r\n")] {
            client.open(URI, "markdown", &text);
            let found = document(&mut client, "textDocument/semanticTokens/full", URI);
            assert_eq!(found["data"], json!(expected), "{text:?}");
        }
    }
}

#[test]
fn lsp_capabilities_inlay_hints_of_citations_notes_and_broken_links() {
    let folder = Folder::new("lsp-hints");
    folder.write(
        "refs.bib",
        "@book{smith, author={Smith, Ann and Jones, Bo}, year={2020}, title={T}}\n",
    );
    folder.write("other.md", "# Real\n");
    let text = "---\nbibliography: refs.bib\n---\n\nSee @smith and @nobody.[^n]\n\n[^n]: A short note.\n\n[good](other.md#real) [bad](other.md#fake)\n";
    let uri = folder.write("doc.md", text);
    let mut client = Client::start(Some(&folder.0), json!({}));
    client.open(&uri, "markdown", text);
    let mut hints = |from: u64, to: u64| -> Vec<(u64, u64, String)> {
        let range =
            json!({"start": {"line": from, "character": 0}, "end": {"line": to, "character": 0}});
        let params = json!({"textDocument": {"uri": uri}, "range": range});
        let hints = client.request("textDocument/inlayHint", params);
        let hints = hints.as_array().unwrap().iter().map(|hint| {
            let position = &hint["position"];
            (
                position["line"].as_u64().unwrap(),
                position["character"].as_u64().unwrap(),
                hint["label"].as_str().unwrap().to_owned(),
            )
        });
        hints.collect()
    };
    let line = |line, character, label: &str| (line, character, label.to_owned());
    assert_eq!(
        hints(0, 9),
        [
            line(4, 10, "Smith 2020"),
            line(4, 26, "A short note."),
            line(8, 41, "no target"),
        ]
    );
    assert_eq!(hints(7, 9), [line(8, 41, "no target")]);
}

/// Returns `(key, detail)` of each bibliography key that the completion of
/// `@` offers for the text of a bibliography file.
fn bibliography(folder: &Folder, bib: &str) -> Vec<(String, String)> {
    folder.write("refs.bib", bib);
    let text = "---\nbibliography: refs.bib\n---\n\n@";
    let uri = folder.write("doc.md", text);
    let mut client = Client::start(Some(&folder.0), json!({}));
    client.open(&uri, "markdown", text);
    let at = json!({"line": 4, "character": 1});
    let found = client.at("textDocument/completion", &uri, &at);
    let items = found["items"].as_array().unwrap().iter();
    items
        .map(|item| {
            let part = |key: &str| item[key].as_str().unwrap().to_owned();
            (part("label"), part("detail"))
        })
        .collect()
}

#[test]
fn lsp_capabilities_bibliography_entries_of_each_form() {
    let folder = Folder::new("lsp-bib-forms");
    let cases: &[(&str, &[(&str, &str)])] = &[
        (
            "@Book{a, AUTHOR = {Ann {de} Vos}, Title = \"The {B}ig\n  One\", year = 2020}\n",
            &[("a", "Ann de Vos (2020) The Big One")],
        ),
        (
            "@book{a, year=1, title={A}} @misc(b, title = {B) b}, year = \"2\")@misc{c,year=3}",
            &[("a", " (1) A"), ("b", " (2) B) b"), ("c", " (3) ")],
        ),
        // The names in a value and in a longer name are not fields.
        (
            "@book{a, booktitle={No}, note={x, title = {No}, @misc{no, year=1}}, title={Yes}}",
            &[("a", " () Yes")],
        ),
        // A quotation mark in braces does not end a value.
        (
            "@book{a, title = \"A {\"}b{\"} c\", author = \"X\" # \" title = \" # y, year = 3}",
            &[("a", "X (3) A \"b\" c")],
        ),
        (
            "@book{a, title={A\n  @book{b, title={B}, year={2\n@book{c,\n@book{d, year=\n@book{e}\n@book{\n@book{f, title=\"F",
            &[
                ("a", " () A"),
                ("b", " (2) B"),
                ("c", " () "),
                ("d", " () "),
                ("f", " () F"),
            ],
        ),
        (
            "@book{a, abstract={x\n@home y\n  @b.c (d)}, year={4}}\nann@example.org {x, year=1}",
            &[("a", " (4) ")],
        ),
        (
            "@string{x = \"y\"}\n@comment{@book{in, year=1}}\n@book{漢é, title={😀}}",
            &[("in", " (1) "), ("漢é", " () 😀")],
        ),
    ];
    for (bib, expected) in cases {
        let found = bibliography(&folder, bib);
        let found: Vec<(&str, &str)> = found
            .iter()
            .map(|(key, detail)| (key.as_str(), detail.as_str()))
            .collect();
        assert_eq!(found, *expected, "{bib}");
    }
}

#[test]
fn lsp_capabilities_bibliography_time_grows_with_the_length() {
    let folder = Folder::new("lsp-bib-time");
    let shapes = [
        "@a{k,",
        "@a(k,",
        "@a{",
        "@a(",
        "@",
        "@a ",
        "@a{k,title=",
        "@a{k,title={",
        "@a{k,title=\"",
        "@a{k,\n",
        "\n@a{k,title={",
        "\n@a{k,title=\"{",
        "\n @a",
        "@a{k\n",
    ];
    for shape in shapes {
        let start = std::time::Instant::now();
        bibliography(&folder, &shape.repeat(200_000 / shape.len()));
        let time = start.elapsed();
        if std::env::var_os("WEAVON_TIMING").is_some() {
            assert!(time.as_secs() < 5, "{shape:?}: {time:?}");
        }
    }
}

#[test]
fn lsp_capabilities_outline_of_a_text_with_a_line_that_starts_with_an_accent() {
    let mut client = client();
    for (language, heading) in [
        ("org", "* One"),
        ("rst", "One\n==="),
        ("asciidoc", "== One"),
        ("typst", "= One"),
        ("mediawiki", "= One ="),
        ("djot", "# One"),
        ("markdown", "# One"),
    ] {
        let text = format!("Élan\n\n{heading}\n\n\u{301}é 😀\n");
        client.open(URI, language, &text);
        let found = document(&mut client, "textDocument/documentSymbol", URI);
        assert_eq!(found[0]["name"], "One", "{language}: {found}");
    }
}

#[test]
fn lsp_capabilities_rename_in_one_document() {
    let mut client = client();
    let text = "# Old title\n\nSee [a](#old-title), @fig:a and [^n].\n\n![A](a.png){#fig:a}\n\n[^n]: Note.\n\n`@fig:a` stays.\n";
    client.open(URI, "markdown", text);
    let mut rename = |needle: &str, name: &str| {
        let at = position(text, needle);
        let response = client.rename(URI, &at, name);
        let edits = &response["result"]["changes"][URI];
        assert!(edits.is_array(), "{response}");
        apply(text, edits)
    };
    assert_eq!(
        rename("fig:a and", "fig:b"),
        text.replacen("@fig:a", "@fig:b", 1)
            .replace("{#fig:a", "{#fig:b")
    );
    assert_eq!(rename("n].", "note-1"), text.replace("[^n]", "[^note-1]"));
    let renamed = text
        .replace("(#old-title)", "(#new)")
        .replace("# Old title", "# Old title {#new}");
    assert_eq!(rename("old-title", "new"), renamed);
    assert_eq!(rename("Old title", "#new"), renamed);
    let prepared = client.at(
        "textDocument/prepareRename",
        URI,
        &position(text, "fig:a and"),
    );
    assert_eq!(prepared["placeholder"], "fig:a");
    assert_eq!(prepared["range"]["start"], position(text, "fig:a and"));
}

#[test]
fn lsp_capabilities_rename_adds_an_identifier_to_the_attributes_of_a_heading() {
    let mut client = client();
    let cases = [
        ("# Intro {.unnumbered}", "# Intro {#new .unnumbered}"),
        ("# Intro{.a}", "# Intro{#new .a}"),
        ("# Intro {-}", "# Intro {#new -}"),
        ("# Intro { .a }", "# Intro {#new .a }"),
        ("# Intro {}", "# Intro {#new}"),
        ("# Intro ## {.a}  ", "# Intro ## {#new .a}  "),
        ("Intro {.a}\n====", "Intro {#new .a}\n===="),
        (
            "# Intro {.a k=v l=\"b } #d\"}",
            "# Intro {#new .a k=v l=\"b } #d\"}",
        ),
        ("# Intro {k='a\"}' .a}", "# Intro {#new k='a\"}' .a}"),
        ("# Intro {.a #old k=v}", "# Intro {.a #new k=v}"),
        ("# Intro {.a\t#old}", "# Intro {.a\t#new}"),
        ("# Intro {k=\"}\" #old}", "# Intro {k=\"}\" #new}"),
        ("# Intro {#a #old}", "# Intro {#a #new}"),
        ("# Intro {id=}", "# Intro {id=new}"),
        ("# Intro {#a id=''}", "# Intro {#a id='new'}"),
        ("# Intro {id=\"a\\\"b\"}", "# Intro {id=\"new\"}"),
        ("# Intro {.a k=b\\}c}", "# Intro {#new .a k=b\\}c}"),
        ("# Intro", "# Intro {#new}"),
        ("# Intro {two words}", "# Intro {two words} {#new}"),
        ("# Intro {.a} ##", "# Intro {.a} ## {#new}"),
        ("# An `x`{.hs}", "# An `x`{.hs} {#new}"),
        ("# An `x` {.hs}", "# An `x` {#new .hs}"),
        ("# A [b]{.c}", "# A [b]{.c} {#new}"),
        ("# A [b](c){.d}", "# A [b](c){.d} {#new}"),
        ("# A ![b](c){.d}", "# A ![b](c){.d} {#new}"),
        ("# f(x){.a}", "# f(x){#new .a}"),
        ("# Intro {#a/b}", "# Intro {#a/b} {#new}"),
    ];
    for (heading, renamed) in cases {
        for end in ["\n", "\r\n"] {
            let text = |heading: &str| format!("{heading}\n\nText.\n").replace('\n', end);
            let (text, renamed) = (text(heading), text(renamed));
            client.open(URI, "markdown", &text);
            let before = outline(&mut client, URI);
            let at = json!({"line": 0, "character": 2});
            let response = client.rename(URI, &at, "new");
            let edits = &response["result"]["changes"][URI];
            assert!(edits.is_array(), "{heading}: {response}");
            assert_eq!(apply(&text, edits), renamed);
            let linked = format!("{renamed}\n[a](#new)\n");
            client.open(URI, "markdown", &linked);
            let link = position(&linked, "#new)");
            let found = client.at("textDocument/definition", URI, &link);
            assert_eq!(found[0]["range"]["start"]["line"], 0, "{renamed}");
            assert_eq!(outline(&mut client, URI)[0].1, before[0].1, "{renamed}");
        }
    }
    let text = "# Intro\n\n![A](a.png){#fig:a}\n";
    client.open(URI, "markdown", text);
    for needle in ["Intro", "fig:a"] {
        for name in ["a/b", "a+b"] {
            let response = client.rename(URI, &position(text, needle), name);
            assert_eq!(response["error"]["code"], -32803, "{name}: {response}");
        }
    }
}

#[test]
fn lsp_capabilities_rename_reads_the_attribute_syntax_of_pandoc() {
    let mut client = client();
    let cases = [
        (
            "# Intro {#«old»\t.unnumbered key=val}\n\nSee [x](#«old»).\n",
            vec!["Intro", "old\t", "old)"],
        ),
        (
            "::: {#«old»\t.note}\nHi\n:::\n\nSee [x](#«old»).\n",
            vec!["old\t", "old)"],
        ),
        (
            "# Intro {key=\"see #old here\" #«old» .unnumbered}\n\nSee [x](#«old»).\n",
            vec!["Intro", "old .", "old)"],
        ),
        (
            "# Intro {.a k=v l=\"b #old c\"}\n\n# Old« {#old}»\n\nSee [x](#«old»).\n",
            vec!["Old", "old)"],
        ),
        (
            "![A](a.png){title=\"item #old ok\" #«old»}\n\nSee @«old».\n",
            vec!["old}", "old."],
        ),
        (
            "[x]{k='a #old \\' #old' .b #a #«old»} [y](#«old»)\n",
            vec!["old}", "old)"],
        ),
        (
            "[x]{.a k=\"{#old}\"\n  #«old»} [y](#«old»)\n",
            vec!["old} [y]", "old)"],
        ),
        ("> [x]{#«old»\n> .b} [y](#«old»)\n", vec!["old\n", "old)"]),
        (
            "[x]{k=\"a\n\n[y]{#«old»} [z](#«old»)\n",
            vec!["old}", "old)"],
        ),
        (
            "[x]\\{#old} [y]{#«old»} [z](#«old»)\n",
            vec!["old} [z]", "old)"],
        ),
    ];
    for (marked, needles) in cases {
        assert_renames(&mut client, "markdown", marked, &needles);
    }
}

/// Renames `old` to `new` at each needle, for both line ends. The brackets
/// `«»` mark the places that change, and `« {#old}»` a list that is new.
fn assert_renames(client: &mut Client, language: &str, marked: &str, needles: &[&str]) {
    for end in ["\n", "\r\n"] {
        let marked = marked.replace('\n', end);
        let text = marked.replace("« {#old}»", "").replace(['«', '»'], "");
        let renamed = marked
            .replace("« {#old}»", " {#new}")
            .replace("«old»", "new");
        client.open(URI, language, &text);
        for needle in needles {
            let at = position(&text, &needle.replace('\n', end));
            let response = client.rename(URI, &at, "new");
            let edits = &response["result"]["changes"][URI];
            assert!(edits.is_array(), "{text:?} {needle:?}: {response}");
            assert_eq!(apply(&text, edits), renamed, "{needle:?}");
        }
    }
}

#[test]
fn lsp_capabilities_rename_reads_the_key_id_of_an_attribute_list() {
    let mut client = client();
    for (marked, needles) in [
        (
            "# Intro {id=«old»}\n\n[x](#«old»)\n",
            &["Intro", "old}", "old)"][..],
        ),
        (
            "# Intro {id='«old»' .a}\n\n[x](#«old»)\n",
            &["Intro", "old'", "old)"],
        ),
        (
            "# Intro {#first id=«old»}\n\n[x](#«old»)\n",
            &["Intro", "old}", "old)"],
        ),
        (
            "# Intro {id=first #«old»}\n\n[x](#«old»)\n",
            &["Intro", "old}", "old)"],
        ),
        ("[x]{id=\"«old»\"} [y](#«old»)\n", &["old\"", "old)"]),
        (
            "# Intro {id=\"old\" #other}\n\n# Old« {#old}»\n\n[x](#«old»)\n",
            &["Old", "old)"],
        ),
    ] {
        assert_renames(&mut client, "markdown", marked, needles);
    }
}

#[test]
fn lsp_capabilities_rename_keeps_the_values_of_attributes() {
    let mut client = client();
    for value in [
        "'see id=\"old\" here'",
        "'see href=\"#old\" here'",
        "\"see @old here\"",
        "\"see [a](#old) here\"",
        "\"\n[a]: #old \"",
    ] {
        let heading = format!("# Intro {{k={value} #«old»}}\n\n[x](#«old») @«old».\n");
        let span = format!("[x]{{k={value}}} [y]{{#«old»}} [z](#«old»)\n");
        let other = format!("# Intro {{k={value}}}\n\n# Old« {{#old}}»\n\n[x](#«old»)\n");
        if !value.contains('\n') {
            assert_renames(
                &mut client,
                "markdown",
                &heading,
                &["Intro", "old)", "old."],
            );
            assert_renames(&mut client, "markdown", &other, &["Old", "old)\n"]);
        }
        assert_renames(&mut client, "markdown", &span, &["old} [z]", "old)\n"]);
    }
}

#[test]
fn lsp_capabilities_rename_finds_an_attribute_list_between_code() {
    let mut client = client();
    for marked in [
        "```\n{a=\"\n```\n# Intro {#«old»}\n```\n\"}\n```\n[x](#«old»)\n",
        "```\n{a=\"\n```\n[x]{#«old»}\n```\n\"}\n```\n[x](#«old»)\n",
        "Use `{a=\"x` and [x]{#«old»} and `\"}` and [y](#«old»)\n",
        "<!-- {a=\" -->\n[x]{#«old»}\n<!-- \"} -->\n[y](#«old»)\n",
        "`{a=\"`{=html} [x]{#«old»} `\"}`{=html} [y](#«old»)\n",
        "Use `{` and [x]{#«old»} [y](#«old»)\n",
        "Text\n\n    [x]{#old}\n\n[y]{#«old»} [z](#«old»)\n",
        "Text\n\n    `[x]{#old}`\n\n[y]{#«old»} [z](#«old»)\n",
        "- Text\n\n      [x]{#old}\n\n[y]{#«old»} [z](#«old»)\n",
        "\t[x]{#old}\n\n[y]{#«old»} [z](#«old»)\n",
        "- Text\n\n  ```{#«old»}\n  a\n  ```\n\n[z](#«old»)\n",
        "  ```{#«old»}\n  a\n  ```\n\n[z](#«old»)\n",
        "[z](#«old»)\n\n```{#«old»}",
        "``a`b``{k=\"`\" #«old»} [y](#«old»)\n",
        "Text {a=\"x [y]{k=\"} foo\" #«old»} and [z](#«old»)\n",
        "[z {k=x]{#«old» .c} d [y](#«old»)\n",
        "[z {k=x]{.c #«old»} d [y](#«old»)\n",
        "[z {#a k=x]{#«old» .c} d [y](#«old»)\n",
    ] {
        assert_renames(&mut client, "markdown", marked, &["old)"]);
    }
}

#[test]
fn lsp_capabilities_rename_reads_the_attribute_syntax_of_each_format() {
    let mut client = client();
    for (language, marked) in [
        ("markdown", "# Intro {k=a\\}b #«old»}\n\n[x](#«old»)\n"),
        ("markdown", "[x]{k=a\\}b #«old»} [y](#«old»)\n"),
        ("markdown", "[x]{k=a{b #«old»} [y](#«old»)\n"),
        ("markdown", "[x]{k=\"v\"#«old»} [y](#«old»)\n"),
        ("markdown", "# Intro {-a=b #«old»}\n\n[x](#«old»)\n"),
        (
            "markdown",
            "[x]{#a}{#old} b\n\n# Old« {#old}»\n\n[y](#«old»)\n",
        ),
        (
            "commonmark_x",
            "[x]{:a=b .cafe\u{301} #«old»} [y](#«old»)\n",
        ),
        ("commonmark_x", "[x]{#«old»}{#a} [y](#«old»)\n"),
        ("commonmark_x", "[x]{.a}{#«old»} [y](#«old»)\n"),
        ("commonmark_x", "[x]{#a}{#old} [y]{#«old»} [z](#«old»)\n"),
        ("commonmark_x", "[x]{id=«old» #a} [y](#«old»)\n"),
        ("commonmark_x", "[x]{#a id=old} [y]{#«old»} [z](#«old»)\n"),
        ("commonmark_x", "[x]{k='a' #old} [y]{#«old»} [z](#«old»)\n"),
        (
            "commonmark_x",
            "[x]{k=\"a\\\"b\" #old} [y]{#«old»} [z](#«old»)\n",
        ),
        (
            "commonmark_x",
            "[x]{k=a\\}b #old} [y]{#«old»} [z](#«old»)\n",
        ),
        ("commonmark_x", "[x]{- #old} [y]{#«old»} [z](#«old»)\n"),
        ("djot", "[x]{#a}{#«old»} [y](#«old»)\n"),
        ("djot", "[x]{#a % #old % #«old»} [y](#«old»)\n"),
        ("djot", "[x]{1a=b #«old»} [y](#«old»)\n"),
        ("djot", "[x]{k=a{b #old} [y]{#«old»} [z](#«old»)\n"),
    ] {
        assert_renames(&mut client, language, marked, &["old)"]);
    }
}

#[test]
fn lsp_capabilities_rename_uses_the_identifier_that_the_format_keeps() {
    let mut client = client();
    let cases = [
        ("markdown", "[x]{#a .c #old} [y](#old)\n"),
        ("commonmark_x", "[x]{#old .c #a} [y](#old)\n"),
        ("markdown", "# H {#a #old}\n\n[y](#old)\n"),
        ("commonmark_x", "# H {#old #a}\n\n[y](#old)\n"),
    ];
    for (language, text) in cases {
        client.open(URI, language, text);
        let response = client.rename(URI, &position(text, "old)"), "new");
        let edits = &response["result"]["changes"][URI];
        assert!(edits.is_array(), "{language} {text:?}: {response}");
        assert_eq!(apply(text, edits), text.replace("old", "new"), "{language}");
    }
}

#[test]
fn lsp_capabilities_attribute_lists_need_a_linear_time() {
    let mut client = client();
    for language in ["markdown", "commonmark_x", "djot"] {
        for part in ["{k=x\" k=\"", "{k=", "{k='", "{#a ", "{", "`{k=\"` "] {
            let (lists, spaces) = (part.repeat(60_000 / part.len()), " ".repeat(60_000));
            let text = format!("# A {lists}}}\n\n{lists}}}{spaces}a\n");
            client.open(URI, language, &text);
            let start = std::time::Instant::now();
            outline(&mut client, URI);
            let at = json!({"line": 0, "character": 2});
            client.at("textDocument/references", URI, &at);
            let time = start.elapsed();
            if std::env::var_os("WEAVON_TIMING").is_some() {
                assert!(time.as_secs() < 5, "{language} {part:?}: {time:?}");
            }
        }
    }
}

#[test]
fn lsp_capabilities_rename_keeps_the_text_of_code_blocks() {
    let mut client = client();
    let cases = [
        (
            "org",
            "* One\n:PROPERTIES:\n:CUSTOM_ID: one\n:END:\n\n[[#one]]\n\n#+BEGIN_SRC text\n[[#one]]\n#+END_SRC\n\n[[#one]]\n",
            "[[#one]]",
        ),
        (
            "asciidoc",
            "[[one]]\n== One\n\n<<one>>\n\n----\n<<one>>\n----\n\n<<one>>\n",
            "<<one>>",
        ),
        (
            "djot",
            "{#one}\n# One\n\n[a](#one)\n\n```\n[a](#one)\n```\n\n[a](#one)\n",
            "[a](#one)",
        ),
        (
            "markdown",
            "# One {#one}\n\n[a](#one)\n\n```\n[a](#one)\n```\n\n[a](#one)\n",
            "[a](#one)",
        ),
    ];
    for (format, text, link) in cases {
        let uri = format!("untitled:code.{format}");
        client.open(&uri, format, text);
        let response = client.rename(&uri, &position(text, "one"), "two");
        // The second of the three links is in the code block.
        let renamed = text.replace("one", "two");
        let new_link = link.replace("one", "two");
        let parts: Vec<&str> = renamed.split(&new_link).collect();
        let [before, middle, end, after] = parts[..] else {
            panic!("{format}: three links");
        };
        let expected = [before, &new_link, middle, link, end, &new_link, after].concat();
        assert_eq!(
            apply(text, &response["result"]["changes"][&uri]),
            expected,
            "{response}"
        );
    }
}

#[test]
fn lsp_capabilities_rename_refuses_a_target_or_a_name_that_is_not_valid() {
    let mut client = client();
    let text = "# One\n\n# Two {#two}\n\nPlain [x](#two) @nobody [y](https://a.org/#two).\n";
    client.open(URI, "markdown", text);
    for needle in ["Plain", "nobody", "a.org"] {
        let at = position(text, needle);
        let prepared = client.at("textDocument/prepareRename", URI, &at);
        assert_eq!(prepared, Value::Null, "{needle}");
        let response = client.rename(URI, &at, "new");
        assert_eq!(response["error"]["code"], -32803, "{needle}: {response}");
    }
    let at = position(text, "two}");
    for name in ["", "a b", "a}", "a\n", "one", "two", "a.", "é[", "#"] {
        let response = client.rename(URI, &at, name);
        assert_eq!(response["error"]["code"], -32803, "{name:?}: {response}");
    }
    let response = client.rename(URI, &at, "zwei");
    assert!(response["result"]["changes"][URI].is_array(), "{response}");
}

/// Formats a document and returns the new text, or `None` for no edit.
fn formatted(client: &mut Client, language: &str, text: &str) -> Option<String> {
    let uri = format!("untitled:doc.{language}");
    client.open(&uri, language, text);
    let edits = document(client, "textDocument/formatting", &uri);
    (edits != json!([])).then(|| apply(text, &edits))
}

#[test]
fn lsp_capabilities_formatting_writes_each_format_in_one_form() {
    let mut client = client();
    let cases = [
        (
            "rst",
            "Title\n=====\n\nText   *em*  ``x``.\n\n* a\n* b\n",
            "Title\n=====\n\nText *em* ``x``.\n\n- a\n- b\n",
        ),
        (
            "org",
            "#+title: T\n#+options: toc:nil\n\n* One\nText   /em/.\n** Two\n+ a\n+ b\n",
            "#+title: T\n#+options: toc:nil\n\n* One\nText /em/.\n\n** Two\n- a\n- b\n",
        ),
        (
            "asciidoc",
            "= T\n:toc:\n\n== One\n\nText   _em_.\n\n- a\n- b\n",
            "= T\n:toc:\n\n== One\n\nText _em_.\n\n* a\n* b\n",
        ),
        (
            "djot",
            "# One\n\nText   _em_.\n\n* a\n* b\n",
            "# One\n\nText _em_.\n\n- a\n- b\n",
        ),
        (
            "gfm",
            "---\ntitle: T\n---\n\nOne\n===\n\nText   *em*.\n\n* a\n* b\n",
            "---\ntitle: T\n---\n\n# One\n\nText *em*.\n\n- a\n- b\n",
        ),
        (
            "commonmark",
            "One\n===\n\n+ a\n+ b\n",
            "# One\n\n- a\n- b\n",
        ),
        ("markdown", "One\n===\n\n* a\n* b\n", "# One\n\n- a\n- b\n"),
    ];
    for (language, text, expected) in cases {
        let out = formatted(&mut client, language, text);
        assert_eq!(out.as_deref(), Some(expected), "{language}");
        assert_eq!(
            formatted(&mut client, language, expected),
            None,
            "{language}"
        );
    }
}

#[test]
fn lsp_capabilities_formatting_keeps_a_text_that_the_writer_cannot_keep() {
    let mut client = client();
    let cases = [
        ("rst", "Text   a.\n\n.. a hidden comment\n"),
        ("org", "Text   a.\n\n# a hidden comment\n"),
        ("asciidoc", "Text   a.\n\n// a hidden comment\n"),
        ("djot", "Text   a.\n\n{% a hidden comment %}\n"),
        ("latex", "Text   a. % a hidden comment\n"),
    ];
    for (language, text) in cases {
        assert_eq!(formatted(&mut client, language, text), None, "{language}");
    }
}

#[test]
fn lsp_capabilities_unknown_method_returns_method_not_found() {
    let mut client = client();
    for (method, params) in [
        ("textDocument/unknownMethod", json!({})),
        (
            "textDocument/unknownMethod",
            json!({"textDocument": {"uri": "untitled:missing.md"}}),
        ),
        ("foo/bar", json!({})),
    ] {
        let reply = client.response(method, params);
        assert_eq!(reply["error"]["code"], -32601, "{method}: {reply}");
    }
    let missing_doc = client.response(
        "textDocument/hover",
        json!({
            "textDocument": {"uri": "untitled:missing.md"},
            "position": {"line": 0, "character": 0},
        }),
    );
    assert_eq!(missing_doc["error"]["code"], -32602, "{missing_doc}");
    client.open(URI, "markdown", "# Title\n");
    let open_unknown = client.response(
        "textDocument/unknownMethod",
        json!({"textDocument": {"uri": URI}}),
    );
    assert_eq!(open_unknown["error"]["code"], -32601, "{open_unknown}");
}

#[test]
fn lsp_capabilities_enforces_initialization_lifecycle() {
    let mut client = Client::start_uninitialized();
    client.open(URI, "markdown", "# Title\n");
    for (method, params) in [
        ("foo/bar", json!({})),
        (
            "textDocument/hover",
            json!({"textDocument": {"uri": URI}, "position": {"line": 0, "character": 2}}),
        ),
        ("workspace/symbol", json!({"query": ""})),
        (
            "textDocument/documentSymbol",
            json!({"textDocument": {"uri": URI}}),
        ),
    ] {
        let reply = client.response(method, params);
        assert_eq!(reply["error"]["code"], -32002, "{method}: {reply}");
    }
    assert_eq!(
        client.diagnostics,
        Value::Null,
        "pre-initialize notifications must not publish diagnostics"
    );

    let init = client.request("initialize", json!({"capabilities": {}}));
    assert!(init["capabilities"].is_object(), "{init}");
    client.notify("initialized", json!({}));

    let missing = client.response(
        "textDocument/documentSymbol",
        json!({"textDocument": {"uri": URI}}),
    );
    assert_eq!(
        missing["error"]["code"], -32602,
        "pre-initialize didOpen must not open documents: {missing}"
    );

    let dup_init = client.response("initialize", json!({"capabilities": {}}));
    assert_eq!(dup_init["error"]["code"], -32600, "{dup_init}");
}

#[test]
fn lsp_capabilities_rejects_malformed_position_and_range_params() {
    let mut client = client();
    client.open(URI, "markdown", "# Title\n\nBody.\n");
    let doc = json!({"uri": URI});
    for method in [
        "textDocument/hover",
        "textDocument/definition",
        "textDocument/completion",
        "textDocument/references",
        "textDocument/prepareRename",
        "textDocument/rename",
    ] {
        for params in [
            json!({"textDocument": doc}),
            json!({"textDocument": doc, "position": false}),
            json!({"textDocument": doc, "position": null}),
            json!({"textDocument": doc, "position": {"line": -1, "character": 0}}),
            json!({"textDocument": doc, "position": {"line": 0, "character": "bad"}}),
            json!({"textDocument": doc, "position": {"line": 1.5, "character": 0}}),
            json!({"textDocument": doc, "position": {"line": 0}}),
        ] {
            let reply = client.response(method, params.clone());
            assert_eq!(reply["error"]["code"], -32602, "{method} {params}: {reply}");
        }
    }
    for method in ["textDocument/inlayHint", "textDocument/codeAction"] {
        for params in [
            json!({"textDocument": doc}),
            json!({"textDocument": doc, "range": false}),
            json!({"textDocument": doc, "range": {"start": {"line": -1, "character": 0}, "end": {"line": 0, "character": 0}}}),
            json!({"textDocument": doc, "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": "x"}}}),
        ] {
            let reply = client.response(method, params.clone());
            assert_eq!(reply["error"]["code"], -32602, "{method} {params}: {reply}");
        }
    }
}

#[test]
fn lsp_versions_guard_full_sync_and_atomic_batches() {
    let mut c = client();
    c.open(URI, "markdown", "# Original\n");
    let send = |c: &mut Client, version, changes: Value| {
        c.notify(
            "textDocument/didChange",
            json!({"textDocument":{"uri":URI,"version":version},"contentChanges":changes}),
        );
        document(c, "textDocument/documentSymbol", URI)[0]["name"].clone()
    };
    assert_eq!(send(&mut c, 3, json!([{"text":"# 😀bar\n"}])), "😀bar");
    for v in [3, 2] {
        assert_eq!(send(&mut c, v, json!([{"text":"# Stale"}])), "😀bar");
    }
    assert_eq!(
        send(
            &mut c,
            4,
            json!([{"range":{"start":{"line":0,"character":3},"end":{"line":0,"character":3}},"text":"x"}])
        ),
        "\u{fffd}x\u{fffd}bar"
    );
    c.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": URI, "version": 5},
            "contentChanges": [
                {"text": "# Partial\n"},
                {"range": {"start": {"line": 1, "character": 0}, "end": {"line": 0, "character": 0}}, "text": "foo"}
            ]
        }),
    );
    let err = c.response(
        "textDocument/documentSymbol",
        json!({"textDocument": {"uri": URI}}),
    );
    assert_eq!(err["error"]["code"], -32803, "{err}");
    assert_eq!(
        send(&mut c, 6, json!([{"text":"# Recovered\n"}])),
        "Recovered"
    );
}

#[test]
fn lsp_completion_replaces_only_the_anchor_or_note_prefix() {
    let mut c = client();
    c.open(
        URI,
        "markdown",
        "# Title {#intro}\n\n[^note]: Detail\n\n😀 [link](#in\n\nSee [^no\n",
    );
    for (line, start, label) in [(4, 11, "intro"), (6, 6, "note")] {
        let at = json!({"line":line,"character":start+2});
        let result = c.at("textDocument/completion", URI, &at);
        let edit = &result["items"][0]["textEdit"];
        assert_eq!(edit["newText"], label, "{result}");
        assert_eq!(edit["range"]["start"]["character"], start);
        assert_eq!(edit["range"]["end"], at);
    }
}

#[test]
fn lsp_null_range_and_cross_surrogate_utf16_edits_succeed() {
    let send = |c: &mut Client, version, changes: Value| {
        c.notify(
            "textDocument/didChange",
            json!({"textDocument":{"uri":URI,"version":version},"contentChanges":changes}),
        );
        document(c, "textDocument/documentSymbol", URI)[0]["name"].clone()
    };
    let mut utf16 = client();
    utf16.open(URI, "markdown", "# 😀漢字 OK\n");
    assert_eq!(
        send(
            &mut utf16,
            5,
            json!([{"range": null, "text": "# REPLACED\n"}])
        ),
        "REPLACED"
    );
    assert_eq!(
        send(&mut utf16, 6, json!([{"range": null, "text": "# 😀😁\n"}])),
        "😀😁"
    );
    assert_eq!(
        send(
            &mut utf16,
            7,
            json!([{"range":{"start":{"line":0,"character":3},"end":{"line":0,"character":5}},"text":""}])
        ),
        "😁"
    );
    let mut utf8 = Client::start(
        None,
        json!({"general": {"positionEncodings": ["utf-8", "utf-16"]}}),
    );
    utf8.open(URI, "markdown", "# 😀漢字 OK\n");
    assert_eq!(
        send(
            &mut utf8,
            5,
            json!([{"range": null, "text": "# REPLACED\n"}])
        ),
        "REPLACED"
    );
}

#[test]
fn lsp_large_edit_batch_applies_cleanly_and_formats_updated_text() {
    let mut c = client();
    c.open(URI, "markdown", "# A\n\nbody  \n");
    let inserts: Vec<Value> = (0..8193)
        .map(|i| {
            json!({
                "range": {
                    "start": {"line": 0, "character": 3 + i},
                    "end": {"line": 0, "character": 3 + i}
                },
                "text": "x"
            })
        })
        .collect();
    c.notify(
        "textDocument/didChange",
        json!({"textDocument": {"uri": URI, "version": 2}, "contentChanges": inserts}),
    );
    let symbols = document(&mut c, "textDocument/documentSymbol", URI);
    assert_eq!(symbols[0]["name"].as_str().unwrap().len(), 8194);
    let end_char = 3 + 8193;
    c.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": URI, "version": 3},
            "contentChanges": [
                {"range": {"start": {"line": 0, "character": end_char}, "end": {"line": 0, "character": end_char}}, "text": "y"},
                {"range": {"start": {"line": 0, "character": end_char + 1}, "end": {"line": 0, "character": end_char + 1}}, "text": "y"},
                {"range": {"start": {"line": 0, "character": end_char + 2}, "end": {"line": 0, "character": end_char + 2}}, "text": "y"}
            ]
        }),
    );
    let expected_heading = format!("A{}yyy", "x".repeat(8193));
    let symbols = document(&mut c, "textDocument/documentSymbol", URI);
    assert_eq!(symbols[0]["name"], expected_heading);
    let edits = document(&mut c, "textDocument/formatting", URI);
    let formatted = edits[0]["newText"].as_str().unwrap();
    assert!(formatted.contains(&expected_heading));
    assert!(formatted.ends_with("body\n"));
}

#[test]
fn lsp_over_limit_batch_marks_doc_desynced_until_full_sync_or_reopen() {
    let mut c = client();
    let initial = format!("# Start\n\n{}\n", "a".repeat(9 << 20));
    c.open(URI, "markdown", &initial);
    let extra = "b".repeat(8 << 20);
    c.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": URI, "version": 2},
            "contentChanges": [{
                "range": {"start": {"line": 2, "character": 0}, "end": {"line": 2, "character": 0}},
                "text": extra
            }]
        }),
    );
    c.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": URI, "version": 3},
            "contentChanges": [{
                "range": {"start": {"line": 0, "character": 2}, "end": {"line": 0, "character": 2}},
                "text": "Stale"
            }]
        }),
    );
    let fmt_err = c.response(
        "textDocument/formatting",
        json!({"textDocument": {"uri": URI}}),
    );
    assert_eq!(fmt_err["error"]["code"], -32803, "{fmt_err}");
    let sym_err = c.response(
        "textDocument/documentSymbol",
        json!({"textDocument": {"uri": URI}}),
    );
    assert_eq!(sym_err["error"]["code"], -32803, "{sym_err}");

    c.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": URI, "version": 4},
            "contentChanges": [{"range": null, "text": "# Resynced\n\nbody  \n"}]
        }),
    );
    let edits = document(&mut c, "textDocument/formatting", URI);
    assert_eq!(edits[0]["newText"], "# Resynced\n\nbody\n");

    let big_again = format!("# Again\n\n{}\n", "c".repeat(9 << 20));
    c.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": URI, "version": 5},
            "contentChanges": [{"text": big_again}]
        }),
    );
    c.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": URI, "version": 6},
            "contentChanges": [{
                "range": {"start": {"line": 2, "character": 0}, "end": {"line": 2, "character": 0}},
                "text": "d".repeat(8 << 20)
            }]
        }),
    );
    let err2 = c.response(
        "textDocument/formatting",
        json!({"textDocument": {"uri": URI}}),
    );
    assert_eq!(err2["error"]["code"], -32803, "{err2}");

    c.open(URI, "markdown", "# Reopened\n\nbody  \n");
    let edits = document(&mut c, "textDocument/formatting", URI);
    assert_eq!(edits[0]["newText"], "# Reopened\n\nbody\n");
}

#[test]
fn lsp_past_eof_replacement_and_invalid_edit_desync_protection() {
    let mut c = client();
    c.open(URI, "markdown", "Old line one  \nOld line two");
    c.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": URI, "version": 2},
            "contentChanges": [{
                "range": {"start": {"line": 0, "character": 0}, "end": {"line": 2, "character": 0}},
                "text": "# New\n\nNew body  \n"
            }]
        }),
    );
    let edits = document(&mut c, "textDocument/formatting", URI);
    assert_eq!(edits[0]["newText"], "# New\n\nNew body\n");

    c.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": URI, "version": 3},
            "contentChanges": [{
                "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}},
                "text": "z"
            }]
        }),
    );
    let edits = document(&mut c, "textDocument/formatting", URI);
    assert_eq!(edits[0]["newText"], "z# New\n\nNew body\n");

    let mut version = 4;
    for bad_change in [
        json!([{"range": {"start": {"line": 1, "character": 0}, "end": {"line": 0, "character": 0}}, "text": "x"}]),
        json!([{"range": {"start": {"line": -1, "character": 0}, "end": {"line": 0, "character": 0}}, "text": "x"}]),
        json!([{"range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}}}]),
    ] {
        c.notify(
            "textDocument/didChange",
            json!({"textDocument": {"uri": URI, "version": version}, "contentChanges": bad_change}),
        );
        version += 1;
        c.notify(
            "textDocument/didChange",
            json!({
                "textDocument": {"uri": URI, "version": version},
                "contentChanges": [{
                    "range": {"start": {"line": 0, "character": 0}, "end": {"line": 0, "character": 0}},
                    "text": "ignored"
                }]
            }),
        );
        version += 1;
        let fmt = c.response(
            "textDocument/formatting",
            json!({"textDocument": {"uri": URI}}),
        );
        assert_eq!(fmt["error"]["code"], -32803, "{bad_change}: {fmt}");
        c.notify(
            "textDocument/didChange",
            json!({"textDocument": {"uri": URI, "version": version}, "contentChanges": [{"text": "# Clean\n\nBody  \n"}]}),
        );
        version += 1;
        let ok = document(&mut c, "textDocument/formatting", URI);
        assert_eq!(ok[0]["newText"], "# Clean\n\nBody\n");
    }

    let mut utf8 = Client::start(
        None,
        json!({"general": {"positionEncodings": ["utf-8", "utf-16"]}}),
    );
    utf8.open(URI, "markdown", "# 😀\n");
    utf8.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": URI, "version": 2},
            "contentChanges": [{
                "range": {"start": {"line": 0, "character": 3}, "end": {"line": 0, "character": 3}},
                "text": "x"
            }]
        }),
    );
    let err = utf8.response(
        "textDocument/formatting",
        json!({"textDocument": {"uri": URI}}),
    );
    assert_eq!(err["error"]["code"], -32803, "{err}");
}

#[test]
fn lsp_rename_refuses_cross_file_edits_when_another_document_is_desynced() {
    let folder = Folder::new("lsp-rename-desynced");
    let a_text = "# Intro {#old}\n\nSee [^n].\n\n[^n]: Note.\n";
    let b_text = format!("See [link](a.md#old)\n{}\n", "a".repeat(9 << 20));
    let ua = folder.write("a.md", a_text);
    let ub = folder.write("b.md", &b_text);
    let mut c = Client::start(Some(&folder.0), json!({}));
    c.open(&ua, "markdown", a_text);
    c.open(&ub, "markdown", &b_text);
    c.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": ub, "version": 2},
            "contentChanges": [{
                "range": {"start": {"line": 1, "character": 0}, "end": {"line": 1, "character": 0}},
                "text": "b".repeat(8 << 20)
            }]
        }),
    );
    let denied = c.rename(&ua, &position(a_text, "old}"), "new");
    assert_eq!(denied["error"]["code"], -32803, "{denied}");

    let local_note = c.rename(&ua, &position(a_text, "n]."), "note1");
    assert!(
        local_note["result"]["changes"][&ua].is_array(),
        "{local_note}"
    );

    c.notify(
        "textDocument/didChange",
        json!({
            "textDocument": {"uri": ub, "version": 3},
            "contentChanges": [{"range": null, "text": "See [link](a.md#old)\n"}]
        }),
    );
    let allowed = c.rename(&ua, &position(a_text, "old}"), "new");
    assert!(allowed["result"]["changes"][&ua].is_array(), "{allowed}");
    assert!(allowed["result"]["changes"][&ub].is_array(), "{allowed}");
}

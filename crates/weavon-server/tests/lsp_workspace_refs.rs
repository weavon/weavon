//! Protocol tests of the workspace index of `weavon lsp`: definitions,
//! references, rename and symbols in files that no client opened.

#![allow(
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

mod lsp_support;

use lsp_support::{Client, Folder, apply, position, uri};
use serde_json::{Value, json};

const BIB: &str = "@book{smith, author={Smith, Ann}, year={2020}, title={T}}\n";
const GUIDE: &str = "# Guide\n\n## Set up\n\nText.\n\n![A](a.png){#fig:one}\n";
const INTRO: &str = "# Intro\n\nSee [setup](guide.md#set-up), [the guide](guide.md) and @fig:one.\n\nAlso [-@smith, p. 2] 😀 and @smith.\n";
const NOTES: &str = "---\nbibliography: ../refs.bib\n---\n\n# Notes\n\n[up](../guide.md#set-up)\n\n[ref]: ../guide.md#set-up\n\n```\n@smith [x](../guide.md#set-up)\n```\n\nBy @smith.\n";

struct Workspace {
    folder: Folder,
    guide: String,
    intro: String,
    notes: String,
    bib: String,
}

fn workspace(name: &str) -> Workspace {
    let folder = Folder::new(name);
    Workspace {
        guide: folder.write("guide.md", GUIDE),
        intro: folder.write("intro.md", INTRO),
        notes: folder.write("deep/notes.md", NOTES),
        bib: folder.write("refs.bib", BIB),
        folder,
    }
}

impl Workspace {
    fn client(&self) -> Client {
        Client::start(Some(&self.folder.0), json!({}))
    }

    /// Returns `(file name, line)` of each location, in order.
    fn places(&self, locations: &Value) -> Vec<(String, u64)> {
        let root = format!("{}/", uri(&self.folder.0));
        let locations = locations.as_array().unwrap().iter();
        let mut places: Vec<(String, u64)> = locations
            .map(|location| {
                let uri = location["uri"].as_str().unwrap();
                let name = uri.strip_prefix(&root).unwrap_or(uri);
                let line = location["range"]["start"]["line"].as_u64().unwrap();
                (name.to_owned(), line)
            })
            .collect();
        places.sort();
        places
    }
}

fn expected(places: &[(&str, u64)]) -> Vec<(String, u64)> {
    let places = places.iter();
    places
        .map(|(name, line)| ((*name).to_owned(), *line))
        .collect()
}

#[test]
fn lsp_workspace_refs_finds_backlinks_in_files_that_are_not_open() {
    let work = workspace("refs-backlinks");
    let mut client = work.client();
    client.open(&work.guide, "markdown", GUIDE);
    let mut references = |uri: &str, text: &str, needle: &str| {
        let found = client.at("textDocument/references", uri, &position(text, needle));
        work.places(&found)
    };
    // The link in the code block of `notes.md` is not a use.
    let heading = [
        ("deep/notes.md", 6),
        ("deep/notes.md", 8),
        ("guide.md", 2),
        ("intro.md", 2),
    ];
    assert_eq!(references(&work.guide, GUIDE, "Set up"), expected(&heading));
    // On the title, the links to the file count.
    let title = [("guide.md", 0), ("intro.md", 2)];
    assert_eq!(references(&work.guide, GUIDE, "Guide"), expected(&title));
    let figure = [("guide.md", 6), ("intro.md", 2)];
    assert_eq!(references(&work.guide, GUIDE, "fig:one"), expected(&figure));

    client.open(&work.intro, "markdown", INTRO);
    let found = client.at(
        "textDocument/references",
        &work.intro,
        &position(INTRO, "smith."),
    );
    let citations = [
        ("deep/notes.md", 14),
        ("intro.md", 4),
        ("intro.md", 4),
        ("refs.bib", 0),
    ];
    assert_eq!(work.places(&found), expected(&citations));
    let without = client.request(
        "textDocument/references",
        json!({
            "textDocument": {"uri": work.intro},
            "position": position(INTRO, "smith."),
            "context": {"includeDeclaration": false},
        }),
    );
    assert_eq!(work.places(&without), expected(&citations[..3]));
    let found = client.at(
        "textDocument/references",
        &work.intro,
        &position(INTRO, "guide.md)"),
    );
    let files = [
        ("deep/notes.md", 6),
        ("deep/notes.md", 8),
        ("intro.md", 2),
        ("intro.md", 2),
    ];
    assert_eq!(work.places(&found), expected(&files));
}

#[test]
fn lsp_workspace_refs_definitions_and_hover_reach_other_files() {
    let work = workspace("refs-definition");
    let mut client = work.client();
    client.open(&work.intro, "markdown", INTRO);
    let mut definition = |needle: &str| {
        let at = position(INTRO, needle);
        work.places(&client.at("textDocument/definition", &work.intro, &at))
    };
    assert_eq!(definition("set-up"), expected(&[("guide.md", 2)]));
    assert_eq!(definition("guide.md)"), expected(&[("guide.md", 0)]));
    assert_eq!(definition("fig:one"), expected(&[("guide.md", 6)]));
    assert_eq!(definition("smith,"), expected(&[("refs.bib", 0)]));
    let hover = client.at(
        "textDocument/hover",
        &work.intro,
        &position(INTRO, "set-up"),
    );
    assert_eq!(hover["contents"]["value"], "**set-up**\n\n## Set up");
}

#[test]
fn lsp_workspace_refs_rename_changes_open_and_unopened_files() {
    let work = workspace("refs-rename");
    let mut client = work.client();
    client.open(&work.intro, "markdown", INTRO);
    let files = [
        (&work.guide, GUIDE),
        (&work.intro, INTRO),
        (&work.notes, NOTES),
        (&work.bib, BIB),
    ];
    let mut rename = |needle: &str, name: &str| -> Vec<String> {
        let response = client.rename(&work.intro, &position(INTRO, needle), name);
        let changes = &response["result"]["changes"];
        assert!(changes.is_object(), "{response}");
        files
            .iter()
            .map(|(uri, text)| match changes.get(uri.as_str()) {
                Some(edits) => apply(text, edits),
                None => (*text).to_owned(),
            })
            .collect()
    };
    let code = "@smith [x](../guide.md#set-up)";
    let notes = |old: &str, new: &str| {
        NOTES
            .replace(code, "CODE")
            .replace(old, new)
            .replace("CODE", code)
    };
    assert_eq!(
        rename("smith.", "smith2020"),
        [
            GUIDE.to_owned(),
            INTRO.replace("@smith", "@smith2020"),
            notes("@smith", "@smith2020"),
            BIB.replace("{smith", "{smith2020"),
        ]
    );
    assert_eq!(
        rename("set-up", "install"),
        [
            GUIDE.replace("## Set up", "## Set up {#install}"),
            INTRO.replace("#set-up", "#install"),
            notes("#set-up", "#install"),
            BIB.to_owned(),
        ]
    );
    let taken = client.rename(&work.intro, &position(INTRO, "set-up"), "fig:one");
    assert_eq!(taken["error"]["code"], -32803, "{taken}");
}

#[test]
fn lsp_workspace_refs_symbols_of_each_file() {
    let work = workspace("refs-symbols");
    let mut client = work.client();
    let mut symbols = |query: &str| -> Vec<String> {
        let found = client.request("workspace/symbol", json!({"query": query}));
        let found = found.as_array().unwrap().iter();
        found
            .map(|symbol| {
                let part = |key: &str| symbol[key].as_str().unwrap().to_owned();
                format!("{} {}", part("containerName"), part("name"))
            })
            .collect()
    };
    let mut all = symbols("");
    all.sort();
    let names = [
        "guide.md Guide",
        "guide.md Set up",
        "guide.md fig:one",
        "intro.md Intro",
        "notes.md Notes",
        "refs.bib smith",
    ];
    assert_eq!(all, names);
    assert_eq!(symbols("SET"), ["guide.md Set up"]);
    assert_eq!(symbols("gde"), ["guide.md Guide"]);
    assert_eq!(symbols("nope"), [""; 0]);
}

#[test]
fn lsp_workspace_refs_follow_each_edit() {
    let work = workspace("refs-edits");
    let mut client = work.client();
    client.open(&work.guide, "markdown", GUIDE);
    let at = position(GUIDE, "Set up");
    let lines =
        |client: &mut Client| work.places(&client.at("textDocument/references", &work.guide, &at));
    let intro = ("intro.md", 2);
    let base = [("deep/notes.md", 6), ("deep/notes.md", 8), ("guide.md", 2)];
    let with = |more: &[(&str, u64)]| {
        let mut places = [&base[..], more].concat();
        places.sort_unstable();
        expected(&places)
    };
    assert_eq!(lines(&mut client), with(&[intro]));

    client.open(&work.intro, "markdown", INTRO);
    let start = json!({"line": 0, "character": 0});
    let insert =
        json!([{"range": {"start": start, "end": start}, "text": "[a](guide.md#set-up)\n\n"}]);
    client.change(&work.intro, insert);
    assert_eq!(
        lines(&mut client),
        with(&[("intro.md", 0), ("intro.md", 4)])
    );

    // After a close without a save, the text of the file counts again.
    client.notify(
        "textDocument/didClose",
        json!({"textDocument": {"uri": work.intro}}),
    );
    assert_eq!(lines(&mut client), with(&[intro]));

    // A change on the disk, first with a file event and then without one.
    // The second text has the same length as the first text.
    let changed = |uri: &str, kind: u8| json!({"changes": [{"uri": uri, "type": kind}]});
    work.folder
        .write("intro.md", "Not here.\n\n[a](guide.md#set-up)\n");
    client.notify("workspace/didChangeWatchedFiles", changed(&work.intro, 2));
    assert_eq!(lines(&mut client), with(&[("intro.md", 2)]));
    work.folder
        .write("intro.md", "[a](guide.md#set-up)\n\nNot here.\n");
    assert_eq!(lines(&mut client), with(&[("intro.md", 0)]));

    let new = work.folder.write("new.md", "[a](guide.md#set-up)\n");
    client.notify("workspace/didChangeWatchedFiles", changed(&new, 1));
    assert_eq!(lines(&mut client), with(&[("intro.md", 0), ("new.md", 0)]));
    std::fs::remove_file(work.folder.0.join("new.md")).unwrap();
    std::fs::remove_file(work.folder.0.join("intro.md")).unwrap();
    assert_eq!(lines(&mut client), with(&[]));

    // A save with an event for the open document keeps the open text.
    client.notify(
        "textDocument/didSave",
        json!({"textDocument": {"uri": work.guide}}),
    );
    client.notify("workspace/didChangeWatchedFiles", changed(&work.guide, 2));
    assert_eq!(lines(&mut client), with(&[]));
}

#[test]
fn lsp_workspace_refs_follow_the_change_time_and_the_watch_events() {
    let work = workspace("refs-stamps");
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    let write = |text: &str, time| {
        work.folder.write("guide.md", text);
        let path = work.folder.0.join("guide.md");
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(time).unwrap();
    };
    let mut client = work.client();
    let mut names = |query: &str| -> usize {
        let found = client.request("workspace/symbol", json!({"query": query}));
        found.as_array().unwrap().len()
    };
    write("# Alpha\n", old);
    assert_eq!(names("alpha"), 1);
    let later = old + std::time::Duration::from_secs(1);
    write("# Bravo\n", later);
    assert_eq!((names("alpha"), names("bravo")), (0, 1));
    // The length and the change time stay the same, so only the event of the
    // client tells of the change.
    write("# Delta\n", later);
    let event = json!({"changes": [{"uri": work.guide, "type": 2}]});
    client.notify("workspace/didChangeWatchedFiles", event);
    let found = client.request("workspace/symbol", json!({"query": "delta"}));
    assert_eq!(found[0]["location"]["uri"], json!(work.guide));
}

#[test]
fn lsp_workspace_refs_covers_the_link_forms_of_each_format() {
    let folder = Folder::new("refs-formats");
    let files = [
        (
            "tex/a.tex",
            "latex",
            "\\section{One}\\label{sec:tex}\n\nSee \\ref{sec:tex}.\n",
            "tex/b.tex",
            "By \\citep[see][p. 3]{other,smith} and \\autoref{sec:tex}, \\href{sec:tex}{x}.\n",
            "sec:tex}\n",
            vec![("tex/a.tex", 0), ("tex/a.tex", 2), ("tex/b.tex", 0)],
        ),
        (
            "a.org",
            "org",
            "* One\n:PROPERTIES:\n:CUSTOM_ID: one-org\n:END:\n",
            "b.org",
            "[[file:a.org::#one-org][x]]\n",
            "one-org",
            vec![("a.org", 2), ("b.org", 0)],
        ),
        (
            "a.adoc",
            "asciidoc",
            "[[one-adoc]]\n== One\n\n<<one-adoc>>\n",
            "b.adoc",
            "xref:a.adoc#one-adoc[x]\n",
            "one-adoc",
            vec![("a.adoc", 0), ("a.adoc", 3), ("b.adoc", 0)],
        ),
        (
            "a.rst",
            "rst",
            ".. _one-rst:\n\nOne\n===\n",
            "b.rst",
            "See :ref:`the text <one-rst>`.\n",
            "one-rst",
            vec![("a.rst", 0), ("b.rst", 0)],
        ),
        (
            "a.typ",
            "typst",
            "= One <one-typ>\n\n@one-typ\n",
            "b.typ",
            "@one-typ\n",
            "one-typ",
            vec![("a.typ", 0), ("a.typ", 2), ("b.typ", 0)],
        ),
    ];
    for (name, _, text, other, uses, ..) in &files {
        folder.write(name, text);
        folder.write(other, uses);
    }
    let bib = folder.write("refs.bib", BIB);
    let work = Workspace {
        guide: String::new(),
        intro: String::new(),
        notes: String::new(),
        bib,
        folder,
    };
    let mut client = work.client();
    for (name, language, text, _, _, needle, places) in &files {
        let uri = uri(&work.folder.0.join(name));
        client.open(&uri, language, text);
        let found = client.at("textDocument/references", &uri, &position(text, needle));
        assert_eq!(work.places(&found), expected(places), "{name}");
    }
    client.open(&work.bib, "bibtex", BIB);
    let found = client.at(
        "textDocument/references",
        &work.bib,
        &position(BIB, "smith"),
    );
    assert_eq!(
        work.places(&found),
        expected(&[("refs.bib", 0), ("tex/b.tex", 0)])
    );
}

#[cfg(unix)]
#[test]
fn lsp_workspace_refs_stays_in_the_workspace_and_reads_only_regular_files() {
    use std::os::unix::fs::symlink;

    let outside = Folder::new("refs-outside");
    let link = "[a](guide.md#set-up)\n";
    outside.write("secret.md", "# Secret\n");
    outside.write("folder/also.md", link);
    let work = workspace("refs-inside");
    let root = &*work.folder.0;
    symlink(outside.0.join("secret.md"), root.join("secret.md")).unwrap();
    symlink(outside.0.join("folder"), root.join("linked")).unwrap();
    symlink(root, root.join("loop")).unwrap();
    // The index must not open the pipe, because a read of a pipe waits for a
    // writer.
    let made = std::process::Command::new("mkfifo")
        .arg(root.join("pipe.md"))
        .status();
    assert!(made.unwrap().success());
    work.folder.write(".hidden/x.md", link);
    work.folder.write("node_modules/x.md", link);

    let mut client = work.client();
    let text = format!(
        "{INTRO}\n[s](secret.md#secret) [t](../{}/secret.md#secret) [u](linked/also.md)\n\n!include ../{0}/secret.md\n",
        outside.0.file_name().unwrap().to_str().unwrap()
    );
    client.open(&work.intro, "markdown", &text);
    let symbols = client.request("workspace/symbol", json!({"query": "secret"}));
    assert_eq!(symbols, json!([]));
    let found = client.at(
        "textDocument/references",
        &work.intro,
        &position(&text, "set-up"),
    );
    let places = [
        ("deep/notes.md", 6),
        ("deep/notes.md", 8),
        ("guide.md", 2),
        ("intro.md", 2),
    ];
    assert_eq!(work.places(&found), expected(&places));
    for needle in [
        "secret.md#secret) [t]",
        "secret.md#secret) [u]",
        "linked/also",
        "!include",
    ] {
        let at = position(&text, needle);
        let found = client.at("textDocument/definition", &work.intro, &at);
        assert_eq!(found, json!([]), "{needle}");
    }
}

#[test]
fn lsp_workspace_refs_a_rename_needs_a_complete_index() {
    let work = workspace("refs-limits");
    let mut client = work.client();
    client.open(&work.intro, "markdown", INTRO);
    let at = position(INTRO, "smith.");
    let big = work.folder.0.join("big.md");
    std::fs::File::create(&big)
        .unwrap()
        .set_len((4 << 20) + 1)
        .unwrap();
    let response = client.rename(&work.intro, &at, "smith2020");
    let message = response["error"]["message"].as_str().unwrap();
    assert!(message.contains("big.md"), "{response}");
    // The other requests use the files that the index has.
    let found = client.at("textDocument/references", &work.intro, &at);
    assert_eq!(found.as_array().unwrap().len(), 4);
    std::fs::remove_file(big).unwrap();
    let response = client.rename(&work.intro, &at, "smith2020");
    assert!(response["result"]["changes"].is_object(), "{response}");
}

#[test]
fn lsp_workspace_refs_without_a_root_use_the_folder_of_the_document() {
    let work = workspace("refs-no-root");
    let mut client = Client::start(None, json!({}));
    client.open(&work.guide, "markdown", GUIDE);
    let found = client.at(
        "textDocument/references",
        &work.guide,
        &position(GUIDE, "Set up"),
    );
    assert_eq!(
        work.places(&found),
        expected(&[("guide.md", 2), ("intro.md", 2)])
    );
}

#[test]
fn lsp_workspace_refs_reads_a_folder_of_more_than_one_root_once() {
    let work = workspace("refs-roots");
    // Three times this number is more than the limit of the index.
    const LINKING: usize = 3400;
    for number in 0..LINKING {
        let name = format!("deep/{}/{number}.md", number % 10);
        work.folder.write(&name, "[a](../../guide.md#set-up)\n");
    }
    let link = "[a](../guide.md#set-up)\n";
    work.folder.write(".hidden/x.md", link);
    let root = &*work.folder.0;
    let folder = |path: &std::path::Path| json!({"uri": uri(path), "name": "w"});
    let mut client = Client::start_with(json!({
        "capabilities": {},
        "workspaceFolders": [
            folder(root),
            folder(&root.join("deep")),
            folder(&root.join("deep/1")),
            folder(&root.join(".hidden")),
        ],
        "rootUri": uri(root),
        "rootPath": root,
    }));
    client.open(&work.guide, "markdown", GUIDE);
    let response = client.rename(&work.guide, &position(GUIDE, "Set up"), "install");
    let changes = response["result"]["changes"].as_object();
    let others = ["guide.md", "intro.md", "deep/notes.md", ".hidden/x.md"];
    assert_eq!(
        changes.map(serde_json::Map::len),
        Some(LINKING + others.len()),
        "{}",
        response["error"]
    );
    let hidden = &response["result"]["changes"][uri(&root.join(".hidden/x.md"))];
    assert_eq!(apply(link, hidden), "[a](../guide.md#install)\n");
}

#[test]
fn lsp_workspace_refs_rename_changes_the_target_of_a_rst_reference() {
    let folder = Folder::new("refs-rst");
    let text = ".. _foo:\n\nTitle\n=====\n\n:ref:`foo <foo>` :ref:`foo` :ref:`a < foo <foo>`\n:ref:`x<foo>` :ref:`foo < foo` :ref:`😀 foo < foo >`\n";
    let renamed = ".. _bar:\n\nTitle\n=====\n\n:ref:`foo <bar>` :ref:`bar` :ref:`a < foo <bar>`\n:ref:`x<bar>` :ref:`foo < foo` :ref:`😀 foo < bar >`\n";
    let uri = folder.write("a.rst", text);
    let mut client = Client::start(Some(&folder.0), json!({}));
    client.open(&uri, "rst", text);
    for needle in ["foo:", "foo>` :ref:`foo`", "foo` :ref:`a", "foo>`\n"] {
        let response = client.rename(&uri, &position(text, needle), "bar");
        let edits = &response["result"]["changes"][&uri];
        assert!(edits.is_array(), "{needle}: {response}");
        assert_eq!(apply(text, edits), renamed, "{needle}");
    }
}

#[cfg(unix)]
#[test]
fn lsp_workspace_refs_give_the_path_that_the_client_uses_for_a_root() {
    let folder = Folder::new("refs-root-link");
    let text = "---\nbibliography: .bib/refs.bib\n---\n\n[b](b.md) ![p](p.png) @smith\n";
    for (name, text) in [
        ("a.md", text),
        ("b.md", ""),
        ("p.png", ""),
        (".bib/refs.bib", BIB),
    ] {
        folder.write(&format!("real/{name}"), text);
    }
    let link = folder.0.join("link");
    std::os::unix::fs::symlink("real", &link).unwrap();
    let open = uri(&link.join("a.md"));
    for root in [Some(link.as_path()), None] {
        let mut client = Client::start(root, json!({}));
        client.open(&open, "markdown", text);
        for (needle, name) in [
            ("b.md", "b.md"),
            ("p.png", "p.png"),
            ("smith", ".bib/refs.bib"),
        ] {
            let found = client.at("textDocument/definition", &open, &position(text, needle));
            assert_eq!(found[0]["uri"], uri(&link.join(name)), "{root:?} {found}");
        }
    }
}

#[cfg(unix)]
#[test]
fn lsp_workspace_refs_a_watch_event_can_name_a_different_path_of_a_file() {
    let folder = Folder::new("refs-watch-link");
    let canonical = std::fs::canonicalize(&folder.0).unwrap();
    let (real, link) = (canonical.join("real"), canonical.join("link"));
    folder.write("real/guide é.md", "");
    std::os::unix::fs::symlink(&real, &link).unwrap();
    let old = std::time::SystemTime::now() - std::time::Duration::from_secs(3600);
    let write = |text: &str| {
        let path = real.join("guide é.md");
        std::fs::write(&path, text).unwrap();
        let file = std::fs::File::options().write(true).open(path).unwrap();
        file.set_modified(old).unwrap();
    };
    for (root, event) in [(&link, &real), (&real, &link), (&link, &link)] {
        write("# Old {#old}\n");
        let mut client = Client::start(Some(root), json!({}));
        let mut names = || -> Vec<Value> {
            let found = client.request("workspace/symbol", json!({"query": ""}));
            let found = found.as_array().unwrap().iter();
            found.map(|symbol| symbol["name"].clone()).collect()
        };
        assert_eq!(names(), ["Old", "old"]);
        write("# New {#new}\n");
        assert_eq!(names(), ["Old", "old"]);
        let event = uri(&event.join("guide é.md"));
        client.notify(
            "workspace/didChangeWatchedFiles",
            json!({"changes": [{"uri": event, "type": 2}]}),
        );
        let found = client.request("workspace/symbol", json!({"query": ""}));
        assert_eq!(found[0]["name"], "New", "{event}");
    }
}

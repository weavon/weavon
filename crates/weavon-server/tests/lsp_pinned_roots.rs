//! Protocol tests of the folders and the files that `weavon lsp` reads, also
//! when another process replaces a folder.

#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

#[allow(dead_code, reason = "each test program uses a part of the client")]
mod lsp_support;

use std::os::unix::fs::symlink;
use std::os::unix::net::UnixListener;
use std::path::{Path, PathBuf};
use std::time::Duration;

use lsp_support::{Client, Folder, position, uri};
use serde_json::{Value, json};

const PAGE: &str =
    "---\nbibliography: refs.bib\n---\n\n[g](guide.md#place) @key\n\n!include part.org\n";

#[derive(Clone, Copy, Debug)]
enum Swap {
    Link,
    Folder,
}

struct Tree {
    folder: Folder,
    note: String,
    page: String,
}

impl Tree {
    fn new(name: &str) -> Self {
        let folder = Folder::new(name);
        for (parent, word) in [("above", "Inside"), ("other", "Outside")] {
            let write = |name: &str, text: &str| {
                folder.write(&format!("{parent}/work/{name}"), text);
            };
            write("part.org", &format!("[[#{word}-part][link]]\n"));
            write("guide.md", &format!("# {word} title {{#place}}\n"));
            write(
                "refs.bib",
                &format!("@book{{key, author={{{word}}}, title={{T}}, year={{2020}}}}\n"),
            );
        }
        let work = folder.0.join("above/work");
        Tree {
            note: uri(&work.join("note.org")),
            page: uri(&work.join("page.md")),
            folder,
        }
    }

    fn path(&self, name: &str) -> PathBuf {
        self.folder.0.join(name)
    }

    fn include(&self) -> String {
        format!(
            "#+include: \"{}\"\n",
            self.path("above/work/part.org").display()
        )
    }

    fn client(&self, with_root: bool) -> Client {
        let root = self.path("above/work");
        let mut client = Client::start(with_root.then_some(root.as_path()), json!({}));
        self.open(&mut client);
        client
    }

    fn open(&self, client: &mut Client) {
        client.open(&self.note, "org", &self.include());
        client.open(&self.page, "markdown", PAGE);
        self.wait(client);
    }

    fn wait(&self, client: &mut Client) {
        client.request(
            "textDocument/foldingRange",
            json!({"textDocument": {"uri": self.note}}),
        );
    }

    fn remove(&self) {
        std::fs::rename(self.path("above"), self.path("moved")).unwrap();
    }

    fn replace(&self, swap: Swap) {
        self.remove();
        self.put(swap);
    }

    fn put(&self, swap: Swap) {
        match swap {
            Swap::Link => symlink(self.path("other"), self.path("above")).unwrap(),
            Swap::Folder => std::fs::rename(self.path("other"), self.path("above")).unwrap(),
        }
    }

    fn restore(&self, swap: Swap) {
        match swap {
            Swap::Link => std::fs::remove_file(self.path("above")).unwrap(),
            Swap::Folder => std::fs::rename(self.path("above"), self.path("other")).unwrap(),
        }
        std::fs::rename(self.path("moved"), self.path("above")).unwrap();
    }

    fn answers(&self, client: &mut Client) -> Vec<(&'static str, Value)> {
        let mut page =
            |method: &str, needle: &str| client.at(method, &self.page, &position(PAGE, needle));
        let mut answers = vec![
            ("hover of a link", page("textDocument/hover", "place")),
            ("hover of a citation", page("textDocument/hover", "key")),
            (
                "completion of a citation",
                page("textDocument/completion", "key"),
            ),
            (
                "definition of a link",
                page("textDocument/definition", "place"),
            ),
            (
                "definition of an include",
                page("textDocument/definition", "!include"),
            ),
        ];
        let symbols = client.request("workspace/symbol", json!({"query": "title"}));
        answers.push(("symbols", symbols));
        client.change(&self.note, json!([{"text": self.include()}]));
        self.wait(client);
        answers.push(("diagnostics of an include", client.diagnostics.clone()));
        answers
    }
}

fn assert_no_text(answers: &[(&'static str, Value)]) {
    for (name, answer) in answers {
        let text = answer.to_string();
        for word in ["Inside", "Outside"] {
            assert!(!text.contains(word), "{name}: {answer}");
        }
    }
}

fn changed_files(renamed: &Value) -> Vec<&str> {
    assert!(renamed["error"].is_null(), "{renamed}");
    let changes = renamed["result"]["changes"].as_object().unwrap();
    let mut names: Vec<&str> = changes
        .keys()
        .map(|uri| uri.rsplit('/').next().unwrap())
        .collect();
    names.sort_unstable();
    names
}

fn a_replaced_folder_gives_no_text(with_root: bool, swap: Swap) {
    let tree = Tree::new(&format!("lsp-pinned-{with_root}-{swap:?}"));
    let mut client = tree.client(with_root);
    let before = tree.answers(&mut client);
    for (name, answer) in &before {
        let is_empty = answer.is_null() || *answer == json!([]);
        let is_open_documents_only = !with_root && *name == "symbols";
        assert_eq!(is_empty, is_open_documents_only, "{name}: {answer}");
    }
    let text = json!(before.iter().map(|(_, answer)| answer).collect::<Vec<_>>()).to_string();
    for word in ["Inside-part", "Inside title", "Inside (2020)"] {
        assert!(text.contains(word), "{word}: {text}");
    }

    tree.replace(swap);
    for (name, answer) in tree.answers(&mut client) {
        assert!(!answer.to_string().contains("Outside"), "{name}: {answer}");
        if name.starts_with("definition") {
            assert_eq!(answer, json!([]), "{name}");
        }
    }
    let renamed = client.rename(&tree.page, &position(PAGE, "key"), "other");
    assert!(renamed["error"].is_object(), "{renamed}");

    tree.restore(swap);
    assert_eq!(tree.answers(&mut client), before);
}

#[test]
fn a_link_above_a_workspace_root_gives_no_outside_text() {
    a_replaced_folder_gives_no_text(true, Swap::Link);
}

#[test]
fn a_new_folder_above_a_workspace_root_gives_no_outside_text() {
    a_replaced_folder_gives_no_text(true, Swap::Folder);
}

#[test]
fn a_link_above_the_folder_of_a_document_gives_no_outside_text() {
    a_replaced_folder_gives_no_text(false, Swap::Link);
}

#[test]
fn a_new_folder_above_the_folder_of_a_document_gives_no_outside_text() {
    a_replaced_folder_gives_no_text(false, Swap::Folder);
}

fn make_fifo(path: &Path) {
    nix::unistd::mkfifo(path, nix::sys::stat::Mode::S_IRWXU).unwrap();
}

fn make_socket(path: &Path) {
    drop(UnixListener::bind(path).unwrap());
}

#[test]
fn a_fifo_or_a_socket_is_not_a_file_of_the_workspace() {
    let text =
        "---\nbibliography: [pipe.bib, refs.bib]\n---\n\n[p](pipe.md) @key\n\n!include pipe.md\n";
    for (name, make) in [("fifo", make_fifo as fn(&Path)), ("socket", make_socket)] {
        let folder = Folder::new(&format!("lsp-{name}"));
        folder.write("refs.bib", "@book{key, title={T}}\n");
        let page = folder.write("page.md", text);
        make(&folder.0.join("pipe.md"));
        make(&folder.0.join("pipe.bib"));
        let mut client = Client::start(Some(&folder.0), json!({}));
        client.open(&page, "markdown", text);
        for needle in ["pipe.md)", "!include"] {
            let found = client.at("textDocument/definition", &page, &position(text, needle));
            assert_eq!(found, json!([]), "{name}: {needle}");
        }
        let renamed = client.rename(&page, &position(text, "key"), "other");
        assert_eq!(changed_files(&renamed), ["page.md", "refs.bib"], "{name}");
    }
}

#[test]
fn a_folder_that_becomes_a_link_during_a_rename_gives_no_outside_name() {
    let folder = Folder::new("lsp-rename-race");
    let text = "# Title {#place}\n\n[t](#place)\n";
    let page = folder.write("work/page.md", text);
    for index in 0..100 {
        folder.write(&format!("work/part{index}/a.md"), "# A\n");
    }
    folder.write("work/target/inside.md", "# Inside\n");
    folder.write("outside/SECRET.md", "# SECRET\n");
    let [target, parked, link] = ["work/target", "parked", "link"].map(|name| folder.0.join(name));
    symlink(folder.0.join("outside"), &link).unwrap();

    let mut client = Client::start(Some(&folder.0.join("work")), json!({}));
    client.open(&page, "markdown", text);
    let answers = std::thread::scope(|scope| {
        let swaps = scope.spawn(|| {
            for _ in 0..250 {
                for (old, new) in [(&parked, &link), (&link, &parked)] {
                    std::fs::rename(&target, old).unwrap();
                    std::fs::rename(new, &target).unwrap();
                    std::thread::sleep(Duration::from_millis(2));
                }
            }
        });
        let mut answers = Vec::new();
        while !swaps.is_finished() {
            answers.push(client.rename(&page, &position(text, "place"), "other"));
            answers.push(client.response("workspace/symbol", json!({"query": "SECRET"})));
        }
        answers
    });
    for answer in answers {
        assert!(!answer.to_string().contains("SECRET"), "{answer}");
    }
    let renamed = client.rename(&page, &position(text, "place"), "other");
    assert_eq!(changed_files(&renamed), ["page.md"]);
}

#[test]
fn a_folder_that_appears_after_its_document_opened_gives_no_text() {
    let tree = Tree::new("lsp-late-folder");
    tree.remove();
    let mut client = tree.client(false);
    tree.put(Swap::Link);
    assert_no_text(&tree.answers(&mut client));
    tree.restore(Swap::Link);
    assert_no_text(&tree.answers(&mut client));

    tree.open(&mut client);
    let hover = client.at("textDocument/hover", &tree.page, &position(PAGE, "key"));
    assert!(hover.to_string().contains("Inside (2020)"), "{hover}");
}

#[test]
fn a_missing_workspace_root_gives_no_text_of_a_different_folder() {
    let tree = Tree::new("lsp-missing-root");
    let missing = tree.path("missing");
    for params in [
        json!({"workspaceFolders": [{"uri": uri(&missing), "name": "w"}]}),
        json!({"workspaceFolders": null, "rootUri": uri(&missing)}),
        json!({"rootUri": null, "rootPath": missing}),
    ] {
        let mut client = Client::start_with(params);
        tree.open(&mut client);
        assert_no_text(&tree.answers(&mut client));
    }
}

#[test]
fn a_rename_needs_the_folder_of_each_open_document() {
    const OTHER: &str = "---\nbibliography: b.bib\n---\n\n@key\n";
    for swap in [Swap::Link, Swap::Folder] {
        let tree = Tree::new(&format!("lsp-two-folders-{swap:?}"));
        let other = tree.folder.write("b/b.md", OTHER);
        tree.folder.write("b/b.bib", "@book{key, title={T}}\n");
        let mut client = tree.client(false);
        client.open(&other, "markdown", OTHER);
        let mut rename = || client.rename(&other, &position(OTHER, "key"), "new");
        let all = ["b.bib", "b.md", "page.md", "refs.bib"];
        assert_eq!(changed_files(&rename()), all);

        tree.replace(swap);
        let renamed = rename();
        assert!(renamed["error"].is_object(), "{swap:?}: {renamed}");
        tree.restore(swap);
        assert_eq!(changed_files(&rename()), all);
    }
}

#[test]
fn a_rename_needs_a_folder_that_appeared_after_the_client_named_it() {
    const OTHER: &str = "# Title {#title}\n";
    for with_root in [true, false] {
        let tree = Tree::new(&format!("lsp-late-rename-{with_root}"));
        let other = tree.folder.write("b/b.md", OTHER);
        tree.remove();
        let mut client = tree.client(with_root);
        client.open(&other, "markdown", OTHER);
        let mut rename = || client.rename(&other, &position(OTHER, "title"), "new");
        assert_eq!(changed_files(&rename()), ["b.md"]);

        std::fs::rename(tree.path("moved"), tree.path("above")).unwrap();
        let renamed = rename();
        assert!(renamed["error"].is_object(), "{with_root}: {renamed}");
    }
}

const CITATION: &str = "---\nbibliography: refs.bib\n---\n\n@key\n";
const BOOK: &str = "@book{key, title={T}}\n";

fn point(link: &Path, target: Option<&Path>) {
    if link.is_symlink() {
        std::fs::remove_file(link).unwrap();
    }
    if let Some(target) = target {
        symlink(target, link).unwrap();
    }
}

fn assert_moved(renamed: &Value) {
    let message = "a folder of the workspace was moved or replaced";
    let error = json!({"code": -32803, "message": message});
    assert_eq!(renamed["error"], error, "{renamed}");
}

fn symbol_uris(client: &mut Client) -> Vec<Value> {
    let found = client.request("workspace/symbol", json!({"query": "key"}));
    let found = found.as_array().unwrap().iter();
    found
        .map(|symbol| symbol["location"]["uri"].clone())
        .collect()
}

#[test]
fn a_rename_needs_the_folder_that_the_link_of_a_root_named() {
    for (below, root) in [("work", "link"), ("", "link/work")] {
        for absolute in [false, true] {
            let folder = Folder::new(&format!("lsp-root-link-{}-{absolute}", root.len()));
            for name in ["real", "other"] {
                folder.write(&format!("{name}/work/refs.bib"), BOOK);
            }
            let book = folder.0.join("real/work/refs.bib");
            let text = match absolute {
                true => CITATION.replace("refs.bib", book.to_str().unwrap()),
                false => CITATION.to_owned(),
            };
            let [real, other] = ["real", "other"].map(|name| folder.0.join(name).join(below));
            let link = folder.0.join("link");
            point(&link, Some(&real));
            let root = folder.0.join(root);
            let page = uri(&root.join("page.md"));
            let mut client = Client::start(Some(&root), json!({}));
            client.open(&page, "markdown", &text);
            let place = position(&text, "key");
            let all = ["page.md", "refs.bib"];
            assert_eq!(changed_files(&client.rename(&page, &place, "new")), all);
            assert_eq!(symbol_uris(&mut client), [uri(&root.join("refs.bib"))]);

            for target in [Some(other.as_path()), None] {
                point(&link, target);
                assert_moved(&client.rename(&page, &place, "new"));
                assert_eq!(symbol_uris(&mut client), [] as [Value; 0], "{target:?}");
            }
            point(&link, Some(&real));
            assert_eq!(changed_files(&client.rename(&page, &place, "new")), all);
        }
    }
}

#[test]
fn a_rename_needs_the_folder_that_the_link_of_each_open_document_named() {
    let folder = Folder::new("lsp-document-link");
    for name in ["real/a.bib", "other/a.bib", "b/b.bib"] {
        folder.write(name, BOOK);
    }
    let [real, other, link] = ["real", "other", "link"].map(|name| folder.0.join(name));
    point(&link, Some(&real));
    let mut client = Client::start(None, json!({}));
    let text = CITATION.replace("refs", "b");
    let page = uri(&folder.0.join("b/b.md"));
    client.open(&page, "markdown", &text);
    let linked = uri(&link.join("a.md"));
    client.open(&linked, "markdown", &CITATION.replace("refs", "a"));
    let mut rename = || client.rename(&page, &position(&text, "key"), "new");
    let all = ["a.bib", "a.md", "b.bib", "b.md"];
    assert_eq!(changed_files(&rename()), all);

    for target in [Some(other.as_path()), None] {
        point(&link, target);
        assert_moved(&rename());
    }
    point(&link, Some(&real));
    assert_eq!(changed_files(&rename()), all);
}

#[test]
fn a_root_link_that_moves_keeps_the_files_of_a_different_root() {
    let folder = Folder::new("lsp-two-roots");
    let book = folder.write("real/refs.bib", BOOK);
    folder.write("other/refs.bib", BOOK);
    let [real, other, link] = ["real", "other", "link"].map(|name| folder.0.join(name));
    point(&link, Some(&real));
    let roots = [&link, &real].map(|root| json!({"uri": uri(root), "name": "w"}));
    let mut client = Client::start_with(json!({"workspaceFolders": roots}));
    assert_eq!(symbol_uris(&mut client), [uri(&link.join("refs.bib"))]);

    point(&link, Some(&other));
    assert_eq!(symbol_uris(&mut client), [book]);
}

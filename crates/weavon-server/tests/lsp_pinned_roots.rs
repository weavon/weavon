//! Protocol tests of `weavon lsp` when another process replaces a folder
//! above a workspace root between two requests.

#![cfg(unix)]
#![allow(
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

#[allow(dead_code, reason = "each test program uses a part of the client")]
mod lsp_support;

use std::os::unix::fs::symlink;
use std::path::PathBuf;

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
        client.open(&self.note, "org", &self.include());
        client.open(&self.page, "markdown", PAGE);
        client
    }

    fn replace(&self, swap: Swap) {
        std::fs::rename(self.path("above"), self.path("moved")).unwrap();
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
        client.request(
            "textDocument/foldingRange",
            json!({"textDocument": {"uri": self.note}}),
        );
        answers.push(("diagnostics of an include", client.diagnostics.clone()));
        answers
    }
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

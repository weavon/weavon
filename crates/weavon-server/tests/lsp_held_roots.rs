//! Protocol tests of the folders that `weavon lsp` keeps in their place on
//! Windows.

#![cfg(windows)]
#![allow(
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

#[allow(dead_code, reason = "each test program uses a part of the client")]
mod lsp_support;

use lsp_support::{Client, Folder, position};
use serde_json::json;

const PAGE: &str = "[g](guide.md#place)\n";

fn a_folder_keeps_its_place(with_root: bool) {
    let folder = Folder::new(&format!("lsp-held-{with_root}"));
    folder.write("above/work/guide.md", "# Inside title {#place}\n");
    folder.write("other/work/guide.md", "# Outside title {#place}\n");
    let path = |name: &str| folder.0.join(name);
    let page = folder.write("above/work/page.md", PAGE);
    let work = path("above/work");
    let mut client = Client::start(with_root.then_some(work.as_path()), json!({}));
    client.open(&page, "markdown", PAGE);
    let place = position(PAGE, "place");
    let before = client.at("textDocument/hover", &page, &place);
    assert!(before.to_string().contains("Inside title"), "{before}");

    for name in ["above", "above/work"] {
        let moved = std::fs::rename(path(name), path("moved"));
        assert!(moved.is_err(), "{name} moved while the server runs");
    }
    assert!(std::fs::remove_dir_all(path("above")).is_err());
    folder.write("above/work/guide.md", "# Inside title {#place}\n");
    let after = client.at("textDocument/hover", &page, &place);
    assert_eq!(after, before);

    drop(client);
    std::fs::rename(path("above"), path("moved")).unwrap();
    std::fs::rename(path("other"), path("above")).unwrap();
}

#[test]
fn a_folder_above_a_workspace_root_keeps_its_place() {
    a_folder_keeps_its_place(true);
}

#[test]
fn a_folder_above_the_folder_of_a_document_keeps_its_place() {
    a_folder_keeps_its_place(false);
}

#[test]
fn a_document_out_of_the_workspace_does_not_hold_its_folder() {
    let folder = Folder::new("lsp-held-outside");
    folder.write("work/guide.md", "# Inside title {#place}\n");
    let page = folder.write("other/docs/page.md", PAGE);
    let path = |name: &str| folder.0.join(name);
    let mut client = Client::start(Some(path("work").as_path()), json!({}));
    client.open(&page, "markdown", PAGE);
    client.at("textDocument/hover", &page, &position(PAGE, "place"));

    std::fs::rename(path("other"), path("moved")).unwrap();
    assert!(std::fs::rename(path("work"), path("moved-work")).is_err());
    drop(client);
}

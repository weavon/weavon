//! The jobs of the corpus index through the program: `weavon index`,
//! `weavon grep`, `weavon read`, `weavon build --to vault`,
//! `weavon inspect --citations` and `weavon extract --schema`.

#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::unwrap_used,
    reason = "a failed step stops the test with a panic"
)]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");
static NEXT: AtomicUsize = AtomicUsize::new(0);

struct Work(PathBuf);

impl Work {
    fn new() -> Self {
        let root = std::env::temp_dir().join(format!(
            "weavon-index-cli-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed),
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();
        Work(root)
    }

    fn put(&self, name: &str, bytes: impl AsRef<[u8]>) {
        let path = self.0.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, bytes).unwrap();
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(WEAVON)
            .current_dir(&self.0)
            .env_remove("WEAVON_OFFLINE")
            .args(args)
            .output()
            .unwrap()
    }

    fn fails(&self, args: &[&str], code: i32) -> String {
        let output = self.run(args);
        assert_eq!(output.status.code(), Some(code), "{args:?}");
        assert!(output.stdout.is_empty(), "{args:?}");
        String::from_utf8(output.stderr).unwrap()
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn compat_mode_reads_each_command_word_as_an_input_file() {
    let work = Work::new();
    for word in ["index", "grep", "read"] {
        work.put(word, format!("The {word} file."));
        let output = work.run(&["--compat=pandoc-3.14", "--eol=lf", word]);
        assert_eq!(
            String::from_utf8(output.stdout).unwrap(),
            format!("<p>The {word} file.</p>\n")
        );
        assert_eq!(output.status.code(), Some(0));
    }
}

#[cfg(not(feature = "index"))]
#[test]
fn without_the_feature_each_job_names_the_feature() {
    let work = Work::new();
    work.put("docs/a.md", "Text.");
    for args in [
        &["index", "docs"][..],
        &["grep", "text", "docs"],
        &["read", "docs/a.md"],
        &["build", "docs", "--to", "vault"],
        &["inspect", "docs", "--citations"],
        &["extract", "docs/a.md", "--schema", "s.json"],
    ] {
        let error = work.fails(args, 6);
        assert!(
            error.contains("needs the `index` feature. The default build has it"),
            "{args:?}: {error}"
        );
    }
    let help = work.run(&["help", "reading"]);
    assert!(
        !String::from_utf8(help.stdout)
            .unwrap()
            .contains("    index ")
    );
}

#[cfg(feature = "index")]
#[path = "index_cli/cut_text.rs"]
mod cut_text;
#[cfg(feature = "index")]
#[path = "index_cli/locators.rs"]
mod locators;

#[cfg(feature = "index")]
mod with_index {
    use std::collections::{BTreeMap, BTreeSet};
    use std::fs;
    use std::path::Path;

    use serde_json::Value;

    use super::Work;

    const CITATIONS: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../weavon-index/tests/fixtures/citations"
    );

    impl Work {
        pub(super) fn ok(&self, args: &[&str]) -> String {
            let output = self.run(args);
            assert!(
                output.status.success(),
                "{args:?} failed ({:?}):\n{}",
                output.status.code(),
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8(output.stdout).unwrap()
        }

        fn json(&self, args: &[&str]) -> Value {
            serde_json::from_str(&self.ok(args)).unwrap()
        }

        fn files(&self, folder: &str) -> BTreeMap<String, Vec<u8>> {
            let root = self.0.join(folder);
            let mut files = BTreeMap::new();
            let mut folders = vec![root.clone()];
            while let Some(dir) = folders.pop() {
                for entry in fs::read_dir(dir).unwrap() {
                    let path = entry.unwrap().path();
                    if path.is_dir() {
                        folders.push(path);
                    } else {
                        let name = path.strip_prefix(&root).unwrap();
                        let name = name.to_string_lossy().replace('\\', "/");
                        files.insert(name, fs::read(&path).unwrap());
                    }
                }
            }
            files
        }
    }

    #[test]
    fn empty_html_distinguishes_comments_from_skipped_content() {
        for (html, complete) in [
            ("<!-- only a comment -->\n", true),
            ("<html><body><script>alert(1)</script></body></html>", false),
            ("<!-- header --><script>0</script><!-- end -->", false),
        ] {
            let work = Work::new();
            work.put("input.html", html);
            for verbose in [false, true] {
                let mut args = vec!["input.html", "-t", "plain", "--fail-if-warnings"];
                if verbose {
                    args.push("--verbose");
                }
                let out = work.run(&args);
                let stderr = String::from_utf8_lossy(&out.stderr);
                assert_eq!(
                    out.status.code(),
                    Some(if complete { 0 } else { 3 }),
                    "{html} {args:?} {stderr}"
                );
                assert_eq!(stderr.contains("W_EMPTY_EXTRACTION"), !complete, "{stderr}");
            }
            for args in [
                ["extract", "input.html", "--format=json"],
                ["read", "input.html", "--json"],
                ["index", ".", "--json"],
            ] {
                let report = work.json(&args);
                assert_eq!(report["complete"], complete, "{html} {args:?} {report}");
            }
        }
    }

    fn docs(work: &Work) {
        work.put(
            "docs/terms.md",
            "# Payment terms\n\nPay the invoice in 30 days.\n\nLate fees apply after 45 days.\n",
        );
        work.put(
            "docs/sub/notes.txt",
            "Meeting notes\n\nThe invoice number is INV-1.\n",
        );
        work.put(
            "docs/q#1 50%.md",
            "Quarter one\n\nThe invoice of the quarter.\n",
        );
        work.put("docs/.private/secret.md", "The invoice secret.\n");
        work.put("docs/image.png", [0x89, b'P', b'N', b'G']);
        #[cfg(unix)]
        {
            let link = |to: &str, from: &str| {
                std::os::unix::fs::symlink(work.0.join(to), work.0.join(from)).unwrap();
            };
            link("docs/terms.md", "docs/link.md");
            link("docs/sub", "docs/linked");
        }
    }

    fn counts(summary: &Value) -> [u64; 5] {
        ["documents", "added", "changed", "removed", "unchanged"]
            .map(|key| summary[key].as_u64().unwrap())
    }

    #[cfg(unix)]
    #[test]
    fn index_lists_failures_by_path() {
        use std::os::unix::fs::PermissionsExt as _;
        let mut results = Vec::new();
        for names in [["a", "z"], ["z", "a"]] {
            let work = Work::new();
            let folders = names.map(|name| work.0.join("docs").join(name));
            for path in &folders {
                fs::create_dir_all(path).unwrap();
                fs::set_permissions(path, fs::Permissions::from_mode(0o000)).unwrap();
            }
            let readable = fs::read_dir(&folders[0]).is_ok();
            let output = work.run(&["index", "docs", "--json"]);
            for path in folders {
                fs::set_permissions(path, fs::Permissions::from_mode(0o700)).unwrap();
            }
            if readable {
                return;
            }
            assert!(output.status.success());
            let json: Value = serde_json::from_slice(&output.stdout).unwrap();
            assert_eq!(json["failed"][0]["path"], "docs/a");
            assert_eq!(json["failed"][1]["path"], "docs/z");
            results.push((output.stderr, json));
        }
        assert_eq!(results[0], results[1]);
    }

    #[test]
    fn index_ignores_preflight_overlays_and_keeps_pandoc_json() {
        let work = Work::new();
        work.put("docs/notes.md", "# Rent\n\nDue in June.\n");
        work.ok(&[
            "check",
            "docs/notes.md",
            "--preflight",
            "--overlay",
            "docs/notes_overlay.png",
        ]);
        assert!(work.0.join("docs/notes_overlay.png.json").is_file());
        work.put("docs/pages/page-2.png.json", "[]");
        work.put("docs/sheet.PNG.json", "[]");
        work.ok(&["docs/notes.md", "-t", "json", "-o", "docs/notes.json"]);
        let summary = work.json(&["index", "docs", "--json"]);
        assert_eq!(summary["failed"], serde_json::json!([]));
        assert_eq!(counts(&summary), [2, 2, 0, 0, 0]);
    }

    #[test]
    fn an_update_reads_only_the_changed_files() {
        let work = Work::new();
        docs(&work);
        let first = work.json(&["index", "docs", "--json"]);
        assert_eq!(first["schema"], "weavon.index");
        assert_eq!(first["schema_version"], "1.0");
        assert_eq!(first["index"], "docs/.weavon/index");
        assert_eq!(counts(&first), [3, 3, 0, 0, 0]);
        assert_eq!(first["failed"], Value::Array(Vec::new()));
        assert_eq!(
            counts(&work.json(&["index", "docs", "--json"])),
            [3, 0, 0, 0, 3]
        );
        work.put(
            "docs/sub/notes.txt",
            "Meeting notes\n\nThe invoice number is INV-22.\n",
        );
        assert_eq!(
            counts(&work.json(&["index", "docs", "--json"])),
            [3, 0, 1, 0, 2]
        );
        fs::remove_file(work.0.join("docs/terms.md")).unwrap();
        assert_eq!(
            work.ok(&["index", "docs"]),
            "The index of docs has 2 documents. 0 added, 0 changed, 1 removed, 2 unchanged.\n"
        );
        assert_eq!(
            counts(&work.json(&["index", "docs", "--rebuild", "--json"])),
            [2, 2, 0, 0, 0]
        );
    }

    #[test]
    fn a_broken_index_is_built_again() {
        let work = Work::new();
        docs(&work);
        work.ok(&["index", "docs"]);
        work.put("docs/.weavon/index/index.wvidx", "not an index");
        let output = work.run(&["index", "docs", "--json"]);
        assert!(output.status.success());
        let stderr = String::from_utf8(output.stderr).unwrap();
        assert!(
            stderr.contains("is not valid, so weavon index builds it again"),
            "{stderr}"
        );
        let summary: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(counts(&summary), [3, 3, 0, 0, 0]);
    }

    #[test]
    fn grep_gives_the_address_of_the_best_block_of_each_document() {
        let work = Work::new();
        docs(&work);
        let fresh = work.ok(&["grep", "invoice", "docs"]);
        let lines: BTreeSet<&str> = fresh.lines().collect();
        assert_eq!(
            lines,
            BTreeSet::from([
                "docs/q%231 50%25.md#b2\tThe invoice of the quarter.",
                "docs/sub/notes.txt#b2\tThe invoice number is INV-1.",
                "docs/terms.md#b2\tPay the invoice in 30 days.",
            ])
        );
        let error = work.fails(&["grep", "invoice", "docs", "--index"], 6);
        assert!(error.contains("docs has no index. Run weavon index docs first."));
        work.ok(&["index", "docs"]);
        assert_eq!(work.ok(&["grep", "invoice", "docs", "--index"]), fresh);
        assert_eq!(
            work.ok(&["grep", "-i", "INVOICE", "docs", "--index"]),
            fresh
        );
        for line in fresh.lines() {
            let (address, text) = line.split_once('\t').unwrap();
            assert_eq!(work.ok(&["read", address]), format!("{text}\n"));
        }
        assert_eq!(
            work.ok(&["grep", "invoice", "docs", "--limit", "1"])
                .lines()
                .count(),
            1
        );
        work.fails(&["grep", "secret", "docs"], 1);
    }

    #[test]
    fn grep_finds_words_in_one_kind_of_block() {
        let work = Work::new();
        docs(&work);
        work.ok(&["index", "docs"]);
        assert_eq!(
            work.ok(&["grep", "payment", "docs", "--index", "--kind", "heading"]),
            "docs/terms.md#b1\tPayment terms\n"
        );
        work.fails(&["grep", "payment", "docs", "--index", "--kind", "body"], 1);
        let title = work.json(&["grep", "meeting", "docs", "--kind", "title", "--json"]);
        let hit = &title["hits"][0];
        assert_eq!(hit["address"], "docs/sub/notes.txt");
        assert_eq!(hit["kind"], "title");
        assert!(hit.get("part").is_none(), "{hit}");
        let error = work.fails(&["grep", "x", "docs", "--kind", "table"], 6);
        assert!(error.contains("--kind takes title, heading or body, not 'table'."));
    }

    #[test]
    fn grep_json_has_the_schema_and_each_field_of_a_hit() {
        let work = Work::new();
        docs(&work);
        let found = work.json(&["grep", "late fees", "docs", "--json"]);
        assert_eq!(found["schema"], "weavon.grep");
        assert_eq!(found["schema_version"], "1.0");
        assert_eq!(found["query"], "late fees");
        let hits = found["hits"].as_array().unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0]["address"], "docs/terms.md#b3");
        assert_eq!(hits[0]["path"], "docs/terms.md");
        assert_eq!(hits[0]["part"], "b3");
        assert_eq!(hits[0]["kind"], "body");
        assert_eq!(hits[0]["phrase"], true);
        assert!(hits[0]["score"].as_f64().unwrap() > 0.0);
        assert_eq!(hits[0]["text"], "Late fees apply after 45 days.");
        let none = work.run(&["grep", "nothing here", "docs", "--json"]);
        assert_eq!(none.status.code(), Some(1));
        let none: Value = serde_json::from_slice(&none.stdout).unwrap();
        assert_eq!(none["hits"], Value::Array(Vec::new()));
    }

    fn report() -> String {
        let mut text = String::from("# Report\n\n");
        for n in 1..=30 {
            text.push_str(&format!(
                "Paragraph {n} has a first sentence. It has a second sentence with more words.\n\n"
            ));
        }
        text
    }

    #[test]
    fn a_read_in_a_token_limit_is_the_same_each_time_and_tells_how_to_read_the_rest() {
        let work = Work::new();
        work.put("report.md", report());
        let args = ["read", "report.md", "--max-tokens", "60", "--json"];
        let first = work.ok(&args);
        assert_eq!(work.ok(&args), first);
        let read: Value = serde_json::from_str(&first).unwrap();
        assert_eq!(read["schema"], "weavon.read");
        assert_eq!(read["schema_version"], "1.0");
        assert_eq!(read["max_tokens"], 60);
        assert_eq!(read["complete"], false);
        assert!(read["tokens"].as_u64().unwrap() <= 60);
        let text = read["text"].as_str().unwrap();
        assert!(
            text.starts_with("## Report\n\nParagraph 1 has a first sentence. [rest omitted"),
            "{text}"
        );
        let omitted = read["omitted"].as_array().unwrap();
        assert!(!omitted.is_empty());
        for omission in omitted {
            let address = omission["address"].as_str().unwrap();
            assert!(text.contains(&format!("-> read {address}]")), "{address}");
            assert!(address.starts_with("report.md#b"), "{address}");
            assert!(!work.ok(&["read", address]).trim().is_empty());
        }
        let plain = work.ok(&["read", "report.md", "--max-tokens", "60"]);
        assert_eq!(plain, format!("{text}\n"));
        let whole = work.json(&["read", "report.md", "--json"]);
        assert_eq!(whole["complete"], true);
        assert!(whole.get("max_tokens").is_none());
        assert!(whole["text"].as_str().unwrap().contains("Paragraph 30 has"));
    }

    #[test]
    fn a_read_in_a_token_limit_keeps_the_first_and_last_rows_of_a_table() {
        let work = Work::new();
        let rows: String = (1..=40)
            .map(|row| format!("| Item {row} | {row}.00 |\n"))
            .collect();
        work.put(
            "prices.md",
            format!("# Prices\n\n| Item | Price |\n|---|---|\n{rows}"),
        );
        assert_eq!(
            work.ok(&["read", "prices.md", "--max-tokens", "40"]),
            "## Prices\n\nItem\tPrice\nItem 1\t1.00\n[38 rows omitted -> read prices.md#b2]\nItem 40\t40.00\n"
        );
    }

    /// Regression: `inspect` gave EPUB addresses with no text, and `read`
    /// refused them.
    #[test]
    fn inspect_gives_only_the_addresses_that_read_takes() {
        let work = Work::new();
        work.put("b.md", "---\ntitle: Book\n---\n\n# One\n\nFirst.\n");
        work.ok(&["b.md", "-o", "b.epub"]);
        let inspected = work.json(&["inspect", "b.epub", "--json"]);
        let addresses = inspected["addresses"].as_array().unwrap();
        assert!(!addresses.is_empty(), "{inspected}");
        for address in addresses {
            assert!(
                work.ok(&["read", address.as_str().unwrap()])
                    .contains("First.")
            );
        }
    }

    /// Regression: `read` took the `#` of a file name as the start of a part.
    #[test]
    fn a_read_of_a_file_with_a_hash_in_its_name_gives_the_whole_file() {
        let work = Work::new();
        work.put("notes#1.md", "One.\n\nTwo.\n");
        work.put("notes%231.md", "Literal.\n");
        assert_eq!(work.ok(&["read", "notes%231.md"]), "Literal.\n");
        assert_eq!(work.ok(&["read", "notes%231.md#b2"]), "Two.\n");
        assert_eq!(work.ok(&["read", "notes%25231.md#b1"]), "Literal.\n");
        work.fails(&["read", "notes#1.md"], 6);
        work.fails(&["read", "notes%231.md#b2", "--at", "b1"], 6);
    }

    #[test]
    fn a_read_of_a_part_gives_that_block_only() {
        let work = Work::new();
        work.put("report.md", report());
        assert_eq!(
            work.ok(&["read", "report.md#b2"]),
            "Paragraph 1 has a first sentence. It has a second sentence with more words.\n"
        );
        let error = work.fails(&["read", "report.md#b99"], 6);
        assert!(error.contains("report.md has no part b99 with text. Its parts are b1 to b31."));
        for json in [&[][..], &["--json"]] {
            let error = work.fails(
                &[&["read", "report.md", "--max-tokens", "0"], json].concat(),
                6,
            );
            assert!(
                error.contains("weavon read: --max-tokens must be 1 or more."),
                "{error}"
            );
        }
        let output = work.run(&["read", "report.md", "--max-tokens", "2"]);
        assert!(output.stdout.is_empty());
        let note = String::from_utf8(output.stderr).unwrap();
        assert!(
            note.contains("2 tokens hold no part of report.md"),
            "{note}"
        );
    }

    fn json_in(script: &[u8]) -> Value {
        let text = std::str::from_utf8(script).unwrap();
        let start = text.find('{').unwrap();
        let end = text.rfind('}').unwrap();
        serde_json::from_str(&text[start..=end]).unwrap()
    }

    fn broken_links(vault: &BTreeMap<String, Vec<u8>>) -> Vec<String> {
        let ids = |page: &str| -> BTreeSet<String> {
            let text = String::from_utf8_lossy(&vault[page]);
            text.split("id=\"")
                .skip(1)
                .filter_map(|rest| rest.split_once('"').map(|(id, _)| id.to_owned()))
                .collect()
        };
        let mut broken = Vec::new();
        for (name, bytes) in vault.iter().filter(|(name, _)| name.ends_with(".html")) {
            let text = String::from_utf8_lossy(bytes);
            let base = name.rsplit_once('/').map_or("", |(dir, _)| dir);
            for attribute in ["href=\"", "src=\""] {
                for rest in text.split(attribute).skip(1) {
                    let link = rest.split_once('"').unwrap().0;
                    let target = link.split('#').next().unwrap();
                    let mut parts: Vec<&str> = Vec::new();
                    for part in base.split('/').chain(target.split('/')) {
                        match part {
                            ".." => {
                                parts.pop();
                            }
                            "" | "." => {}
                            part => parts.push(part),
                        }
                    }
                    if !vault.contains_key(&parts.join("/")) {
                        broken.push(format!("{name}: {link}"));
                    }
                }
            }
        }
        let meta = json_in(&vault["data/meta.js"]);
        let documents = meta["docs"].as_array().unwrap();
        for shard in 0..meta["shards"].as_u64().unwrap() {
            let name = format!("data/s/{shard:04}.js");
            let Some(bytes) = vault.get(&name) else {
                broken.push(name);
                continue;
            };
            for postings in json_in(bytes).as_object().unwrap().values() {
                for posting in postings.as_array().unwrap() {
                    let document = &documents[posting[0].as_u64().unwrap() as usize];
                    let page = document["page"].as_str().unwrap();
                    if !vault.contains_key(page) {
                        broken.push(page.to_owned());
                        continue;
                    }
                    let anchors = ids(page);
                    for block in posting[2].as_array().unwrap() {
                        if !anchors.contains(&format!("k{block}")) {
                            broken.push(format!("{page}#k{block}"));
                        }
                    }
                }
            }
        }
        broken
    }

    #[test]
    fn a_vault_is_the_same_for_the_same_folder_and_has_no_broken_link() {
        let work = Work::new();
        docs(&work);
        let output = work.run(&["build", "docs", "--to", "vault", "--output-dir", "v1"]);
        assert!(output.status.success());
        assert_eq!(
            String::from_utf8(output.stderr).unwrap(),
            "Wrote the vault of 3 documents to v1. Open v1/index.html in a browser.\n"
        );
        work.ok(&[
            "build",
            "docs",
            "--to=vault",
            "--output-dir",
            "v2",
            "--title",
            "Search",
        ]);
        let first = work.files("v1");
        assert_eq!(first, work.files("v2"));
        assert_eq!(
            first.keys().map(String::as_str).collect::<Vec<_>>(),
            [
                "data/meta.js",
                "data/s/0000.js",
                "docs/00001.html",
                "docs/00002.html",
                "docs/00003.html",
                "index.html",
                "vault.js",
            ]
        );
        assert_eq!(broken_links(&first), Vec::<String>::new());
        fs::remove_file(work.0.join("docs/terms.md")).unwrap();
        work.ok(&["build", "docs", "-t", "vault", "--output-dir", "v1"]);
        work.ok(&["build", "docs", "-tvault", "--output-dir", "v3"]);
        let second = work.files("v1");
        assert_eq!(second, work.files("v3"));
        assert!(!second.contains_key("docs/00003.html"));
        assert_eq!(broken_links(&second), Vec::<String>::new());
        let error = work.fails(&["build", "docs", "-t", "vault", "-t", "html"], 6);
        assert!(error.contains("--to vault writes only a vault, not 'html' too."));
        let error = work.fails(
            &["build", "docs", "--to", "vault", "--output-dir", "docs"],
            6,
        );
        assert!(
            error.contains("docs holds files that are not a vault."),
            "{error}"
        );
    }

    #[cfg(unix)]
    #[test]
    fn each_index_job_writes_only_a_new_or_a_regular_file() {
        use std::os::unix::fs::{OpenOptionsExt as _, symlink};

        let fifo = |path: &Path| {
            nix::unistd::mkfifo(path, nix::sys::stat::Mode::S_IRWXU).unwrap();
            fs::OpenOptions::new()
                .read(true)
                .custom_flags(nix::fcntl::OFlag::O_NONBLOCK.bits())
                .open(path)
                .unwrap()
        };
        let work = Work::new();
        docs(&work);
        work.put("a.txt", "Total: 5\n");
        work.put(
            "s.json",
            r#"{"type":"object","properties":{"total":{"type":"number"}}}"#,
        );
        work.put("target.txt", "kept");
        work.put("real/.keep", "");
        work.ok(&["build", "docs", "--to", "vault", "--output-dir", "v1"]);
        let _reader = fifo(&work.0.join("fifo.json"));
        symlink("target.txt", work.0.join("live.json")).unwrap();
        symlink("real", work.0.join("linkdir")).unwrap();
        let refused = |args: &[&str]| {
            let output = work.run(args);
            let message = String::from_utf8_lossy(&output.stderr);
            assert_eq!(output.status.code(), Some(6), "{args:?}: {message}");
            assert_eq!(fs::read(work.0.join("target.txt")).unwrap(), b"kept");
            assert_eq!(
                fs::read_dir(work.0.join("real")).unwrap().count(),
                1,
                "{args:?}"
            );
            message.into_owned()
        };
        for output in [
            "fifo.json",
            "live.json",
            "linkdir/out.json",
            "linkdir/new/out.json",
            "newdot/.",
        ] {
            for args in [
                &["extract", "a.txt", "--schema", "s.json", "-o", output][..],
                &["inspect", "docs", "--citations", "-o", output],
            ] {
                let message = refused(args);
                assert!(message.contains("-o takes a new file"), "{message}");
            }
        }
        let vault_refused = |args: &[&str]| {
            let message = refused(args);
            assert!(message.contains("The vault needs a new file"), "{message}");
            assert!(!message.contains("-o takes"), "{message}");
        };
        refused(&["build", "docs", "--to", "vault", "--output-dir", "linkdir"]);
        let page = work.0.join("v1/index.html");
        fs::remove_file(&page).unwrap();
        symlink("../target.txt", &page).unwrap();
        vault_refused(&["build", "docs", "--to", "vault", "--output-dir", "v1"]);
        fs::remove_file(&page).unwrap();
        let _page_reader = fifo(&page);
        vault_refused(&["build", "docs", "--to", "vault", "--output-dir", "v1"]);
        assert!(!work.0.join("newdot").exists());
    }

    #[test]
    fn build_refuses_an_output_dir_that_is_not_a_folder() {
        let work = Work::new();
        docs(&work);
        work.put("afile", "kept");
        for output in ["", "afile", "afile/vault"] {
            let error = work.fails(
                &["build", "docs", "--to", "vault", "--output-dir", output],
                6,
            );
            assert!(
                error.contains("--output-dir needs a folder"),
                "{output}: {error}"
            );
        }
        assert_eq!(fs::read(work.0.join("afile")).unwrap(), b"kept");
    }

    #[cfg(unix)]
    #[test]
    fn build_writes_and_removes_nothing_through_a_link_in_the_vault() {
        use std::os::unix::fs::symlink;

        let work = Work::new();
        docs(&work);
        work.put("empty/.keep", "");
        work.put("precious/00001.html", "kept");
        work.put("precious/s/0000.js", "kept");
        work.ok(&["build", "docs", "--to", "vault", "--output-dir", "v1"]);
        let built = work.files("v1");
        symlink("real", work.0.join("linkdir")).unwrap();
        work.put("real/.keep", "");
        let refuse = |input: &str, output: &str, place: &str| {
            let before = work.files("v1");
            let error = work.fails(
                &["build", input, "--to", "vault", "--output-dir", output],
                6,
            );
            assert!(error.contains(place), "{output}: {error}");
            assert_eq!(work.files("v1"), before, "{output}");
            assert_eq!(work.files("precious").len(), 2, "{output}");
            assert_eq!(work.files("real").len(), 1, "{output}");
            assert!(!work.0.join("newdir").exists(), "{output}");
        };
        refuse("docs", "linkdir", "linkdir is a symbolic link");
        refuse("docs", "newdir/../linkdir", "newdir does not exist");
        for (owned, link) in [("docs", "../precious"), ("data/s", "../../precious/s")] {
            let folder = work.0.join("v1").join(owned);
            fs::rename(&folder, work.0.join("moved")).unwrap();
            symlink(link, &folder).unwrap();
            for input in ["docs", "empty"] {
                refuse(input, "v1", &format!("v1/{owned} is a symbolic link"));
            }
            fs::remove_file(&folder).unwrap();
            fs::rename(work.0.join("moved"), &folder).unwrap();
        }
        work.ok(&["build", "docs", "--to", "vault", "--output-dir", "v1"]);
        assert_eq!(work.files("v1"), built);
    }

    #[cfg(unix)]
    #[test]
    fn build_keeps_a_backslash_in_the_output_dir_name() {
        let work = Work::new();
        docs(&work);
        work.put("precious/index.html", "kept");
        work.put("precious/notes.txt", "kept");
        let before = work.files("precious");
        work.ok(&[
            "build",
            "docs",
            "--to",
            "vault",
            "--output-dir",
            "precious\\",
        ]);
        assert_eq!(work.files("precious"), before);
        assert!(work.0.join("precious\\/index.html").is_file());
    }

    #[cfg(unix)]
    #[test]
    fn build_refuses_an_output_dir_that_it_cannot_list() {
        use std::os::unix::fs::PermissionsExt as _;

        let work = Work::new();
        docs(&work);
        work.put("locked/index.html", "kept");
        let locked = work.0.join("locked");
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o300)).unwrap();
        let output = work.run(&["build", "docs", "--to", "vault", "--output-dir", "locked"]);
        fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
        let error = String::from_utf8_lossy(&output.stderr);
        assert!(!output.status.success(), "{error}");
        assert!(error.contains("locked"), "{error}");
        assert_eq!(fs::read(locked.join("index.html")).unwrap(), b"kept");
        assert_eq!(fs::read_dir(&locked).unwrap().count(), 1);
    }

    #[cfg(unix)]
    #[test]
    fn build_checks_each_vault_file_before_it_writes_one() {
        use std::os::unix::fs::symlink;

        let work = Work::new();
        docs(&work);
        work.put("docs/locked.md", "# Locked\n");
        work.put("target.txt", "secret");
        work.ok(&["build", "docs", "--to", "vault", "--output-dir", "v"]);
        let names: Vec<String> = work.files("v").into_keys().collect();
        assert!(names.iter().any(|name| name.starts_with("docs/")));
        assert!(names.iter().any(|name| name.starts_with("data/s/")));
        set_mode(&work.0.join("docs/locked.md"), 0o000);
        for name in &names {
            for kind in ["link", "fifo", "folder"] {
                for other in &names {
                    work.put(&format!("v/{other}"), "old");
                }
                let path = work.0.join("v").join(name);
                fs::remove_file(&path).unwrap();
                match kind {
                    "link" => symlink(work.0.join("target.txt"), &path).unwrap(),
                    "fifo" => {
                        nix::unistd::mkfifo(&path, nix::sys::stat::Mode::S_IRWXU).unwrap();
                    }
                    _ => fs::create_dir(&path).unwrap(),
                }
                let error = work.fails(&["build", "docs", "--to", "vault", "--output-dir", "v"], 6);
                if ["index.html", "vault.js", "data/meta.js"].contains(&name.as_str()) {
                    assert!(!error.contains("gave no text"), "{name} {kind}: {error}");
                }
                match kind {
                    "folder" => fs::remove_dir(&path).unwrap(),
                    _ => fs::remove_file(&path).unwrap(),
                }
                let kept: BTreeMap<String, Vec<u8>> = names
                    .iter()
                    .filter(|other| *other != name)
                    .map(|other| (other.clone(), b"old".to_vec()))
                    .collect();
                assert_eq!(work.files("v"), kept, "{name} {kind}");
                assert_eq!(fs::read(work.0.join("target.txt")).unwrap(), b"secret");
            }
        }
        set_mode(&work.0.join("docs/locked.md"), 0o600);
    }

    #[cfg(unix)]
    fn set_mode(path: &Path, mode: u32) {
        use std::os::unix::fs::PermissionsExt as _;

        fs::set_permissions(path, fs::Permissions::from_mode(mode)).unwrap();
    }

    fn copy_folder(from: &Path, to: &Path) {
        fs::create_dir_all(to).unwrap();
        for entry in fs::read_dir(from).unwrap() {
            let entry = entry.unwrap();
            fs::copy(entry.path(), to.join(entry.file_name())).unwrap();
        }
    }

    #[test]
    fn the_citation_graph_of_the_papers_has_each_edge_of_the_edge_list() {
        let work = Work::new();
        for folder in ["contracts", "papers"] {
            copy_folder(
                &Path::new(CITATIONS).join(folder),
                &work.0.join("corpus").join(folder),
            );
        }
        let want: BTreeSet<(String, String, String)> =
            fs::read_to_string(Path::new(CITATIONS).join("edges.tsv"))
                .unwrap()
                .lines()
                .skip(1)
                .map(|line| {
                    let mut cells = line.split('\t').map(str::to_owned);
                    (
                        cells.next().unwrap(),
                        cells.next().unwrap(),
                        cells.next().unwrap(),
                    )
                })
                .collect();
        let json = work.ok(&["inspect", "corpus", "--citations"]);
        assert_eq!(
            work.ok(&["inspect", "corpus", "--citations", "-t", "json"]),
            json
        );
        let graph: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(graph["schema"], "weavon.citations");
        assert_eq!(graph["schema_version"], "1.0");
        assert_eq!(graph["documents"].as_array().unwrap().len(), 52);
        let citations = graph["citations"].as_array().unwrap();
        let found: BTreeSet<(String, String, String)> = citations
            .iter()
            .map(|edge| {
                let text = |key: &str| edge[key].as_str().unwrap().to_owned();
                (text("from"), text("to"), text("by"))
            })
            .collect();
        assert_eq!(found, want);
        assert_eq!(citations.len(), want.len());
        for edge in citations {
            let place = &edge["place"];
            let address = place["locator"].as_str().unwrap();
            let block = work.ok(&["read", &format!("corpus/{address}")]);
            assert!(
                block.contains(place["text"].as_str().unwrap()),
                "{address}: {block}"
            );
        }
        let dot = work.ok(&["inspect", "corpus", "--citations", "--to", "dot"]);
        assert!(dot.starts_with("digraph citations {\n") && dot.ends_with("}\n"));
        for (from, to, by) in &want {
            assert!(dot.contains(&format!("  \"{from}\" -> \"{to}\" [label=\"{by}\"];\n")));
        }
        let references = graph["cross_references"].as_array().unwrap().len();
        assert_eq!(dot.matches(" -> ").count(), want.len() + references);
        assert_eq!(dot.matches('{').count(), dot.matches('}').count());
        for line in dot.lines().skip(1) {
            let line = line.trim();
            assert!(
                line == "}" || line.ends_with(';') || line.ends_with('{'),
                "{line}"
            );
        }
        work.ok(&[
            "inspect",
            "corpus",
            "--citations",
            "-t",
            "dot",
            "-o",
            "graph.dot",
        ]);
        assert_eq!(fs::read_to_string(work.0.join("graph.dot")).unwrap(), dot);
        let error = work.fails(&["inspect", "corpus", "--citations", "-t", "svg"], 6);
        assert!(error.contains("--citations writes json or dot, not 'svg'."));
    }

    #[test]
    fn the_front_matter_gives_the_identifiers_of_a_document() {
        let work = Work::new();
        work.put(
            "docs/doi.md",
            "---\ntitle: One\nDOI: https://doi.org/10.1000/Yaml.123\n---\n\nText.\n",
        );
        work.put(
            "docs/arxiv.md",
            "---\ntitle: Two\narxiv: 2101.00010\n---\n\nText.\n",
        );
        work.put(
            "docs/url.md",
            "---\ntitle: Three\narXiv: https://arxiv.org/abs/1706.03762v5\n---\n\nText.\n",
        );
        work.put(
            "docs/cites.md",
            "# Review\n\nSee [1], [2] and [3].\n\n# References\n\n\
             [1] https://doi.org/10.1000/yaml.123\n\n[2] arXiv:2101.00010\n\n[3] arXiv:1706.03762\n",
        );
        let want = [
            ("cites.md", "arxiv.md", "arxiv"),
            ("cites.md", "doi.md", "doi"),
            ("cites.md", "url.md", "arxiv"),
        ];
        let edges = || {
            let json = work.ok(&["inspect", "docs", "--citations"]);
            let graph: Value = serde_json::from_str(&json).unwrap();
            assert_eq!(graph["unresolved"], serde_json::json!([]));
            let mut found: Vec<(String, String, String)> = graph["citations"]
                .as_array()
                .unwrap()
                .iter()
                .map(|edge| {
                    let text = |key: &str| edge[key].as_str().unwrap().to_owned();
                    (text("from"), text("to"), text("by"))
                })
                .collect();
            found.sort();
            found
        };
        let want = want.map(|(from, to, by)| (from.to_owned(), to.to_owned(), by.to_owned()));
        assert_eq!(edges(), want);
        work.ok(&["index", "docs"]);
        assert_eq!(edges(), want, "from the stored index");
    }

    #[test]
    fn a_required_field_with_two_values_is_missing_and_in_conflict() {
        let work = Work::new();
        work.put("a.txt", "Total: 5\n\nTotal: 6\n");
        work.put(
            "s.json",
            r#"{"type":"object","properties":{"total":{"type":"number"},"tax":{"type":"number"}},"required":["total","tax"]}"#,
        );
        let json = work.ok(&["extract", "a.txt", "--schema", "s.json"]);
        let found: Value = serde_json::from_str(&json).unwrap();
        assert_eq!(found["data"], serde_json::json!({}));
        assert_eq!(
            found["missing_required"],
            serde_json::json!(["/total", "/tax"])
        );
        assert_eq!(found["conflicts"][0]["pointer"], "/total");
    }

    #[test]
    fn a_schema_gives_each_number_with_its_evidence_and_invents_no_field() {
        let work = Work::new();
        work.put(
            "invoice.md",
            "Invoice INV-2041\n\nInvoice number: INV-2041\n\nTotal: 1,234.50 EUR\n\nDue in 30 days.\n",
        );
        work.put(
            "invoice.json",
            r#"{"type":"object","properties":{"invoice_number":{"type":"string"},"total":{"type":"number"},"tax":{"type":"number"}},"required":["total","tax"]}"#,
        );
        let args = ["extract", "invoice.md", "--schema", "invoice.json"];
        let first = work.ok(&args);
        assert_eq!(
            work.ok(&["extract", "--schema=invoice.json", "invoice.md"]),
            first
        );
        assert_eq!(
            first,
            concat!(
                r#"{"schema":"weavon.fields","schema_version":"1.0","#,
                r#""data":{"invoice_number":"INV-2041","total":1234.5},"#,
                r#""evidence":[{"pointer":"/invoice_number","value":"INV-2041","locator":"invoice.md#b2","span":[16,24],"text":"INV-2041"},"#,
                r#"{"pointer":"/total","value":1234.5,"locator":"invoice.md#b3","span":[7,19],"text":"1,234.50 EUR"}],"#,
                r#""missing_required":["/tax"],"conflicts":[]}"#,
                "\n"
            )
        );
        work.ok(&[
            "extract",
            "invoice.md",
            "--schema",
            "invoice.json",
            "-o",
            "out.json",
        ]);
        assert_eq!(fs::read_to_string(work.0.join("out.json")).unwrap(), first);
        work.put("bad.json", r#"{"type":"#);
        let error = work.fails(&["extract", "invoice.md", "--schema", "bad.json"], 6);
        assert!(
            error.contains("bad.json is not a schema that weavon reads."),
            "{error}"
        );
    }

    #[test]
    fn the_help_lists_the_search_commands_and_each_job_has_its_help() {
        let work = Work::new();
        let help = work.ok(&["help", "reading"]).replace("\r\n", "\n");
        for word in ["index", "grep", "read"] {
            assert!(help.contains(&format!("    {word} ")), "{help}");
        }
        for (args, first) in [
            (&["index", "--help"][..], "Usage: weavon index [DIR]"),
            (&["grep", "-h"], "Usage: weavon grep QUERY [DIR]"),
            (&["read", "--help"], "Usage: weavon read INPUT[#PART]"),
            (
                &["build", "d", "--to", "vault", "--help"],
                "Usage: weavon build DIR --to vault",
            ),
            (
                &["inspect", "--citations", "-h"],
                "Usage: weavon inspect DIR --citations",
            ),
            (
                &["extract", "--schema", "s", "--help"],
                "Usage: weavon extract INPUT --schema",
            ),
        ] {
            assert!(work.ok(args).starts_with(first), "{args:?}");
        }
        assert!(
            work.ok(&["build", "--help"])
                .starts_with("Usage: weavon build [INPUTS...]")
        );
    }
}

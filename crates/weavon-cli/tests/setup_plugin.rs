//! Tests of `weavon setup --plugins list`.

#![forbid(unsafe_code)]
#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{Value, json};
use weavon::pack::{FsPackStore, PackIndex, PackKind, PackLimits, RootKeyRing, SigningKey};
use weavon::revision::Sha256Digest;

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");
const REFUSED: i32 = 4;
const USAGE: i32 = 6;
const KEY_ERROR: &str = "expected root public keys of 64 lowercase hexadecimal digits";

fn root() -> SigningKey {
    SigningKey::from_seed([1; 32])
}

fn index(sequence: u64, packs: &[(&str, &str, PackKind)]) -> Vec<u8> {
    let packs: Vec<Value> = packs
        .iter()
        .map(|(name, version, kind)| {
            json!({
                "name": name,
                "version": version,
                "kind": kind.as_str(),
                "url": format!("https://example.org/packs/{name}.wvpk"),
                "size": 1024,
                "sha256": Sha256Digest::of(name.as_bytes()).to_string(),
            })
        })
        .collect();
    json!({
        "sequence": sequence,
        "keys": [{
            "key_id": "signer-a",
            "public_key": SigningKey::from_seed([7; 32]).public_key().to_string(),
            "valid_from": "2026-12-01",
        }],
        "revoked_keys": [],
        "revoked_packs": [],
        "packs": packs,
    })
    .to_string()
    .into_bytes()
}

struct Work(PathBuf);

impl Work {
    fn new(name: &str) -> Work {
        let dir =
            std::env::temp_dir().join(format!("weavon-setup-plugin-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("from")).unwrap();
        let work = Work(dir);
        work.trust(&[&root()]);
        work
    }

    fn path(&self, name: &str) -> PathBuf {
        self.0.join(name)
    }

    fn packs(&self) -> PathBuf {
        self.path("packs")
    }

    fn trust(&self, roots: &[&SigningKey]) {
        let keys: Vec<String> = roots
            .iter()
            .map(|key| key.public_key().to_string())
            .collect();
        fs::write(self.path("root.key"), keys.join("\n") + "\n").unwrap();
    }

    fn publish(&self, index: &[u8], key: &SigningKey) {
        fs::write(self.path("from/index.json"), index).unwrap();
        fs::write(
            self.path("from/index.json.sig"),
            PackIndex::sign(index, key).to_bytes(),
        )
        .unwrap();
    }

    fn keep(&self, index: &[u8], key: &SigningKey) {
        FsPackStore::new(self.packs())
            .accept_index(
                &RootKeyRing::new(vec![key.public_key()]),
                index,
                &PackIndex::sign(index, key).to_bytes(),
                &PackLimits::default(),
            )
            .unwrap();
    }

    fn command(&self) -> Command {
        let mut command = Command::new(WEAVON);
        command
            .current_dir(&self.0)
            .env("WEAVON_PACK_PATH", self.packs())
            .env_remove("WEAVON_COMPAT");
        command
    }

    fn list_with(&self, args: &[&str], edit: impl FnOnce(&mut Command)) -> Output {
        let mut command = self.command();
        command
            .args(["setup", "--plugins", "list", "--from"])
            .arg(self.path("from"))
            .arg("--root-key")
            .arg(self.path("root.key"))
            .args(args);
        edit(&mut command);
        command.output().unwrap()
    }

    fn list(&self) -> Output {
        self.list_with(&[], |_| {})
    }

    fn pack_folder(&self) -> Option<Vec<(String, Vec<u8>)>> {
        let mut files: Vec<(String, Vec<u8>)> = fs::read_dir(self.packs())
            .ok()?
            .map(|entry| {
                let entry = entry.unwrap();
                let name = entry.file_name().to_string_lossy().into_owned();
                (name, fs::read(entry.path()).unwrap())
            })
            .collect();
        files.sort();
        Some(files)
    }
}

impl Drop for Work {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).replace("\r\n", "\n")
}

fn assert_listed(output: &Output, folder: &Path, lines: &[&str]) {
    assert!(output.status.success(), "{}", stderr(output));
    let mut expected = format!("Plugin pack folder: {}\n", folder.display());
    for line in lines {
        expected.push_str("  ");
        expected.push_str(line);
        expected.push('\n');
    }
    assert_eq!(stdout(output), expected);
}

fn assert_refused(output: &Output, message: &str) {
    let text = stderr(output);
    assert_eq!(output.status.code(), Some(REFUSED), "{text}");
    assert!(text.contains(message), "{text}");
    assert!(output.stdout.is_empty(), "{}", stdout(output));
}

#[test]
fn the_list_shows_each_signed_plugin_in_name_order_and_changes_no_file() {
    let work = Work::new("list");
    work.publish(
        &index(
            3,
            &[
                ("zeta", "2.0.0", PackKind::Wasm),
                ("fonts", "1.0.0", PackKind::Data),
                ("alpha", "1.0.0", PackKind::Wasm),
            ],
        ),
        &root(),
    );

    assert_listed(
        &work.list(),
        &work.packs(),
        &[
            "alpha                    1.0.0        [not present]",
            "zeta                     2.0.0        [not present]",
        ],
    );
    assert_eq!(work.pack_folder(), None);

    fs::create_dir_all(work.packs()).unwrap();
    fs::write(work.packs().join("alpha.wvpk"), b"alpha").unwrap();
    fs::write(work.packs().join("fonts.wvpk"), b"fonts").unwrap();
    let before = work.pack_folder();
    assert_listed(
        &work.list(),
        &work.packs(),
        &[
            "alpha                    1.0.0        [present]",
            "zeta                     2.0.0        [not present]",
        ],
    );
    assert_eq!(work.pack_folder(), before);
}

#[test]
fn an_index_without_plugins_says_so() {
    let work = Work::new("empty");
    work.publish(&index(1, &[("fonts", "1.0.0", PackKind::Data)]), &root());
    assert_listed(&work.list(), &work.packs(), &["The index has no plugins."]);
}

#[test]
fn a_changed_index_or_signature_is_refused() {
    let work = Work::new("changed");
    let signed = index(1, &[("alpha", "1.0.0", PackKind::Wasm)]);
    let index_path = work.path("from/index.json");
    let signature_path = work.path("from/index.json.sig");
    let refusal = format!("{}: The signature is not valid.", index_path.display());

    work.publish(&signed, &root());
    let changed = String::from_utf8(signed.clone())
        .unwrap()
        .replace("\"1.0.0\"", "\"9.0.0\"");
    fs::write(&index_path, changed).unwrap();
    assert_refused(&work.list(), &refusal);

    work.publish(&signed, &root());
    let mut signature = fs::read(&signature_path).unwrap();
    signature[0] ^= 1;
    fs::write(&signature_path, &signature).unwrap();
    assert_refused(&work.list(), &refusal);
    fs::write(&signature_path, &signature[..63]).unwrap();
    assert_refused(&work.list(), &refusal);
    assert_eq!(work.pack_folder(), None);
}

#[test]
fn an_index_or_a_kept_index_of_a_revoked_root_key_is_refused() {
    let work = Work::new("revoked");
    let (old, new) = (root(), SigningKey::from_seed([9; 32]));
    let plugins = index(2, &[("alpha", "1.0.0", PackKind::Wasm)]);
    work.trust(&[&new]);

    work.publish(&plugins, &old);
    assert_refused(&work.list(), "The signature is not valid.");
    work.publish(&plugins, &new);
    assert_listed(
        &work.list(),
        &work.packs(),
        &["alpha                    1.0.0        [not present]"],
    );

    work.keep(&index(1, &[]), &old);
    let kept = work.pack_folder();
    assert_refused(
        &work.list(),
        &format!(
            "The kept index {} does not pass the check.",
            work.packs().join("index.signed").display()
        ),
    );
    assert_eq!(work.pack_folder(), kept);
}

#[test]
fn an_invalid_root_key_is_refused_before_the_signature_check() {
    let work = Work::new("root-key");
    work.publish(&index(1, &[("alpha", "1.0.0", PackKind::Wasm)]), &root());
    let root_key = root().public_key().to_string();
    let identity = format!("01{}", "00".repeat(31));
    let field_prime = format!("ed{}7f", "ff".repeat(30));
    let not_a_point = |key: &str| {
        format!(
            "the root public key {key} is not a point of the curve, or is a point of small order"
        )
    };
    for (text, message) in [
        (String::new(), KEY_ERROR.to_owned()),
        ("not a key\n".to_owned(), KEY_ERROR.to_owned()),
        (root_key.to_uppercase(), KEY_ERROR.to_owned()),
        (format!("{root_key}\n{identity}\n"), not_a_point(&identity)),
        (format!("{field_prime}\n"), not_a_point(&field_prime)),
    ] {
        fs::write(work.path("root.key"), &text).unwrap();
        let refusal = format!("{}: {message}", work.path("root.key").display());
        assert_refused(&work.list(), &refusal);
    }
    fs::write(work.path("from/index.json.sig"), [0; 64]).unwrap();
    assert_refused(&work.list(), &not_a_point(&field_prime));
}

#[cfg(unix)]
#[test]
fn a_symbolic_link_is_never_read() {
    let work = Work::new("symlink");
    work.publish(&index(1, &[]), &root());
    let real = work.path("real");
    for name in ["root.key", "from/index.json", "from/index.json.sig"] {
        let path = work.path(name);
        fs::rename(&path, &real).unwrap();
        std::os::unix::fs::symlink(&real, &path).unwrap();
        let output = work.list();
        let prefix = format!("weavon setup: {}: ", path.display());
        assert_eq!(output.status.code(), Some(REFUSED), "{name}");
        assert!(stderr(&output).starts_with(&prefix), "{}", stderr(&output));
        fs::remove_file(&path).unwrap();
        fs::rename(&real, &path).unwrap();
    }
    assert!(work.list().status.success());
}

#[test]
fn an_index_older_than_the_kept_index_is_refused() {
    let work = Work::new("rollback");
    work.keep(&index(5, &[("alpha", "2.0.0", PackKind::Wasm)]), &root());
    let kept = work.pack_folder();
    work.publish(&index(4, &[("alpha", "1.0.0", PackKind::Wasm)]), &root());
    assert_refused(
        &work.list(),
        "The index has the sequence 4, lower than the sequence 5 of the last accepted index.",
    );
    assert_eq!(work.pack_folder(), kept);
}

#[test]
fn a_different_index_with_the_kept_sequence_is_refused_and_a_newer_one_is_not_kept() {
    let work = Work::new("equivocation");
    let kept_index = index(5, &[("alpha", "1.0.0", PackKind::Wasm)]);
    work.keep(&kept_index, &root());
    let kept = work.pack_folder();

    work.publish(&index(5, &[("other", "1.0.0", PackKind::Wasm)]), &root());
    assert_refused(&work.list(), "It has the sequence 5 of the kept index");
    work.publish(&kept_index, &root());
    assert_listed(
        &work.list(),
        &work.packs(),
        &["alpha                    1.0.0        [not present]"],
    );
    work.publish(&index(6, &[("beta", "1.0.0", PackKind::Wasm)]), &root());
    assert_listed(
        &work.list(),
        &work.packs(),
        &["beta                     1.0.0        [not present]"],
    );
    assert_eq!(work.pack_folder(), kept);
}

#[test]
fn the_pack_folder_is_dir_then_data_dir_then_weavon_pack_path_then_the_data_folder() {
    let work = Work::new("folders");
    work.publish(&index(1, &[]), &root());
    let (dir, data, env) = (work.path("dir"), work.path("data"), work.path("env"));
    fn text(path: &Path) -> &str {
        path.to_str().unwrap()
    }
    let cases = [
        (vec!["--dir", text(&dir)], text(&env), dir.clone()),
        (
            vec!["--data-dir", text(&data)],
            text(&env),
            data.join("packs"),
        ),
        (vec![], text(&env), env.clone()),
        #[cfg(unix)]
        (vec![], "", work.path("xdg/pandoc/packs")),
    ];
    for (args, pack_path, folder) in cases {
        let output = work.list_with(&args, |command| {
            command
                .env("WEAVON_PACK_PATH", pack_path)
                .env("XDG_DATA_HOME", work.path("xdg"));
        });
        assert_listed(&output, &folder, &["The index has no plugins."]);
    }
    for folder in [dir, data, env, work.path("xdg")] {
        assert!(!folder.exists(), "{}", folder.display());
    }
}

#[test]
fn wrong_setup_options_are_usage_errors() {
    let work = Work::new("options");
    let one_action =
        "weavon setup: use only one of pandoc, --fonts, --plugins, --as-pandoc, or --unlink.";
    let sources = "weavon setup: --plugins list needs --from DIR and --root-key FILE.";
    let list = [
        "setup",
        "--plugins",
        "list",
        "--from",
        "f",
        "--root-key",
        "k",
    ];
    let with = |extra: &[&'static str]| [&list[..], extra].concat();
    for (args, message) in [
        (
            with(&["--dir", ""]),
            "weavon setup: --dir needs a path, not an empty value.",
        ),
        (
            with(&["--data-dir="]),
            "weavon setup: --data-dir needs a path, not an empty value.",
        ),
        (
            vec!["setup", "--plugins", "list", "--from", ""],
            "weavon setup: --from needs a path, not an empty value.",
        ),
        (
            vec!["setup", "--plugins", "list", "--root-key="],
            "weavon setup: --root-key needs a path, not an empty value.",
        ),
        (
            vec!["setup", "--fonts", "cjk", "--dir", ""],
            "weavon setup: --dir needs a path, not an empty value.",
        ),
        (
            with(&["--dir", "d", "--data-dir", "e"]),
            "weavon setup: use only one of --dir and --data-dir.",
        ),
        (with(&["--plugins", "list"]), one_action),
        (vec!["setup", "pandoc", "pandoc"], one_action),
        (
            vec!["setup", "--fonts", "cjk", "--fonts", "cjk"],
            one_action,
        ),
        (vec!["setup", "--plugins", "list"], sources),
        (vec!["setup", "--plugins", "list", "--from", "f"], sources),
        (
            vec!["setup", "--plugins", "list", "--root-key", "k"],
            sources,
        ),
        (
            vec!["setup", "--plugins", "all"],
            "weavon setup: expected list after --plugins.",
        ),
        (
            vec!["setup", "--fonts", "cjk", "--root-key", "k"],
            "weavon setup: --root-key works only with --plugins.",
        ),
        (
            vec!["setup", "pandoc", "--data-dir", "d"],
            "weavon setup: --data-dir works only with --fonts or --plugins.",
        ),
        (
            with(&["--force"]),
            "weavon setup: --force works only with --as-pandoc or --fonts.",
        ),
    ] {
        let output = work.command().args(&args).output().unwrap();
        assert_eq!(
            output.status.code(),
            Some(USAGE),
            "{args:?}: {}",
            stderr(&output)
        );
        assert!(
            stderr(&output).starts_with(message),
            "{args:?}: {}",
            stderr(&output)
        );
    }
    assert_eq!(work.pack_folder(), None);
}

#[test]
fn compat_mode_has_no_setup_command() {
    let work = Work::new("compat");
    work.publish(&index(1, &[("alpha", "1.0.0", PackKind::Wasm)]), &root());
    let mut runs = vec![work.list_with(&[], |command| {
        command.env("WEAVON_COMPAT", "pandoc");
    })];
    let mut compat = work.command();
    compat
        .args(["--compat=pandoc", "setup", "--plugins", "list", "--from"])
        .arg(work.path("from"))
        .arg("--root-key")
        .arg(work.path("root.key"));
    runs.push(compat.output().unwrap());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        runs.push(work.list_with(&[], |command| {
            command.arg0("pandoc");
        }));
    }
    for output in runs {
        assert_eq!(output.status.code(), Some(USAGE), "{}", stderr(&output));
        assert!(output.stdout.is_empty(), "{}", stdout(&output));
        assert!(
            stderr(&output).starts_with("Unknown option --plugins."),
            "{}",
            stderr(&output)
        );
    }
    assert_eq!(work.pack_folder(), None);
}

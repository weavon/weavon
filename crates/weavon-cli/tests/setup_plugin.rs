//! Tests of the plugin install of `weavon setup`.

#![forbid(unsafe_code)]
#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

mod packs;

use std::fs;
use std::process::Command;

use serde_json::json;
use weavon::pack::{PackKind, SigningKey};

use packs::*;

const KEY_ERROR: &str = "expected root public keys of 64 lowercase hexadecimal digits";

#[test]
fn the_list_shows_each_signed_plugin_in_index_order_and_changes_no_file() {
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
            "zeta                     2.0.0        [not present]",
            "alpha                    1.0.0        [not present]",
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
            "zeta                     2.0.0        [not present]",
            "alpha                    1.0.0        [present]",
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
fn without_dir_the_pack_folder_is_packs_in_the_data_folder() {
    let work = Work::new("folders");
    work.publish(&index(1, &[]), &root());
    let folder = work.path("xdg/pandoc/packs");
    assert_listed(
        &work.list_with(|_| {}),
        &folder,
        &["The index has no plugins."],
    );
    assert!(!work.path("xdg").exists());
}

#[test]
fn wrong_setup_options_are_usage_errors() {
    let work = Work::new("options");
    let one_action = "weavon setup: use only one of pandoc, plugin, ocr, --fonts, --plugins, --models, --as-pandoc, or --unlink.";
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
        (with(&["--fonts", "cjk"]), one_action),
        (
            vec!["setup", "plugin"],
            "weavon setup: expected list, all, or plugin names after plugin or --plugins.",
        ),
        (
            vec!["setup", "--models", "speech"],
            "weavon setup: --models accepts only ocr.",
        ),
        (
            vec!["setup", "plugin", "all", "--undo"],
            "weavon setup: --undo needs the names of the plugins to remove.",
        ),
        (
            vec!["setup", "plugin", "../alpha", "--undo"],
            "weavon setup: ../alpha is not a plugin name.",
        ),
        (
            vec!["setup", "--fonts", "cjk", "--undo"],
            "weavon setup: --undo works only with pandoc, plugin, or ocr.",
        ),
        (
            vec![
                "setup",
                "--plugins",
                " , ",
                "--from",
                "f",
                "--root-key",
                "k",
            ],
            "weavon setup: expected list, all, or plugin names after plugin or --plugins.",
        ),
        (
            vec!["setup", "--fonts", "cjk", "--root-key", "k"],
            "weavon setup: --root-key works only with plugin or ocr.",
        ),
        (
            vec!["setup", "pandoc", "--from", "f"],
            "weavon setup: --from works only with --fonts, plugin, or ocr.",
        ),
        (
            vec!["setup", "--dir", "d"],
            "weavon setup: --dir works only with pandoc, --fonts, plugin, or ocr.",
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
    let mut runs = vec![work.list_with(|command| {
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
        runs.push(work.list_with(|command| {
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
    assert!(!work.path("xdg").exists());
}

#[test]
fn with_no_pack_index_the_list_shows_the_installed_plugins() {
    let work = Work::new("local-list");
    let list = |offline: bool| {
        let mut command = work.command();
        command
            .args(["setup", "plugin", "list"])
            .env("WEAVON_PACK_PATH", work.packs());
        if offline {
            command
                .env("WEAVON_PACK_ROOT_KEY", root().public_key().to_string())
                .env("WEAVON_OFFLINE", "1");
        }
        command.output().unwrap()
    };
    for (offline, note) in [
        (true, "WEAVON_OFFLINE is set, so the list"),
        (false, "this build trusts no root key for signed packs"),
    ] {
        let output = list(offline);
        assert_listed(&output, &work.packs(), &["No plugin is installed."]);
        assert!(stderr(&output).contains(note), "{}", stderr(&output));
    }

    let alpha = pack("alpha", PackKind::Wasm);
    work.serve(1, &[("alpha", PackKind::Wasm, &alpha)]);
    assert!(work.plugins("alpha").status.success());
    let present = ["alpha                    1.0.0        [present]"];
    assert_listed(&list(true), &work.packs(), &present);

    let refused = "WEAVON_OFFLINE is set, so weavon setup cannot download";
    for args in [
        &[
            "setup",
            "plugin",
            "alpha",
            "--root-key",
            "root.key",
            "--dir",
            "other",
        ][..],
        &["setup", "--fonts", "cjk", "--dir", "fonts"],
    ] {
        let output = work
            .command()
            .args(args)
            .env("WEAVON_PACK_URL", "https://example.org/packs")
            .env("WEAVON_OFFLINE", "1")
            .output()
            .unwrap();
        assert!(!output.status.success(), "{args:?}");
        assert!(
            stderr(&output).contains(refused),
            "{args:?}: {}",
            stderr(&output)
        );
    }
}

#[test]
fn packs_come_from_the_packs_release_when_no_address_is_set() {
    let work = Work::new("official");
    let run = |args: &[&str], address: Option<&str>| {
        let mut command = work.command();
        command.args(args).env("WEAVON_OFFLINE", "1");
        if let Some(address) = address {
            command.env("WEAVON_PACK_URL", address);
        }
        command.output().unwrap()
    };
    let official = "https://github.com/weavon/weavon/releases/download/packs/index.json";
    for pack in ["ocr", "plugin alpha"] {
        let mut args = vec!["setup"];
        args.extend(pack.split(' '));
        args.extend(["--dir", "packs"]);
        assert_refused(&run(&args, None), "This build trusts no root key");

        args.extend(["--root-key", "root.key"]);
        assert!(stderr(&run(&args, None)).contains(official), "{pack}");
        let own = run(&args, Some("https://example.org/packs/"));
        assert!(
            stderr(&own).contains("https://example.org/packs/index.json"),
            "{pack}: {}",
            stderr(&own)
        );
    }
    assert_eq!(work.pack_folder(), None);
}

#[test]
fn a_plugin_installs_once_and_a_second_run_changes_nothing() {
    let work = Work::new("once");
    let alpha = pack("alpha", PackKind::Wasm);
    work.serve(1, &[("alpha", PackKind::Wasm, &alpha)]);

    assert_listed(
        &work.plugins("alpha"),
        &work.packs(),
        &["alpha                    1.0.0        [installed]"],
    );
    let installed = work.packs().join("alpha.wvpk");
    assert_eq!(fs::read(&installed).unwrap(), alpha);
    assert_eq!(work.stored(), ["alpha.wvpk", "index.signed"]);
    let written = fs::metadata(&installed).unwrap().modified().unwrap();

    assert_listed(
        &work.plugins("alpha"),
        &work.packs(),
        &["alpha                    1.0.0        [already installed]"],
    );
    assert_eq!(
        fs::metadata(&installed).unwrap().modified().unwrap(),
        written
    );
    assert_eq!(work.stored(), ["alpha.wvpk", "index.signed"]);
    assert_listed(
        &work.list(),
        &work.packs(),
        &["alpha                    1.0.0        [present]"],
    );
}

#[test]
fn all_installs_each_plugin_in_index_order_and_no_data_pack() {
    let work = Work::new("all");
    let (beta, fonts, alpha) = (
        pack("beta", PackKind::Wasm),
        pack("fonts", PackKind::Data),
        pack("alpha", PackKind::Wasm),
    );
    work.serve(
        3,
        &[
            ("beta", PackKind::Wasm, &beta),
            ("fonts", PackKind::Data, &fonts),
            ("alpha", PackKind::Wasm, &alpha),
        ],
    );

    assert_listed(
        &work.plugins("all"),
        &work.packs(),
        &[
            "beta                     1.0.0        [installed]",
            "alpha                    1.0.0        [installed]",
        ],
    );
    assert_eq!(work.stored(), ["alpha.wvpk", "beta.wvpk", "index.signed"]);
    assert_eq!(fs::read(work.packs().join("beta.wvpk")).unwrap(), beta);
}

#[test]
fn an_index_that_no_root_key_signed_installs_nothing() {
    let work = Work::new("unsigned");
    let alpha = pack("alpha", PackKind::Wasm);
    let signed = plugin_index(1, &[("alpha", PackKind::Wasm, &alpha)]);
    work.serve(1, &[("alpha", PackKind::Wasm, &alpha)]);
    let signature_path = work.path("from/index.json.sig");
    let mut signature = fs::read(&signature_path).unwrap();
    signature[0] ^= 1;
    fs::write(&signature_path, &signature).unwrap();
    assert_refused(&work.plugins("alpha"), "The signature is not valid.");

    let changed = String::from_utf8(signed.clone())
        .unwrap()
        .replace("\"sequence\":1", "\"sequence\":9");
    work.publish(&signed, &root());
    fs::write(work.path("from/index.json"), changed).unwrap();
    assert_refused(&work.plugins("alpha"), "The signature is not valid.");

    work.publish(&signed, &SigningKey::from_seed([9; 32]));
    assert_refused(&work.plugins("alpha"), "The signature is not valid.");
    assert!(work.stored().is_empty(), "{:?}", work.stored());
}

#[test]
fn an_install_refuses_an_older_index_and_a_changed_kept_index() {
    let work = Work::new("install-rollback");
    let new = pack("alpha", PackKind::Wasm);
    work.serve(2, &[("alpha", PackKind::Wasm, &new)]);
    assert!(work.plugins("alpha").status.success());
    let kept = work.pack_folder();

    let old = pack_with_unchecked_licence("alpha", "Apache-2.0");
    work.serve(1, &[("alpha", PackKind::Wasm, &old)]);
    assert_refused(
        &work.plugins("alpha"),
        "The index has the sequence 1, lower than the sequence 2 of the last accepted index.",
    );
    assert_eq!(work.pack_folder(), kept);

    let kept_index = work.packs().join("index.signed");
    let mut bytes = fs::read(&kept_index).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(&kept_index, &bytes).unwrap();
    work.serve(3, &[("alpha", PackKind::Wasm, &new)]);
    assert_refused(
        &work.plugins("alpha"),
        &format!(
            "The kept index {} does not pass the check.",
            kept_index.display()
        ),
    );
    assert_eq!(fs::read(&kept_index).unwrap(), bytes);
}

#[test]
fn a_changed_pack_a_refused_licence_or_a_wrong_size_installs_nothing() {
    let alpha = pack("alpha", PackKind::Wasm);
    let last = alpha.len() - 1;
    let signature_byte = alpha.len() - MODULE.len() - DESCRIPTOR.len() - 1;
    let changed = |at: usize| {
        let mut bytes = alpha.clone();
        bytes[at] ^= 1;
        bytes
    };
    let longer = [&alpha[..], b"\0"].concat();
    let huge = 1u64 << 50;
    let cases = [
        (
            "payload",
            changed(last),
            Some(&alpha),
            "The pack has the SHA-256".to_owned(),
        ),
        (
            "signature",
            changed(signature_byte),
            None,
            "The signature is not valid.".to_owned(),
        ),
        (
            "file-hash",
            changed(last),
            None,
            "The file plugin.wasm has a different SHA-256 than the manifest.".to_owned(),
        ),
        (
            "licence",
            pack_with_unchecked_licence("alpha", "GPL-3.0-only"),
            None,
            "The file plugin.wasm has the licence \"GPL-3.0-only\", which a pack of this kind cannot hold.".to_owned(),
        ),
        (
            "longer",
            longer,
            Some(&alpha),
            format!("The pack has {} bytes", alpha.len() + 1),
        ),
        (
            "too-large",
            alpha.clone(),
            None,
            format!("The pack has {huge} bytes of files, more than the limit of"),
        ),
    ];
    for (case, served, listed, message) in cases {
        let work = Work::new(case);
        let mut entry = entry("alpha", "1.0.0", PackKind::Wasm, listed.unwrap_or(&served));
        if case == "too-large" {
            entry["size"] = json!(huge);
        }
        work.publish(&index_of(1, vec![entry]), &root());
        let source = work.path("from/alpha.wvpk");
        fs::write(&source, &served).unwrap();

        let output = work.plugins("alpha");
        assert_refused(&output, &format!("{}: {message}", source.display()));
        assert_eq!(work.stored(), [""; 0], "{case}");
    }
}

#[test]
fn a_name_that_is_not_a_plugin_of_the_index_installs_nothing() {
    let work = Work::new("names");
    let (alpha, fonts) = (pack("alpha", PackKind::Wasm), pack("fonts", PackKind::Data));
    work.serve(
        1,
        &[
            ("alpha", PackKind::Wasm, &alpha),
            ("fonts", PackKind::Data, &fonts),
        ],
    );
    let index_path = work.path("from/index.json").display().to_string();
    for (spec, name) in [
        ("nope", "nope"),
        ("alpha,fonts", "fonts"),
        ("../alpha", "../alpha"),
        ("alpha, /tmp/alpha", "/tmp/alpha"),
    ] {
        assert_refused(
            &work.plugins(spec),
            &format!("{index_path}: the index has no plugin {name}"),
        );
        assert_eq!(work.stored(), [""; 0], "{spec}");
    }
}

#[cfg(unix)]
#[test]
fn a_symbolic_link_to_a_pack_is_never_read() {
    let work = Work::new("pack-symlink");
    let alpha = pack("alpha", PackKind::Wasm);
    work.serve(1, &[("alpha", PackKind::Wasm, &alpha)]);
    let source = work.path("from/alpha.wvpk");
    let real = work.path("real.wvpk");
    fs::rename(&source, &real).unwrap();
    std::os::unix::fs::symlink(&real, &source).unwrap();

    let output = work.plugins("alpha");
    assert_eq!(output.status.code(), Some(REFUSED), "{}", stderr(&output));
    let prefix = format!("weavon setup: {}: ", source.display());
    assert!(stderr(&output).starts_with(&prefix), "{}", stderr(&output));
    assert_eq!(work.stored(), [""; 0]);
}

#[test]
fn each_spelling_installs_lists_and_removes_the_same_plugins() {
    let work = Work::new("spellings");
    let (alpha, beta) = (pack("alpha", PackKind::Wasm), pack("beta", PackKind::Wasm));
    work.serve(
        1,
        &[
            ("alpha", PackKind::Wasm, &alpha),
            ("beta", PackKind::Wasm, &beta),
        ],
    );
    let folder = work.packs();
    let lines =
        |state: &str| ["alpha", "beta"].map(|name| format!("{name:<24} 1.0.0        [{state}]"));
    let check = |args: &[&str], state: &str| {
        let lines = lines(state);
        assert_listed(
            &work.weavon(args),
            &folder,
            &lines.each_ref().map(String::as_str),
        );
    };
    for install in [
        &["setup", "plugin", "alpha", "beta", "--from", "from"][..],
        &["setup", "plugin", "alpha,beta", "--from", "from"],
        &["setup", "plugin", "--from", "from", "all"],
        &["setup", "--plugins", "alpha,beta", "--from", "from"],
        &["setup", "--plugins=all", "--from", "from"],
    ] {
        check(
            &["setup", "plugin", "list", "--from", "from"],
            "not present",
        );
        check(install, "installed");
        check(install, "already installed");
        check(&["setup", "--plugins", "list", "--from", "from"], "present");
        let removed = work.weavon(&["setup", "plugin", "alpha", "beta", "--undo"]);
        assert_eq!(stdout(&removed).matches("[removed]").count(), 2);
        assert_eq!(work.stored(), ["index.signed"], "{install:?}");
    }
    let nothing = work.weavon(&["setup", "--plugins", "alpha", "--undo"]);
    assert!(
        stdout(&nothing).contains("[not installed]"),
        "{}",
        stderr(&nothing)
    );
}

#[test]
fn a_plugin_with_a_bad_descriptor_never_gets_its_name() {
    for (case, descriptor, message) in [
        (
            "abi",
            DESCRIPTOR.replace("plugin-1", "plugin-9"),
            "The abi \"weavon-plugin-9\" is not supported.",
        ),
        (
            "output",
            DESCRIPTOR.replace("pandoc-json", "html"),
            "The output \"html\" is not supported.",
        ),
        (
            "module",
            DESCRIPTOR.replace("plugin.wasm", "other.wasm"),
            "The pack has no file other.wasm.",
        ),
        (
            "json",
            "{".to_owned(),
            "The plugin descriptor is not valid.",
        ),
    ] {
        let work = Work::new(&format!("descriptor-{case}"));
        let bad = plugin_pack("alpha", &descriptor, MODULE);
        work.serve(1, &[("alpha", PackKind::Wasm, &bad)]);
        assert_refused(&work.plugins("alpha"), message);
        assert_eq!(work.stored(), [""; 0], "{case}");
    }
    let work = Work::new("no-descriptor");
    let bare = pack_of("alpha", PackKind::Wasm, None, &[("plugin.wasm", MODULE)]);
    work.serve(1, &[("alpha", PackKind::Wasm, &bare)]);
    assert_refused(&work.plugins("alpha"), "The pack has no file plugin.json.");
}

#[test]
fn the_root_key_variable_is_checked_as_the_file_is() {
    let work = Work::new("key-variable");
    work.serve(
        1,
        &[("alpha", PackKind::Wasm, &pack("alpha", PackKind::Wasm))],
    );
    let run = |key: Option<&str>| {
        let mut command = work.command();
        command.args(["setup", "plugin", "alpha", "--from", "from"]);
        command.env("WEAVON_PACK_PATH", work.packs());
        if let Some(key) = key {
            command.env("WEAVON_PACK_ROOT_KEY", key);
        }
        command.output().unwrap()
    };
    let key = root().public_key().to_string();
    for bad in [
        "",
        " ",
        "00",
        &key[1..],
        &key.to_uppercase(),
        &format!("{key}00"),
    ] {
        assert_refused(&run(Some(bad)), KEY_ERROR);
    }
    assert_refused(&run(Some(&"00".repeat(32))), "is not a point of the curve");
    assert_refused(
        &run(None),
        "This build trusts no root key for signed packs.",
    );
    let other = SigningKey::from_seed([9; 32]).public_key().to_string();
    assert_refused(&run(Some(&other)), "The signature is not valid.");
    assert_eq!(work.pack_folder().unwrap_or_default().len(), 0);
    assert!(run(Some(&key)).status.success());
}

#[test]
fn a_pack_url_must_use_https_and_name_a_host() {
    let work = Work::new("url");
    for url in [
        "http://example.org/packs",
        "https://",
        "https:///packs",
        "https://:443/packs",
        "https://user@/packs",
        "https://?packs",
    ] {
        let output = work
            .command()
            .args(["setup", "plugin", "list"])
            .env("WEAVON_PACK_URL", url)
            .env("WEAVON_OFFLINE", "1")
            .output()
            .unwrap();
        assert_refused(
            &output,
            &format!("{url}: a pack download needs an https URL"),
        );
    }
}

#[test]
fn a_failed_install_keeps_the_last_accepted_index_and_installs_no_pack() {
    let work = Work::new("failed-index");
    let alpha = pack("alpha", PackKind::Wasm);
    work.serve(1, &[("alpha", PackKind::Wasm, &alpha)]);
    assert!(work.plugins("alpha").status.success());
    let installed = work.pack_folder();

    let beta = pack("beta", PackKind::Wasm);
    let gamma = pack("gamma", PackKind::Wasm);
    work.serve(
        9,
        &[
            ("alpha", PackKind::Wasm, &alpha),
            ("beta", PackKind::Wasm, &beta),
            ("gamma", PackKind::Wasm, &gamma),
        ],
    );
    change_last_byte(&work.path("from/gamma.wvpk"));
    for (spec, message) in [
        ("nonexistent", "the index has no plugin nonexistent"),
        ("beta,nonexistent", "the index has no plugin nonexistent"),
        ("gamma", "The pack has the SHA-256"),
        ("beta,gamma", "The pack has the SHA-256"),
        ("all", "The pack has the SHA-256"),
    ] {
        assert_refused(&work.plugins(spec), message);
        assert_eq!(work.pack_folder(), installed, "{spec}");
    }

    work.serve(2, &[("alpha", PackKind::Wasm, &alpha)]);
    assert!(work.plugins("alpha").status.success());
}

#[test]
fn a_name_given_two_times_installs_one_pack() {
    let work = Work::new("twice");
    work.serve(
        1,
        &[("alpha", PackKind::Wasm, &pack("alpha", PackKind::Wasm))],
    );
    assert_listed(
        &work.plugins("alpha,alpha"),
        &work.packs(),
        &["alpha                    1.0.0        [installed]"],
    );
    assert_eq!(work.stored(), ["alpha.wvpk", "index.signed"]);
}

#[test]
fn a_plugin_never_has_a_name_of_the_ocr_pack() {
    let work = Work::new("ocr-name");
    let names = ["ocr", "ocr-x86_64-unknown-linux-musl", "ocr-languages"];
    let packs = names.map(|name| pack(name, PackKind::Wasm));
    work.serve(
        1,
        &[0, 1, 2].map(|at| (names[at], PackKind::Wasm, packs[at].as_slice())),
    );
    for name in &names[..2] {
        assert_refused(
            &work.plugins(name),
            &format!("the index has no plugin {name}"),
        );
        assert_eq!(work.stored(), [""; 0]);
    }
    assert_listed(
        &work.list(),
        &work.packs(),
        &["ocr-languages            1.0.0        [not present]"],
    );
    assert!(work.plugins("all").status.success());
    assert_eq!(work.stored(), ["index.signed", "ocr-languages.wvpk"]);
}

#[cfg(unix)]
#[test]
fn a_symbolic_link_at_the_pack_folder_is_refused_also_when_it_is_empty() {
    let work = Work::new("folder-link");
    let real = work.path("real");
    fs::create_dir(&real).unwrap();
    std::os::unix::fs::symlink(&real, work.packs()).unwrap();
    for file in [None, Some("alpha.wvpk")] {
        if let Some(file) = file {
            fs::write(real.join(file), b"WVPK").unwrap();
        }
        let output = work.weavon(&["setup"]);
        let text = stdout(&output);
        assert!(output.status.success(), "{}", stderr(&output));
        assert!(
            text.contains("\n  Refused") && text.contains("\n  OCR refused"),
            "{file:?}: {text}"
        );
    }
}

#[test]
fn the_help_names_the_plugin_options() {
    let output = Command::new(WEAVON)
        .args(["setup", "--help"])
        .output()
        .unwrap();
    let text = stdout(&output);
    for word in [
        "plugin NAME",
        "--plugins NAMES",
        "--models ocr",
        "--root-key FILE",
    ] {
        assert!(text.contains(word), "{word}: {text}");
    }
}

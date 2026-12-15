//! Tests of `weavon setup plugin` and `weavon setup --plugins`.

#![forbid(unsafe_code)]
#![allow(clippy::unwrap_used, reason = "a fixture error must stop the test")]

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

use serde_json::{Value, json};
use weavon::byte_source::SliceSource;
use weavon::pack::{
    PACK_DOMAIN, PackBuilder, PackIndex, PackKind, PackName, SIGNATURE_LEN, SigningKey,
};
use weavon::revision::Sha256Digest;

const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");
const KEY_ID: &str = "signer-a";
const MODULE: &[u8] = b"\0asm\x01\0\0\0";
const HEADER_LEN: usize = 10;

fn root_key() -> SigningKey {
    SigningKey::from_seed([1; 32])
}

fn signer() -> SigningKey {
    SigningKey::from_seed([7; 32])
}

fn pack(name: &str, kind: PackKind) -> Vec<u8> {
    let module = SliceSource(MODULE);
    let mut out = Vec::new();
    PackBuilder::new(PackName::new(name).unwrap(), "1.0.0", kind, KEY_ID)
        .file("plugin.wasm", "MIT", "", &module)
        .write_to(&signer(), &mut out)
        .unwrap();
    out
}

fn pack_with_licence(name: &str, licence: &str) -> Vec<u8> {
    let mut manifest = String::new();
    let mut offset = 0;
    loop {
        let next = json!({
            "name": name,
            "version": "1.0.0",
            "kind": "wasm",
            "key_id": KEY_ID,
            "files": [{
                "path": "plugin.wasm",
                "offset": offset,
                "size": MODULE.len(),
                "sha256": Sha256Digest::of(MODULE).to_string(),
                "licence": licence,
                "notice": "",
            }],
        })
        .to_string();
        let start = HEADER_LEN + SIGNATURE_LEN + next.len();
        if start == offset {
            break;
        }
        (manifest, offset) = (next, start);
    }
    let signature = signer().sign_with_domain(PACK_DOMAIN, manifest.as_bytes());
    let mut out = b"WVPK\x01\0".to_vec();
    out.extend_from_slice(&(manifest.len() as u32).to_le_bytes());
    out.extend_from_slice(manifest.as_bytes());
    out.extend_from_slice(&signature.to_bytes());
    out.extend_from_slice(MODULE);
    out
}

fn index(sequence: u64, packs: &[(&str, PackKind, &[u8])]) -> Vec<u8> {
    let packs: Vec<Value> = packs
        .iter()
        .map(|(name, kind, bytes)| {
            json!({
                "name": name,
                "version": "1.0.0",
                "kind": kind.as_str(),
                "url": format!("https://example.org/packs/{name}.wvpk"),
                "size": bytes.len(),
                "sha256": Sha256Digest::of(bytes).to_string(),
            })
        })
        .collect();
    json!({
        "sequence": sequence,
        "keys": [{
            "key_id": KEY_ID,
            "public_key": signer().public_key().to_string(),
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
        fs::write(
            dir.join("root.key"),
            format!("{}\r\n", root_key().public_key()),
        )
        .unwrap();
        Work(dir)
    }

    fn from(&self) -> PathBuf {
        self.0.join("from")
    }

    fn packs(&self) -> PathBuf {
        self.0.join("packs")
    }

    fn publish(&self, sequence: u64, packs: &[(&str, PackKind, &[u8])]) {
        let bytes = index(sequence, packs);
        self.publish_index(&bytes, &PackIndex::sign(&bytes, &root_key()).to_bytes());
        for (name, _, pack) in packs {
            fs::write(self.from().join(format!("{name}.wvpk")), pack).unwrap();
        }
    }

    fn publish_index(&self, index: &[u8], signature: &[u8]) {
        fs::write(self.from().join("index.json"), index).unwrap();
        fs::write(self.from().join("index.json.sig"), signature).unwrap();
    }

    fn setup(&self, args: &[&str]) -> Output {
        Command::new(WEAVON)
            .arg("setup")
            .args(args)
            .arg("--from")
            .arg(self.from())
            .arg("--root-key")
            .arg(self.0.join("root.key"))
            .env("WEAVON_PACK_PATH", self.packs())
            .output()
            .unwrap()
    }

    fn stored(&self) -> Vec<String> {
        let Ok(entries) = fs::read_dir(self.packs()) else {
            return Vec::new();
        };
        let mut names: Vec<String> = entries
            .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        names.sort();
        names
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

fn assert_refused(output: &Output, code: i32, message: &str) {
    let text = stderr(output);
    assert_eq!(output.status.code(), Some(code), "{text}");
    assert!(text.contains(message), "{text}");
}

fn installed_line(work: &Work, name: &str, state: &str) -> String {
    let path = work.packs().join(format!("{name}.wvpk"));
    format!("{name} 1.0.0: {state} ({})\n", path.display())
}

#[test]
fn a_plugin_installs_once_and_a_second_run_changes_nothing() {
    let work = Work::new("once");
    let sample = pack("sample", PackKind::Wasm);
    work.publish(1, &[("sample", PackKind::Wasm, &sample)]);

    let first = work.setup(&["plugin", "sample"]);
    assert!(first.status.success(), "{}", stderr(&first));
    assert_eq!(stdout(&first), installed_line(&work, "sample", "installed"));
    let installed = work.packs().join("sample.wvpk");
    assert_eq!(fs::read(&installed).unwrap(), sample);
    assert_eq!(work.stored(), ["index.signed", "sample.wvpk"]);
    let written = fs::metadata(&installed).unwrap().modified().unwrap();

    let second = work.setup(&["plugin", "sample"]);
    assert!(second.status.success(), "{}", stderr(&second));
    assert_eq!(
        stdout(&second),
        installed_line(&work, "sample", "already installed")
    );
    assert_eq!(fs::read(&installed).unwrap(), sample);
    assert_eq!(
        fs::metadata(&installed).unwrap().modified().unwrap(),
        written
    );
    assert_eq!(work.stored(), ["index.signed", "sample.wvpk"]);
}

#[test]
fn all_installs_each_plugin_and_no_data_pack() {
    let work = Work::new("all");
    let (alpha, beta, fonts) = (
        pack("alpha", PackKind::Wasm),
        pack("beta", PackKind::Wasm),
        pack("fonts", PackKind::Data),
    );
    work.publish(
        3,
        &[
            ("alpha", PackKind::Wasm, &alpha),
            ("fonts", PackKind::Data, &fonts),
            ("beta", PackKind::Wasm, &beta),
        ],
    );

    let output = work.setup(&["--plugins", "all"]);
    assert!(output.status.success(), "{}", stderr(&output));
    assert_eq!(
        stdout(&output),
        installed_line(&work, "alpha", "installed") + &installed_line(&work, "beta", "installed")
    );
    assert_eq!(work.stored(), ["alpha.wvpk", "beta.wvpk", "index.signed"]);
    assert_eq!(fs::read(work.packs().join("alpha.wvpk")).unwrap(), alpha);
    assert_eq!(fs::read(work.packs().join("beta.wvpk")).unwrap(), beta);
}

#[test]
fn the_pack_folder_is_data_dir_packs_without_weavon_pack_path() {
    let work = Work::new("data-dir");
    let sample = pack("sample", PackKind::Wasm);
    work.publish(1, &[("sample", PackKind::Wasm, &sample)]);
    let data = work.0.join("data");
    let output = Command::new(WEAVON)
        .args(["setup", "plugin", "sample", "--data-dir"])
        .arg(&data)
        .arg("--from")
        .arg(work.from())
        .arg("--root-key")
        .arg(work.0.join("root.key"))
        .env_remove("WEAVON_PACK_PATH")
        .output()
        .unwrap();
    assert!(output.status.success(), "{}", stderr(&output));
    let installed = data.join("packs").join("sample.wvpk");
    assert_eq!(fs::read(&installed).unwrap(), sample);
    assert_eq!(
        stdout(&output),
        format!("sample 1.0.0: installed ({})\n", installed.display())
    );
}

#[test]
fn an_index_with_a_wrong_signature_installs_nothing() {
    let work = Work::new("index-signature");
    let sample = pack("sample", PackKind::Wasm);
    work.publish(1, &[("sample", PackKind::Wasm, &sample)]);
    let mut signature = fs::read(work.from().join("index.json.sig")).unwrap();
    signature[0] ^= 1;
    fs::write(work.from().join("index.json.sig"), signature).unwrap();

    let output = work.setup(&["plugin", "sample"]);
    assert_refused(&output, 4, "The signature is not valid.");
    assert!(work.stored().is_empty(), "{:?}", work.stored());
}

#[test]
fn a_changed_index_installs_nothing() {
    let work = Work::new("index-tampered");
    let sample = pack("sample", PackKind::Wasm);
    work.publish(1, &[("sample", PackKind::Wasm, &sample)]);
    let signed = fs::read(work.from().join("index.json")).unwrap();
    let changed = String::from_utf8(signed)
        .unwrap()
        .replace("\"sequence\":1", "\"sequence\":9");
    fs::write(work.from().join("index.json"), changed).unwrap();

    let output = work.setup(&["plugin", "sample"]);
    assert_refused(&output, 4, "The signature is not valid.");
    assert!(work.stored().is_empty(), "{:?}", work.stored());
}

#[test]
fn an_index_from_an_untrusted_root_key_installs_nothing() {
    let work = Work::new("index-untrusted");
    let sample = pack("sample", PackKind::Wasm);
    let bytes = index(1, &[("sample", PackKind::Wasm, &sample)]);
    let other = SigningKey::from_seed([9; 32]);
    work.publish_index(&bytes, &PackIndex::sign(&bytes, &other).to_bytes());
    fs::write(work.from().join("sample.wvpk"), &sample).unwrap();

    let output = work.setup(&["plugin", "sample"]);
    assert_refused(&output, 4, "The signature is not valid.");
    assert!(work.stored().is_empty(), "{:?}", work.stored());
}

#[test]
fn an_older_index_than_the_last_accepted_one_is_refused() {
    let work = Work::new("rollback");
    let new = pack("sample", PackKind::Wasm);
    work.publish(2, &[("sample", PackKind::Wasm, &new)]);
    assert!(work.setup(&["plugin", "sample"]).status.success());
    let kept = fs::read(work.packs().join("index.signed")).unwrap();

    let old = pack_with_licence("sample", "Apache-2.0");
    work.publish(1, &[("sample", PackKind::Wasm, &old)]);
    let output = work.setup(&["plugin", "sample"]);
    assert_refused(
        &output,
        4,
        "The index has the sequence 1, lower than the sequence 2 of the last accepted index.",
    );
    assert_eq!(fs::read(work.packs().join("sample.wvpk")).unwrap(), new);
    assert_eq!(fs::read(work.packs().join("index.signed")).unwrap(), kept);
    assert_eq!(work.stored(), ["index.signed", "sample.wvpk"]);
}

#[test]
fn a_changed_kept_index_stops_each_install() {
    let work = Work::new("kept-index");
    let sample = pack("sample", PackKind::Wasm);
    work.publish(1, &[("sample", PackKind::Wasm, &sample)]);
    assert!(work.setup(&["plugin", "sample"]).status.success());
    let kept = work.packs().join("index.signed");
    let mut bytes = fs::read(&kept).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(&kept, &bytes).unwrap();

    let output = work.setup(&["plugin", "sample"]);
    assert_refused(
        &output,
        4,
        &format!("The kept index {} does not pass the check.", kept.display()),
    );
    assert_eq!(fs::read(&kept).unwrap(), bytes);
}

#[test]
fn a_changed_pack_or_a_refused_licence_installs_nothing() {
    let sample = pack("sample", PackKind::Wasm);
    let payload_byte = sample.len() - 1;
    let signature_byte = sample.len() - MODULE.len() - 1;
    let flip = |at: usize| {
        let mut bytes = sample.clone();
        bytes[at] ^= 1;
        bytes
    };
    let cases: [(&str, Vec<u8>, bool, &str); 4] = [
        (
            "payload",
            flip(payload_byte),
            false,
            "The pack has the SHA-256",
        ),
        (
            "signature",
            flip(signature_byte),
            true,
            "The signature is not valid.",
        ),
        (
            "file-hash",
            flip(payload_byte),
            true,
            "The file plugin.wasm has a different SHA-256 than the manifest.",
        ),
        (
            "licence",
            pack_with_licence("sample", "GPL-3.0-only"),
            true,
            "The file plugin.wasm has the licence \"GPL-3.0-only\", which a pack of this kind cannot hold.",
        ),
    ];
    for (case, served, indexed, message) in cases {
        let work = Work::new(case);
        let listed = if indexed { &served } else { &sample };
        let bytes = index(1, &[("sample", PackKind::Wasm, listed)]);
        work.publish_index(&bytes, &PackIndex::sign(&bytes, &root_key()).to_bytes());
        fs::write(work.from().join("sample.wvpk"), &served).unwrap();

        let output = work.setup(&["plugin", "sample"]);
        assert_refused(&output, 4, message);
        let source = work.from().join("sample.wvpk");
        assert!(stderr(&output).contains(&source.display().to_string()));
        assert_eq!(work.stored(), ["index.signed"], "{case}");
    }
}

#[test]
fn a_wrong_plugin_name_or_kind_installs_nothing() {
    let work = Work::new("names");
    let (sample, fonts) = (
        pack("sample", PackKind::Wasm),
        pack("fonts", PackKind::Data),
    );
    work.publish(
        1,
        &[
            ("sample", PackKind::Wasm, &sample),
            ("fonts", PackKind::Data, &fonts),
        ],
    );

    let unknown = work.setup(&["plugin", "nope"]);
    assert_refused(&unknown, 4, "The index has no pack nope.");
    let data = work.setup(&["--plugins", "sample,fonts"]);
    assert_refused(
        &data,
        4,
        "weavon setup: fonts is a data pack and not a plugin",
    );
    let escape = work.setup(&["plugin", "../evil"]);
    assert_refused(&escape, 6, "the plugin name '../evil' is not valid");
    let absolute = work.setup(&["--plugins", "/tmp/evil"]);
    assert_refused(&absolute, 6, "the plugin name '/tmp/evil' is not valid");
    assert!(
        work.stored().iter().all(|name| name == "index.signed"),
        "{:?}",
        work.stored()
    );
}

#[test]
fn plugins_need_a_source_folder_and_a_root_key() {
    let work = Work::new("usage");
    for args in [
        &["setup", "plugin", "sample"][..],
        &["setup", "plugin", "sample", "--root-key", "root.key"],
        &["setup", "--plugins", "all", "--from", "from"],
    ] {
        let output = Command::new(WEAVON)
            .args(args)
            .current_dir(&work.0)
            .env("WEAVON_PACK_PATH", work.packs())
            .output()
            .unwrap();
        assert_refused(&output, 6, "plugins need --from DIR and --root-key FILE");
    }
    let bad_key = work.0.join("bad.key");
    fs::write(&bad_key, "not a key\n").unwrap();
    let output = Command::new(WEAVON)
        .args(["setup", "plugin", "sample", "--from"])
        .arg(work.from())
        .arg("--root-key")
        .arg(&bad_key)
        .env("WEAVON_PACK_PATH", work.packs())
        .output()
        .unwrap();
    assert_refused(
        &output,
        4,
        "expected root public keys of 64 lowercase hexadecimal digits",
    );
    assert!(work.stored().is_empty());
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
        "--root-key FILE",
        "WEAVON_PACK_PATH",
    ] {
        assert!(text.contains(word), "{word}: {text}");
    }
}

#[test]
fn a_plugin_name_with_a_path_separator_is_refused() {
    let work = Work::new("separator");
    let sample = pack("sample", PackKind::Wasm);
    work.publish(1, &[("sample", PackKind::Wasm, &sample)]);
    let name = format!("a{}b", std::path::MAIN_SEPARATOR);
    let output = work.setup(&["plugin", &name]);
    assert_refused(
        &output,
        6,
        &format!("the plugin name '{name}' is not valid"),
    );
    assert!(!work.packs().exists());
}

#![allow(dead_code, reason = "each test program uses a part of this module")]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{Value, json};
use weavon::byte_source::SliceSource;
use weavon::pack::{
    FsPackStore, PACK_DOMAIN, PackBuilder, PackIndex, PackKind, PackLimits, PackName, RootKeyRing,
    SIGNATURE_LEN, SigningKey,
};
use weavon::revision::Sha256Digest;

pub(crate) const WEAVON: &str = env!("CARGO_BIN_EXE_weavon");
pub(crate) const REFUSED: i32 = 4;
pub(crate) const USAGE: i32 = 6;
pub(crate) const KEY_ID: &str = "signer-a";
pub(crate) const MODULE: &[u8] = b"\0asm\x01\0\0\0";
pub(crate) const DESCRIPTOR: &str = r#"{"abi":"weavon-plugin-1","output":"pandoc-json","formats":[{"name":"sample","extensions":["sample"],"module":"plugin.wasm"}]}"#;
pub(crate) const HEADER_LEN: usize = 10;

pub(crate) fn root() -> SigningKey {
    SigningKey::from_seed([1; 32])
}

pub(crate) fn signer() -> SigningKey {
    SigningKey::from_seed([7; 32])
}

pub(crate) fn entry(name: &str, version: &str, kind: PackKind, bytes: &[u8]) -> Value {
    json!({
        "name": name,
        "version": version,
        "kind": kind.as_str(),
        "url": format!("https://example.org/packs/{name}.wvpk"),
        "size": bytes.len(),
        "sha256": Sha256Digest::of(bytes).to_string(),
    })
}

pub(crate) fn index_of(sequence: u64, packs: Vec<Value>) -> Vec<u8> {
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

pub(crate) fn index(sequence: u64, packs: &[(&str, &str, PackKind)]) -> Vec<u8> {
    let packs = packs
        .iter()
        .map(|&(name, version, kind)| entry(name, version, kind, name.as_bytes()))
        .collect();
    index_of(sequence, packs)
}

pub(crate) fn pack_of(
    name: &str,
    kind: PackKind,
    target: Option<&str>,
    files: &[(&str, &[u8])],
) -> Vec<u8> {
    let sources: Vec<_> = files
        .iter()
        .map(|(path, bytes)| (*path, SliceSource(*bytes)))
        .collect();
    let mut builder = PackBuilder::new(PackName::new(name).unwrap(), "1.0.0", kind, KEY_ID);
    if let Some(target) = target {
        builder = builder.target(target);
    }
    for (path, source) in &sources {
        builder = builder.file(*path, "MIT", "", source);
    }
    let mut out = Vec::new();
    builder.write_to(&signer(), &mut out).unwrap();
    out
}

pub(crate) fn pack(name: &str, kind: PackKind) -> Vec<u8> {
    match kind {
        PackKind::Wasm => plugin_pack(name, DESCRIPTOR, MODULE),
        _ => pack_of(name, kind, None, &[("plugin.wasm", MODULE)]),
    }
}

pub(crate) fn plugin_pack(name: &str, descriptor: &str, module: &[u8]) -> Vec<u8> {
    pack_of(
        name,
        PackKind::Wasm,
        None,
        &[
            ("plugin.json", descriptor.as_bytes()),
            ("plugin.wasm", module),
        ],
    )
}

pub(crate) fn pack_with_unchecked_licence(name: &str, licence: &str) -> Vec<u8> {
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

pub(crate) fn plugin_index(sequence: u64, packs: &[(&str, PackKind, &[u8])]) -> Vec<u8> {
    let packs = packs
        .iter()
        .map(|&(name, kind, bytes)| entry(name, "1.0.0", kind, bytes))
        .collect();
    index_of(sequence, packs)
}

pub(crate) struct Work(pub(crate) PathBuf);

impl Work {
    pub(crate) fn new(name: &str) -> Work {
        let dir =
            std::env::temp_dir().join(format!("weavon-setup-plugin-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(dir.join("from")).unwrap();
        let work = Work(dir);
        work.trust(&[&root()]);
        work
    }

    pub(crate) fn path(&self, name: &str) -> PathBuf {
        name.split('/')
            .fold(self.0.clone(), |path, part| path.join(part))
    }

    pub(crate) fn packs(&self) -> PathBuf {
        self.path("packs")
    }

    pub(crate) fn trust(&self, roots: &[&SigningKey]) {
        let keys: Vec<String> = roots
            .iter()
            .map(|key| key.public_key().to_string())
            .collect();
        fs::write(self.path("root.key"), keys.join("\n") + "\n").unwrap();
    }

    pub(crate) fn publish(&self, index: &[u8], key: &SigningKey) {
        fs::write(self.path("from/index.json"), index).unwrap();
        fs::write(
            self.path("from/index.json.sig"),
            PackIndex::sign(index, key).to_bytes(),
        )
        .unwrap();
    }

    pub(crate) fn keep(&self, index: &[u8], key: &SigningKey) {
        FsPackStore::new(self.packs())
            .accept_index(
                &RootKeyRing::new(vec![key.public_key()]),
                index,
                &PackIndex::sign(index, key).to_bytes(),
                &PackLimits::default(),
            )
            .unwrap();
    }

    pub(crate) fn command(&self) -> Command {
        let mut command = Command::new(WEAVON);
        command
            .current_dir(&self.0)
            .env("XDG_DATA_HOME", self.path("xdg"))
            .env_remove("WEAVON_COMPAT")
            .env_remove("WEAVON_PACK_PATH")
            .env_remove("WEAVON_PACK_ROOT_KEY")
            .env_remove("WEAVON_PACK_URL");
        command
    }

    pub(crate) fn setup(&self, plugins: &str, edit: impl FnOnce(&mut Command)) -> Output {
        let mut command = self.command();
        command
            .args(["setup", "--plugins", plugins, "--from"])
            .arg(self.path("from"))
            .arg("--root-key")
            .arg(self.path("root.key"));
        edit(&mut command);
        command.output().unwrap()
    }

    pub(crate) fn weavon(&self, args: &[&str]) -> Output {
        self.command()
            .args(args)
            .env("WEAVON_PACK_PATH", self.packs())
            .env("WEAVON_PACK_ROOT_KEY", root().public_key().to_string())
            .output()
            .unwrap()
    }

    pub(crate) fn list_with(&self, edit: impl FnOnce(&mut Command)) -> Output {
        self.setup("list", edit)
    }

    pub(crate) fn list(&self) -> Output {
        self.plugins("list")
    }

    pub(crate) fn plugins(&self, plugins: &str) -> Output {
        self.setup(plugins, |command| {
            command.arg("--dir").arg(self.packs());
        })
    }

    pub(crate) fn serve(&self, sequence: u64, packs: &[(&str, PackKind, &[u8])]) {
        self.publish(&plugin_index(sequence, packs), &root());
        for (name, _, bytes) in packs {
            fs::write(self.path(&format!("from/{name}.wvpk")), bytes).unwrap();
        }
    }

    pub(crate) fn stored(&self) -> Vec<String> {
        self.pack_folder()
            .unwrap_or_default()
            .into_iter()
            .map(|(name, _)| name)
            .filter(|name| name != "index.lock")
            .collect()
    }

    pub(crate) fn pack_folder(&self) -> Option<Vec<(String, Vec<u8>)>> {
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

pub(crate) fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).replace("\r\n", "\n")
}

pub(crate) fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).replace("\r\n", "\n")
}

pub(crate) fn assert_listed(output: &Output, folder: &Path, lines: &[&str]) {
    assert!(output.status.success(), "{}", stderr(output));
    let text = stdout(output);
    let (first, rest) = text.split_once('\n').unwrap_or_default();
    assert_eq!(
        first.strip_prefix("Plugin pack folder: ").map(Path::new),
        Some(folder),
        "{text}"
    );
    let expected: String = lines.iter().map(|line| format!("  {line}\n")).collect();
    assert_eq!(rest, expected);
}

pub(crate) fn change_last_byte(path: &Path) {
    let mut bytes = fs::read(path).unwrap();
    *bytes.last_mut().unwrap() ^= 1;
    fs::write(path, bytes).unwrap();
}

pub(crate) fn assert_refused(output: &Output, message: &str) {
    let text = stderr(output);
    assert_eq!(output.status.code(), Some(REFUSED), "{text}");
    assert!(text.contains(message), "{text}");
    assert!(output.stdout.is_empty(), "{}", stdout(output));
}

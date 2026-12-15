use super::*;
use weavon::pack::{
    FsPackStore, InstallOutcome, PackError, PackKind, PackLimits, PackName, PublicKey, RootKeyRing,
    SIGNATURE_LEN, install_pack,
};

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Plugins {
    All,
    Named(Vec<PackName>),
}

pub(super) fn parse_plugins(spec: &str) -> Result<Plugins> {
    if spec.trim() == "all" {
        return Ok(Plugins::All);
    }
    let names = spec
        .split(',')
        .map(str::trim)
        .filter(|name| !name.is_empty())
        .map(|name| {
            PackName::new(name).map_err(|_| {
                usage_error(&format!(
                    "the plugin name '{name}' is not valid (use lowercase letters, digits, _ and -)"
                ))
            })
        })
        .collect::<Result<Vec<_>>>()?;
    if names.is_empty() {
        return Err(usage_error("expected a plugin name or all"));
    }
    Ok(Plugins::Named(names))
}

pub(super) fn install_plugins(
    plugins: &Plugins,
    from: &Path,
    packs_dir: &Path,
    root_keys: &Path,
) -> Result<String> {
    let limits = PackLimits::default();
    let roots = read_root_keys(root_keys)?;
    let index_path = from.join("index.json");
    let index_bytes = read_file(&index_path, limits.max_index_bytes)?;
    let signature = read_file(&from.join("index.json.sig"), SIGNATURE_LEN as u64)?;
    let store = FsPackStore::new(packs_dir);
    let index = store
        .accept_index(&roots, &index_bytes, &signature, &limits)
        .map_err(|error| failed(&index_path, error))?;
    let entries = match plugins {
        Plugins::All => index
            .packs
            .iter()
            .filter(|entry| entry.kind == PackKind::Wasm)
            .collect(),
        Plugins::Named(names) => names
            .iter()
            .map(|name| match index.pack(name) {
                Some(entry) if entry.kind == PackKind::Wasm => Ok(entry),
                Some(entry) => Err(crate::app_err_fmt(format_args!(
                    "weavon setup: {name} is a {} pack and not a plugin",
                    entry.kind.as_str()
                ))),
                None => Err(failed(
                    &index_path,
                    PackError::UnknownPack(name.to_string()),
                )),
            })
            .collect::<Result<Vec<_>>>()?,
    };
    let mut out = String::new();
    for entry in entries {
        let path = from.join(format!("{}.wvpk", entry.name));
        let mut file =
            weavon::open_regular_nofollow(&path).map_err(|error| failed(&path, error))?;
        let outcome = install_pack(&store, &index, &entry.name, &mut file, &limits)
            .map_err(|error| failed(&path, error))?;
        let state = match outcome {
            InstallOutcome::Installed(_) => "installed",
            InstallOutcome::AlreadyInstalled(_) => "already installed",
        };
        let _ = writeln!(
            out,
            "{} {}: {state} ({})",
            entry.name,
            entry.version,
            store.pack_path(&entry.name).display()
        );
    }
    if out.is_empty() {
        out.push_str("The index lists no plugin.\n");
    }
    Ok(out)
}

fn read_root_keys(path: &Path) -> Result<RootKeyRing> {
    String::from_utf8_lossy(&read_file(path, 4096)?)
        .split_ascii_whitespace()
        .map(PublicKey::from_hex)
        .collect::<Option<Vec<_>>>()
        .filter(|keys| !keys.is_empty())
        .map(RootKeyRing::new)
        .ok_or_else(|| {
            failed(
                path,
                "expected root public keys of 64 lowercase hexadecimal digits",
            )
        })
}

fn read_file(path: &Path, max_bytes: u64) -> Result<Vec<u8>> {
    weavon::read_regular_nofollow_file(path, Some(max_bytes as usize))
        .map_err(|error| failed(path, error))
}

fn failed(path: &Path, error: impl std::fmt::Display) -> Error {
    crate::app_err_fmt(format_args!("weavon setup: {}: {error}", path.display()))
}

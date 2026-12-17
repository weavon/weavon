use super::*;
use weavon::ast::SortCold as _;
use weavon::pack::{FsPackStore, PackKind, PackLimits, PublicKey, RootKeyRing, SIGNATURE_LEN};

const MAX_ROOT_KEY_BYTES: u64 = 4096;

pub(super) fn packs_dir(dir: Option<PathBuf>, data_dir: Option<PathBuf>) -> PathBuf {
    dir.or_else(|| data_dir.map(|data| data.join("packs")))
        .or_else(|| {
            std::env::var_os("WEAVON_PACK_PATH")
                .filter(|path| !path.is_empty())
                .map(PathBuf::from)
        })
        .unwrap_or_else(|| PathBuf::from(crate::default_user_data_dir()).join("packs"))
}

pub(super) fn list_plugins(from: &Path, root_key: &Path, packs_dir: &Path) -> Result<String> {
    let roots = read_root_keys(root_key)?;
    let limits = PackLimits::default();
    let index_path = from.join("index.json");
    let index = read_file(&index_path, limits.max_index_bytes)?;
    let signature = read_file(&from.join("index.json.sig"), SIGNATURE_LEN as u64)?;
    let store = FsPackStore::new(packs_dir);
    let index = store
        .check_index(&roots, &index, &signature, &limits)
        .map_err(|error| failed(&index_path, error))?;
    let mut plugins: Vec<_> = index
        .packs
        .iter()
        .filter(|pack| pack.kind == PackKind::Wasm)
        .collect();
    plugins.sort_cold_by(|a, b| a.name.cmp(&b.name));
    let mut out = format!("Plugin pack folder: {}\n", packs_dir.display());
    if plugins.is_empty() {
        out.push_str("  The index has no plugins.\n");
    }
    for plugin in plugins {
        let present = std::fs::symlink_metadata(store.pack_path(&plugin.name))
            .is_ok_and(|meta| meta.is_file());
        let state = if present { "present" } else { "not present" };
        let _ = writeln!(
            out,
            "  {:<24} {:<12} [{state}]",
            plugin.name.as_str(),
            plugin.version
        );
    }
    Ok(out)
}

fn read_root_keys(path: &Path) -> Result<RootKeyRing> {
    let not_keys = || {
        failed(
            path,
            "expected root public keys of 64 lowercase hexadecimal digits",
        )
    };
    let text = read_file(path, MAX_ROOT_KEY_BYTES)?;
    let mut keys = Vec::new();
    for word in String::from_utf8_lossy(&text).split_ascii_whitespace() {
        let key = PublicKey::from_hex(word).ok_or_else(not_keys)?;
        if !key.is_valid() {
            return Err(failed(
                path,
                format_args!(
                    "the root public key {key} is not a point of the curve, or is a point of small order"
                ),
            ));
        }
        keys.push(key);
    }
    if keys.is_empty() {
        return Err(not_keys());
    }
    Ok(RootKeyRing::new(keys))
}

fn read_file(path: &Path, max_bytes: u64) -> Result<Vec<u8>> {
    weavon::read_regular_nofollow_file(path, usize::try_from(max_bytes).ok())
        .map_err(|error| failed(path, error))
}

fn failed(path: &Path, error: impl std::fmt::Display) -> Error {
    crate::app_err_fmt(format_args!("weavon setup: {}: {error}", path.display()))
}

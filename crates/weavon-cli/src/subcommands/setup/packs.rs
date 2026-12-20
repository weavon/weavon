use std::io::{self, Read};

use super::fonts::{download, is_list, read_bounded_regular_file};
use super::*;
use crate::pack_loader::{self, PACK_PATH_VARIABLE, ROOT_KEY_VARIABLE};
use weavon::byte_source::ByteSource;
use weavon::pack::{
    FsPackStore, IndexPackEntry, InstallOutcome, PackError, PackIndex, PackKind, PackLimits,
    PackName, RootKeyRing, SIGNATURE_LEN, VerifiedPack, install_pack_with,
};

const MAX_ROOT_KEY_BYTES: u64 = 4096;

const OFFICIAL_PACK_URL: Option<&str> = None;
const PACK_URL_VARIABLE: &str = "WEAVON_PACK_URL";

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum Packs {
    Plugins(String),
    Ocr,
}

impl Packs {
    fn has_no_name(&self) -> bool {
        matches!(self, Packs::Plugins(_)) && self.names().is_empty()
    }

    fn kind_name(&self) -> &'static str {
        match self {
            Packs::Plugins(_) => "Plugin",
            Packs::Ocr => "OCR",
        }
    }

    fn names(&self) -> Vec<&str> {
        match self {
            Packs::Plugins(spec) => spec
                .split(',')
                .map(str::trim)
                .filter(|name| !name.is_empty())
                .collect(),
            Packs::Ocr => Vec::new(),
        }
    }

    fn is_list(&self) -> bool {
        matches!(self, Packs::Plugins(spec) if is_list(spec))
    }

    fn select<'i>(
        &self,
        index: &'i PackIndex,
    ) -> std::result::Result<Vec<&'i IndexPackEntry>, String> {
        let names = self.names();
        if matches!(self, Packs::Ocr) {
            let entry = index.packs.iter().find(|pack| {
                pack.kind == PackKind::Executable && pack_loader::is_ocr_name(&pack.name)
            });
            return entry
                .map(|entry| vec![entry])
                .ok_or_else(|| "the index has no OCR pack for this computer".to_owned());
        }
        let plugins = index
            .packs
            .iter()
            .filter(|pack| pack.kind == PackKind::Wasm);
        if self.is_list() || names == ["all"] {
            return Ok(plugins.collect());
        }
        names
            .into_iter()
            .map(|name| {
                plugins
                    .clone()
                    .find(|pack| pack.name.as_str() == name)
                    .ok_or_else(|| format!("the index has no plugin {name}"))
            })
            .collect()
    }

    fn accept(
        &self,
        pack: &VerifiedPack,
        source: &dyn ByteSource,
    ) -> std::result::Result<(), PackError> {
        match self {
            Packs::Plugins(_) => pack_loader::plugin_descriptor(pack, source).map(drop),
            Packs::Ocr => pack_loader::check_ocr_pack(pack),
        }
    }
}

enum PackSource<'a> {
    Folder(&'a Path),
    Network(String, &'a mut dyn Host),
}

impl PackSource<'_> {
    fn place(&self, file: &str) -> String {
        match self {
            PackSource::Folder(folder) => folder.join(file).display().to_string(),
            PackSource::Network(url, _) => weavon_data::concat3(url, "/", file),
        }
    }

    fn read(&mut self, file: &str, max_bytes: u64) -> Result<Vec<u8>> {
        let place = self.place(file);
        match self {
            PackSource::Folder(folder) => read(&folder.join(file), max_bytes),
            PackSource::Network(_, host) => download(&place, file, max_bytes, &mut **host),
        }
    }
}

fn network_url() -> Result<String> {
    let Some(url) = std::env::var(PACK_URL_VARIABLE)
        .ok()
        .or_else(|| OFFICIAL_PACK_URL.map(str::to_owned))
    else {
        return Err(usage_error(
            "this build has no download address for packs. Use --from DIR, or set WEAVON_PACK_URL to an https URL",
        ));
    };
    if !url.starts_with("https://") {
        return Err(failed(&url, &"a pack download needs an https URL"));
    }
    Ok(url.trim_end_matches('/').to_owned())
}

struct PackReader<'r, 's> {
    source: &'r mut PackSource<'s>,
    entry: &'r IndexPackEntry,
    open: Option<Box<dyn Read>>,
}

impl PackReader<'_, '_> {
    fn open(&mut self) -> io::Result<Box<dyn Read>> {
        let entry = self.entry;
        Ok(match self.source {
            PackSource::Folder(folder) => Box::new(weavon::open_regular_nofollow(
                &folder.join(pack_file(entry)),
            )?),
            PackSource::Network(_, host) => {
                let name = entry.name.as_str();
                let body = download(&entry.url, name, entry.size, &mut **host)
                    .map_err(io::Error::other)?;
                Box::new(io::Cursor::new(body))
            }
        })
    }
}

impl Read for PackReader<'_, '_> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        let mut open = match self.open.take() {
            Some(open) => open,
            None => self.open()?,
        };
        let count = open.read(buf);
        self.open = Some(open);
        count
    }
}

fn pack_file(entry: &IndexPackEntry) -> String {
    weavon_data::concat2(entry.name.as_str(), ".wvpk")
}

pub(super) fn run(
    packs: &Packs,
    from: Option<&Path>,
    root_key: Option<&Path>,
    dir: Option<PathBuf>,
) -> Result<String> {
    if packs.has_no_name() {
        return Err(usage_error(
            "expected list, all, or plugin names after plugin or --plugins",
        ));
    }
    let mut host;
    let source = match from {
        Some(folder) => PackSource::Folder(folder),
        None => {
            host = network_host();
            PackSource::Network(network_url()?, host.as_dyn())
        }
    };
    let roots = match root_key {
        Some(path) => read_root_keys(path)?,
        None => pack_loader::trusted_roots()?,
    };
    let packs_dir = dir.unwrap_or_else(pack_loader::packs_dir);
    let text = install(packs, source, &roots, &packs_dir)?;
    if !packs.is_list() {
        load_settings_note(&packs_dir);
    }
    Ok(text)
}

fn install(
    packs: &Packs,
    mut source: PackSource<'_>,
    roots: &RootKeyRing,
    packs_dir: &Path,
) -> Result<String> {
    let list = packs.is_list();
    let limits = PackLimits::default();
    let index_place = source.place("index.json");
    let index = source.read("index.json", limits.max_index_bytes)?;
    let signature = source.read("index.json.sig", SIGNATURE_LEN as u64)?;
    let store = FsPackStore::new(packs_dir);
    let index = if list {
        store.check_index(roots, &index, &signature, &limits)
    } else {
        store.accept_index(roots, &index, &signature, &limits)
    }
    .map_err(|error| failed(&index_place, &error))?;
    let selected = packs
        .select(&index)
        .map_err(|error| failed(&index_place, &error))?;
    let mut out = heading(packs, packs_dir);
    for entry in &selected {
        let state = if list {
            let present = std::fs::symlink_metadata(store.pack_path(&entry.name))
                .is_ok_and(|metadata| metadata.is_file());
            if present { "present" } else { "not present" }
        } else {
            install_one(
                packs,
                &mut source,
                &store,
                &index,
                entry,
                &limits,
                packs_dir,
            )?
        };
        row(&mut out, entry.name.as_str(), &entry.version, state);
    }
    if selected.is_empty() {
        out.push_str("  The index has no plugins.\n");
    }
    Ok(out)
}

fn install_one(
    packs: &Packs,
    source: &mut PackSource<'_>,
    store: &FsPackStore,
    index: &PackIndex,
    entry: &IndexPackEntry,
    limits: &PackLimits,
    packs_dir: &Path,
) -> Result<&'static str> {
    let place = match source {
        PackSource::Folder(_) => source.place(&pack_file(entry)),
        PackSource::Network(..) => entry.url.clone(),
    };
    let mut reader = PackReader {
        source,
        entry,
        open: None,
    };
    let outcome = install_pack_with(
        store,
        index,
        &entry.name,
        &mut reader,
        limits,
        &mut |pack, source| packs.accept(pack, source),
    )
    .map_err(|error| failed(&place, &error))?;
    if *packs == Packs::Ocr {
        pack_loader::unpack_ocr(packs_dir, outcome.pack())
            .map_err(|error| failed(&packs_dir.display(), &error))?;
    }
    Ok(match outcome {
        InstallOutcome::Installed(_) => "installed",
        InstallOutcome::AlreadyInstalled(_) => "already installed",
    })
}

fn load_settings_note(packs_dir: &Path) {
    let mut note = String::new();
    if packs_dir != pack_loader::packs_dir() {
        let _ = writeln!(note, "  {PACK_PATH_VARIABLE}={}", quote(packs_dir));
    }
    if pack_loader::trusted_roots().is_err() {
        let _ = writeln!(note, "  {ROOT_KEY_VARIABLE}=<root public key>");
    }
    if !note.is_empty() {
        let _ = crate::stderr::text(&weavon_data::concat2(
            "Set these variables before a conversion uses the packs.\n",
            &note,
        ));
    }
}

pub(super) fn status(out: &mut String) {
    out.push_str("\nPlugins and OCR\n");
    let (formats, refused) = pack_loader::plugin_formats();
    match formats.as_slice() {
        [] => super::row(out, "Plugins", "weavon setup plugin list"),
        formats => super::row(out, "Plugins", &formats.join(", ")),
    }
    for error in refused {
        super::row(out, "Refused", &error.to_string());
    }
    match pack_loader::installed_ocr_command() {
        Ok(None) => super::row(out, "Install OCR", "weavon setup ocr"),
        Ok(Some(command)) => super::row(out, "OCR", &command.join(" ")),
        Err(error) => super::row(out, "OCR refused", &error.to_string()),
    }
}

pub(super) fn undo(packs: &Packs, packs_dir: &Path) -> Result<String> {
    let store = FsPackStore::new(packs_dir);
    let io_failed = |error: io::Error| failed(&packs_dir.display(), &error);
    let names = match packs {
        Packs::Ocr => {
            let mut names = store.installed_names().map_err(io_failed)?;
            names.retain(pack_loader::is_ocr_name);
            names
        }
        Packs::Plugins(_) => {
            let names = packs.names();
            if names.is_empty() || packs.is_list() || names == ["all"] {
                return Err(usage_error(
                    "--undo needs the names of the plugins to remove",
                ));
            }
            names
                .into_iter()
                .map(|name| {
                    PackName::new(name)
                        .ok()
                        .filter(|name| !pack_loader::is_ocr_name(name))
                        .ok_or_else(|| usage_error(&format!("{name} is not a plugin name")))
                })
                .collect::<Result<_>>()?
        }
    };
    let mut out = heading(packs, packs_dir);
    for name in &names {
        let removed = store.remove_pack(name).map_err(io_failed)?;
        if *packs == Packs::Ocr {
            pack_loader::remove_unpacked(packs_dir, name, None).map_err(io_failed)?;
        }
        let state = if removed { "removed" } else { "not installed" };
        row(&mut out, name.as_str(), "", state);
    }
    if names.is_empty() {
        out.push_str("  No OCR pack is installed.\n");
    }
    Ok(out)
}

fn heading(packs: &Packs, packs_dir: &Path) -> String {
    format!(
        "{} pack folder: {}\n",
        packs.kind_name(),
        packs_dir.display()
    )
}

fn row(out: &mut String, name: &str, version: &str, state: &str) {
    let _ = writeln!(out, "  {name:<24} {version:<12} [{state}]");
}

fn read_root_keys(path: &Path) -> Result<RootKeyRing> {
    let text = read(path, MAX_ROOT_KEY_BYTES)?;
    pack_loader::parse_root_keys(&String::from_utf8_lossy(&text))
        .map_err(|error| failed(&path.display(), &error))
}

fn read(path: &Path, max_bytes: u64) -> Result<Vec<u8>> {
    read_bounded_regular_file(path, max_bytes).map_err(|error| failed(&path.display(), &error))
}

fn failed(place: &dyn std::fmt::Display, error: &dyn std::fmt::Display) -> Error {
    crate::app_err_fmt(format_args!("weavon setup: {place}: {error}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;
    use weavon::byte_source::SliceSource;
    use weavon::pack::{PackBuilder, SigningKey};
    use weavon::revision::Sha256Digest;
    use weavon::shared::IntoText;

    const FOLDER: &str = "https://example.org/packs";
    const PACK_URL: &str = "https://example.org/files/alpha.wvpk";

    struct FileHost {
        files: HashMap<String, Vec<u8>>,
        seen: Vec<String>,
    }

    impl Host for FileHost {
        fn supports_single_hop_fetch(&self) -> bool {
            true
        }

        fn fetch(&mut self, request: &FetchRequest<'_>) -> Result<weavon::FetchResponse> {
            self.seen.push(request.url.to_owned());
            let body = self.files.get(request.url);
            Ok(weavon::FetchResponse {
                status: if body.is_some() { 200 } else { 404 },
                final_url: request.url.into_text(),
                content_type: None,
                body: body.cloned().unwrap_or_default(),
                location: None,
            })
        }
    }

    #[test]
    fn a_download_installs_a_signed_plugin_and_a_second_run_downloads_no_pack() {
        let (root, signer) = (
            SigningKey::from_seed([1; 32]),
            SigningKey::from_seed([7; 32]),
        );
        let descriptor = SliceSource(
            r#"{"abi":"weavon-plugin-1","output":"pandoc-json","formats":[{"name":"a","extensions":[],"module":"a.wasm"}]}"#,
        );
        let module = SliceSource(b"\0asm\x01\0\0\0");
        let mut pack = Vec::new();
        PackBuilder::new(PackName::new("alpha").unwrap(), "1", PackKind::Wasm, "k")
            .file("plugin.json", "MIT", "", &descriptor)
            .file("a.wasm", "MIT", "", &module)
            .write_to(&signer, &mut pack)
            .unwrap();
        let index_of = |url: &str, sequence: u32| {
            format!(
                r#"{{"sequence":{sequence},"keys":[{{"key_id":"k","public_key":"{}","valid_from":"2026-12-01"}}],"revoked_keys":[],"revoked_packs":[],"packs":[{{"name":"alpha","version":"1","kind":"wasm","url":"{url}","size":{},"sha256":"{}"}}]}}"#,
                signer.public_key(),
                pack.len(),
                Sha256Digest::of(&pack)
            )
            .into_bytes()
        };
        let mut host = FileHost {
            files: HashMap::from([(PACK_URL.to_owned(), pack.clone())]),
            seen: Vec::new(),
        };
        let dir = super::super::tests::Dir::new("packs-network");
        let roots = RootKeyRing::new(vec![root.public_key()]);
        let mut run = |index: Vec<u8>| {
            let signature = PackIndex::sign(&index, &root).to_bytes().to_vec();
            host.files.insert(format!("{FOLDER}/index.json"), index);
            host.files
                .insert(format!("{FOLDER}/index.json.sig"), signature);
            host.seen.clear();
            let source = PackSource::Network(FOLDER.to_owned(), &mut host);
            let result = install(&Packs::Plugins("alpha".into()), source, &roots, &dir.0);
            (
                result.map_err(|error| error.to_string()),
                host.seen.split_off(2),
            )
        };

        let (refused, seen) = run(index_of("http://example.org/alpha.wvpk", 1));
        assert!(refused.unwrap_err().contains("is not an https:// URL"));
        assert_eq!(seen, [""; 0]);
        let (missing, seen) = run(index_of("https://example.org/none", 2));
        assert!(missing.unwrap_err().contains("HTTP 404"));
        assert_eq!(seen, ["https://example.org/none"]);
        let (installed, seen) = run(index_of(PACK_URL, 3));
        assert!(installed.unwrap().contains("[installed]"));
        assert_eq!(seen, [PACK_URL]);
        let (again, seen) = run(index_of(PACK_URL, 3));
        assert!(again.unwrap().contains("[already installed]"));
        assert_eq!(seen, [""; 0]);
        assert_eq!(std::fs::read(dir.0.join("alpha.wvpk")).unwrap(), pack);
    }
}

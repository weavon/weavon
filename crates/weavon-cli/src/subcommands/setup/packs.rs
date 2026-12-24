use crate::BoxError;
use crate::lists::{CollectVec as _, PushAll as _};
use std::io::{self, Read};

use super::fonts::{download, is_list, open_download};
use super::*;
use crate::pack_loader::{self, PACK_PATH_VARIABLE, ROOT_KEY_VARIABLE, ocr};
use weavon::byte_source::ByteSource;
use weavon::pack::{
    FsPackStore, IndexPackEntry, PackIndex, PackKind, PackLimits, PackName, PackStore, RootKeyRing,
    SIGNATURE_LEN, StageOutcome, StagedPack, VerifiedPack, stage_pack,
};

const MAX_ROOT_KEY_BYTES: usize = 4096;

/// A `releases/latest/download` address does not work, because it has two
/// redirects and `open_download` accepts one.
const OFFICIAL_PACK_URL: &str = "https://github.com/weavon/weavon/releases/download/packs";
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
                .collect_vec(),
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
        if matches!(self, Packs::Ocr) {
            return ocr::names_by_preference()
                .iter()
                .find_map(|name| {
                    index.packs.iter().find(|pack| {
                        pack.kind == PackKind::Executable && pack.name.as_str() == name
                    })
                })
                .map(|entry| vec![entry])
                .ok_or_else(|| cold!("the index has no OCR pack for this computer").to_owned());
        }
        let plugins = index
            .packs
            .iter()
            .filter(|pack| pack.kind == PackKind::Wasm && !ocr::is_reserved_name(&pack.name));
        let names = self.names();
        if self.is_list() || names == ["all"] {
            return Ok(plugins.collect_vec());
        }
        let mut selected: Vec<&IndexPackEntry> = Vec::new();
        for name in names {
            let entry = plugins
                .clone()
                .find(|pack| pack.name.as_str() == name)
                .ok_or_else(|| say!("the index has no plugin {}", name))?;
            if !selected.contains(&entry) {
                selected.push(entry);
            }
        }
        Ok(selected)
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
            PackSource::Folder(folder) => read(&folder.join(file), max_bytes as usize),
            PackSource::Network(_, host) => download(&place, file, max_bytes, &mut **host),
        }
    }
}

fn network_url() -> Result<String> {
    let url = std::env::var(PACK_URL_VARIABLE).unwrap_or_else(|_| OFFICIAL_PACK_URL.to_owned());
    let has_host = url.strip_prefix("https://").is_some_and(|rest| {
        let authority = rest.split(['/', '?', '#', '\\']).next().unwrap_or_default();
        let host = authority.rsplit('@').next().unwrap_or_default();
        !host.is_empty() && !host.starts_with(':')
    });
    if !has_host {
        return Err(failed(&url, &cold!("a pack download needs an https URL")));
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
                open_download(&entry.url, name, entry.size, &mut **host)
                    .map_err(|error| io::Error::other(weavon::Error::from(error)))?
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
        return Err(usage_error(cold!(
            "expected list, all, or plugin names after plugin or --plugins"
        )));
    }
    let packs_dir = dir.unwrap_or_else(pack_loader::packs_dir);
    let mut host;
    let source = match from {
        Some(folder) => PackSource::Folder(folder),
        None => {
            let url = network_url()?;
            let only_installed = if !packs.is_list() {
                None
            } else if crate::native::offline_from_env() {
                Some(cold!(
                    "WEAVON_OFFLINE is set, so the list shows only the installed plugins"
                ))
            } else if root_key.is_none() && !pack_loader::has_root_key() {
                Some(cold!(
                    "this build trusts no root key for signed packs, so the list shows only the installed plugins. Use --root-key FILE, or set WEAVON_PACK_ROOT_KEY to the root public key, to list the plugins of the index"
                ))
            } else {
                None
            };
            if let Some(why) = only_installed {
                return Ok(installed_list(packs, &packs_dir, why));
            }
            host = network_host();
            PackSource::Network(url, host.as_dyn())
        }
    };
    let roots = match root_key {
        Some(path) => read_root_keys(path)?,
        None => pack_loader::trusted_roots()?,
    };
    let text = install(packs, source, &roots, &packs_dir)?;
    if !packs.is_list() {
        load_settings_note(&packs_dir);
    }
    Ok(text)
}

struct StagedInstall<'s> {
    store: &'s FsPackStore,
    packs: Vec<(PackName, StagedPack)>,
    folders: Vec<ocr::NewFolder>,
}

impl StagedInstall<'_> {
    fn commit(mut self) -> io::Result<()> {
        while let Some((name, staged)) = self.packs.pop() {
            self.store.commit_tmp(&name, staged)?;
        }
        self.folders.clear();
        Ok(())
    }
}

impl Drop for StagedInstall<'_> {
    fn drop(&mut self) {
        for (_, staged) in self.packs.drain(..) {
            let _ = self.store.remove_tmp(staged);
        }
        for ocr::NewFolder(folder) in &self.folders {
            let _ = ocr::remove_tree(folder);
        }
    }
}

fn install(
    packs: &Packs,
    mut source: PackSource<'_>,
    roots: &RootKeyRing,
    packs_dir: &Path,
) -> Result<String> {
    let limits = PackLimits::default();
    let index_place = source.place("index.json");
    let index_failed = |error: &dyn std::fmt::Display| failed(&index_place, error);
    let index_bytes = source.read("index.json", limits.max_index_bytes)?;
    let signature = source.read("index.json.sig", SIGNATURE_LEN as u64)?;
    let store = &FsPackStore::new(packs_dir);
    let index = store
        .check_index(roots, &index_bytes, &signature, &limits)
        .map_err(|error| index_failed(&error))?;
    let selected = packs.select(&index).map_err(|error| index_failed(&error))?;
    let mut out = heading(packs, packs_dir);
    let mut staged = StagedInstall {
        store,
        packs: Vec::new(),
        folders: Vec::new(),
    };
    let mut verified = Vec::new();
    for entry in &selected {
        let state = if packs.is_list() {
            let present = std::fs::symlink_metadata(store.pack_path(&entry.name))
                .is_ok_and(|metadata| metadata.is_file());
            if present { "present" } else { "not present" }
        } else {
            let place = match &source {
                PackSource::Folder(_) => source.place(&pack_file(entry)),
                PackSource::Network(..) => entry.url.clone(),
            };
            let mut download = PackReader {
                source: &mut source,
                entry,
                open: None,
            };
            let folders = &mut staged.folders;
            let mut accept = |pack: &VerifiedPack, source: &dyn ByteSource| {
                if *packs == Packs::Ocr {
                    ocr::check_pack(pack)?;
                    folders.push_all(ocr::unpack(packs_dir, pack, source)?);
                    Ok(())
                } else {
                    pack_loader::plugin_descriptor(pack, source).map(drop)
                }
            };
            let name = &entry.name;
            match stage_pack(store, &index, name, &mut download, &limits, &mut accept)
                .map_err(|error| failed(&place, &error))?
            {
                StageOutcome::Staged(pack, file) => {
                    staged.packs.push((name.clone(), file));
                    verified.push(pack);
                    "installed"
                }
                StageOutcome::AlreadyInstalled(pack) => {
                    verified.push(pack);
                    "already installed"
                }
            }
        };
        row(&mut out, entry.name.as_str(), &entry.version, state);
    }
    if selected.is_empty() {
        out.push_str(cold!("  The index has no plugins.\n"));
    }
    if packs.is_list() {
        return Ok(out);
    }
    store
        .accept_index(roots, &index_bytes, &signature, &limits)
        .map_err(|error| index_failed(&error))?;
    let folder_failed = |error: io::Error| failed(&packs_dir.display(), &error);
    staged.commit().map_err(folder_failed)?;
    if *packs == Packs::Ocr {
        for pack in &verified {
            ocr::remove_unpacked(packs_dir, &pack.manifest().name, Some(pack))
                .map_err(folder_failed)?;
        }
    }
    Ok(out)
}

fn load_settings_note(packs_dir: &Path) {
    let mut note = String::new();
    if packs_dir != pack_loader::packs_dir() {
        let _ = writeln!(note, "  {PACK_PATH_VARIABLE}={}", quote(packs_dir));
    }
    if pack_loader::trusted_roots().is_err() {
        note.push_str(&say!("  {}=<root public key>\n", ROOT_KEY_VARIABLE));
    }
    if !note.is_empty() {
        let _ = crate::stderr::text(&say!(
            "Set these variables before a conversion uses the packs.\n{}",
            note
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
    let (command, refused) = ocr::installed_command();
    match command {
        Some(command) => {
            let words: Vec<String> = command
                .iter()
                .map(|word| quote(Path::new(word.as_str())))
                .collect_vec();
            super::row(out, "OCR", &words.join(" "));
        }
        None if refused.is_empty() => {
            let install = match network_url() {
                Ok(_) => "weavon setup ocr",
                Err(_) => cold!("weavon setup ocr --from DIR"),
            };
            super::row(out, "Install OCR", install);
        }
        None => {}
    }
    for error in refused {
        super::row(out, "OCR refused", &error.to_string());
    }
}

pub(super) fn undo(packs: &Packs, packs_dir: &Path) -> Result<String> {
    let store = FsPackStore::new(packs_dir);
    let io_failed = |error: io::Error| failed(&packs_dir.display(), &error);
    let names = match packs {
        Packs::Ocr => {
            let mut names = store.installed_names().map_err(io_failed)?;
            names.retain(ocr::is_name_for_this_computer);
            names
        }
        Packs::Plugins(_) => {
            let names = packs.names();
            if names.is_empty() || packs.is_list() || names == ["all"] {
                return Err(usage_error(cold!(
                    "--undo needs the names of the plugins to remove"
                )));
            }
            names
                .into_iter()
                .map(|name| {
                    PackName::new(name)
                        .ok()
                        .filter(|name| !ocr::is_reserved_name(name))
                        .ok_or_else(|| usage_error(&say!("{} is not a plugin name", name)))
                })
                .try_collect_vec()?
        }
    };
    let mut out = heading(packs, packs_dir);
    for name in &names {
        let removed = store.remove_pack(name).map_err(io_failed)?;
        if *packs == Packs::Ocr {
            ocr::remove_unpacked(packs_dir, name, None).map_err(io_failed)?;
        }
        let state = if removed { "removed" } else { "not installed" };
        row(&mut out, name.as_str(), "", state);
    }
    if names.is_empty() {
        out.push_str(cold!("  No OCR pack is installed.\n"));
    }
    Ok(out)
}

/// Lists the plugins in `packs_dir` with no pack index, and writes the
/// sentence `why` to standard error.
fn installed_list(packs: &Packs, packs_dir: &Path, why: &str) -> String {
    let mut out = heading(packs, packs_dir);
    let (plugins, refused) = pack_loader::installed_plugin_versions(packs_dir);
    for (name, version) in &plugins {
        row(&mut out, name, version, "present");
    }
    if plugins.is_empty() {
        out.push_str(cold!("  No plugin is installed.\n"));
    }
    let mut note = say!("weavon setup: {}.\n", why);
    for error in refused {
        let _ = writeln!(note, "  {error}");
    }
    let _ = crate::stderr::text(&note);
    out
}

fn heading(packs: &Packs, packs_dir: &Path) -> String {
    say!(
        "{} pack folder: {}\n",
        display: packs.kind_name(),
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

fn read(path: &Path, max_bytes: usize) -> Result<Vec<u8>> {
    weavon::read_regular_nofollow_file(path, Some(max_bytes))
        .map_err(|error| app_err!("weavon setup: {}", at_path(path, &error)))
}

fn failed(place: &dyn std::fmt::Display, error: &dyn std::fmt::Display) -> BoxError {
    app_err!("weavon setup: {}: {}", display: place, error)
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

        fn fetch(&mut self, request: &FetchRequest<'_>) -> weavon::Result<weavon::FetchResponse> {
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

    struct EndlessPack {
        index: FileHost,
        read: std::sync::Arc<std::sync::atomic::AtomicUsize>,
    }

    struct Endless(std::sync::Arc<std::sync::atomic::AtomicUsize>);

    impl Read for Endless {
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            self.0
                .fetch_add(buf.len(), std::sync::atomic::Ordering::Relaxed);
            buf.fill(b'x');
            Ok(buf.len())
        }
    }

    impl Host for EndlessPack {
        fn supports_single_hop_fetch(&self) -> bool {
            true
        }

        fn fetch_stream(
            &mut self,
            request: &FetchRequest<'_>,
        ) -> weavon::Result<(weavon::FetchResponse, Box<dyn Read>)> {
            if request.url != PACK_URL {
                return self.index.fetch_stream(request);
            }
            let response = weavon::FetchResponse {
                status: 200,
                final_url: request.url.into_text(),
                content_type: None,
                body: Vec::new(),
                location: None,
            };
            Ok((response, Box::new(Endless(self.read.clone()))))
        }
    }

    #[test]
    fn a_pack_download_stops_at_the_size_of_the_index() {
        const SIZE: usize = 300_000;
        let root = SigningKey::from_seed([1; 32]);
        let index = format!(
            r#"{{"sequence":1,"keys":[],"revoked_keys":[],"revoked_packs":[],"packs":[{{"name":"alpha","version":"1","kind":"wasm","url":"{PACK_URL}","size":{SIZE},"sha256":"{}"}}]}}"#,
            "0".repeat(64)
        )
        .into_bytes();
        let signature = PackIndex::sign(&index, &root).to_bytes().to_vec();
        let mut host = EndlessPack {
            index: FileHost {
                files: HashMap::from([
                    (format!("{FOLDER}/index.json"), index),
                    (format!("{FOLDER}/index.json.sig"), signature),
                ]),
                seen: Vec::new(),
            },
            read: Default::default(),
        };
        let read = host.read.clone();
        let dir = super::super::tests::Dir::new("packs-endless");
        let error = install(
            &Packs::Plugins("alpha".into()),
            PackSource::Network(FOLDER.to_owned(), &mut host),
            &RootKeyRing::new(vec![root.public_key()]),
            &dir.0,
        )
        .unwrap_err();
        assert!(error.to_string().contains("not a Weavon pack"), "{error}");
        assert_eq!(read.load(std::sync::atomic::Ordering::Relaxed), SIZE + 1);
        assert_eq!(std::fs::read_dir(&dir.0).unwrap().count(), 0);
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

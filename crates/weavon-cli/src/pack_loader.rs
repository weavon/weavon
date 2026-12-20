//! The installed signed packs of `docs/adr/0013-pack-signatures.md`.

use std::path::{Path, PathBuf};

use weavon::ast::Pandoc;
use weavon::byte_source::ByteSource;
use weavon::pack::{
    FsPackStore, PackError, PackIndex, PackKind, PackLimits, PackManifest, PackName,
    PackStore as _, PluginDescriptor, PublicKey, RootKeyRing, VerifiedPack, verify_pack,
};
use weavon::shared::{IntoText, Sha256Hasher};
use weavon::{CompatMode, Context, Error, ReaderOptions, Result, Source, Sources, Text};
use weavon_wasm_filter::{PluginError, PluginLimits, run_plugin_with_context};

const OFFICIAL_ROOT_KEYS: &[&str] = &[];

pub(crate) const ROOT_KEY_VARIABLE: &str = "WEAVON_PACK_ROOT_KEY";
pub(crate) const PACK_PATH_VARIABLE: &str = "WEAVON_PACK_PATH";

const OCR: &str = "ocr";
const OCR_CONFIG: &str = "ocr.json";
const OCR_PROGRAM: &str = if cfg!(windows) {
    "bin/weavon-ocr.exe"
} else {
    "bin/weavon-ocr"
};
const MANIFEST: &str = "manifest.json";

pub(crate) fn packs_dir() -> PathBuf {
    match std::env::var_os(PACK_PATH_VARIABLE) {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => PathBuf::from(crate::default_user_data_dir()).join("packs"),
    }
}

pub(crate) fn parse_root_keys(text: &str) -> std::result::Result<RootKeyRing, String> {
    const NOT_KEYS: &str = "expected root public keys of 64 lowercase hexadecimal digits";
    let mut keys = Vec::new();
    for word in text.split_ascii_whitespace() {
        let key = PublicKey::from_hex(word).ok_or(NOT_KEYS)?;
        if !key.is_valid() {
            return Err(format!(
                "the root public key {word} is not a point of the curve, or is a point of small order"
            ));
        }
        keys.push(key);
    }
    if keys.is_empty() {
        return Err(NOT_KEYS.to_owned());
    }
    Ok(RootKeyRing::new(keys))
}

pub(crate) fn trusted_roots() -> Result<RootKeyRing> {
    if let Some(value) = std::env::var_os(ROOT_KEY_VARIABLE) {
        return parse_root_keys(&value.to_string_lossy())
            .map_err(|error| failed(&ROOT_KEY_VARIABLE, &error));
    }
    if OFFICIAL_ROOT_KEYS.is_empty() {
        return Err(crate::app_err_fmt(format_args!(
            "This build trusts no root key for signed packs. Set {ROOT_KEY_VARIABLE} to the root public key of the pack index."
        )));
    }
    parse_root_keys(&OFFICIAL_ROOT_KEYS.join(" "))
        .map_err(|error| failed(&"the official root keys", &error))
}

fn failed(place: &dyn std::fmt::Display, error: &dyn std::fmt::Display) -> Error {
    crate::app_err_fmt(format_args!("{place}: {error}"))
}

struct Installed {
    store: FsPackStore,
    index: PackIndex,
    limits: PackLimits,
    names: Vec<PackName>,
}

impl Installed {
    fn open(dir: &Path, keep: fn(&PackName) -> bool) -> Result<Option<Installed>> {
        let store = FsPackStore::new(dir);
        let mut names = store
            .installed_names()
            .map_err(|error| failed(&dir.display(), &error))?;
        names.retain(keep);
        if names.is_empty() {
            return Ok(None);
        }
        let limits = PackLimits::default();
        let index = store
            .kept_index(&trusted_roots()?, &limits)
            .map_err(|error| failed(&dir.display(), &error))?
            .ok_or_else(|| {
                failed(
                    &dir.display(),
                    &"the folder has packs and no signed index. Install them with weavon setup",
                )
            })?;
        Ok(Some(Installed {
            store,
            index,
            limits,
            names,
        }))
    }

    fn load(&self, name: &PackName) -> std::result::Result<LoadedPack, PackError> {
        let source = self
            .store
            .open_installed(name)?
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
        let pack = verify_pack(&*source, &self.index, None, &self.limits)?;
        if pack.manifest().name != *name {
            return Err(PackError::InvalidManifest(format!(
                "The file {name}.wvpk is the pack {}.",
                pack.manifest().name
            )));
        }
        Ok(LoadedPack { source, pack })
    }

    fn refused(&self, name: &PackName, error: &PackError) -> Error {
        crate::app_err_fmt(format_args!(
            "Weavon refuses the installed pack {}. {error}\nRemove it with weavon setup {} --undo, or install it again.",
            self.store.pack_path(name).display(),
            if is_ocr_name(name) {
                OCR.to_owned()
            } else {
                format!("plugin {name}")
            }
        ))
    }
}

struct LoadedPack {
    source: Box<dyn ByteSource>,
    pack: VerifiedPack,
}

pub(crate) fn plugin_descriptor(
    pack: &VerifiedPack,
    source: &dyn ByteSource,
) -> std::result::Result<PluginDescriptor, PackError> {
    let bytes = pack.read_file(source, PluginDescriptor::PATH, PluginDescriptor::MAX_BYTES)?;
    let descriptor = PluginDescriptor::parse(&bytes)?;
    descriptor.validate_against(pack.manifest())?;
    Ok(descriptor)
}

fn visit_plugins(
    visit: &mut dyn FnMut(
        &PackName,
        &LoadedPack,
        &PluginDescriptor,
    ) -> std::result::Result<bool, PackError>,
) -> Result<Vec<Error>> {
    let Some(installed) = Installed::open(&packs_dir(), |name| !is_ocr_name(name))? else {
        return Ok(Vec::new());
    };
    let mut refused = Vec::new();
    for name in &installed.names {
        let listed = installed.index.pack(name);
        if listed.is_some_and(|entry| entry.kind != PackKind::Wasm) {
            continue;
        }
        let visited = installed.load(name).and_then(|loaded| {
            if loaded.pack.manifest().kind != PackKind::Wasm {
                return Ok(false);
            }
            let descriptor = plugin_descriptor(&loaded.pack, &*loaded.source)?;
            visit(name, &loaded, &descriptor)
        });
        match visited {
            Ok(true) => break,
            Ok(false) => {}
            Err(error) => refused.push(installed.refused(name, &error)),
        }
    }
    Ok(refused)
}

pub(crate) fn plugin_formats() -> (Vec<String>, Vec<Error>) {
    let mut formats = Vec::new();
    let refused = visit_plugins(&mut |_, _, descriptor| {
        formats.extend(
            descriptor
                .formats()
                .iter()
                .map(|format| format.name().to_owned()),
        );
        Ok(false)
    });
    (formats, refused.unwrap_or_else(|error| vec![error]))
}

pub(crate) enum Wanted<'a> {
    Format(&'a str),
    Extension(&'a str),
}

pub(crate) struct Plugin {
    name: PackName,
    format: String,
    module: Vec<u8>,
}

impl Plugin {
    pub(crate) fn find(wanted: &Wanted<'_>) -> Result<Option<Plugin>> {
        let mut found = None;
        let refused = visit_plugins(&mut |name, loaded, descriptor| {
            let matched = descriptor.formats().iter().find(|format| match wanted {
                Wanted::Format(name) => format.name() == *name,
                Wanted::Extension(extension) => format
                    .extensions()
                    .iter()
                    .any(|known| known.eq_ignore_ascii_case(extension)),
            });
            let Some(format) = matched else {
                return Ok(false);
            };
            found = Some(Plugin {
                name: name.clone(),
                format: format.name().to_owned(),
                module: loaded.pack.read_file(
                    &*loaded.source,
                    format.module(),
                    PluginLimits::default().max_module_bytes,
                )?,
            });
            Ok(true)
        })?;
        match (found, refused.into_iter().next()) {
            (None, Some(error)) => Err(error),
            (found, _) => Ok(found),
        }
    }

    pub(crate) fn format(&self) -> &str {
        &self.format
    }

    pub(crate) fn read(&self, source: &dyn ByteSource, context: &mut Context) -> Result<Pandoc> {
        let limits = PluginLimits::for_context(context);
        let json =
            run_plugin_with_context(&self.module, source, &limits, context).map_err(|error| {
                match error {
                    PluginError::Interrupted(error) => error,
                    error => failed(&format_args!("The plugin {}", self.name), &error),
                }
            })?;
        let json = String::from_utf8(json).map_err(|_| {
            failed(
                &format_args!("The plugin {}", self.name),
                &"the output is not UTF-8",
            )
        })?;
        let reader = weavon::formats::text_reader_with_mode("json", CompatMode::Native)
            .ok_or_else(|| Error::UnknownReader("json".into_text()))?;
        let sources = Sources(vec![Source {
            name: Text::default(),
            text: json.into_text(),
        }]);
        reader.read(&sources, &ReaderOptions::default(), context)
    }
}

pub(crate) fn is_ocr_name(name: &PackName) -> bool {
    name.as_str() == OCR
        || name
            .as_str()
            .strip_prefix("ocr-")
            .is_some_and(target_matches)
}

fn target_matches(target: &str) -> bool {
    let systems: &[&str] = match std::env::consts::OS {
        "macos" => &["apple-darwin"],
        "windows" => &["pc-windows-msvc"],
        "linux" => &["unknown-linux-gnu", "unknown-linux-musl"],
        _ => &[],
    };
    target.split_once('-').is_some_and(|(processor, system)| {
        processor == std::env::consts::ARCH && systems.contains(&system)
    })
}

pub(crate) fn check_ocr_pack(pack: &VerifiedPack) -> std::result::Result<(), PackError> {
    let manifest = pack.manifest();
    let target = manifest.target.as_deref().unwrap_or_default();
    if manifest.kind != PackKind::Executable || !target_matches(target) {
        return Err(PackError::InvalidManifest(format!(
            "The {} pack for the target {target:?} does not run on {} {}.",
            manifest.kind.as_str(),
            std::env::consts::OS,
            std::env::consts::ARCH
        )));
    }
    match [OCR_CONFIG, OCR_PROGRAM]
        .into_iter()
        .find(|path| manifest.file(path).is_none())
    {
        Some(path) => Err(PackError::NoSuchFile(path.to_owned())),
        None => Ok(()),
    }
}

pub(crate) fn installed_ocr_command() -> Result<Option<Vec<Text>>> {
    let dir = packs_dir();
    let Some(installed) = Installed::open(&dir, is_ocr_name)? else {
        return Ok(None);
    };
    let Some(name) = installed.names.first() else {
        return Ok(None);
    };
    let checked = installed.load(name).and_then(|loaded| {
        check_ocr_pack(&loaded.pack)?;
        let folder = unpacked_dir(&dir, &loaded.pack);
        check_unpacked(&folder, loaded.pack.manifest())?;
        Ok(folder)
    });
    let folder = checked.map_err(|error| installed.refused(name, &error))?;
    Ok(Some(
        [
            folder.join(OCR_PROGRAM).to_string_lossy().as_ref(),
            "--pack",
            folder.to_string_lossy().as_ref(),
        ]
        .map(IntoText::into_text)
        .into(),
    ))
}

fn unpacked_prefix(name: &PackName) -> String {
    format!("{name}.files-")
}

fn unpacked_dir(packs_dir: &Path, pack: &VerifiedPack) -> PathBuf {
    let digest = pack.pack_sha256().to_string();
    let prefix = unpacked_prefix(&pack.manifest().name);
    packs_dir.join(prefix + digest.get(..16).unwrap_or(&digest))
}

fn check_unpacked(folder: &Path, manifest: &PackManifest) -> std::result::Result<(), PackError> {
    let expected = manifest.to_json();
    let check = |path: &str, size: u64, sha256: [u8; 32]| {
        let file = weavon::open_regular_nofollow(&folder.join(path))?;
        let mut hasher = HashWriter(Sha256Hasher::new());
        let copied = std::io::copy(&mut std::io::Read::take(file, size + 1), &mut hasher)?;
        if copied == size && hasher.0.finish() == sha256 {
            Ok(())
        } else {
            Err(PackError::FileHashMismatch(path.to_owned()))
        }
    };
    check(
        MANIFEST,
        expected.len() as u64,
        weavon::shared::sha256(expected.as_bytes()),
    )?;
    manifest
        .files
        .iter()
        .try_for_each(|file| check(&file.path, file.size, *file.sha256.as_bytes()))
}

struct HashWriter(Sha256Hasher);

impl std::io::Write for HashWriter {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0.update(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

pub(crate) fn unpack_ocr(
    packs_dir: &Path,
    pack: &VerifiedPack,
) -> std::result::Result<(), PackError> {
    let name = &pack.manifest().name;
    let folder = unpacked_dir(packs_dir, pack);
    if check_unpacked(&folder, pack.manifest()).is_err() {
        let source = FsPackStore::new(packs_dir)
            .open_installed(name)?
            .ok_or_else(|| std::io::Error::from(std::io::ErrorKind::NotFound))?;
        let mut staged = folder.clone().into_os_string();
        staged.push(format!(".{}.tmp", std::process::id()));
        let staged = PathBuf::from(staged);
        remove_tree(&staged)?;
        let written = write_files(&staged, pack, &*source)
            .and_then(|()| Ok(remove_tree(&folder)?))
            .and_then(|()| Ok(std::fs::rename(&staged, &folder)?));
        if let Err(error) = written {
            let _ = remove_tree(&staged);
            return Err(error);
        }
    }
    remove_unpacked(packs_dir, name, Some(&folder))?;
    Ok(())
}

fn write_files(
    folder: &Path,
    pack: &VerifiedPack,
    source: &dyn ByteSource,
) -> std::result::Result<(), PackError> {
    std::fs::create_dir_all(folder)?;
    std::fs::write(folder.join(MANIFEST), pack.manifest().to_json())?;
    for file in &pack.manifest().files {
        let bytes = pack.read_file(source, &file.path, usize::MAX)?;
        let path = folder.join(&file.path);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let mut options = std::fs::OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        if file.path.starts_with("bin/") {
            use std::os::unix::fs::OpenOptionsExt as _;
            options.mode(0o755);
        }
        std::io::Write::write_all(&mut options.open(&path)?, &bytes)?;
    }
    Ok(())
}

pub(crate) fn remove_unpacked(
    packs_dir: &Path,
    name: &PackName,
    keep: Option<&Path>,
) -> std::io::Result<()> {
    let entries = match std::fs::read_dir(packs_dir) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(error),
    };
    let prefix = unpacked_prefix(name);
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if entry.file_name().to_string_lossy().starts_with(&prefix) && keep != Some(&*path) {
            remove_tree(&path)?;
        }
    }
    Ok(())
}

fn remove_tree(path: &Path) -> std::io::Result<()> {
    match std::fs::remove_dir_all(path) {
        Err(error) if error.kind() != std::io::ErrorKind::NotFound => Err(error),
        _ => Ok(()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_official_root_key_is_valid() {
        if !OFFICIAL_ROOT_KEYS.is_empty() {
            parse_root_keys(&OFFICIAL_ROOT_KEYS.join(" ")).unwrap();
        }
    }

    #[test]
    fn an_ocr_target_needs_the_processor_and_the_system_of_this_computer() {
        let os = if cfg!(target_os = "macos") {
            "apple-darwin"
        } else if cfg!(windows) {
            "pc-windows-msvc"
        } else if cfg!(target_env = "musl") {
            "unknown-linux-musl"
        } else {
            "unknown-linux-gnu"
        };
        let host = format!("{}-{os}", std::env::consts::ARCH);
        assert!(target_matches(&host));
        assert!(!target_matches(&format!("sparc64-{os}")));
        let other_libc = if cfg!(target_env = "musl") {
            "unknown-linux-gnu"
        } else {
            "unknown-linux-musl"
        };
        for other in [
            "linux-android",
            "unknown-linux-ohos",
            "apple-ios",
            other_libc,
        ] {
            assert!(!target_matches(&format!(
                "{}-{other}",
                std::env::consts::ARCH
            )));
        }
        assert!(is_ocr_name(&PackName::new(&format!("ocr-{host}")).unwrap()));
        assert!(!is_ocr_name(&PackName::new("ocr-languages").unwrap()));
    }
}

//! The installed signed packs of `docs/adr/0013-pack-signatures.md`.

pub(crate) mod ocr;

use crate::BoxError;
use crate::lists::{CollectVec as _, PushAll as _};
use std::io;
use std::path::{Path, PathBuf};

use weavon::ast::{Pandoc, SortCold as _};
use weavon::byte_source::ByteSource;
use weavon::pack::{
    FsPackStore, PackError, PackIndex, PackKind, PackLimits, PackName, PackStore as _,
    PluginDescriptor, PluginFormat, PublicKey, RootKeyRing, StagedPack, VerifiedPack,
    unverified_plugin_descriptor, verify_pack,
};
use weavon::shared::IntoText;
use weavon::{CompatMode, Context, Error, ReaderOptions, Source, Sources, Text};
use weavon_wasm_filter::{PluginError, PluginLimits, run_plugin_with_context};

type Result<T, E = Error> = std::result::Result<T, E>;

static OFFICIAL_ROOT_KEYS: &[&str] = &[];

pub(crate) const ROOT_KEY_VARIABLE: &str = "WEAVON_PACK_ROOT_KEY";
pub(crate) const PACK_PATH_VARIABLE: &str = "WEAVON_PACK_PATH";

pub(crate) struct StagedInstall<'s> {
    store: &'s FsPackStore,
    pub(crate) packs: Vec<(PackName, StagedPack)>,
    pub(crate) folders: Vec<ocr::NewFolder>,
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

impl<'s> StagedInstall<'s> {
    pub(crate) fn new(store: &'s FsPackStore) -> Self {
        Self {
            store,
            packs: Vec::new(),
            folders: Vec::new(),
        }
    }

    pub(crate) fn commit(
        mut self,
        roots: &RootKeyRing,
        index: &[u8],
        signature: &[u8],
        limits: &PackLimits,
    ) -> Result<(), PackError> {
        self.store
            .commit_generation(roots, index, signature, limits, &mut self.packs)?;
        self.folders.clear();
        Ok(())
    }
}

pub(crate) fn packs_dir() -> PathBuf {
    match std::env::var_os(PACK_PATH_VARIABLE) {
        Some(dir) if !dir.is_empty() => PathBuf::from(dir),
        _ => PathBuf::from(crate::default_user_data_dir()).join("packs"),
    }
}

pub(crate) fn parse_root_keys(text: &str) -> Result<RootKeyRing, String> {
    const NOT_KEYS: &str = "expected root public keys of 64 lowercase hexadecimal digits";
    let mut keys = Vec::new();
    for word in text.split_ascii_whitespace() {
        let key = PublicKey::from_hex(word).ok_or(NOT_KEYS)?;
        if !key.is_valid() {
            return Err(say!(
                "the root public key {} is not a point of the curve, or is a point of small order",
                word
            ));
        }
        keys.push(key);
    }
    if keys.is_empty() {
        return Err(NOT_KEYS.to_owned());
    }
    Ok(RootKeyRing::new(keys))
}

pub(crate) fn has_root_key() -> bool {
    trusted_roots().is_ok()
}

pub(crate) fn trusted_roots() -> Result<RootKeyRing> {
    configured_roots(
        std::env::var_os(ROOT_KEY_VARIABLE).as_deref(),
        OFFICIAL_ROOT_KEYS,
    )
}

fn configured_roots(value: Option<&std::ffi::OsStr>, official: &[&str]) -> Result<RootKeyRing> {
    if let Some(value) = value {
        return Ok(parse_root_keys(&value.to_string_lossy())
            .map_err(|error| failed(&ROOT_KEY_VARIABLE, &error))?);
    }
    if official.is_empty() {
        return Err(app_err!("This build trusts no root key for signed packs. Set {} to the root public key of the pack index.", ROOT_KEY_VARIABLE).into());
    }
    Ok(parse_root_keys(&official.join(" "))
        .map_err(|error| failed(&cold!("the official root keys"), &error))?)
}

fn failed(place: &dyn std::fmt::Display, error: &dyn std::fmt::Display) -> BoxError {
    crate::app_err_fmt(format_args!("{place}: {error}"))
}

struct Installed {
    store: FsPackStore,
    index: PackIndex,
    limits: PackLimits,
    names: Vec<PackName>,
}

struct Refusal {
    error: Error,
    claims: Vec<UnverifiedClaim>,
}

enum UnverifiedClaim {
    Formats(PluginDescriptor),
    PackName(String),
}

impl Installed {
    fn open(dir: &Path, keep: fn(&PackName) -> bool) -> Result<Option<Installed>, Refusal> {
        let store = FsPackStore::new(dir);
        let mut names = store.installed_names().map_err(|error| Refusal {
            error: failed(&dir.display(), &error).into(),
            claims: Vec::new(),
        })?;
        names.retain(keep);
        if names.is_empty() {
            return Ok(None);
        }
        let limits = PackLimits::default();
        match kept_index(dir, &store, &limits) {
            Ok(index) => Ok(Some(Installed {
                store,
                index,
                limits,
                names,
            })),
            Err(error) => Err(Refusal {
                error,
                claims: names
                    .iter()
                    .map(|name| UnverifiedClaim::of(&store, name, &limits))
                    .collect_vec(),
            }),
        }
    }

    fn load(&self, name: &PackName) -> Result<LoadedPack, PackError> {
        let source = self
            .store
            .open_installed(name)?
            .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
        let entry = self
            .index
            .pack(name)
            .ok_or_else(|| PackError::UnknownPack(name.to_string()))?;
        let pack = verify_pack(&*source, &self.index, Some(entry), &self.limits)?;
        Ok(LoadedPack { source, pack })
    }

    fn load_plugin(&self, name: &PackName) -> Result<Option<InstalledPlugin>, PackError> {
        let not_wasm = |kind| kind != PackKind::Wasm;
        if self
            .index
            .pack(name)
            .is_some_and(|entry| not_wasm(entry.kind))
        {
            return Ok(None);
        }
        let loaded = self.load(name)?;
        if not_wasm(loaded.pack.manifest().kind) {
            return Ok(None);
        }
        let descriptor = plugin_descriptor(&loaded.pack, &*loaded.source)?;
        Ok(Some(InstalledPlugin {
            name: name.clone(),
            loaded,
            descriptor,
        }))
    }

    fn refused(&self, name: &PackName, error: &PackError) -> BoxError {
        app_err!(
            "Weavon refuses the installed pack {}. {}\nRemove it with weavon setup {} --undo, or install it again.",
            display: self.store.pack_path(name).display(),
            error,
            if ocr::is_reserved_name(name) {
                "ocr".to_owned()
            } else {
                weavon_data::concat2("plugin ", name.as_str())
            }
        )
    }
}

fn kept_index(dir: &Path, store: &FsPackStore, limits: &PackLimits) -> Result<PackIndex> {
    Ok(store
        .kept_index(&trusted_roots()?, limits)
        .map_err(|error| failed(&dir.display(), &error))?
        .ok_or_else(|| {
            failed(
                &dir.display(),
                &cold!("the folder has packs and no signed index. Install them with weavon setup"),
            )
        })?)
}

impl UnverifiedClaim {
    fn of(store: &FsPackStore, name: &PackName, limits: &PackLimits) -> UnverifiedClaim {
        store
            .open_installed(name)
            .ok()
            .flatten()
            .and_then(|source| unverified_plugin_descriptor(&*source, limits).ok())
            .map_or_else(
                || UnverifiedClaim::PackName(name.to_string()),
                UnverifiedClaim::Formats,
            )
    }
}

struct LoadedPack {
    source: Box<dyn ByteSource>,
    pack: VerifiedPack,
}

struct InstalledPlugin {
    name: PackName,
    loaded: LoadedPack,
    descriptor: PluginDescriptor,
}

pub(crate) fn plugin_descriptor(
    pack: &VerifiedPack,
    source: &dyn ByteSource,
) -> Result<PluginDescriptor, PackError> {
    pack.manifest()
        .check_host(weavon::WEAVON_VERSION, None, false)?;
    let bytes = pack.read_file(source, PluginDescriptor::PATH, PluginDescriptor::MAX_BYTES)?;
    let descriptor = PluginDescriptor::parse(&bytes)?;
    descriptor.validate_against(pack.manifest())?;
    Ok(descriptor)
}

fn installed_plugins(dir: &Path) -> (Vec<InstalledPlugin>, Vec<Refusal>) {
    let (mut plugins, mut refusals) = (Vec::new(), Vec::new());
    match Installed::open(dir, |name| !ocr::is_reserved_name(name)) {
        Err(refusal) => refusals.push(refusal),
        Ok(None) => {}
        Ok(Some(installed)) => {
            for name in &installed.names {
                match installed.load_plugin(name) {
                    Ok(plugin) => plugins.push_all(plugin),
                    Err(error) => refusals.push(Refusal {
                        error: installed.refused(name, &error).into(),
                        claims: vec![UnverifiedClaim::of(
                            &installed.store,
                            name,
                            &installed.limits,
                        )],
                    }),
                }
            }
        }
    }
    (plugins, refusals)
}

pub(crate) fn plugin_formats() -> (Vec<String>, Vec<Error>) {
    let (plugins, refusals) = installed_plugins(&packs_dir());
    let mut formats: Vec<String> = plugins
        .iter()
        .flat_map(|plugin| plugin.descriptor.formats())
        .map(|format| format.name().to_owned())
        .collect_vec();
    formats.sort_cold();
    formats.dedup();
    let refused = refusals
        .into_iter()
        .map(|refusal| refusal.error)
        .collect_vec();
    (formats, refused)
}

/// Returns the name and the version of each plugin in `dir` that loads,
/// and the error of each plugin that does not.
pub(crate) fn installed_plugin_versions(dir: &Path) -> (Vec<(String, String)>, Vec<Error>) {
    let (plugins, refusals) = installed_plugins(dir);
    let versions = plugins
        .iter()
        .map(|plugin| {
            let manifest = plugin.loaded.pack.manifest();
            (manifest.name.as_str().to_owned(), manifest.version.clone())
        })
        .collect_vec();
    let refused = refusals
        .into_iter()
        .map(|refusal| refusal.error)
        .collect_vec();
    (versions, refused)
}

#[cfg(feature = "office-edit")]
pub(crate) fn generations() -> Vec<String> {
    let dir = packs_dir();
    let Ok(Some(installed)) = Installed::open(&dir, |_| true) else {
        return Vec::new();
    };
    let mut result = vec![installed.index.sequence.to_string()];
    for name in &installed.names {
        if let Some(entry) = installed
            .index
            .packs
            .iter()
            .find(|entry| entry.name == *name)
        {
            result.push(weavon_data::concat_slices(&[
                name.as_str(),
                "=",
                &entry.version,
                "@",
                &entry.sha256.to_string(),
            ]));
        }
    }
    result
}

pub(crate) enum Wanted<'a> {
    FormatSpec(&'a str),
    ExtensionsWithoutDot(&'a [String]),
}

impl Wanted<'_> {
    fn distance(&self, name: &str, extensions: &[String]) -> Option<usize> {
        match self {
            Wanted::FormatSpec(spec) => {
                let (head, changes) = spec.split_at_checked(name.len())?;
                let ends = changes.is_empty() || changes.starts_with(['+', '-']);
                (ends && head.eq_ignore_ascii_case(name)).then_some(changes.len())
            }
            Wanted::ExtensionsWithoutDot(wanted) => wanted.iter().position(|wanted| {
                extensions
                    .iter()
                    .any(|known| known.eq_ignore_ascii_case(wanted))
            }),
        }
    }

    fn nearest<'d>(&self, plugin: &'d PluginDescriptor) -> Option<(usize, &'d PluginFormat)> {
        plugin
            .formats()
            .iter()
            .filter_map(|format| {
                let distance = self.distance(format.name(), format.extensions())?;
                Some((distance, format))
            })
            .min_by_key(|(distance, _)| *distance)
    }

    fn is_claimed_by(&self, refusal: &Refusal) -> bool {
        refusal.claims.iter().any(|claim| match claim {
            UnverifiedClaim::Formats(descriptor) => self.nearest(descriptor).is_some(),
            UnverifiedClaim::PackName(name) => {
                self.distance(name, std::slice::from_ref(name)).is_some()
            }
        })
    }
}

pub(crate) struct Plugin {
    name: PackName,
    format: String,
    module: Vec<u8>,
}

impl Plugin {
    pub(crate) fn find(wanted: &Wanted<'_>) -> Result<(Option<Plugin>, Vec<String>)> {
        let (plugins, mut refusals) = installed_plugins(&packs_dir());
        let matches: Vec<_> = plugins
            .iter()
            .filter_map(|plugin| {
                let (distance, format) = wanted.nearest(&plugin.descriptor)?;
                Some((distance, plugin, format))
            })
            .collect_vec();
        let nearest = matches.iter().map(|(distance, ..)| *distance).min();
        let mut chosen = matches
            .iter()
            .filter(|(distance, ..)| Some(*distance) == nearest);
        let found = chosen.next();
        if found.is_none() {
            let claimed = refusals
                .iter()
                .position(|refusal| wanted.is_claimed_by(refusal));
            let stops = match wanted {
                Wanted::FormatSpec(_) if !refusals.is_empty() => Some(claimed.unwrap_or(0)),
                Wanted::FormatSpec(_) | Wanted::ExtensionsWithoutDot(_) => claimed,
            };
            if let Some(at) = stops {
                return Err(refusals.swap_remove(at).error);
            }
        }
        let mut warnings: Vec<String> = refusals
            .iter()
            .map(|refusal| refusal.error.to_string())
            .collect_vec();
        let Some((_, plugin, format)) = found else {
            return Ok((None, warnings));
        };
        warnings.push_all(chosen.map(|(_, other, _)| {
            say!(
                "The plugins {} and {} read the same input. Weavon uses {}. To use {}, remove {} with weavon setup plugin {} --undo.",
                plugin.name.as_str(),
                other.name.as_str(),
                plugin.name.as_str(),
                other.name.as_str(),
                plugin.name.as_str(),
                plugin.name.as_str()
            )
        }));
        let limit = PluginLimits::default().max_module_bytes;
        let LoadedPack { source, pack } = &plugin.loaded;
        let module = pack
            .read_file(&**source, format.module(), limit)
            .map_err(|error| failed(&format_args!("The plugin {}", plugin.name), &error))?;
        let plugin = Plugin {
            name: plugin.name.clone(),
            format: format.name().to_owned(),
            module,
        };
        Ok((Some(plugin), warnings))
    }

    pub(crate) fn format(&self) -> &str {
        &self.format
    }

    pub(crate) fn read(&self, source: &dyn ByteSource, context: &mut Context) -> Result<Pandoc> {
        let limits = plugin_limits(context);
        let json =
            run_plugin_with_context(&self.module, source, &limits, context).map_err(|error| {
                match error {
                    PluginError::Interrupted(error) => error,
                    error => failed(&format_args!("The plugin {}", self.name), &error).into(),
                }
            })?;
        let json = String::from_utf8(json).map_err(|_| {
            failed(
                &format_args!("The plugin {}", self.name),
                &cold!("the output is not UTF-8"),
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

/// A plugin parses the bytes of a file, and a filter gets a document that
/// Weavon parsed. So a plugin needs more fuel than a filter.
const PLUGIN_FUEL: u64 = 500_000_000;

fn plugin_limits(context: &Context) -> PluginLimits {
    let mut limits = PluginLimits::for_context(context);
    if !context.is_sandboxed() && !context.limits.is_restricted() {
        limits.max_fuel = PLUGIN_FUEL;
    }
    limits
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_official_root_key_is_valid() {
        for key in OFFICIAL_ROOT_KEYS {
            parse_root_keys(key).unwrap();
        }
    }

    #[test]
    fn a_malformed_explicit_root_does_not_select_another_key() {
        let key = weavon::pack::SigningKey::from_seed([7; 32])
            .public_key()
            .to_string();
        let trusted = [key.as_str()];
        assert!(configured_roots(None, &[]).is_err());
        assert!(configured_roots(None, &trusted).is_ok());
        assert!(configured_roots(Some(key.as_ref()), &[]).is_ok());
        for invalid in ["", "bad", &"0".repeat(64)] {
            assert!(configured_roots(Some(invalid.as_ref()), &trusted).is_err());
        }
    }
}

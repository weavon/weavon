//! The trust record of a project file (`weavon trust`).
//!
//! A record holds, for one `weavon.yaml`, the canonical path and the
//! SHA-256 of the raw bytes of the file, the SHA-256 of each local script
//! that the file names, and the SHA-256 of each Lua file in the folder of
//! the file and in the folder of each Lua script. A found project file
//! applies its settings that need trust only when its record holds its path
//! and each hash is equal at the time of the run.
//!
//! Each record is one file in the trust folder of the user.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use weavon::Host;
use weavon::config::{ProjectFile, ResolvedConfig, ScriptKind};
use weavon::shared::sha256_hex;

mod store;

pub use store::{Entry, Lookup, Record, RecordState, Store};

const MAX_SCRIPT_BYTES: usize = 64 << 20;

const MAX_LUA_SEARCH_FOLDERS: usize = 4096;

const MAX_LUA_FILES: usize = 1024;

/// A SHA-256 digest in lowercase hexadecimal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sha256(String);

impl Sha256 {
    /// Returns the digest of `bytes`.
    pub fn of(bytes: &[u8]) -> Sha256 {
        Sha256(sha256_hex(bytes))
    }

    fn parse(text: &str) -> Option<Sha256> {
        (text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')))
            .then(|| Sha256(text.to_owned()))
    }
}

#[derive(Debug)]
enum Root {
    Relative,
    /// A Windows path from the top of the current drive, such as `\a\b`.
    CurrentDrive,
    Absolute(String),
}

impl Root {
    fn text(&self) -> &str {
        match self {
            Root::Relative => "",
            Root::CurrentDrive => r"\",
            Root::Absolute(root) => root,
        }
    }
}

/// The rules of the paths of one operating system.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PathStyle {
    windows: bool,
    fold_case: bool,
}

impl PathStyle {
    /// Linux and the other Unix systems: `/` and letter case.
    pub const POSIX: PathStyle = PathStyle {
        windows: false,
        fold_case: false,
    };
    /// macOS: `/`, and a usual volume ignores letter case.
    pub const MACOS: PathStyle = PathStyle {
        windows: false,
        fold_case: true,
    };
    /// Windows: `\` and `/`, drive letters, and no letter case.
    pub const WINDOWS: PathStyle = PathStyle {
        windows: true,
        fold_case: true,
    };
    /// The style of this system.
    pub const HOST: PathStyle = if cfg!(windows) {
        PathStyle::WINDOWS
    } else if cfg!(target_os = "macos") {
        PathStyle::MACOS
    } else {
        PathStyle::POSIX
    };

    fn is_separator(self, c: char) -> bool {
        c == '/' || (self.windows && c == '\\')
    }

    fn separator(self) -> char {
        if self.windows { '\\' } else { '/' }
    }

    /// Returns the path without the Windows prefix `\\?\`, for a message:
    /// `\\?\C:\p` gives `C:\p`, and `\\?\UNC\server\share` gives
    /// `\\server\share`.
    pub fn plain(self, path: &str) -> String {
        if !self.windows {
            return path.to_owned();
        }
        if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
            return format!(r"\\{rest}");
        }
        path.strip_prefix(r"\\?\").unwrap_or(path).to_owned()
    }

    fn split(self, path: &str) -> (Root, Vec<String>) {
        let path = self.plain(path);
        let (root, rest) = if self.windows {
            let bytes = path.as_bytes();
            if path.starts_with(r"\\") || path.starts_with("//") {
                let mut parts = path[2..].splitn(3, |c: char| self.is_separator(c));
                let server = parts.next().unwrap_or_default();
                let share = parts.next().unwrap_or_default();
                (
                    Root::Absolute(format!(r"\\{server}\{share}")),
                    parts.next().unwrap_or_default().to_owned(),
                )
            } else if bytes.len() >= 2 && bytes[1] == b':' && bytes[0].is_ascii_alphabetic() {
                (Root::Absolute(path[..2].to_owned()), path[2..].to_owned())
            } else if path.starts_with(['\\', '/']) {
                (Root::CurrentDrive, path.clone())
            } else {
                (Root::Relative, path.clone())
            }
        } else if path.starts_with('/') {
            (Root::Absolute("/".to_owned()), path.clone())
        } else {
            (Root::Relative, path.clone())
        };
        let parts = rest
            .split(|c: char| self.is_separator(c))
            .filter(|part| !part.is_empty())
            .map(str::to_owned)
            .collect();
        (root, parts)
    }

    /// Returns the absolute form of `path` from the folder `cwd`, with each
    /// `.` and `..` part resolved by text.
    pub fn absolute(self, path: &str, cwd: &str) -> String {
        let (root, parts) = self.split(path);
        let (root, mut out) = match root {
            Root::Relative => self.split(cwd),
            Root::CurrentDrive => (self.split(cwd).0, Vec::new()),
            Root::Absolute(_) => (root, Vec::new()),
        };
        for part in parts {
            match part.as_str() {
                "." => {}
                ".." => {
                    out.pop();
                }
                _ => out.push(part),
            }
        }
        let separator = self.separator().to_string();
        let mut text = root.text().to_owned();
        if !text.ends_with(['/', '\\']) {
            text.push_str(&separator);
        }
        text.push_str(&out.join(&separator));
        text
    }

    /// Returns `path` from the folder `cwd` with each `.` and `..` part
    /// kept, as the system gets it. On Unix, the system resolves a `..`
    /// after the link before it, so `link/..` is the parent of the target of
    /// `link`.
    fn joined(self, path: &str, cwd: &str) -> String {
        match self.split(path).0 {
            Root::Absolute(_) => path.to_owned(),
            Root::Relative => {
                let cwd = cwd.trim_end_matches(|c: char| self.is_separator(c));
                format!("{cwd}{}{path}", self.separator())
            }
            Root::CurrentDrive => format!("{}{path}", self.split(cwd).0.text()),
        }
    }

    /// Returns `true` when the absolute path `path` is the folder `root` or
    /// is inside it.
    pub fn is_inside(self, path: &str, root: &str) -> bool {
        let same = |a: &str, b: &str| {
            if self.fold_case {
                a.eq_ignore_ascii_case(b)
            } else {
                a == b
            }
        };
        let (Root::Absolute(path_root), path_parts) = self.split(path) else {
            return false;
        };
        let (Root::Absolute(root_root), root_parts) = self.split(root) else {
            return false;
        };
        same(&path_root, &root_root)
            && path_parts.len() >= root_parts.len()
            && root_parts.iter().zip(&path_parts).all(|(a, b)| same(a, b))
    }

    fn parent(self, path: &str) -> (&str, &str) {
        match path.rfind(|c: char| self.is_separator(c)) {
            Some(0) => (&path[..1], &path[1..]),
            Some(at) => (&path[..at], &path[at + 1..]),
            None => (".", path),
        }
    }

    /// Returns `path` from the folder `cwd` when it is inside it, else the
    /// plain absolute path.
    pub fn shown(self, path: &str, cwd: &str) -> String {
        let absolute = self.absolute(path, cwd);
        let parts = self.split(&absolute).1;
        let cwd_parts = self.split(cwd).1;
        if self.is_inside(&absolute, cwd) && parts.len() > cwd_parts.len() {
            return parts[cwd_parts.len()..].join(&self.separator().to_string());
        }
        self.plain(&absolute)
    }
}

/// The data folders where the converter looks for a script: the user data
/// folder, then each folder of `PANDOC_DATA_DIRS`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct DataFolders {
    /// The user data folder.
    pub user: String,
    /// The folders of `PANDOC_DATA_DIRS`.
    pub extra: Vec<String>,
}

struct ReadScript {
    setting: String,
    kind: ScriptKind,
    file: String,
    canonical: String,
    bytes: Vec<u8>,
}

#[derive(Default)]
struct FoundScripts {
    read: Vec<ReadScript>,
    outside_on_path: Vec<(String, String)>,
}

/// A program that a bare name gives and that no file gives is on the
/// `PATH`, which the `--filter` option of the Pandoc manual sets for a JSON
/// filter.
fn read_scripts(
    config: &ResolvedConfig,
    folders: &DataFolders,
    project: &str,
    host: &mut dyn Host,
) -> Result<FoundScripts, String> {
    let style = PathStyle::HOST;
    let trusted = config.clone().split().1;
    let mut out = FoundScripts::default();
    for script in trusted.local_scripts() {
        let found = crate::filter::locate_script(
            script.kind,
            script.path,
            &folders.user,
            &folders.extra,
            host,
        );
        let file = match found {
            Some(file) => file,
            None if script.kind.searches_path(script.path) => {
                let Some(file) = crate::filter::find_on_path(script.path, host) else {
                    continue;
                };
                let inside = host
                    .canonical_path(&file)
                    .is_ok_and(|canonical| style.is_inside(canonical.as_str(), project));
                if !inside {
                    out.outside_on_path.push((script.path.to_owned(), file));
                    continue;
                }
                file
            }
            None if script.kind == ScriptKind::JsonFilter => continue,
            None => return Err(format!("{} does not exist", script.path)),
        };
        let bytes = host
            .read_regular_file(&file, Some(MAX_SCRIPT_BYTES))
            .map_err(|error| format!("cannot read {file}: {error}"))?;
        let canonical = host
            .canonical_path(&file)
            .map_err(|error| format!("cannot read {file}: {error}"))?
            .as_str()
            .to_owned();
        out.read.push(ReadScript {
            setting: script.path.to_owned(),
            kind: script.kind,
            file,
            canonical,
            bytes,
        });
    }
    Ok(out)
}

/// The Lua scripts of a trusted project file and the guard of their code
/// loaders. The converter runs the bytes that the check hashed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustedScripts {
    lua: BTreeMap<String, LuaScript>,
    programs: BTreeMap<String, Program>,
    guard: LuaGuard,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Program {
    NotFound,
    Hashed(Sha256),
    OutsideOnPath(String),
}

/// A Lua script that the check read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LuaScript {
    /// The file that the converter would find.
    pub file: String,
    /// The bytes that the check hashed.
    pub bytes: Arc<[u8]>,
}

impl TrustedScripts {
    /// Returns the checked script for the path that a setting gives.
    pub fn lua_script(&self, setting: &str) -> Option<&LuaScript> {
        self.lua.get(setting)
    }

    /// Returns the guard of the code loaders.
    pub fn guard(&self) -> &LuaGuard {
        &self.guard
    }

    /// Checks the program `file` of a setting directly before it starts. A
    /// program that the check hashed must still have the same bytes.
    pub fn check_start(
        &self,
        setting: &str,
        file: &str,
        host: &mut dyn Host,
    ) -> Result<(), String> {
        let not_recorded = || {
            format!(
                "{file} is not a script that 'weavon trust' recorded. Run 'weavon trust' to record it."
            )
        };
        match self.programs.get(setting) {
            None => Ok(()),
            Some(Program::NotFound) => Err(not_recorded()),
            Some(Program::OutsideOnPath(found)) if found == file => Ok(()),
            Some(Program::OutsideOnPath(_)) => Err(not_recorded()),
            Some(Program::Hashed(digest)) => {
                let same = host
                    .read_regular_file(file, Some(MAX_SCRIPT_BYTES))
                    .is_ok_and(|bytes| Sha256::of(&bytes) == *digest);
                if same {
                    Ok(())
                } else {
                    Err(format!(
                        "{file} changed after 'weavon trust'. Run 'weavon trust' to trust the new version."
                    ))
                }
            }
        }
    }
}

/// What the guard tells a code loader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GuardDecision {
    /// The file is outside each guarded folder.
    Outside,
    /// The loader runs these bytes.
    Load(Vec<u8>),
    /// The loader stops with this message.
    Refuse(String),
}

/// The guard of the code loaders of a trusted script. In each guarded
/// folder, a loader runs a Lua file only when the record holds its hash.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LuaGuard {
    roots: Vec<String>,
    files: BTreeMap<String, Sha256>,
    identity: [u8; 32],
}

impl LuaGuard {
    /// Returns the identity of the rule: the digest of the record.
    pub fn identity(&self) -> [u8; 32] {
        self.identity
    }

    /// Returns `true` when the file that the system opens for `path` is in
    /// a guarded folder, by the path that the links of its folder give, or
    /// by the path that its own link gives. A working folder that cannot be
    /// read counts as guarded.
    pub fn guards(&self, path: &str, host: &mut dyn Host) -> bool {
        let style = PathStyle::HOST;
        let Some(opened) = opened_path(path, host) else {
            return true;
        };
        let (folder, name) = style.parent(&opened);
        let in_folder = match name {
            "" | "." | ".." => None,
            _ => host
                .canonical_path(folder)
                .ok()
                .map(|folder| format!("{}{}{name}", folder.as_str(), style.separator())),
        };
        let target = host
            .canonical_path(&opened)
            .ok()
            .map(|path| path.as_str().to_owned());
        let paths = [in_folder, target];
        self.roots.iter().any(|root| {
            paths
                .iter()
                .flatten()
                .any(|path| style.is_inside(path, root))
        })
    }

    /// Decides what a code loader does with the Lua file `path`.
    pub fn load(&self, path: &str, host: &mut dyn Host) -> GuardDecision {
        if !self.guards(path, host) {
            return GuardDecision::Outside;
        }
        let Some(opened) = opened_path(path, host) else {
            return GuardDecision::Refuse(format!(
                "cannot check {path}, because the working folder cannot be read"
            ));
        };
        let bytes = match host.read_regular_file(&opened, Some(MAX_SCRIPT_BYTES)) {
            Ok(bytes) => bytes,
            Err(error) => return GuardDecision::Refuse(format!("cannot open {path}: {error}")),
        };
        let recorded = host
            .canonical_path(&opened)
            .ok()
            .and_then(|key| self.files.get(key.as_str()));
        match recorded {
            Some(digest) if *digest == Sha256::of(&bytes) => GuardDecision::Load(bytes),
            Some(_) => GuardDecision::Refuse(format!(
                "{path} changed after 'weavon trust'. Check the change, then run 'weavon trust'."
            )),
            None => GuardDecision::Refuse(format!(
                "{path} is in the folder of a trusted weavon.yaml, and 'weavon trust' did not record it. Check the file, then run 'weavon trust'."
            )),
        }
    }
}

fn opened_path(path: &str, host: &mut dyn Host) -> Option<String> {
    let cwd = host.working_directory().ok()?;
    Some(PathStyle::HOST.joined(path, cwd.as_str()))
}

/// Returns the path of a project file in a trust record. A link named
/// `weavon.yaml` gets the canonical path of its own folder and its own
/// name, because its relative paths start in that folder. Each other file
/// gets its canonical path.
///
/// # Errors
///
/// A folder that cannot be read gives the error of the system.
pub fn config_identity(path: &str, host: &mut dyn Host) -> std::io::Result<String> {
    let style = PathStyle::HOST;
    if !matches!(
        host.path_kind(path, false),
        Ok(weavon::PathKind::SymbolicLink)
    ) {
        return host
            .canonical_path(path)
            .map(|path| path.as_str().to_owned());
    }
    let absolute = style.absolute(path, host.working_directory()?.as_str());
    let (folder, name) = style.parent(&absolute);
    let folder = host.canonical_path(folder)?;
    let folder = folder
        .as_str()
        .trim_end_matches(|c: char| style.is_separator(c));
    Ok(format!("{folder}{}{name}", style.separator()))
}

/// Why a found project file does not get trust from its record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Refusal {
    /// The trust folder has no record of the file.
    NoRecord,
    /// A file differs from its record, or a script cannot be read. The text
    /// names the file.
    Changed(String),
}

/// Checks a found project file against its trust record. `config` is the
/// result of the parse of `file.bytes`, with the selected profile.
pub fn check(
    file: &ProjectFile,
    config: &ResolvedConfig,
    folders: &DataFolders,
    host: &mut dyn Host,
) -> Result<Arc<TrustedScripts>, Refusal> {
    let style = PathStyle::HOST;
    let store = Store::open(host).map_err(|_| Refusal::NoRecord)?;
    let canonical = config_identity(&file.path, host).map_err(|_| Refusal::NoRecord)?;
    let record = match store.get(&canonical) {
        Lookup::Found(record) => record,
        Lookup::Missing => return Err(Refusal::NoRecord),
        Lookup::Ignored(message) => {
            super::config::warn(&message);
            return Err(Refusal::NoRecord);
        }
    };
    let cwd = host
        .working_directory()
        .map(|cwd| cwd.as_str().to_owned())
        .unwrap_or_default();
    let shown = |path: &str| style.shown(path, &cwd);
    if record.config.sha256 != Sha256::of(&file.bytes) {
        return Err(Refusal::Changed(format!(
            "{} changed after 'weavon trust'",
            shown(&file.path)
        )));
    }
    let project = style.parent(&canonical).0.to_owned();
    let found = read_scripts(config, folders, &project, host).map_err(Refusal::Changed)?;
    let mut lua = BTreeMap::new();
    let mut programs: BTreeMap<String, Program> = config
        .clone()
        .split()
        .1
        .local_scripts()
        .iter()
        .filter(|script| {
            script.kind == ScriptKind::JsonFilter && !script.kind.searches_path(script.path)
        })
        .map(|script| (script.path.to_owned(), Program::NotFound))
        .collect();
    programs.extend(
        found
            .outside_on_path
            .into_iter()
            .map(|(setting, file)| (setting, Program::OutsideOnPath(file))),
    );
    let scripts = found.read;
    let mut roots = vec![
        style.absolute(style.parent(&file.path).0, &cwd),
        style.parent(&canonical).0.to_owned(),
    ];
    for script in scripts {
        let digest = Sha256::of(&script.bytes);
        let entry = record
            .scripts
            .iter()
            .find(|entry| entry.path == script.canonical);
        match entry {
            Some(entry) if entry.sha256 == digest => {}
            Some(_) => {
                return Err(Refusal::Changed(format!(
                    "{} changed after 'weavon trust'",
                    shown(&script.file)
                )));
            }
            None => {
                return Err(Refusal::Changed(format!(
                    "{} is not a script that 'weavon trust' recorded",
                    shown(&script.file)
                )));
            }
        }
        if !script.kind.is_lua() {
            programs.insert(script.setting, Program::Hashed(digest));
        } else {
            roots.push(style.absolute(style.parent(&script.file).0, &cwd));
            roots.push(style.parent(&script.canonical).0.to_owned());
            lua.insert(
                script.setting,
                LuaScript {
                    file: script.file,
                    bytes: script.bytes.into(),
                },
            );
        }
    }
    let files = record
        .lua
        .iter()
        .map(|entry| (entry.path.clone(), entry.sha256.clone()))
        .collect();
    let identity = weavon::shared::sha256(record.to_text().as_bytes());
    Ok(Arc::new(TrustedScripts {
        lua,
        programs,
        guard: LuaGuard {
            roots,
            files,
            identity,
        },
    }))
}

/// What `weavon trust` recorded for one project file.
#[derive(Debug, Clone)]
pub struct Recorded {
    /// The record.
    pub record: Record,
    /// The file of each script, as the converter finds it.
    pub scripts: Vec<String>,
    /// The settings that need trust and that the file or a profile sets.
    pub keys: Vec<&'static str>,
    /// `true` when the search for Lua files stopped at a limit.
    pub stopped: bool,
}

/// Makes the trust record of a project file: the file, the scripts of the
/// file and of each profile, and the Lua files of the guarded folders. A
/// record with no Lua script has no Lua file. The search does not follow a
/// link to a folder.
///
/// # Errors
///
/// A file that does not parse, or a script that cannot be read, gives an
/// error message.
pub fn record(
    file: &ProjectFile,
    folders: &DataFolders,
    host: &mut dyn Host,
) -> Result<Recorded, String> {
    let style = PathStyle::HOST;
    let config_path = config_identity(&file.path, host)
        .map_err(|error| format!("cannot read {}: {error}", file.path))?;
    let top = file.parse(None, host).map_err(|error| error.to_string())?;
    let mut configs = Vec::with_capacity(top.available_profiles.len() + 1);
    for profile in &top.available_profiles {
        configs.push(
            file.parse(Some(profile.as_str()), host)
                .map_err(|error| error.to_string())?,
        );
    }
    configs.insert(0, top);
    let mut keys: Vec<&'static str> = Vec::new();
    let mut scripts: Vec<ReadScript> = Vec::new();
    for config in &configs {
        for key in config.clone().split().1.skipped_keys() {
            if !keys.contains(&key) {
                keys.push(key);
            }
        }
        let project = style.parent(&config_path).0;
        for script in read_scripts(config, folders, project, host)?.read {
            if !scripts
                .iter()
                .any(|seen| seen.canonical == script.canonical)
            {
                scripts.push(script);
            }
        }
    }
    let lua_folders: Vec<String> = scripts
        .iter()
        .filter(|script| script.kind.is_lua())
        .map(|script| style.parent(&script.canonical).0.to_owned())
        .collect();
    let roots = if lua_folders.is_empty() {
        Vec::new()
    } else {
        std::iter::once(style.parent(&config_path).0.to_owned())
            .chain(lua_folders)
            .collect()
    };
    let lua = lua_files(&roots, host);
    let paths = std::iter::once(&config_path)
        .chain(scripts.iter().map(|script| &script.canonical))
        .chain(lua.files.iter().map(|entry| &entry.path));
    for path in paths {
        if path.contains(['\n', '\r']) {
            return Err(format!(
                "cannot record {path:?}, because its path has a line break"
            ));
        }
    }
    Ok(Recorded {
        record: Record {
            config: Entry {
                path: config_path,
                sha256: Sha256::of(&file.bytes),
            },
            scripts: scripts
                .iter()
                .map(|script| Entry {
                    path: script.canonical.clone(),
                    sha256: Sha256::of(&script.bytes),
                })
                .collect(),
            lua: lua.files,
        },
        scripts: scripts.into_iter().map(|script| script.file).collect(),
        keys,
        stopped: lua.stopped,
    })
}

/// Reads the project file `path`, makes its record and writes it to the
/// trust folder.
///
/// # Errors
///
/// A file that cannot be read or parsed, a script that cannot be read, and
/// a trust folder that cannot be written give an error message.
pub fn trust_file(path: &str, host: &mut dyn Host) -> Result<Recorded, String> {
    let file = ProjectFile::read(path, host).map_err(|error| error.to_string())?;
    let folders = DataFolders {
        user: crate::default_user_data_dir(),
        extra: crate::pandoc_data_dirs(),
    };
    let recorded = record(&file, &folders, host)?;
    Store::open(host)?.put(&recorded.record, host)?;
    Ok(recorded)
}

struct LuaFiles {
    files: Vec<Entry>,
    stopped: bool,
}

fn lua_files(roots: &[String], host: &mut dyn Host) -> LuaFiles {
    let style = PathStyle::HOST;
    let mut visited = BTreeSet::new();
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let mut pending: Vec<String> = roots.to_vec();
    let mut stopped = false;
    'search: while let Some(folder) = pending.pop() {
        if !visited.insert(folder.clone()) {
            continue;
        }
        if visited.len() > MAX_LUA_SEARCH_FOLDERS {
            stopped = true;
            break;
        }
        let Ok(mut names) = host.list_directory(&folder) else {
            continue;
        };
        names.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        for name in names.iter().rev() {
            let name = name.as_str();
            if name == ".git" {
                continue;
            }
            let path = format!("{folder}{}{name}", style.separator());
            let Ok(canonical) = host.canonical_path(&path) else {
                continue;
            };
            let canonical = canonical.as_str().to_owned();
            if matches!(
                host.path_kind(&path, false),
                Ok(weavon::PathKind::Directory)
            ) {
                pending.push(canonical);
                continue;
            }
            match host.path_kind(&path, true) {
                Ok(weavon::PathKind::File)
                    if name.ends_with(".lua") && seen.insert(canonical.clone()) =>
                {
                    if out.len() == MAX_LUA_FILES {
                        stopped = true;
                        break 'search;
                    }
                    if let Ok(bytes) = host.read_regular_file(&path, Some(MAX_SCRIPT_BYTES)) {
                        out.push(Entry {
                            path: canonical,
                            sha256: Sha256::of(&bytes),
                        });
                    }
                }
                _ => {}
            }
        }
    }
    out.sort_by(|a, b| a.path.cmp(&b.path));
    LuaFiles {
        files: out,
        stopped,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn digest(byte: char) -> Sha256 {
        Sha256(byte.to_string().repeat(64))
    }

    fn sample() -> Record {
        Record {
            config: Entry {
                path: "/p/weavon.yaml".to_owned(),
                sha256: digest('a'),
            },
            scripts: vec![Entry {
                path: "/p/a b/f.lua".to_owned(),
                sha256: digest('b'),
            }],
            lua: vec![Entry {
                path: "/p/lib/u.lua".to_owned(),
                sha256: digest('c'),
            }],
        }
    }

    #[test]
    fn a_record_reads_back_the_text_that_it_writes() {
        let record = sample();
        let text = record.to_text();
        assert!(text.starts_with("weavon-trust 1\nconfig aaaa"));
        assert_eq!(Record::parse(text.as_bytes()), Some(record));
    }

    #[test]
    fn a_damaged_record_is_no_record() {
        let text = sample().to_text();
        let damaged = [
            String::new(),
            text.replacen("weavon-trust 1", "weavon-trust 2", 1),
            text.replacen("config", "script", 1),
            text.replacen(&"a".repeat(64), &"A".repeat(64), 1),
            text[..text.len() - 1].to_owned(),
            text[..text.len() / 2].to_owned(),
            text.replacen("lua ", "lua", 1),
            format!("{text}script {} /p/late.lua\n", "d".repeat(64)),
        ];
        for text in damaged {
            assert_eq!(Record::parse(text.as_bytes()), None, "{text:?}");
        }
    }

    #[test]
    fn windows_paths_have_one_form_for_each_file() {
        let style = PathStyle::WINDOWS;
        assert_eq!(style.plain(r"\\?\C:\Users\me\p"), r"C:\Users\me\p");
        assert_eq!(style.plain(r"\\?\UNC\server\share\p"), r"\\server\share\p");
        assert_eq!(style.absolute(r"lib\u.lua", r"C:\p"), r"C:\p\lib\u.lua");
        assert_eq!(style.absolute("../q/./u.lua", r"C:\p\sub"), r"C:\p\q\u.lua");
        assert_eq!(style.absolute(r"\x.lua", r"D:\p"), r"D:\x.lua");
        assert!(style.is_inside(r"c:\P\lib\U.lua", r"\\?\C:\p"));
        assert!(style.is_inside(r"C:/p/lib/u.lua", r"C:\p"));
        assert!(style.is_inside(r"\\server\share\p\u.lua", r"\\?\UNC\server\share\p"));
        assert!(!style.is_inside(r"D:\p\u.lua", r"C:\p"));
        assert!(!style.is_inside(r"C:\pq\u.lua", r"C:\p"));
        assert!(!style.is_inside(r"lib\u.lua", r"C:\p"));
    }

    #[test]
    fn posix_paths_keep_letter_case_and_macos_paths_do_not() {
        assert!(!PathStyle::POSIX.is_inside("/P/u.lua", "/p"));
        assert!(PathStyle::MACOS.is_inside("/P/u.lua", "/p"));
        assert!(PathStyle::POSIX.is_inside("/p", "/p"));
        assert!(!PathStyle::POSIX.is_inside("/pq/u.lua", "/p"));
        assert_eq!(
            PathStyle::POSIX.absolute("../x/./u.lua", "/p/sub"),
            "/p/x/u.lua"
        );
        assert_eq!(PathStyle::POSIX.shown("/p/sub/u.lua", "/p"), "sub/u.lua");
        assert_eq!(PathStyle::POSIX.shown("/q/u.lua", "/p"), "/q/u.lua");
        assert_eq!(PathStyle::POSIX.parent("/u.lua"), ("/", "u.lua"));
        assert_eq!(PathStyle::POSIX.parent("u.lua"), (".", "u.lua"));
    }
}

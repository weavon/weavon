//! The trust records on the disk: their text form, their folder, and the
//! permissions that keep other users from changing them.

use weavon::Host;
use weavon::config::ProjectFile;
use weavon::shared::sha256_hex;

use super::{MAX_SCRIPT_BYTES, Sha256};

const HEADER: &str = "weavon-trust 1";

const MAX_RECORD_BYTES: usize = 1 << 20;

const EXTENSION: &str = ".trust";

/// One file of a record: its canonical path and the digest of its bytes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// The canonical path.
    pub path: String,
    /// The digest of the bytes.
    pub sha256: Sha256,
}

/// The trust record of one project file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    /// The project file.
    pub config: Entry,
    /// Each local script that the file or a profile of the file names.
    pub scripts: Vec<Entry>,
    /// Each Lua file that the code loaders of a script can reach in a
    /// guarded folder.
    pub lua: Vec<Entry>,
}

/// A record compared with the files on the disk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecordState {
    /// Each file has the recorded bytes.
    Same,
    /// The project file, a script or a Lua file differs from the record, or
    /// a script or a Lua file cannot be read.
    Changed,
    /// The project file cannot be read.
    Missing,
}

impl Record {
    /// Compares each file of the record with the file on the disk.
    pub fn state(&self, host: &mut dyn Host) -> RecordState {
        let Ok(file) = ProjectFile::read(&self.config.path, host) else {
            return RecordState::Missing;
        };
        let same = |entry: &Entry, host: &mut dyn Host| {
            host.read_regular_file(&entry.path, Some(MAX_SCRIPT_BYTES))
                .is_ok_and(|bytes| Sha256::of(&bytes) == entry.sha256)
        };
        let unchanged = Sha256::of(&file.bytes) == self.config.sha256
            && self
                .scripts
                .iter()
                .chain(&self.lua)
                .all(|entry| same(entry, host));
        if unchanged {
            RecordState::Same
        } else {
            RecordState::Changed
        }
    }

    pub(super) fn to_text(&self) -> String {
        let mut text = format!("{HEADER}\n");
        let lines = std::iter::once(("config", &self.config))
            .chain(self.scripts.iter().map(|entry| ("script", entry)))
            .chain(self.lua.iter().map(|entry| ("lua", entry)));
        for (word, entry) in lines {
            text.push_str(&format!("{word} {} {}\n", entry.sha256.0, entry.path));
        }
        text
    }

    pub(super) fn parse(bytes: &[u8]) -> Option<Record> {
        let text = std::str::from_utf8(bytes).ok()?;
        let mut lines = text.strip_suffix('\n')?.split('\n');
        if lines.next()? != HEADER {
            return None;
        }
        let ("config", config) = parse_line(lines.next()?)? else {
            return None;
        };
        let mut scripts = Vec::new();
        let mut lua = Vec::new();
        for line in lines {
            match parse_line(line)? {
                ("script", entry) if lua.is_empty() => scripts.push(entry),
                ("lua", entry) => lua.push(entry),
                _ => return None,
            }
        }
        Some(Record {
            config,
            scripts,
            lua,
        })
    }
}

fn parse_line(line: &str) -> Option<(&str, Entry)> {
    let (word, rest) = line.split_once(' ')?;
    let (digest, path) = rest.split_once(' ')?;
    (!path.is_empty()).then_some(())?;
    Some((
        word,
        Entry {
            path: path.to_owned(),
            sha256: Sha256::parse(digest)?,
        },
    ))
}

/// The trust folder of the user: `$XDG_STATE_HOME/weavon/trust`, else
/// `$HOME/.local/state/weavon/trust`, and `%LOCALAPPDATA%\weavon\trust` on
/// Windows.
#[derive(Debug, Clone)]
pub struct Store {
    dir: String,
}

/// The result of a look for the record of one project file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Lookup {
    /// The trust folder has no record of the file.
    Missing,
    /// The record file is damaged, or other users can change it. The text
    /// tells why Weavon ignores it.
    Ignored(String),
    /// The record of the file.
    Found(Record),
}

impl Store {
    /// Finds the trust folder.
    ///
    /// # Errors
    ///
    /// An error names the variable to set when the environment has no
    /// home folder.
    pub fn open(host: &mut dyn Host) -> Result<Store, String> {
        let mut variable = |name: &str| {
            host.environment_variable(name)
                .map(|value| value.as_str().to_owned())
                .filter(|value| !value.is_empty())
        };
        let dir = if cfg!(windows) {
            variable("LOCALAPPDATA").map(|dir| format!("{dir}\\weavon\\trust"))
        } else {
            variable("XDG_STATE_HOME")
                .filter(|dir| dir.starts_with('/'))
                .map(|dir| format!("{}/weavon/trust", dir.trim_end_matches('/')))
                .or_else(|| {
                    variable("HOME").map(|home| {
                        format!("{}/.local/state/weavon/trust", home.trim_end_matches('/'))
                    })
                })
        };
        dir.map(|dir| Store { dir }).ok_or_else(|| {
            let name = if cfg!(windows) {
                "LOCALAPPDATA"
            } else {
                "HOME"
            };
            format!("Weavon cannot find the folder for trust records. Set {name}.")
        })
    }

    /// Returns the trust folder.
    pub fn dir(&self) -> &str {
        &self.dir
    }

    fn file(&self, config: &str) -> String {
        let separator = if cfg!(windows) { '\\' } else { '/' };
        format!("{}{separator}{}", self.dir, record_name(config))
    }

    /// Returns the record of the project file with the canonical path
    /// `config`.
    pub fn get(&self, config: &str) -> Lookup {
        let file = self.file(config);
        match self.read(&record_name(config)) {
            Ok(record) if record.config.path == config => Lookup::Found(record),
            Ok(_) => Lookup::Ignored(damaged(&file)),
            Err(Unread::Missing) => Lookup::Missing,
            Err(Unread::Ignored(message)) => Lookup::Ignored(message),
        }
    }

    fn read(&self, name: &str) -> Result<Record, Unread> {
        let separator = if cfg!(windows) { '\\' } else { '/' };
        let file = format!("{}{separator}{name}", self.dir);
        let not_safe = |what: &str, path: &str, reason: &str| {
            Unread::Ignored(format!(
                "the trust {what} {path} is not safe, because {reason}, so Weavon ignores the record. Run 'weavon trust' to write it again."
            ))
        };
        let folder = owner_only::open_folder(&self.dir).map_err(|_| Unread::Missing)?;
        let opened = owner_only::open(&folder, name).map_err(|_| Unread::Missing)?;
        #[cfg(unix)]
        if let Some(reason) = owner_only::folder_exposure(&folder) {
            return Err(not_safe("folder", &self.dir, reason));
        }
        let bytes = owner_only::read(opened).map_err(|reason| not_safe("record", &file, reason))?;
        Record::parse(&bytes).ok_or_else(|| Unread::Ignored(damaged(&file)))
    }

    /// Writes a record and returns the path of its file. A reader never sees
    /// a part of a record.
    ///
    /// # Errors
    ///
    /// A folder or a file that cannot be written gives an error message.
    pub fn put(&self, record: &Record, host: &mut dyn Host) -> Result<String, String> {
        let file = self.file(&record.config.path);
        let failed = |error: std::io::Error| format!("cannot write {file}: {error}");
        owner_only::create_folder(&self.dir, host).map_err(failed)?;
        #[cfg(unix)]
        if let Some(reason) = owner_only::open_folder(&self.dir)
            .map_or(Some(owner_only::UNREAD), |folder| {
                owner_only::folder_exposure(&folder)
            })
        {
            return Err(format!("cannot write {file}, because {reason}"));
        }
        let suffix: String = host
            .random_bytes(8)
            .iter()
            .map(|byte| format!("{byte:02x}"))
            .collect();
        let temporary = format!("{file}.{suffix}.tmp");
        owner_only::write_file(&temporary, record.to_text().as_bytes(), host).map_err(failed)?;
        if let Err(error) = host.rename(&temporary, &file) {
            let _ = host.remove_file(&temporary);
            return Err(failed(error));
        }
        Ok(file)
    }

    /// Removes the record of the project file with the canonical path
    /// `config`. Returns `false` when no record exists.
    ///
    /// # Errors
    ///
    /// A record file that cannot be removed gives an error message.
    pub fn remove(&self, config: &str, host: &mut dyn Host) -> Result<bool, String> {
        let file = self.file(config);
        if host
            .read_regular_file(&file, Some(MAX_RECORD_BYTES))
            .is_err()
        {
            return Ok(false);
        }
        host.remove_file(&file)
            .map(|()| true)
            .map_err(|error| format!("cannot remove {file}: {error}"))
    }

    /// Returns each record, by the path of the project file. A record file
    /// that Weavon ignores gives the reason and no record.
    pub fn all(&self, host: &mut dyn Host) -> Vec<Result<Record, String>> {
        let separator = if cfg!(windows) { '\\' } else { '/' };
        let mut names = host.list_directory(&self.dir).unwrap_or_default();
        names.sort_by(|a, b| a.as_str().cmp(b.as_str()));
        let mut records: Vec<Result<Record, String>> = names
            .iter()
            .filter(|name| name.as_str().ends_with(EXTENSION))
            .map(|name| {
                let file = format!("{}{separator}{}", self.dir, name.as_str());
                self.read(name.as_str()).map_err(|unread| match unread {
                    Unread::Missing => damaged(&file),
                    Unread::Ignored(message) => message,
                })
            })
            .collect();
        records.sort_by(|a, b| match (a, b) {
            (Ok(a), Ok(b)) => a.config.path.cmp(&b.config.path),
            (Ok(_), Err(_)) => std::cmp::Ordering::Less,
            (Err(_), Ok(_)) => std::cmp::Ordering::Greater,
            (Err(a), Err(b)) => a.cmp(b),
        });
        records
    }
}

fn record_name(config: &str) -> String {
    format!("{}{EXTENSION}", sha256_hex(config.as_bytes()))
}

fn damaged(file: &str) -> String {
    format!(
        "the trust record {file} is damaged, so Weavon ignores it. Run 'weavon trust' to write it again."
    )
}

enum Unread {
    Missing,
    Ignored(String),
}

mod owner_only {
    use std::io::Read;

    use weavon::Host;

    use super::MAX_RECORD_BYTES;

    #[cfg(unix)]
    pub(super) const UNREAD: &str = "Weavon cannot read its owner and mode";

    #[cfg(unix)]
    pub(super) struct Folder(std::fs::File);

    #[cfg(not(unix))]
    pub(super) struct Folder(String);

    #[cfg(unix)]
    pub(super) fn open_folder(dir: &str) -> std::io::Result<Folder> {
        let folder = std::fs::File::open(dir)?;
        if folder.metadata()?.is_dir() {
            Ok(Folder(folder))
        } else {
            Err(std::io::ErrorKind::NotADirectory.into())
        }
    }

    #[cfg(not(unix))]
    pub(super) fn open_folder(dir: &str) -> std::io::Result<Folder> {
        Ok(Folder(dir.to_owned()))
    }

    #[cfg(unix)]
    pub(super) fn open(folder: &Folder, name: &str) -> std::io::Result<std::fs::File> {
        use nix::fcntl::OFlag;
        let flags = OFlag::O_RDONLY | OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK | OFlag::O_CLOEXEC;
        let file = std::fs::File::from(nix::fcntl::openat(
            &folder.0,
            name,
            flags,
            nix::sys::stat::Mode::empty(),
        )?);
        if file.metadata()?.is_file() {
            Ok(file)
        } else {
            Err(std::io::ErrorKind::InvalidInput.into())
        }
    }

    #[cfg(not(unix))]
    pub(super) fn open(folder: &Folder, name: &str) -> std::io::Result<std::fs::File> {
        weavon::open_regular_nofollow(&std::path::Path::new(&folder.0).join(name))
    }

    pub(super) fn read(file: std::fs::File) -> Result<Vec<u8>, &'static str> {
        #[cfg(unix)]
        {
            let meta = file.metadata().map_err(|_| UNREAD)?;
            if let Some(reason) = exposure(&meta) {
                return Err(reason);
            }
        }
        let mut bytes = Vec::new();
        let limit = u64::try_from(MAX_RECORD_BYTES).unwrap_or(u64::MAX);
        file.take(limit)
            .read_to_end(&mut bytes)
            .map_err(|_| "Weavon cannot read it")?;
        Ok(bytes)
    }

    #[cfg(unix)]
    pub(super) fn folder_exposure(folder: &Folder) -> Option<&'static str> {
        match folder.0.metadata() {
            Ok(meta) => exposure(&meta),
            Err(_) => Some(UNREAD),
        }
    }

    #[cfg(unix)]
    fn exposure(meta: &std::fs::Metadata) -> Option<&'static str> {
        use std::os::unix::fs::MetadataExt;
        if meta.uid() != nix::unistd::geteuid().as_raw() {
            Some("another user owns it")
        } else if meta.mode() & 0o022 != 0 {
            Some("other users can write it")
        } else {
            None
        }
    }

    #[cfg(unix)]
    pub(super) fn create_folder(dir: &str, _host: &mut dyn Host) -> std::io::Result<()> {
        use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
        std::fs::DirBuilder::new()
            .recursive(true)
            .mode(0o700)
            .create(dir)?;
        std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))
    }

    #[cfg(not(unix))]
    pub(super) fn create_folder(dir: &str, host: &mut dyn Host) -> std::io::Result<()> {
        host.create_directory(dir, true)
    }

    #[cfg(unix)]
    pub(super) fn write_file(
        path: &str,
        bytes: &[u8],
        _host: &mut dyn Host,
    ) -> std::io::Result<()> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)?
            .write_all(bytes)
    }

    #[cfg(not(unix))]
    pub(super) fn write_file(path: &str, bytes: &[u8], host: &mut dyn Host) -> std::io::Result<()> {
        host.write_file(path, bytes)
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn the_folder_check_and_the_record_read_use_the_same_open_folder() {
        let dir = std::env::temp_dir().join(format!("weavon-trust-folder-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let trust = dir.join("trust");
        std::fs::create_dir_all(&trust).expect("the folder is made");
        std::fs::set_permissions(&trust, std::fs::Permissions::from_mode(0o700))
            .expect("the mode is set");
        std::fs::write(trust.join("a.trust"), "OPEN-FOLDER").expect("the file is written");
        let folder =
            super::owner_only::open_folder(&trust.to_string_lossy()).expect("the folder opens");
        std::fs::rename(&trust, dir.join("old")).expect("the folder moves");
        std::fs::create_dir_all(&trust).expect("the folder is made");
        std::fs::set_permissions(&trust, std::fs::Permissions::from_mode(0o777))
            .expect("the mode is set");
        std::fs::write(trust.join("a.trust"), "REPLACEMENT").expect("the file is written");
        let exposure = super::owner_only::folder_exposure(&folder);
        let read = super::owner_only::open(&folder, "a.trust")
            .map_err(|_| "no file")
            .and_then(super::owner_only::read);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(exposure, None);
        assert_eq!(read, Ok(b"OPEN-FOLDER".to_vec()));
    }

    #[test]
    fn the_check_and_the_read_use_the_same_open_record_file() {
        let dir = std::env::temp_dir().join(format!("weavon-trust-store-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("the folder is made");
        let record = dir.join("record.trust");
        let replacement = dir.join("replacement.trust");
        std::fs::write(&record, "OPEN-FILE").expect("the file is written");
        std::fs::set_permissions(&record, std::fs::Permissions::from_mode(0o666))
            .expect("the mode is set");
        std::fs::write(&replacement, "REPLACEMENT").expect("the file is written");
        std::fs::set_permissions(&replacement, std::fs::Permissions::from_mode(0o600))
            .expect("the mode is set");
        let folder =
            super::owner_only::open_folder(&dir.to_string_lossy()).expect("the folder opens");
        let opened = super::owner_only::open(&folder, "record.trust").expect("the file opens");
        std::fs::rename(&replacement, &record).expect("the file is replaced");
        let read = super::owner_only::read(opened);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(read, Err("other users can write it"));
    }
}

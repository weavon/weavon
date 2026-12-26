//! The writes of a build into its output folder, for one build at a time.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::Result;
use crate::staged::{NewFolders, StagedFile, replaced_permissions};
use crate::subcommands::document::note;

/// Only the holder of a [`BuildLock`] makes a file with this name, so the next
/// holder can remove a file that stayed.
const TEMPORARY: &str = ".weavon-build-";
const LOCK_FILE: &str = ".weavon-build.lock";
const PAUSE: Duration = Duration::from_millis(20);
const MAX_ENDING_BUILDS: u32 = 50;

/// The right to write into an output folder. The system ends the lock when the
/// process ends, also after a crash.
pub(super) struct BuildLock {
    path: PathBuf,
    _file: File,
    _folders: NewFolders,
}

impl BuildLock {
    /// Makes the folder `root` and waits until no other build writes to it.
    pub(super) fn take(root: &Path, shown: &str, json: crate::JsonMode) -> Result<Self> {
        let path = root.join(LOCK_FILE);
        let mut folders = NewFolders::default();
        let mut is_told = json.enabled();
        let mut ending_builds = 0;
        loop {
            folders.create(root)?;
            match open_locked(&path) {
                Ok(Some(file)) => {
                    return Ok(Self {
                        path,
                        _file: file,
                        _folders: folders,
                    });
                }
                Ok(None) if is_told => {}
                Ok(None) => {
                    is_told = true;
                    note(&say!(
                        "weavon build: another build writes to '{}'. This build starts after it.",
                        shown
                    ));
                }
                Err(error) if is_ending(&error) && ending_builds < MAX_ENDING_BUILDS => {
                    ending_builds += 1;
                }
                Err(error) => {
                    return Err(crate::io_error(&path.to_string_lossy(), "withFile", &error));
                }
            }
            std::thread::sleep(PAUSE);
        }
    }
}

impl Drop for BuildLock {
    fn drop(&mut self) {
        // Windows refuses this call and removes the file when it closes.
        let _ = std::fs::remove_file(&self.path);
    }
}

/// A build that ends removes its lock file, and its folder when that is empty.
fn is_ending(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::NotFound
        || cfg!(windows) && error.kind() == std::io::ErrorKind::PermissionDenied
}

/// Gives `None` when another build holds the lock.
#[cfg(unix)]
fn open_locked(path: &Path) -> std::io::Result<Option<File>> {
    use nix::fcntl::OFlag;
    use rustix::fs::{FlockOperation, flock};
    use rustix::io::Errno;
    use std::os::unix::fs::{MetadataExt as _, OpenOptionsExt as _};

    loop {
        let file = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .custom_flags((OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK).bits())
            .open(path)?;
        match flock(&file, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => {}
            Err(Errno::WOULDBLOCK) => return Ok(None),
            Err(Errno::INTR) => continue,
            // A build also has to work on a file system with no locks.
            Err(errno) if [Errno::NOTSUP, Errno::OPNOTSUPP, Errno::NOLCK].contains(&errno) => {}
            Err(errno) => return Err(errno.into()),
        }
        // The last holder removes its file before it ends its lock, so this can
        // be the lock of a removed file.
        let held = file.metadata()?;
        if std::fs::symlink_metadata(path)
            .is_ok_and(|named| (named.dev(), named.ino()) == (held.dev(), held.ino()))
        {
            return Ok(Some(file));
        }
    }
}

#[cfg(windows)]
fn open_locked(path: &Path) -> std::io::Result<Option<File>> {
    use std::os::windows::fs::OpenOptionsExt as _;

    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    match File::options()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .share_mode(0)
        .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_DELETE_ON_CLOSE)
        .open(path)
    {
        Err(error) if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION) => Ok(None),
        opened => opened.map(Some),
    }
}

/// Writes `bytes` beside the output `path`. The new file gets the access mode of
/// the output that it replaces.
pub(in crate::subcommands) fn stage_output(path: &Path, bytes: &[u8]) -> Result<StagedFile> {
    let replaced = replaced_permissions(path, "An output needs")?;
    StagedFile::write(TEMPORARY, path, replaced, bytes)
}

pub(in crate::subcommands) fn publish(mut staged: StagedFile) -> Result<()> {
    let published = staged.publish();
    #[cfg(windows)]
    if published.is_err() && std::fs::remove_file(&staged.target).is_ok() {
        return staged.publish();
    }
    published
}

pub(in crate::subcommands) fn write_output(path: &Path, bytes: &[u8]) -> Result<()> {
    publish(stage_output(path, bytes)?)
}

/// Writes a file that only Weavon reads, such as the record of the outputs.
pub(in crate::subcommands) fn write_state(path: &Path, bytes: &[u8]) -> Result<()> {
    publish(StagedFile::write(TEMPORARY, path, None, bytes)?)
}

/// Removes the temporary files that stopped builds left in `root`, and with
/// `is_deep` also in its folders. The caller holds the [`BuildLock`].
pub(in crate::subcommands) fn remove_temporary_files(root: &Path, is_deep: bool) {
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(folder).into_iter().flatten().flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            match entry.file_type() {
                Ok(kind) if kind.is_file() && is_temporary(&name) => {
                    let _ = std::fs::remove_file(entry.path());
                }
                Ok(kind) if kind.is_dir() && is_deep && !name.starts_with('.') => {
                    folders.push(entry.path());
                }
                _ => {}
            }
        }
    }
}

fn is_temporary(name: &str) -> bool {
    let is_number = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    let nonce = name
        .strip_prefix(TEMPORARY)
        .and_then(|rest| rest.strip_suffix(".tmp"));
    // Version 0.3.2 and earlier versions made `.NAME.weavon-tmp-PROCESS-COUNT`.
    let old = name
        .strip_prefix('.')
        .and_then(|rest| rest.rsplit_once(".weavon-tmp-"))
        .and_then(|(_, numbers)| numbers.split_once('-'));
    nonce.is_some_and(|nonce| nonce.len() == 32 && nonce.bytes().all(|b| b.is_ascii_hexdigit()))
        || old.is_some_and(|(process, count)| is_number(process) && is_number(count))
}

/// Ends a debug build at a named point, so the command tests can model a
/// build that stops there. A release build has no such point.
pub(in crate::subcommands) fn stop_for_test(variable: &str) {
    #[cfg(debug_assertions)]
    if std::env::var_os(variable).is_some() {
        std::process::exit(70);
    }
    #[cfg(not(debug_assertions))]
    let _ = variable;
}

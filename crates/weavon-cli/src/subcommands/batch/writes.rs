//! The writes of a build into its output folder, for one build at a time.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::Result;
use crate::staged::{NewFolders, StagedFile, replaced_permissions};
use crate::subcommands::document::note;

const TEMPORARY: &str = ".weavon-build-";
const LOCK_FILE: &str = ".weavon-build.lock";
const PAUSE: Duration = Duration::from_millis(20);
const MAX_ENDING_BUILDS: u32 = 50;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::subcommands) enum LockState {
    Held,
    Unsupported,
}

pub(super) struct BuildLock {
    path: PathBuf,
    state: LockState,
    _file: File,
    _folders: NewFolders,
}

impl BuildLock {
    pub(super) fn state(&self) -> LockState {
        self.state
    }

    #[cold]
    #[inline(never)]
    pub(super) fn take(root: &Path, shown: &str, json: crate::JsonMode) -> Result<Self> {
        let path = root.join(LOCK_FILE);
        let mut folders = NewFolders::default();
        let mut is_told = json.enabled();
        let mut ending_builds = 0;
        loop {
            crate::termination::check()?;
            folders.create(root)?;
            match open_locked(&path) {
                Ok(Some((file, state))) => {
                    return Ok(Self {
                        path,
                        state,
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
            std::thread::park_timeout(PAUSE);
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
#[cold]
#[inline(never)]
fn open_locked(path: &Path) -> std::io::Result<Option<(File, LockState)>> {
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
        let state = match flock(&file, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => LockState::Held,
            Err(Errno::WOULDBLOCK) => return Ok(None),
            Err(Errno::INTR) => continue,
            Err(errno) if [Errno::NOTSUP, Errno::OPNOTSUPP, Errno::NOLCK].contains(&errno) => {
                LockState::Unsupported
            }
            Err(errno) => return Err(errno.into()),
        };
        // The last holder removes its file before it ends its lock, so this can
        // be the lock of a removed file.
        let held = file.metadata()?;
        if std::fs::symlink_metadata(path)
            .is_ok_and(|named| (named.dev(), named.ino()) == (held.dev(), held.ino()))
        {
            return Ok(Some((file, state)));
        }
    }
}

#[cfg(windows)]
#[cold]
#[inline(never)]
fn open_locked(path: &Path) -> std::io::Result<Option<(File, LockState)>> {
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
        opened => opened.map(|file| Some((file, LockState::Held))),
    }
}

/// Writes `bytes` beside the output `path`. The new file gets the access mode of
/// the output that it replaces.
pub(in crate::subcommands) fn stage_output(path: &Path, bytes: &[u8]) -> Result<StagedFile> {
    crate::termination::check()?;
    let replaced = replaced_permissions(path, "An output needs")?;
    StagedFile::write(TEMPORARY, path, replaced, bytes)
}

pub(in crate::subcommands) fn publish(mut staged: StagedFile) -> Result<()> {
    staged.publish()
}

pub(in crate::subcommands) fn write_output(path: &Path, bytes: &[u8]) -> Result<()> {
    publish(stage_output(path, bytes)?)
}

/// Writes a file that only Weavon reads, such as the record of the outputs.
pub(in crate::subcommands) fn write_state(path: &Path, bytes: &[u8]) -> Result<()> {
    publish(StagedFile::write(TEMPORARY, path, None, bytes)?)
}

/// Removes the temporary files that stopped builds left in `root`, and with
/// `is_deep` also in its folders when this build owns the lock.
#[cold]
#[inline(never)]
pub(in crate::subcommands) fn remove_temporary_files(root: &Path, is_deep: bool, lock: LockState) {
    if lock == LockState::Unsupported {
        return;
    }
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
    // Earlier versions made `.NAME.weavon-tmp-PROCESS-COUNT`.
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_lock_holder_can_sweep_staged_files() {
        let root = std::env::temp_dir().join(format!("weavon-sweep-{}", std::process::id()));
        let target = root.join("sub/page.html");
        let staged = stage_output(&target, b"ready").unwrap();
        remove_temporary_files(&root, true, LockState::Unsupported);
        publish(staged).unwrap();
        assert_eq!(std::fs::read(&target).unwrap(), b"ready");
        let interrupted = stage_output(&target, b"interrupted").unwrap();
        remove_temporary_files(&root, true, LockState::Held);
        assert!(publish(interrupted).is_err());
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_failed_publish_preserves_the_previous_file() {
        let root = std::env::temp_dir().join(format!("weavon-publish-{}", std::process::id()));
        std::fs::create_dir(&root).unwrap();
        let target = root.join("page.html");
        std::fs::write(&target, b"previous").unwrap();
        let staged = stage_output(&target, b"new").unwrap();
        remove_temporary_files(&root, false, LockState::Held);
        assert!(publish(staged).is_err());
        assert_eq!(std::fs::read(target).unwrap(), b"previous");
        std::fs::remove_dir_all(root).unwrap();
    }
}

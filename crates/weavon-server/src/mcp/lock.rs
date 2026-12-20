//! The lock of a folder, held from the last check of a file to its
//! replacement.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;
use std::time::Duration;

use weavon::Context;

use super::edit::write_error;
use super::tools::ToolError;

const LOCK_FILE: &str = ".wv.lock";
const LONGEST_PAUSE: Duration = Duration::from_millis(16);

/// An exclusive lock of one folder, for the threads and the processes of
/// each `weavon mcp` server. The operating system ends the lock when the
/// process ends.
///
/// On Unix this is a lock of the folder. A file system that cannot lock a
/// folder, such as NFS, gets a lock of the file `.wv.lock`, which stays in
/// the folder. Windows opens `.wv.lock` for one process and deletes the file
/// when the lock ends.
pub(super) struct FolderLock {
    #[cfg(unix)]
    _lock: nix::fcntl::Flock<File>,
    #[cfg(windows)]
    _lock: File,
}

impl FolderLock {
    /// Waits for the lock until the deadline of `cx`. An error names the
    /// file `shown`.
    pub(super) fn take(folder: &Path, shown: &str, cx: &Context) -> Result<Self, ToolError> {
        let mut pause = Duration::from_millis(1);
        loop {
            if let Some(lock) =
                Self::try_take(folder).map_err(|error| write_error(shown, error.kind()))?
            {
                return Ok(lock);
            }
            cx.check_deadline()?;
            std::thread::sleep(pause);
            pause = (pause * 2).min(LONGEST_PAUSE);
        }
    }

    #[cfg(unix)]
    fn try_take(folder: &Path) -> io::Result<Option<Self>> {
        use std::os::unix::fs::OpenOptionsExt as _;

        use nix::errno::Errno;
        use nix::fcntl::{Flock, FlockArg, OFlag};

        let lock = |file| match Flock::lock(file, FlockArg::LockExclusiveNonblock) {
            Ok(lock) => Ok(Some(Self { _lock: lock })),
            Err((_, Errno::EWOULDBLOCK | Errno::EINTR)) => Ok(None),
            Err((_, errno)) => Err(io::Error::from(errno)),
        };
        match File::open(folder).and_then(lock) {
            Err(error)
                if error.raw_os_error().is_some_and(|code| {
                    [
                        Errno::EACCES,
                        Errno::EBADF,
                        Errno::ENOTSUP,
                        Errno::EOPNOTSUPP,
                        Errno::ENOLCK,
                    ]
                    .contains(&Errno::from_raw(code))
                }) => {}
            taken => return taken,
        }
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o666)
            .custom_flags((OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK).bits())
            .open(folder.join(LOCK_FILE))
            .and_then(lock)
    }

    #[cfg(windows)]
    fn try_take(folder: &Path) -> io::Result<Option<Self>> {
        use std::os::windows::fs::OpenOptionsExt as _;

        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
        // CreateFileW gives this error while the delete of the last lock is pending.
        const ERROR_ACCESS_DENIED: i32 = 5;
        const ERROR_SHARING_VIOLATION: i32 = 32;
        match OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT | FILE_FLAG_DELETE_ON_CLOSE)
            .open(folder.join(LOCK_FILE))
        {
            Ok(file) => Ok(Some(Self { _lock: file })),
            Err(error)
                if matches!(
                    error.raw_os_error(),
                    Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION)
                ) =>
            {
                Ok(None)
            }
            Err(error) => Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::mcp::temp_root;

    fn late() -> Context {
        let mut cx = Context::pure();
        cx.set_deadline(Some(Instant::now()));
        cx
    }

    #[test]
    fn a_held_lock_ends_a_second_wait_at_the_deadline() {
        let folder = temp_root("lock-held");
        let held = FolderLock::take(&folder, "a.md", &late()).ok();
        assert!(held.is_some());
        assert!(FolderLock::take(&folder, "a.md", &late()).is_err());
        drop(held);
        assert!(FolderLock::take(&folder, "a.md", &late()).is_ok());
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn a_folder_that_does_not_open_gets_a_lock_file() {
        use std::os::unix::fs::PermissionsExt as _;
        let folder = temp_root("lock-file");
        let mode = |bits| {
            std::fs::set_permissions(&folder, std::fs::Permissions::from_mode(bits)).unwrap();
        };
        mode(0o300);
        let held = FolderLock::take(&folder, "a.md", &late()).ok();
        assert!(held.is_some());
        assert!(FolderLock::take(&folder, "a.md", &late()).is_err());
        drop(held);
        assert!(FolderLock::take(&folder, "a.md", &late()).is_ok());
        mode(0o700);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}

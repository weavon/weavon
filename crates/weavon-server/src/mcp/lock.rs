use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;
use std::time::Duration;

use weavon::Context;

use super::edit::write_error;
use super::tools::ToolError;

const LOCK_FILE: &str = ".wv.lock";
const LONGEST_PAUSE: Duration = Duration::from_millis(16);

/// The operating system ends the lock when the process ends.
///
/// A file system that cannot lock a folder, such as NFS, gets a lock of the
/// file `.wv.lock`, which stays in the folder.
pub(super) struct FolderLock {
    _lock: File,
}

impl FolderLock {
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

        use rustix::fs::{FlockOperation, OFlags, flock};
        use rustix::io::Errno;

        let lock = |file: File| match flock(&file, FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => Ok(Some(Self { _lock: file })),
            Err(Errno::WOULDBLOCK | Errno::INTR) => Ok(None),
            Err(errno) => Err(io::Error::from(errno)),
        };
        match File::open(folder).and_then(lock) {
            Err(error)
                if Errno::from_io_error(&error).is_some_and(|errno| {
                    [
                        Errno::ACCESS,
                        Errno::BADF,
                        Errno::NOTSUP,
                        Errno::OPNOTSUPP,
                        Errno::NOLCK,
                    ]
                    .contains(&errno)
                }) => {}
            taken => return taken,
        }
        OpenOptions::new()
            .write(true)
            .create(true)
            .truncate(false)
            .mode(0o666)
            .custom_flags((OFlags::NOFOLLOW | OFlags::NONBLOCK).bits().cast_signed())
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

// A child process holds a copy of the file until its program starts, so the
// close of the file can end the lock too late.
#[cfg(unix)]
impl Drop for FolderLock {
    fn drop(&mut self) {
        let _ = rustix::fs::flock(&self._lock, rustix::fs::FlockOperation::Unlock);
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

    #[cfg(windows)]
    #[test]
    fn a_read_only_lock_file_gives_a_write_error() {
        let folder = temp_root("lock-read-only");
        let file = folder.join(LOCK_FILE);
        std::fs::write(&file, "").unwrap();
        let writable = std::fs::metadata(&file).unwrap().permissions();
        let mut read_only = writable.clone();
        read_only.set_readonly(true);
        std::fs::set_permissions(&file, read_only).unwrap();
        let mut cx = Context::pure();
        cx.set_deadline(Some(Instant::now() + Duration::from_secs(30)));
        let refused = FolderLock::take(&folder, "a.md", &cx).err().unwrap();
        assert!(
            format!("{refused:?}").contains("permission denied"),
            "{refused:?}"
        );
        std::fs::set_permissions(&file, writable).unwrap();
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

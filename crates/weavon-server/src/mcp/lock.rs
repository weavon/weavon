use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;
use std::time::Duration;

use weavon::Context;

use super::edit::write_error;
use super::tools::ToolError;

const LOCK_FILE: &str = ".wv.lock";
const FIRST_PAUSE: Duration = Duration::from_millis(1);
const LONGEST_PAUSE: Duration =
    Duration::from_millis(if BUSY_FILES_ARE_SIMULATED { 1 } else { 16 });
pub(super) const RETRIES: u32 = 32;
const ERROR_SHARING_VIOLATION: i32 = 32;
const BUSY_FILES_ARE_SIMULATED: bool = cfg!(all(test, not(windows)));
const FILES_CAN_BE_BUSY: bool = cfg!(windows) || BUSY_FILES_ARE_SIMULATED;

pub(super) struct Busy(bool);

impl Busy {
    pub(super) fn note(&mut self, error: &io::Error) {
        const ERROR_LOCK_VIOLATION: i32 = 33;
        self.0 = FILES_CAN_BE_BUSY
            && error.raw_os_error().is_some_and(|code| {
                error.kind() == io::ErrorKind::PermissionDenied
                    || matches!(code, ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)
            });
    }

    pub(super) fn note_host(&mut self, error: &io::Error, path: &str, cx: &mut Context) {
        self.note(error);
        if FILES_CAN_BE_BUSY
            && error.kind() == io::ErrorKind::PermissionDenied
            && error.raw_os_error().is_none()
        {
            self.0 = cx.host().path_kind(path, true).is_ok();
        }
    }
}

/// Windows can refuse to open or replace a file while another handle has it
/// open. A file with no permission can give the same error, so the number of
/// retries has a limit.
pub(super) fn retry<T>(
    cx: &mut Context,
    attempt: impl FnMut(&mut Context, &mut Busy) -> Result<T, ToolError>,
) -> Result<T, ToolError> {
    retry_within(&mut { RETRIES }, cx, attempt)
}

pub(super) fn retry_within<T>(
    retries_left: &mut u32,
    cx: &mut Context,
    mut attempt: impl FnMut(&mut Context, &mut Busy) -> Result<T, ToolError>,
) -> Result<T, ToolError> {
    if !FILES_CAN_BE_BUSY {
        return attempt(cx, &mut Busy(false));
    }
    let mut pause = FIRST_PAUSE;
    loop {
        let mut busy = Busy(false);
        let done = attempt(cx, &mut busy);
        if done.is_ok() || !busy.0 || *retries_left == 0 {
            return done;
        }
        cx.check_deadline()?;
        back_off(&mut pause);
        *retries_left -= 1;
    }
}

fn back_off(pause: &mut Duration) {
    std::thread::sleep(*pause);
    *pause = (*pause * 2).min(LONGEST_PAUSE);
}

/// The operating system ends the lock when the process ends.
///
/// A file system that cannot lock a folder, such as NFS, gets a lock of the
/// file `.wv.lock`, which stays in the folder.
pub(super) struct FolderLock {
    _lock: File,
}

impl FolderLock {
    pub(super) fn take(folder: &Path, shown: &str, cx: &mut Context) -> Result<Self, ToolError> {
        let mut pause = FIRST_PAUSE;
        loop {
            let taken = retry(cx, |_, busy| {
                Self::try_take(folder).map_err(|error| {
                    busy.note(&error);
                    write_error(shown, error.kind())
                })
            })?;
            if let Some(lock) = taken {
                return Ok(lock);
            }
            cx.check_deadline()?;
            back_off(&mut pause);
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
        match open_folder(folder).and_then(lock) {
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
            Err(error) if error.raw_os_error() == Some(ERROR_SHARING_VIOLATION) => Ok(None),
            Err(error) => Err(error),
        }
    }
}

#[cfg(unix)]
pub(super) fn open_folder(folder: &Path) -> io::Result<File> {
    use std::os::unix::fs::OpenOptionsExt as _;

    use rustix::fs::OFlags;

    let flags = OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC;
    OpenOptions::new()
        .read(true)
        .custom_flags(flags.bits().cast_signed())
        .open(folder)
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
pub(super) fn access_denied() -> io::Error {
    const ERROR_ACCESS_DENIED: i32 = 5;
    const EACCES: i32 = 13;
    io::Error::from_raw_os_error(if cfg!(windows) {
        ERROR_ACCESS_DENIED
    } else {
        EACCES
    })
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
        let held = FolderLock::take(&folder, "a.md", &mut late()).ok();
        assert!(held.is_some());
        assert!(FolderLock::take(&folder, "a.md", &mut late()).is_err());
        drop(held);
        assert!(FolderLock::take(&folder, "a.md", &mut late()).is_ok());
        assert_eq!(std::fs::read_dir(&folder).unwrap().count(), 0);
        std::fs::remove_dir_all(&folder).unwrap();
    }

    #[test]
    fn only_a_busy_file_gets_a_limited_number_of_retries() {
        let attempts = |error: io::Error, cx: &mut Context| {
            let mut attempts = 0;
            let refused = retry(cx, |_, busy| -> Result<(), ToolError> {
                attempts += 1;
                busy.note(&error);
                Err(write_error("a.md", error.kind()))
            });
            (attempts, format!("{:?}", refused.unwrap_err()))
        };
        let (count, error) = attempts(io::ErrorKind::NotFound.into(), &mut Context::pure());
        assert_eq!(count, 1);
        assert!(error.contains("E_IO"), "{error}");
        let (count, _) = attempts(io::ErrorKind::PermissionDenied.into(), &mut Context::pure());
        assert_eq!(count, 1);
        let (count, error) = attempts(access_denied(), &mut Context::pure());
        assert!(count > 1);
        assert!(error.contains("permission denied"), "{error}");
        let (count, error) = attempts(access_denied(), &mut late());
        assert_eq!(count, 1);
        assert!(error.contains("E_TIMEOUT"), "{error}");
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
        let refused = FolderLock::take(&folder, "a.md", &mut cx).err().unwrap();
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
        let held = FolderLock::take(&folder, "a.md", &mut late()).ok();
        assert!(held.is_some());
        assert!(FolderLock::take(&folder, "a.md", &mut late()).is_err());
        drop(held);
        assert!(FolderLock::take(&folder, "a.md", &mut late()).is_ok());
        mode(0o700);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}

use crate::{Buf, Bytes, Disk, Error, Found, Managed, R, V, lock, text};
use std::{
    fs::{self, File},
    io::{self, ErrorKind, Read as _},
    path::{Path, PathBuf},
    process,
    string::String,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime},
    vec::Vec,
};
use weavon_base::Fuel;

#[cfg(windows)]
const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;

/// Open the same kind of object that the caller inspected. A pipe must not
/// block a read if another process replaces the file between the two calls.
pub(crate) fn open_path(at: &Path) -> io::Result<File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt as _;
        // O_NOFOLLOW | O_NONBLOCK on targets with these flag values.
        let flags = if cfg!(any(
            target_vendor = "apple",
            target_os = "freebsd",
            target_os = "netbsd",
            target_os = "openbsd",
            target_os = "dragonfly"
        )) {
            0x100 | 0x4
        } else if cfg!(all(
            target_os = "linux",
            any(target_arch = "aarch64", target_arch = "arm")
        )) {
            0o100_000 | 0o4_000
        } else if cfg!(all(
            target_os = "linux",
            any(
                target_arch = "x86_64",
                target_arch = "x86",
                target_arch = "riscv64"
            )
        )) {
            0o400_000 | 0o4_000
        } else {
            0
        };
        options.custom_flags(flags);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt as _;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    let file = options.open(at)?;
    let meta = file.metadata()?;
    if !meta.is_file() && !meta.is_dir() {
        return Err(ErrorKind::InvalidInput.into());
    }
    Ok(file)
}

#[cfg(unix)]
use platform::{create_readonly, flush_path};
#[cfg(not(unix))]
use sealed::{create_readonly, flush_path};

#[cfg(unix)]
mod platform {
    use crate::{Error, FileId, R};
    use std::{
        fs::{Metadata, OpenOptions},
        io::{self, Write as _},
        os::unix::fs::{MetadataExt as _, OpenOptionsExt as _},
        path::Path,
    };

    pub(super) fn check_same_file(
        _at: &Path,
        named: &Metadata,
        opened: &Metadata,
    ) -> R<(FileId, Option<u64>)> {
        if (named.dev(), named.ino()) != (opened.dev(), opened.ino()) {
            return Err(Error::Alias);
        }
        Ok((FileId(opened.dev(), opened.ino()), Some(opened.nlink())))
    }

    pub(super) fn finalize_file_id(id: FileId, _bytes: &[u8]) -> FileId {
        id
    }

    pub(super) fn create_readonly(at: &Path, bytes: &[u8]) -> io::Result<()> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o444)
            .open(at)?;
        file.write_all(bytes)
    }

    pub(super) fn flush_path(at: &Path) -> io::Result<()> {
        super::open_path(at)?.sync_all()
    }

    pub(super) fn clear_readonly(_at: &Path) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(any(not(unix), test))]
mod sealed {
    use std::{
        fs::{self, OpenOptions},
        io::{self, Write as _},
        path::Path,
    };

    pub(super) fn create_readonly(at: &Path, bytes: &[u8]) -> io::Result<()> {
        let mut file = OpenOptions::new().write(true).create_new(true).open(at)?;
        file.write_all(bytes)?;
        // Windows requires GENERIC_WRITE for FlushFileBuffers.
        file.sync_all()?;
        let mut perms = file.metadata()?.permissions();
        perms.set_readonly(true);
        file.set_permissions(perms)
    }

    pub(super) fn flush_path(at: &Path) -> io::Result<()> {
        let metadata = fs::symlink_metadata(at)?;
        if metadata.is_dir() || (metadata.is_file() && metadata.permissions().readonly()) {
            return Ok(());
        }
        Err(io::ErrorKind::InvalidInput.into())
    }

    #[test]
    fn flush_does_not_require_read_access_to_a_sealed_file() -> io::Result<()> {
        let at = std::env::temp_dir().join(std::format!("weavon-sealed-{}", std::process::id()));
        create_readonly(&at, b"sealed")?;
        assert!(fs::metadata(&at)?.permissions().readonly());
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt as _;
            fs::set_permissions(&at, fs::Permissions::from_mode(0o000))?;
        }
        let result = flush_path(&at);
        #[cfg(not(unix))]
        super::platform::clear_readonly(&at)?;
        fs::remove_file(&at)?;
        result?;
        assert_eq!(flush_path(&at).unwrap_err().kind(), io::ErrorKind::NotFound);
        Ok(())
    }
}

#[cfg(not(unix))]
mod platform {
    use crate::{Error, FileId, R};
    use std::{
        fs::{self, Metadata},
        io,
        path::Path,
    };
    use weavon_base::hash::Sha256;

    #[cfg(windows)]
    fn stamp(m: &Metadata) -> R<FileId> {
        use std::os::windows::fs::MetadataExt as _;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;
        if !m.is_file() || m.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0 {
            return Err(Error::Alias);
        }
        Ok(FileId(m.creation_time(), m.last_write_time()))
    }

    #[cfg(not(windows))]
    fn stamp(m: &Metadata) -> R<FileId> {
        if !m.is_file() {
            return Err(Error::Alias);
        }
        let modified = m.modified().map_err(|_| Error::Io)?;
        let time = modified
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|_| Error::Io)?;
        Ok(FileId(time.as_secs(), u64::from(time.subsec_nanos())))
    }

    pub(super) fn check_same_file(
        at: &Path,
        named: &Metadata,
        opened: &Metadata,
    ) -> R<(FileId, Option<u64>)> {
        let after = fs::symlink_metadata(at).map_err(|_| Error::Io)?;
        let id = stamp(opened)?;
        for metadata in [named, &after] {
            if stamp(metadata)? != id || metadata.len() != opened.len() {
                return Err(Error::Alias);
            }
        }
        Ok((id, None))
    }

    pub(super) fn finalize_file_id(id: FileId, bytes: &[u8]) -> FileId {
        let mut hash = Sha256::new();
        hash.update(&id.0.to_le_bytes());
        hash.update(&id.1.to_le_bytes());
        hash.update(bytes);
        let digest = hash.finalize();
        let raw = digest.as_bytes();
        let lo = u64::from_le_bytes([
            raw[0], raw[1], raw[2], raw[3], raw[4], raw[5], raw[6], raw[7],
        ]);
        let hi = u64::from_le_bytes([
            raw[8], raw[9], raw[10], raw[11], raw[12], raw[13], raw[14], raw[15],
        ]);
        FileId(lo, hi)
    }

    pub(super) fn clear_readonly(at: &Path) -> io::Result<()> {
        if let Ok(meta) = fs::symlink_metadata(at) {
            let mut perms = meta.permissions();
            if perms.readonly() {
                perms.set_readonly(false);
                fs::set_permissions(at, perms)?;
            }
        }
        Ok(())
    }
}

/// A managed directory on a local file system with hard links.
///
/// Each file is created read-only. No operation follows a symbolic link below
/// the root.
#[derive(Debug)]
pub struct FsDisk {
    root: PathBuf,
    lease: Duration,
    token: String,
    error: Option<io::Error>,
}
pub type FsStore = Managed<FsDisk>;

static LOCKS: AtomicU64 = AtomicU64::new(0);

impl FsDisk {
    /// Use an existing directory.
    pub fn new(root: impl AsRef<Path>) -> io::Result<Self> {
        let root = root.as_ref().canonicalize()?;
        fs::read_dir(&root)?;
        Ok(Self {
            root,
            lease: Duration::from_secs(5),
            token: String::new(),
            error: None,
        })
    }

    /// Set how long one owner can keep the writer lock before another writer
    /// removes it. The default is 5 seconds. A short lease costs repeated work
    /// and does not affect which writer wins.
    pub fn with_lease(mut self, lease: Duration) -> Self {
        self.lease = lease;
        self
    }

    /// The system error behind the last [`Error::Io`].
    pub fn last_error(&self) -> Option<&io::Error> {
        self.error.as_ref()
    }

    fn keep<X>(&mut self, result: io::Result<X>) -> R<X> {
        result.map_err(|e| {
            self.error = Some(e);
            Error::Io
        })
    }

    /// `Ok(false)` when the target exists.
    fn exclusive(&mut self, result: io::Result<()>) -> R<bool> {
        match result {
            Err(e) if e.kind() == ErrorKind::AlreadyExists => Ok(false),
            result => self.keep(result).map(|()| true),
        }
    }

    fn locate(&self, path: &str) -> R<PathBuf> {
        let mut at = self.root.clone();
        for part in path.split('/').filter(|_| !path.is_empty()) {
            if matches!(part, "" | "." | "..") {
                return Err(Error::Unmanaged);
            }
            at.push(part);
            if fs::symlink_metadata(&at).is_ok_and(|m| m.is_symlink()) {
                return Err(Error::Alias);
            }
        }
        Ok(at)
    }
}

impl Disk for FsDisk {
    fn read(&mut self, path: &str, f: &mut Fuel) -> R<Option<Found>> {
        let at = self.locate(path)?;
        let named = match fs::symlink_metadata(&at) {
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(None),
            result => self.keep(result)?,
        };
        if !named.is_file() {
            return Err(Error::Unmanaged);
        }
        let file = open_path(&at);
        let mut file = self.keep(file)?;
        let opened = file.metadata();
        let opened = self.keep(opened)?;
        let (id, links) = platform::check_same_file(&at, &named, &opened)?;
        let len = usize::try_from(opened.len()).map_err(|_| Error::Invalid)?;
        f.step(len)?;
        f.reserve(size_of::<Vec<u8>>())?;
        let mut bytes = Buf::new();
        bytes.extend_zeroed(len, f)?;
        let filled = file.read_exact(&mut bytes);
        self.keep(filled)?;
        let id = platform::finalize_file_id(id, &bytes);
        Ok(Some(Found {
            bytes: Bytes::new(bytes.into_vec()),
            links,
            id,
        }))
    }
    #[cfg(windows)]
    fn same_file(&mut self, left: (&str, crate::FileId), right: (&str, crate::FileId)) -> R<bool> {
        use std::os::windows::fs::OpenOptionsExt as _;
        if left.1 != right.1 {
            return Ok(false);
        }
        let (a, b) = (self.locate(left.0)?, self.locate(right.0)?);
        // A Windows handle that denies read sharing cannot coexist with a
        // reader through another link, even when a copy kept both timestamps.
        const ERROR_SHARING_VIOLATION: i32 = 32;
        let mut probe = fs::OpenOptions::new();
        probe
            .read(true)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
        let reader = self.keep(open_path(&a))?;
        match probe.open(&b) {
            Err(e) if e.raw_os_error() == Some(ERROR_SHARING_VIOLATION) => {
                drop(reader);
                // A separate reader of a copy would also block the probe.
                self.keep(probe.open(b)).map(|_| true)
            }
            other => self.keep(other).map(|_| false),
        }
    }
    fn list(&mut self, path: &str, limit: usize, f: &mut Fuel) -> R<V<String>> {
        let at = self.locate(path)?;
        let entries = fs::read_dir(at);
        let mut out = V::new();
        for entry in self.keep(entries)?.take(limit) {
            let name = self.keep(entry)?.file_name();
            out.push(text::own(&name.to_string_lossy(), f)?, f)?;
        }
        Ok(out)
    }
    fn create(&mut self, path: &str, bytes: &[u8], _: &mut Fuel) -> R<bool> {
        let at = self.locate(path)?;
        self.exclusive(create_readonly(&at, bytes))
    }
    fn make_dir(&mut self, path: &str, _: &mut Fuel) -> R<bool> {
        let at = self.locate(path)?;
        self.exclusive(fs::create_dir(at))
    }
    fn flush(&mut self, path: &str) -> R<()> {
        let at = self.locate(path)?;
        self.keep(flush_path(&at))
    }
    fn link(&mut self, from: &str, to: &str, _: &mut Fuel) -> R<bool> {
        let (from, to) = (self.locate(from)?, self.locate(to)?);
        self.exclusive(fs::hard_link(from, to))
    }
    fn rename(&mut self, from: &str, to: &str, _: &mut Fuel) -> R<()> {
        let (from, to) = (self.locate(from)?, self.locate(to)?);
        self.keep(platform::clear_readonly(&from))?;
        self.keep(fs::rename(from, to))
    }
    fn lock(&mut self) -> R<()> {
        let count = LOCKS.fetch_add(1, Ordering::Relaxed);
        let now = SystemTime::UNIX_EPOCH.elapsed().unwrap_or_default();
        self.token = std::format!("{} {count} {}", process::id(), now.as_nanos());
        let path = self.locate("lock")?;
        let locked = lock::acquire(&path, &self.token, self.lease);
        self.keep(locked)
    }
    fn unlock(&mut self) {
        let released = lock::release(&self.root.join("lock"), &self.token);
        self.keep(released).ok();
    }
}

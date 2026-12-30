use crate::{Buf, Bytes, Disk, Error, FileId, Found, Managed, R, V, lock, text};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, ErrorKind, Read as _, Write as _},
    os::unix::fs::{MetadataExt as _, OpenOptionsExt as _},
    path::{Path, PathBuf},
    process,
    string::String,
    sync::atomic::{AtomicU64, Ordering},
    time::{Duration, SystemTime},
    vec::Vec,
};
use weavon_base::Fuel;

/// A managed directory on a Unix file system with hard links.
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
        let file = File::open(&at);
        let mut file = self.keep(file)?;
        let opened = file.metadata();
        let opened = self.keep(opened)?;
        if (named.dev(), named.ino()) != (opened.dev(), opened.ino()) {
            return Err(Error::Alias);
        }
        let len = usize::try_from(opened.len()).map_err(|_| Error::Invalid)?;
        f.step(len)?;
        f.reserve(size_of::<Vec<u8>>())?;
        let mut bytes = Buf::new();
        bytes.extend_zeroed(len, f)?;
        let filled = file.read_exact(&mut bytes);
        self.keep(filled)?;
        Ok(Some(Found {
            bytes: Bytes::new(bytes.into_vec()),
            links: opened.nlink(),
            id: FileId(opened.dev(), opened.ino()),
        }))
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
        let mut new = OpenOptions::new();
        let file = new.write(true).create_new(true).mode(0o444).open(at);
        let written = file.and_then(|mut file| file.write_all(bytes));
        self.exclusive(written)
    }
    fn make_dir(&mut self, path: &str, _: &mut Fuel) -> R<bool> {
        let at = self.locate(path)?;
        self.exclusive(fs::create_dir(at))
    }
    fn flush(&mut self, path: &str) -> R<()> {
        let at = self.locate(path)?;
        let flushed = File::open(at).and_then(|file| file.sync_all());
        self.keep(flushed)
    }
    fn link(&mut self, from: &str, to: &str, _: &mut Fuel) -> R<bool> {
        let (from, to) = (self.locate(from)?, self.locate(to)?);
        self.exclusive(fs::hard_link(from, to))
    }
    fn rename(&mut self, from: &str, to: &str, _: &mut Fuel) -> R<()> {
        let (from, to) = (self.locate(from)?, self.locate(to)?);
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

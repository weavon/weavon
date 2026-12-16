#![expect(
    clippy::disallowed_methods,
    reason = "`IndexStore` is the native file system adapter of the index and writes, renames and deletes the files of its folder"
)]

use std::collections::hash_map::RandomState;
use std::fs::{self, File};
use std::hash::BuildHasher;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use crate::builder::{IndexBuilder, UpdateStats};
use crate::document::Corpus;
use crate::error::IndexError;
use crate::index::CorpusIndex;
use crate::limits::{IndexConfig, Interrupt, check_limit};

const INDEX_FILE: &str = "index.wvidx";
const LOCK_FILE: &str = "index.lock";
const TEMP_PREFIX: &str = "index.wvidx.";
const TEMP_SUFFIX: &str = ".tmp";

/// A folder that holds one index file.
///
/// A reader takes no lock. It reads `index.wvidx` whole and checks it, so
/// it sees the last committed index and never a partial write.
///
/// One writer at a time holds an exclusive lock of the operating system on
/// `index.lock`. The lock file stays in the folder after the lock is
/// released, because on Windows the delete of an open file is not certain.
/// Under the lock, the writer deletes the temporary files of writers that
/// stopped, reads the current index, applies its edit, and writes the new
/// bytes to a new temporary file in the same folder. It syncs that file
/// and renames it over `index.wvidx`.
#[derive(Debug, Clone)]
pub struct IndexStore {
    dir: PathBuf,
}

impl IndexStore {
    /// Returns the store of the folder `dir`. The first write makes the
    /// folder.
    pub fn new(dir: impl Into<PathBuf>) -> Self {
        IndexStore { dir: dir.into() }
    }

    /// Returns the path of the index file.
    pub fn index_path(&self) -> PathBuf {
        self.dir.join(INDEX_FILE)
    }

    /// Reads and checks the committed index, or returns `None` when the
    /// folder has no index file.
    ///
    /// # Errors
    ///
    /// The errors of [`CorpusIndex::open`], [`IndexError::LimitExceeded`]
    /// for a file larger than [`IndexLimits::max_index_bytes`](crate::IndexLimits::max_index_bytes),
    /// or [`IndexError::Io`].
    pub fn load(
        &self,
        config: &IndexConfig,
        interrupt: &Interrupt,
    ) -> Result<Option<CorpusIndex>, IndexError> {
        match self.read(config)? {
            Some(bytes) => Ok(Some(CorpusIndex::open(&bytes, config, interrupt)?)),
            None => Ok(None),
        }
    }

    /// Applies `edit` to the committed index and commits the result.
    ///
    /// The builder holds the documents of the committed index, or no
    /// documents when the folder has no index file. When `edit` returns an
    /// error, the store keeps the committed index. When the new bytes equal
    /// the committed bytes, the store writes nothing.
    ///
    /// # Errors
    ///
    /// The errors of [`IndexStore::load`], the error of `edit`, the errors
    /// of [`IndexBuilder::encode`], or [`IndexError::Io`].
    pub fn edit<T>(
        &self,
        config: &IndexConfig,
        interrupt: &Interrupt,
        edit: impl FnOnce(&mut IndexBuilder) -> Result<T, IndexError>,
    ) -> Result<T, IndexError> {
        self.commit(config, interrupt, Start::Committed, edit)
    }

    /// Brings the committed index up to date with `corpus`, as
    /// [`IndexBuilder::sync`] does, and commits it.
    ///
    /// # Errors
    ///
    /// The errors of [`IndexStore::edit`] and of [`IndexBuilder::sync`].
    pub fn update(
        &self,
        corpus: &mut dyn Corpus,
        config: &IndexConfig,
        interrupt: &Interrupt,
    ) -> Result<UpdateStats, IndexError> {
        self.commit(config, interrupt, Start::Committed, |builder| {
            builder.sync(corpus, interrupt)
        })
    }

    /// Builds a new index of `corpus` and commits it. The store does not
    /// read the committed index, so this also replaces a damaged index file
    /// or an index of a different segmenter.
    ///
    /// # Errors
    ///
    /// The errors of [`IndexStore::update`], except the errors of a check
    /// of the committed index.
    pub fn rebuild(
        &self,
        corpus: &mut dyn Corpus,
        config: &IndexConfig,
        interrupt: &Interrupt,
    ) -> Result<UpdateStats, IndexError> {
        self.commit(config, interrupt, Start::Empty, |builder| {
            builder.sync(corpus, interrupt)
        })
    }

    fn commit<T>(
        &self,
        config: &IndexConfig,
        interrupt: &Interrupt,
        start: Start,
        edit: impl FnOnce(&mut IndexBuilder) -> Result<T, IndexError>,
    ) -> Result<T, IndexError> {
        fs::create_dir_all(&self.dir)?;
        let _lock = lock(&self.dir.join(LOCK_FILE), interrupt)?;
        self.remove_temp_files()?;
        let committed = self.read(config)?;
        let mut builder = match (&committed, start) {
            (Some(bytes), Start::Committed) => {
                CorpusIndex::open(bytes, config, interrupt)?.to_builder()
            }
            _ => IndexBuilder::new(config.clone()),
        };
        let value = edit(&mut builder)?;
        let bytes = builder.encode(interrupt)?;
        if committed.as_deref() != Some(&bytes[..]) {
            self.write(&bytes)?;
        }
        Ok(value)
    }

    fn read(&self, config: &IndexConfig) -> Result<Option<Vec<u8>>, IndexError> {
        let max = config.limits.max_index_bytes;
        let file = match retry(|| weavon_core::open_regular_nofollow(&self.index_path())) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error.into()),
        };
        check_limit("max_index_bytes", file.metadata()?.len(), max)?;
        let mut bytes = Vec::new();
        file.take(max.saturating_add(1)).read_to_end(&mut bytes)?;
        check_limit("max_index_bytes", bytes.len() as u64, max)?;
        Ok(Some(bytes))
    }

    fn write(&self, bytes: &[u8]) -> Result<(), IndexError> {
        let temp = self.dir.join(temp_name());
        let written =
            write_new(&temp, bytes).and_then(|()| retry(|| fs::rename(&temp, self.index_path())));
        if let Err(error) = written {
            let _ = fs::remove_file(&temp);
            return Err(error.into());
        }
        sync_dir(&self.dir)?;
        Ok(())
    }

    fn remove_temp_files(&self) -> io::Result<()> {
        for entry in fs::read_dir(&self.dir)? {
            let entry = entry?;
            let name = entry.file_name();
            let is_temp = name
                .to_str()
                .is_some_and(|name| name.starts_with(TEMP_PREFIX) && name.ends_with(TEMP_SUFFIX));
            if is_temp && entry.file_type()?.is_file() {
                match fs::remove_file(entry.path()) {
                    Err(error) if error.kind() != io::ErrorKind::NotFound => return Err(error),
                    _ => {}
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum Start {
    Committed,
    Empty,
}

fn temp_name() -> String {
    static COUNTER: AtomicU64 = AtomicU64::new(0);
    let seed = RandomState::new().hash_one(COUNTER.fetch_add(1, Ordering::Relaxed));
    format!("{TEMP_PREFIX}{seed:016x}{TEMP_SUFFIX}")
}

fn write_new(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let mut file = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)?;
    file.write_all(bytes)?;
    file.sync_all()
}

#[cfg(unix)]
fn sync_dir(dir: &Path) -> io::Result<()> {
    File::open(dir)?.sync_all()
}

#[cfg(not(unix))]
fn sync_dir(_dir: &Path) -> io::Result<()> {
    Ok(())
}

#[cfg(not(windows))]
fn retry<T>(mut operation: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    operation()
}

#[cfg(unix)]
fn lock(path: &Path, _interrupt: &Interrupt) -> Result<nix::fcntl::Flock<File>, IndexError> {
    use std::os::unix::fs::OpenOptionsExt;

    use nix::errno::Errno;
    use nix::fcntl::{Flock, FlockArg, OFlag};
    let mut file = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .custom_flags((OFlag::O_NOFOLLOW | OFlag::O_NONBLOCK).bits())
        .open(path)?;
    if !file.metadata()?.is_file() {
        return Err(not_a_lock_file());
    }
    loop {
        match Flock::lock(file, FlockArg::LockExclusive) {
            Ok(locked) => return Ok(locked),
            Err((returned, Errno::EINTR)) => file = returned,
            Err((_, errno)) => return Err(io::Error::from(errno).into()),
        }
    }
}

#[cfg(windows)]
fn lock(path: &Path, interrupt: &Interrupt) -> Result<File, IndexError> {
    use std::os::windows::fs::OpenOptionsExt;
    const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
    let mut pause = std::time::Duration::from_millis(1);
    loop {
        match fs::OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(false)
            .share_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
        {
            Ok(file) if is_plain_file(&file.metadata()?) => return Ok(file),
            Ok(_) => return Err(not_a_lock_file()),
            Err(error) if is_busy(&error, path) => {}
            Err(error) => return Err(error.into()),
        }
        interrupt.check()?;
        std::thread::sleep(pause);
        pause = (pause * 2).min(std::time::Duration::from_millis(16));
    }
}

fn not_a_lock_file() -> IndexError {
    io::Error::new(
        io::ErrorKind::InvalidInput,
        format!("{LOCK_FILE} is not a regular file"),
    )
    .into()
}

/// Repeats an open or a rename that another process blocks for a short
/// time, such as a reader of the old file or a virus scanner.
#[cfg(windows)]
fn retry<T>(mut operation: impl FnMut() -> io::Result<T>) -> io::Result<T> {
    use std::time::{Duration, Instant};
    const LONGEST_WAIT: Duration = Duration::from_secs(10);
    let deadline = Instant::now() + LONGEST_WAIT;
    let mut pause = Duration::from_millis(1);
    loop {
        match operation() {
            Err(error) if is_sharing_error(&error) && Instant::now() < deadline => {
                std::thread::sleep(pause);
                pause = (pause * 2).min(Duration::from_millis(16));
            }
            done => return done,
        }
    }
}

#[cfg(windows)]
fn is_sharing_error(error: &io::Error) -> bool {
    const ERROR_ACCESS_DENIED: i32 = 5;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    const ERROR_LOCK_VIOLATION: i32 = 33;
    matches!(
        error.raw_os_error(),
        Some(ERROR_ACCESS_DENIED | ERROR_SHARING_VIOLATION | ERROR_LOCK_VIOLATION)
    )
}

#[cfg(windows)]
fn is_busy(error: &io::Error, lock_file: &Path) -> bool {
    const ERROR_ACCESS_DENIED: i32 = 5;
    if error.raw_os_error() != Some(ERROR_ACCESS_DENIED) {
        return is_sharing_error(error);
    }
    // CreateFileW fails with ERROR_ACCESS_DENIED while a delete of the file is pending.
    // https://learn.microsoft.com/en-us/windows/win32/api/fileapi/nf-fileapi-deletefilew
    match fs::symlink_metadata(lock_file) {
        Ok(meta) => is_plain_file(&meta) && !meta.permissions().readonly(),
        Err(stat) => stat.kind() != io::ErrorKind::NotFound,
    }
}

#[cfg(windows)]
fn is_plain_file(meta: &fs::Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
    meta.is_file() && meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT == 0
}

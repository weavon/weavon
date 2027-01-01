//! Files that replace a target in one step, so a run that stops never leaves a
//! part of a file at the target.

use std::fs::{File, Permissions};
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};

use crate::Result;
use crate::lists::{CollectVec as _, PushAll as _};

/// The start of the name of a temporary file.
pub(crate) const TEMPORARY: &str = ".weavon-";

static ACTIVE: std::sync::Mutex<Vec<PathBuf>> = std::sync::Mutex::new(Vec::new());

fn register(path: &Path) {
    ACTIVE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .push(path.to_owned());
}

fn retire(path: &Path) {
    let mut active = ACTIVE
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if let Some(i) = active.iter().rposition(|p| p == path) {
        active.swap_remove(i);
    }
}

fn remove(path: &Path) {
    if path.is_dir() {
        let _ = std::fs::remove_dir_all(path);
    } else {
        let _ = std::fs::remove_file(path);
    }
}

pub(crate) fn cleanup() {
    if let Ok(mut active) = ACTIVE.try_lock() {
        for path in active.drain(..) {
            remove(&path);
        }
    }
}

/// A new file beside its target. [`StagedFile::publish`] moves it to the
/// target, and a drop before that removes it.
pub(crate) struct StagedFile {
    temporary: PathBuf,
    target: PathBuf,
}

impl StagedFile {
    /// Makes an empty file with a name that starts with `prefix`. It gets the
    /// access mode `replaced` of the file at the target.
    pub(crate) fn create(
        prefix: &str,
        target: &Path,
        replaced: Option<Permissions>,
    ) -> io::Result<(Self, File)> {
        let temporary = temp_path(prefix, target)?;
        crate::memory::child::record_output(&temporary);
        let file = create_output(&temporary, replaced)?;
        register(&temporary);
        let staged = Self {
            temporary,
            target: target.to_path_buf(),
        };
        Ok((staged, file))
    }

    pub(crate) fn directory(target: &Path) -> io::Result<Self> {
        if std::fs::symlink_metadata(target).is_ok() {
            return Err(io::ErrorKind::AlreadyExists.into());
        }
        let temporary = temp_path(TEMPORARY, target)?;
        crate::memory::child::record_output(&temporary);
        std::fs::create_dir(&temporary)?;
        register(&temporary);
        Ok(Self {
            temporary,
            target: target.to_owned(),
        })
    }

    pub(crate) fn path(&self) -> &Path {
        &self.temporary
    }

    pub(crate) fn spool() -> io::Result<(Self, File)> {
        let target = std::env::temp_dir().join("stdout");
        let temporary = temp_path(TEMPORARY, &target)?;
        crate::memory::child::record_output(&temporary);
        let mut options = File::options();
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
        let file = options
            .read(true)
            .write(true)
            .create_new(true)
            .open(&temporary)?;
        register(&temporary);
        Ok((Self { temporary, target }, file))
    }

    /// As [`StagedFile::create`], with the missing folders and with `bytes` in
    /// the file.
    pub(crate) fn write(
        prefix: &str,
        target: &Path,
        replaced: Option<Permissions>,
        bytes: &[u8],
    ) -> Result<Self> {
        if let Some(folder) = target.parent() {
            std::fs::create_dir_all(folder).map_err(|error| {
                crate::io_error(&folder.to_string_lossy(), "createDirectory", &error)
            })?;
        }
        let failed = |error| crate::io_error(&target.to_string_lossy(), "withFile", &error);
        let (staged, mut file) = Self::create(prefix, target, replaced).map_err(failed)?;
        file.write_all(bytes).map_err(failed)?;
        Ok(staged)
    }

    pub(crate) fn publish_new(&self) -> Result<()> {
        std::fs::hard_link(&self.temporary, &self.target)
            .map_err(|_| crate::app_err(cold!("Redaction requires a new output file.")))
    }

    pub(crate) fn publish(&mut self) -> Result<()> {
        crate::termination::check()?;
        std::fs::rename(&self.temporary, &self.target)
            .map_err(|error| crate::io_error(&self.target.to_string_lossy(), "withFile", &error))?;
        retire(&self.temporary);
        self.temporary.clear();
        Ok(())
    }
}

impl Drop for StagedFile {
    fn drop(&mut self) {
        if !self.temporary.as_os_str().is_empty() {
            remove(&self.temporary);
            retire(&self.temporary);
        }
    }
}

/// The folders that a run made. A drop removes each one that is empty.
#[derive(Default)]
pub(crate) struct NewFolders(Vec<PathBuf>);

impl NewFolders {
    pub(crate) fn create(&mut self, folder: &Path) -> Result<()> {
        let missing = folder
            .ancestors()
            .take_while(|folder| {
                !folder.as_os_str().is_empty() && std::fs::symlink_metadata(folder).is_err()
            })
            .map(Path::to_path_buf)
            .collect_vec();
        self.0.push_all(missing.into_iter().rev());
        std::fs::create_dir_all(folder)
            .map_err(|error| crate::io_error(&folder.to_string_lossy(), "createDirectory", &error))
    }
}

impl Drop for NewFolders {
    fn drop(&mut self) {
        for folder in self.0.iter().rev() {
            let _ = std::fs::remove_dir(folder);
        }
    }
}

/// Gives the access mode of the file that a new file at `target` replaces.
/// `needs` starts the message for a link, a folder or a device.
pub(crate) fn replaced_permissions(target: &Path, needs: &str) -> Result<Option<Permissions>> {
    match std::fs::symlink_metadata(target) {
        Ok(metadata) if metadata.is_symlink() => Err(is_a_link(target, needs)),
        Ok(metadata) if !metadata.is_file() => Err(not_a_file(target, needs)),
        Ok(metadata) if metadata.permissions().readonly() => {
            let denied = io::ErrorKind::PermissionDenied.into();
            Err(crate::io_error(
                &target.to_string_lossy(),
                "withFile",
                &denied,
            ))
        }
        Ok(metadata) => Ok(Some(metadata.permissions())),
        Err(_) => Ok(None),
    }
}

pub(crate) fn is_a_link(path: &Path, needs: &str) -> crate::BoxError {
    opt_err!(
        "{} a new file or a regular file, but {} is a symbolic link.",
        display: needs,
        path.display()
    )
}

pub(crate) fn not_a_file(path: &Path, needs: &str) -> crate::BoxError {
    opt_err!(
        "{} a new file or a regular file, not '{}'.",
        display: needs,
        path.display()
    )
}

pub(crate) fn create_output(path: &Path, replaced: Option<Permissions>) -> io::Result<File> {
    let mut options = File::options();
    options.write(true).create_new(true);
    #[cfg(unix)]
    if replaced.is_some() {
        use std::os::unix::fs::OpenOptionsExt as _;
        options.mode(0o600);
    }
    let file = options.open(path)?;
    if let Some(permissions) = replaced
        && let Err(error) = file.set_permissions(permissions)
    {
        drop(file);
        let _ = std::fs::remove_file(path);
        return Err(error);
    }
    Ok(file)
}

/// The name does not hold the name of the target, because a file system limits
/// the length of a name.
pub(crate) fn temp_path(prefix: &str, target: &Path) -> io::Result<PathBuf> {
    let mut nonce = [0u8; 16];
    getrandom::fill(&mut nonce).map_err(|error| io::Error::other(error.to_string()))?;
    let nonce = u128::from_ne_bytes(nonce);
    Ok(target.with_file_name(format!("{prefix}{nonce:032x}.tmp")))
}

use std::io::{self, Read};

use super::index::PackIndex;
use super::wvpk::{VerifiedPack, verify_pack};
use super::{PackError, PackLimits, PackName};
use crate::byte_source::ByteSource;

/// The pack folder of an install. It holds the installed pack `NAME.wvpk`
/// and, during an install, the download `NAME.wvpk.tmp`.
///
/// [`install_pack`] drops each source that the store gave before it calls
/// [`PackStore::commit_tmp`], so a store can rename a file that no handle
/// holds open. One install of a name runs at a time.
pub trait PackStore {
    /// Opens `NAME.wvpk`, or returns `None` when it does not exist.
    ///
    /// # Errors
    ///
    /// The file exists and does not open.
    fn open_installed(&self, name: &PackName) -> io::Result<Option<Box<dyn ByteSource>>>;

    /// Deletes `NAME.wvpk.tmp`. A missing file is no error.
    ///
    /// # Errors
    ///
    /// The file exists and the delete fails.
    fn remove_tmp(&self, name: &PackName) -> io::Result<()>;

    /// Writes each byte of `download` to a new file `NAME.wvpk.tmp`, and
    /// returns a source that reads the written bytes.
    ///
    /// # Errors
    ///
    /// The file exists, or a read or a write fails.
    fn write_tmp(
        &self,
        name: &PackName,
        download: &mut dyn Read,
    ) -> io::Result<Box<dyn ByteSource>>;

    /// Renames `NAME.wvpk.tmp` to `NAME.wvpk` in one atomic step. An
    /// earlier `NAME.wvpk` is replaced.
    ///
    /// # Errors
    ///
    /// The rename fails.
    fn commit_tmp(&self, name: &PackName) -> io::Result<()>;
}

/// The result of an install that succeeded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InstallOutcome {
    /// The store holds the download as the new `NAME.wvpk`.
    Installed(VerifiedPack),
    /// The store already held a valid `NAME.wvpk` with the SHA-256 of the
    /// index, and the install did nothing.
    AlreadyInstalled(VerifiedPack),
}

impl InstallOutcome {
    /// Returns the installed pack.
    pub fn pack(&self) -> &VerifiedPack {
        match self {
            InstallOutcome::Installed(pack) | InstallOutcome::AlreadyInstalled(pack) => pack,
        }
    }
}

/// Installs the pack `name` of `index` from `download`, by rules 12 and 13.
///
/// 1. The index must list `name` and must not revoke its SHA-256.
/// 2. When `NAME.wvpk` passes [`verify_pack`] with the size and the SHA-256
///    of the index, the install deletes a `NAME.wvpk.tmp` and does nothing
///    more.
/// 3. Otherwise it deletes a `NAME.wvpk.tmp` from an earlier run, writes at
///    most one byte more than the size of the index from `download` to
///    `NAME.wvpk.tmp`, and checks the file by [`verify_pack`].
/// 4. When the check passes, it renames `NAME.wvpk.tmp` to `NAME.wvpk`.
///    When it fails, it deletes `NAME.wvpk.tmp`, and an earlier
///    `NAME.wvpk` stays as it was.
///
/// A second run after a stop at any step gives the result of one run.
///
/// # Errors
///
/// [`PackError::UnknownPack`], the error of [`verify_pack`] for the
/// download, or an error of `store`.
pub fn install_pack(
    store: &dyn PackStore,
    index: &PackIndex,
    name: &PackName,
    download: &mut dyn Read,
    limits: &PackLimits,
) -> Result<InstallOutcome, PackError> {
    let entry = index
        .pack(name)
        .ok_or_else(|| PackError::UnknownPack(name.to_string()))?;
    index.check_pack_revocation(&entry.sha256)?;
    if let Some(installed) = store.open_installed(name)?
        && let Ok(pack) = verify_pack(&*installed, index, Some(entry), limits)
    {
        store.remove_tmp(name)?;
        return Ok(InstallOutcome::AlreadyInstalled(pack));
    }
    store.remove_tmp(name)?;
    let checked = store
        .write_tmp(name, &mut download.take(entry.size.saturating_add(1)))
        .map_err(PackError::from)
        .and_then(|written| verify_pack(&*written, index, Some(entry), limits));
    match checked {
        Ok(pack) => {
            store.commit_tmp(name)?;
            Ok(InstallOutcome::Installed(pack))
        }
        Err(error) => {
            // The next install removes the temporary file first, so the
            // verification error has priority over a cleanup error.
            let _ = store.remove_tmp(name);
            Err(error)
        }
    }
}

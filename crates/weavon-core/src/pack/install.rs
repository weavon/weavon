use std::fmt;
use std::io::{self, Read};

use super::index::PackIndex;
use super::wvpk::{FRAME_LEN, UnverifiedPack, VerifiedPack};
use super::{PackError, PackLimits, PackName};
use crate::byte_source::ByteSource;

/// The pack folder of an install. It holds the installed pack `NAME.wvpk`
/// and, during an install, a download in a temporary file.
///
/// Each call of [`PackStore::write_tmp`] writes a new temporary file that
/// no other call names, and gives a [`StagedPack`] for it.
/// [`PackStore::commit_tmp`] and [`PackStore::remove_tmp`] act on the file
/// of that [`StagedPack`] only. So an install never renames the download
/// of a different install to `NAME.wvpk`.
pub trait PackStore {
    /// Opens `NAME.wvpk`, or returns `None` when it does not exist.
    ///
    /// # Errors
    ///
    /// The file exists and does not open.
    fn open_installed(&self, name: &PackName) -> io::Result<Option<Box<dyn ByteSource>>>;

    /// Deletes each temporary file of `name`, for example a file that a
    /// crash left. A different install of `name` that runs at the same time
    /// then fails in [`PackStore::commit_tmp`].
    ///
    /// # Errors
    ///
    /// A delete fails.
    fn remove_stale_tmp(&self, name: &PackName) -> io::Result<()>;

    /// Writes each byte of `download` to a new temporary file of `name`,
    /// and returns the file with a source that reads the written bytes.
    ///
    /// # Errors
    ///
    /// The file does not open, or a read or a write fails.
    fn write_tmp(&self, name: &PackName, download: &mut dyn Read) -> io::Result<StagedPack>;

    /// Drops the source of `staged`, then renames its temporary file to
    /// `NAME.wvpk` in one atomic step. An earlier `NAME.wvpk` is replaced.
    ///
    /// # Errors
    ///
    /// The rename fails, for example because a different install deleted
    /// the temporary file.
    fn commit_tmp(&self, name: &PackName, staged: StagedPack) -> io::Result<()>;

    /// Drops the source of `staged`, then deletes its temporary file. A
    /// missing file is no error.
    ///
    /// # Errors
    ///
    /// The file exists and the delete fails.
    fn remove_tmp(&self, staged: StagedPack) -> io::Result<()>;
}

/// A download that [`PackStore::write_tmp`] wrote to a temporary file.
pub struct StagedPack {
    tmp_name: String,
    source: Box<dyn ByteSource>,
}

impl StagedPack {
    /// Returns the download in the temporary file `tmp_name` of a store,
    /// with `source`, the source that reads the file.
    pub fn new(tmp_name: impl Into<String>, source: Box<dyn ByteSource>) -> StagedPack {
        StagedPack {
            tmp_name: tmp_name.into(),
            source,
        }
    }

    /// Drops the source, and returns the name of the temporary file.
    pub fn into_tmp_name(self) -> String {
        self.tmp_name
    }
}

impl fmt::Debug for StagedPack {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("StagedPack")
            .field("tmp_name", &self.tmp_name)
            .finish_non_exhaustive()
    }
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
/// 1. The index must list `name` and must not revoke its SHA-256. Before a
///    read of `download`, the size of the index must hold the header and
///    the signature, and must be in `limits`.
/// 2. When `NAME.wvpk` passes [`UnverifiedPack::verify`] with the size and the SHA-256
///    of the index, the install deletes the temporary files of `name` and
///    does nothing more.
/// 3. Otherwise it deletes the temporary files of `name` from an earlier
///    run, writes at most one byte more than the size of the index from
///    `download` to a new temporary file, and checks the file by
///    [`UnverifiedPack::verify`].
/// 4. When the check passes, it renames the temporary file to `NAME.wvpk`.
///    When it fails, it deletes the temporary file, and an earlier
///    `NAME.wvpk` stays as it was.
///
/// A second run after a stop at any step gives the result of one run.
///
/// # Errors
///
/// [`PackError::UnknownPack`], [`PackError::Truncated`] for a size of the
/// index that cannot hold the header and the signature,
/// [`PackError::TooLarge`] for a size of the index above `limits`, the
/// error of [`UnverifiedPack::verify`] for the download, or an error of `store`.
pub fn install_pack(
    store: &dyn PackStore,
    index: &PackIndex,
    name: &PackName,
    download: &mut dyn Read,
    limits: &PackLimits,
) -> Result<InstallOutcome, PackError> {
    match stage_pack(store, index, name, download, limits, &mut |_, _| Ok(()))? {
        StageOutcome::Staged(pack, staged) => {
            store.commit_tmp(name, staged)?;
            Ok(InstallOutcome::Installed(pack))
        }
        StageOutcome::AlreadyInstalled(pack) => Ok(InstallOutcome::AlreadyInstalled(pack)),
    }
}

/// The result of [`stage_pack`].
#[derive(Debug)]
pub enum StageOutcome {
    /// The download passed each check and is in a temporary file. Give the
    /// file to [`PackStore::commit_tmp`] or to [`PackStore::remove_tmp`].
    Staged(VerifiedPack, StagedPack),
    /// The store already holds a valid `NAME.wvpk` with the SHA-256 of the
    /// index, and needs no commit.
    AlreadyInstalled(VerifiedPack),
}

/// Does steps 1 to 3 of [`install_pack`], and gives the checked download
/// without the rename. So a caller can check more than one pack before the
/// first one gets its name.
///
/// After [`UnverifiedPack::verify`], the call gives the pack and its source to `accept`.
/// An installed pack gets the same check before its reuse. An error of
/// `accept` is a failed check, for example for a plugin with no valid
/// `plugin.json`.
///
/// # Errors
///
/// The errors of [`install_pack`], and the error of `accept`.
pub fn stage_pack(
    store: &dyn PackStore,
    index: &PackIndex,
    name: &PackName,
    download: &mut dyn Read,
    limits: &PackLimits,
    accept: &mut dyn FnMut(&VerifiedPack, &dyn ByteSource) -> Result<(), PackError>,
) -> Result<StageOutcome, PackError> {
    let mut check = |source: &dyn ByteSource, entry: &super::IndexPackEntry| {
        let pack = UnverifiedPack::new(source).verify(index, Some(entry), limits)?;
        accept(&pack, source).map(|()| pack)
    };
    let entry = index
        .pack(name)
        .ok_or_else(|| PackError::UnknownPack(name.to_string()))?;
    index.check_pack_revocation(&entry.sha256)?;
    if entry.size < FRAME_LEN {
        return Err(PackError::Truncated);
    }
    let largest = FRAME_LEN
        .saturating_add(limits.max_manifest_bytes)
        .saturating_add(limits.max_total_bytes);
    let read_limit = entry
        .size
        .checked_add(1)
        .filter(|_| entry.size <= largest)
        .ok_or(PackError::TooLarge {
            total: entry.size,
            limit: largest,
        })?;
    if let Some(installed) = store.open_installed(name)?
        && let Ok(pack) = check(&*installed, entry)
    {
        store.remove_stale_tmp(name)?;
        return Ok(StageOutcome::AlreadyInstalled(pack));
    }
    store.remove_stale_tmp(name)?;
    let staged = store.write_tmp(name, &mut download.take(read_limit))?;
    match check(&*staged.source, entry) {
        Ok(pack) => Ok(StageOutcome::Staged(pack, staged)),
        Err(error) => {
            let _ = store.remove_tmp(staged);
            Err(error)
        }
    }
}

use std::ffi::OsStr;
use std::io;
use std::path::{Component, Path, PathBuf};

use super::super::open_folder::OpenFolder;
use super::changed;

#[derive(Debug, Clone)]
pub(super) struct PinnedFolder {
    pub(super) path: PathBuf,
    pub(super) id: [u64; 2],
}

impl PinnedFolder {
    pub(super) fn nearest_existing(permitted: &Path) -> io::Result<Self> {
        let mut folder = OpenFolder::open_file_system_root()?;
        for name in names(permitted) {
            folder = match folder.open_folder(name) {
                Ok(next) => next,
                Err(error)
                    if matches!(
                        error.kind(),
                        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
                    ) =>
                {
                    break;
                }
                Err(error) => return Err(error),
            };
        }
        Ok(PinnedFolder {
            path: folder.path().to_path_buf(),
            id: folder.identity()?,
        })
    }

    /// Opens the folder. Fails when a different folder is at its path.
    pub(super) fn open(&self) -> io::Result<OpenFolder> {
        // `O_NOFOLLOW` checks only the last part of a path, so the walk opens
        // each folder in the folder before it.
        let folder = open_folders(OpenFolder::open_file_system_root()?, &self.path)?;
        if folder.identity()? == self.id {
            Ok(folder)
        } else {
            Err(changed(&self.path.to_string_lossy()))
        }
    }
}

/// Opens the folder `below` of `folder`, and no folder through a link.
pub(super) fn open_folders(folder: OpenFolder, below: &Path) -> io::Result<OpenFolder> {
    names(below).try_fold(folder, |folder, name| folder.open_folder(name))
}

pub(super) fn names(path: &Path) -> impl DoubleEndedIterator<Item = &OsStr> {
    path.components().filter_map(|part| match part {
        Component::Normal(name) => Some(name),
        _ => None,
    })
}

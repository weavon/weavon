use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;
use std::path::{Component, Path, PathBuf};

use nix::fcntl::{OFlag, open, openat};
use nix::libc::{dev_t, ino_t};
use nix::sys::stat::{Mode, fstat};

use super::super::files::open_regular_in;
use super::changed;

// `O_PATH` and `O_SEARCH` open a folder that permits a search but not a
// list. `O_RDONLY` also needs the permission to list.
#[cfg(any(target_os = "linux", target_os = "android"))]
const SEARCH: OFlag = OFlag::O_PATH;
#[cfg(target_vendor = "apple")]
const SEARCH: OFlag = OFlag::O_SEARCH;
#[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
const SEARCH: OFlag = OFlag::O_RDONLY;

const FOLDER: OFlag = SEARCH
    .union(OFlag::O_DIRECTORY)
    .union(OFlag::O_NOFOLLOW)
    .union(OFlag::O_CLOEXEC);

#[derive(Debug)]
pub(super) struct PinnedFolder {
    path: PathBuf,
    id: (dev_t, ino_t),
}

impl PinnedFolder {
    pub(super) fn nearest_existing(permitted: &Path) -> io::Result<Self> {
        let mut path = PathBuf::from("/");
        let mut folder = open(&path, FOLDER, Mode::empty())?;
        for name in names(permitted) {
            folder = match open_folder(&folder, name) {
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
            path.push(name);
        }
        let id = identity(&folder)?;
        Ok(PinnedFolder { path, id })
    }

    pub(super) fn open_file(&self, canonical: &str) -> io::Result<File> {
        let path = Path::new(canonical);
        let below = path.strip_prefix(&self.path).ok();
        let (parent, name) = below
            .and_then(|below| Some((below.parent()?, below.file_name()?)))
            .ok_or_else(|| changed(canonical))?;
        // `O_NOFOLLOW` checks only the last part of a path, so the walk opens
        // each folder in the folder before it.
        let root = open("/", FOLDER, Mode::empty())?;
        let pinned = names(&self.path).try_fold(root, |folder, name| open_folder(&folder, name))?;
        if identity(&pinned)? != self.id {
            return Err(changed(canonical));
        }
        let folder = names(parent).try_fold(pinned, |folder, name| open_folder(&folder, name))?;
        open_regular_in(&folder, name, path)
    }
}

fn names(path: &Path) -> impl Iterator<Item = &OsStr> {
    path.components().filter_map(|part| match part {
        Component::Normal(name) => Some(name),
        _ => None,
    })
}

fn open_folder(parent: &OwnedFd, name: &OsStr) -> io::Result<OwnedFd> {
    Ok(openat(parent, name, FOLDER, Mode::empty())?)
}

fn identity(folder: &OwnedFd) -> io::Result<(dev_t, ino_t)> {
    let stat = fstat(folder)?;
    Ok((stat.st_dev, stat.st_ino))
}

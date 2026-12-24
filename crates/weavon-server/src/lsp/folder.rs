use std::ffi::{OsStr, OsString};
use std::io;
use std::time::SystemTime;

use weavon::PinnedRoot;
use weavon_core::OpenFolder;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct Stamp {
    pub(super) modified: SystemTime,
    pub(super) len: u64,
}

pub(super) struct Entry {
    pub(super) name: OsString,
    pub(super) is_folder: bool,
}

#[cfg(unix)]
pub(super) type Listed = std::fs::File;
#[cfg(not(unix))]
pub(super) type Listed = OpenFolder;

/// Open handles that keep a folder at its path. While a handle without
/// `FILE_SHARE_DELETE` is open, Windows does not rename or delete the folder,
/// or a folder above it. So no other folder takes the path of a `Hold`.
///
/// A `Hold` does not protect the time before it exists. A folder that takes the
/// path in that time is the folder that the `Hold` keeps. `std` has no stable
/// access to the volume and the index of a file on Windows, and
/// `PinnedRoot::identity` is zero there. So the server cannot find that the
/// client meant an earlier folder.
#[cfg(windows)]
#[derive(Debug)]
pub(super) struct Hold {
    pub(super) path: std::path::PathBuf,
    _folders: Vec<std::fs::File>,
}

#[cfg(windows)]
impl Hold {
    /// Holds the folder that `shown` names, and gives its canonical path.
    ///
    /// The first handle follows the links of `shown`, and it is open before the
    /// server finds the canonical path. So the folder stays at its path between
    /// these two steps. When a link of `shown` changes there, the canonical path
    /// names the new target, and the `Hold` keeps that folder.
    pub(super) fn new(shown: &std::path::Path) -> io::Result<Self> {
        use std::os::windows::fs::OpenOptionsExt as _;

        // Windows compares the share mode only with a handle that has a right
        // to the data, to execute, or to delete. The right to traverse a folder
        // is the right to execute, and an account can have it without the right
        // to list the folder.
        const FILE_TRAVERSE: u32 = 0x20;
        const FILE_READ_ATTRIBUTES: u32 = 0x80;
        const FILE_SHARE_READ_AND_WRITE: u32 = 0x3;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
        let open = |path: &std::path::Path, flags: u32| {
            std::fs::OpenOptions::new()
                .access_mode(FILE_TRAVERSE | FILE_READ_ATTRIBUTES)
                .share_mode(FILE_SHARE_READ_AND_WRITE)
                .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | flags)
                .open(path)
        };
        let _shown = open(shown, 0)?;
        let path = PinnedRoot::new(shown)?.path().to_path_buf();
        let mut folders = vec![open(&path, FILE_FLAG_OPEN_REPARSE_POINT)?];
        // The account can lack the right to open a folder above the path. The
        // open folder below protects that one too.
        let above = path.ancestors().skip(1);
        let above = above.filter(|path| path.parent().is_some());
        folders.extend(above.filter_map(|path| open(path, FILE_FLAG_OPEN_REPARSE_POINT).ok()));
        Ok(Hold {
            path,
            _folders: folders,
        })
    }
}

#[cfg(unix)]
pub(super) fn open_child(
    root: &PinnedRoot,
    parent: &OpenFolder,
    name: &OsStr,
) -> io::Result<Listed> {
    use rustix::fs::{Mode, OFlags, openat};

    let _ = root;
    let flags = OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    Ok(openat(parent, name, flags, Mode::empty())?.into())
}

#[cfg(not(unix))]
pub(super) fn open_child(
    root: &PinnedRoot,
    parent: &OpenFolder,
    name: &OsStr,
) -> io::Result<Listed> {
    root.open_folder(&parent.path().join(name))
}

#[cfg(unix)]
pub(super) fn entries(folder: &Listed) -> io::Result<impl Iterator<Item = Entry> + '_> {
    use rustix::fs::{AtFlags, Dir, FileType, statat};
    use std::os::unix::ffi::OsStrExt as _;

    let entries = Dir::new(folder.try_clone()?)?.flatten();
    Ok(entries.filter_map(move |entry| {
        let name = OsStr::from_bytes(entry.file_name().to_bytes());
        let kind = match entry.file_type() {
            // Some file systems do not give the type in the list.
            FileType::Unknown => {
                let stat = statat(folder, name, AtFlags::SYMLINK_NOFOLLOW).ok()?;
                FileType::from_raw_mode(stat.st_mode)
            }
            kind => kind,
        };
        (name != "." && name != "..").then(|| Entry {
            name: name.to_os_string(),
            is_folder: kind == FileType::Directory,
        })
    }))
}

#[cfg(not(unix))]
pub(super) fn entries(folder: &Listed) -> io::Result<impl Iterator<Item = Entry>> {
    let entries = std::fs::read_dir(folder.path())?.flatten();
    Ok(entries.filter_map(|entry| {
        Some(Entry {
            name: entry.file_name(),
            is_folder: entry.file_type().ok()?.is_dir(),
        })
    }))
}

/// Does not open the entry, because a process can wait for a reader of a FIFO.
#[cfg(unix)]
pub(super) fn regular_file(folder: impl std::os::fd::AsFd, name: &OsStr) -> Option<Stamp> {
    use rustix::fs::{AtFlags, FileType, statat};

    let stat = statat(folder, name, AtFlags::SYMLINK_NOFOLLOW).ok()?;
    if FileType::from_raw_mode(stat.st_mode) != FileType::RegularFile {
        return None;
    }
    Some(Stamp {
        modified: system_time(stat.st_mtime, stat.st_mtime_nsec)?,
        len: u64::try_from(stat.st_size).ok()?,
    })
}

#[cfg(not(unix))]
pub(super) fn regular_file(folder: &OpenFolder, name: &OsStr) -> Option<Stamp> {
    let meta = std::fs::symlink_metadata(folder.path().join(name)).ok()?;
    if !meta.is_file() {
        return None;
    }
    Some(Stamp {
        modified: meta.modified().ok()?,
        len: meta.len(),
    })
}

#[cfg(unix)]
fn system_time(seconds: impl Into<i64>, nanoseconds: impl TryInto<u32>) -> Option<SystemTime> {
    use std::time::Duration;

    let seconds = seconds.into();
    let distance = Duration::from_secs(seconds.unsigned_abs());
    let time = if seconds < 0 {
        SystemTime::UNIX_EPOCH.checked_sub(distance)
    } else {
        SystemTime::UNIX_EPOCH.checked_add(distance)
    };
    time?.checked_add(Duration::new(0, nanoseconds.try_into().ok()?))
}

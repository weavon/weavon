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

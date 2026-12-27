use std::ffi::OsStr;
use std::fs::File;
use std::io;
use std::path::{Component, Path, PathBuf};

use super::PathKind;

/// A folder of the system that stays open.
///
/// On Unix, each method uses the open folder and not its path, so a call
/// reaches the same folder after another process renames it or puts a link or
/// a different folder at its path. On other systems, each method uses the
/// path. A name is one file name without a separator, and no method follows a
/// symbolic link at that name.
///
/// [`PinnedRoot::open_folder`](super::PinnedRoot::open_folder) opens a folder.
#[derive(Debug)]
pub struct OpenFolder {
    path: PathBuf,
    #[cfg(unix)]
    folder: File,
}

fn single_name(name: &OsStr) -> io::Result<&OsStr> {
    let mut parts = Path::new(name).components();
    match (parts.next(), parts.next()) {
        (Some(Component::Normal(only)), None) if only == name => Ok(only),
        _ => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            weavon_ast::join_text!(name.display(), ": not a single file name"),
        )),
    }
}

impl OpenFolder {
    /// The path at which the folder was opened.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Reads the regular file `name`, at most `max_bytes` bytes.
    ///
    /// # Errors
    ///
    /// The entry is not a regular file, does not open, or is too large.
    pub fn read_file(&self, name: &OsStr, max_bytes: usize) -> io::Result<Vec<u8>> {
        super::files::read_open_file(self.open_file(name)?, Some(max_bytes))
    }

    pub(super) fn copy_file(&self, input: File, name: &OsStr) -> io::Result<()> {
        if input.metadata()?.is_dir() {
            return Err(io::Error::from(io::ErrorKind::IsADirectory));
        }
        let (temporary, file) = self.create_copy_file()?;
        let copied =
            copy_contents(input, file).and_then(|()| self.rename(temporary.as_ref(), name));
        if copied.is_err() {
            #[cfg(windows)]
            super::files::make_writable(&self.path.join(&temporary));
            let _ = self.remove_file(temporary.as_ref());
        }
        copied
    }

    fn create_copy_file(&self) -> io::Result<(String, File)> {
        for name in super::files::copy_file_names() {
            match self.create_file(name.as_ref(), 0o666) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                made => return made.map(|file| (name, file)),
            }
        }
        Err(io::Error::from(io::ErrorKind::AlreadyExists))
    }
}

fn copy_contents(mut input: File, mut output: File) -> io::Result<()> {
    io::copy(&mut input, &mut output)?;
    // A file system without permissions (exFAT) refuses the change; the copy
    // is still correct.
    let _ = output.set_permissions(input.metadata()?.permissions());
    Ok(())
}

#[cfg(unix)]
impl std::os::fd::AsFd for OpenFolder {
    fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.folder.as_fd()
    }
}

#[cfg(unix)]
pub(super) use unix::Entry;
#[cfg(target_os = "linux")]
pub(super) use unix::open_entry;

#[cfg(unix)]
mod unix {
    use std::ffi::{OsStr, OsString};
    use std::fs::File;
    use std::io;
    #[cfg(target_os = "linux")]
    use std::os::fd::BorrowedFd;
    use std::os::unix::ffi::{OsStrExt as _, OsStringExt as _};
    use std::os::unix::fs::MetadataExt as _;
    use std::path::{Path, PathBuf};

    use nix::errno::Errno;
    use nix::fcntl::{AtFlags, OFlag, open, openat, readlinkat, renameat};
    #[cfg(not(target_os = "linux"))]
    use nix::sys::stat::lstat;
    use nix::sys::stat::{FileStat, Mode, SFlag, fstat, fstatat, mkdirat};
    use nix::unistd::{UnlinkatFlags, linkat, unlinkat};

    use super::{OpenFolder, PathKind, single_name};
    use crate::context::files::{open_nonblock, open_regular_in, require_regular};

    // `O_PATH` and `O_SEARCH` open a folder that permits a search but not a
    // list. `O_RDONLY` also needs the permission to list.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    const SEARCH: OFlag = OFlag::O_PATH;
    #[cfg(target_vendor = "apple")]
    const SEARCH: OFlag = OFlag::O_SEARCH;
    #[cfg(not(any(target_os = "linux", target_os = "android", target_vendor = "apple")))]
    const SEARCH: OFlag = OFlag::O_RDONLY;

    const FOLDER: OFlag = SEARCH.union(OFlag::O_DIRECTORY).union(OFlag::O_CLOEXEC);

    /// Opens an entry, also a link or an entry that permits no read. The file
    /// gives the facts of the entry and not its contents.
    #[cfg(target_os = "linux")]
    const ENTRY: OFlag = OFlag::O_PATH
        .union(OFlag::O_NOFOLLOW)
        .union(OFlag::O_CLOEXEC);

    #[cfg(target_os = "linux")]
    pub(in crate::context) fn open_entry(path: &str) -> io::Result<File> {
        Ok(open(path, ENTRY, Mode::empty())?.into())
    }

    #[derive(Debug, Clone, Copy)]
    pub(in crate::context) struct Entry(FileStat);

    impl Entry {
        #[cfg(not(target_os = "linux"))]
        pub(in crate::context) fn at_path(path: &str) -> io::Result<Self> {
            Ok(Entry(lstat(path)?))
        }

        #[cfg(target_os = "linux")]
        pub(in crate::context) fn of_open(file: BorrowedFd<'_>) -> io::Result<Self> {
            Ok(Entry(fstat(file)?))
        }

        fn file_type(self) -> SFlag {
            SFlag::from_bits_truncate(self.0.st_mode) & SFlag::S_IFMT
        }

        pub(in crate::context) fn is_regular_file(self) -> bool {
            self.file_type() == SFlag::S_IFREG
        }

        pub(in crate::context) fn kind(self) -> PathKind {
            match self.file_type() {
                SFlag::S_IFDIR => PathKind::Directory,
                SFlag::S_IFLNK => PathKind::SymbolicLink,
                _ => PathKind::File,
            }
        }

        pub(in crate::context) fn mode(self) -> u32 {
            permission_bits(self.0.st_mode)
        }

        #[cfg(not(target_os = "linux"))]
        pub(in crate::context) fn is_on_device_of(self, other: Entry) -> bool {
            self.0.st_dev == other.0.st_dev
        }

        #[cfg(not(target_os = "linux"))]
        pub(in crate::context) fn is_unchanged_from(self, before: Entry) -> bool {
            let facts = |Entry(stat): Entry| {
                // macOS gives the generation number only to the superuser.
                #[cfg(target_os = "macos")]
                let generation = stat.st_gen;
                #[cfg(not(target_os = "macos"))]
                let generation = ();
                let number = (stat.st_dev, stat.st_ino, generation);
                (number, stat.st_mode, stat.st_uid, stat.st_gid)
            };
            facts(self) == facts(before)
        }

        pub(in crate::context) fn stat(&self) -> &FileStat {
            &self.0
        }
    }

    impl OpenFolder {
        pub(in crate::context) fn open_file_system_root() -> io::Result<Self> {
            Self::open(Path::new("/"))
        }

        pub(in crate::context) fn open(path: &Path) -> io::Result<Self> {
            Self::open_with(path, OFlag::empty())
        }

        pub(in crate::context) fn open_nofollow(path: &Path) -> io::Result<Self> {
            Self::open_with(path, OFlag::O_NOFOLLOW)
        }

        fn open_with(path: &Path, flags: OFlag) -> io::Result<Self> {
            Ok(OpenFolder {
                folder: open(path, FOLDER | flags, Mode::empty())?.into(),
                path: path.to_path_buf(),
            })
        }

        pub(in crate::context) fn open_folder(&self, name: &OsStr) -> io::Result<Self> {
            let name = single_name(name)?;
            let flags = FOLDER | OFlag::O_NOFOLLOW;
            Ok(OpenFolder {
                folder: openat(&self.folder, name, flags, Mode::empty())?.into(),
                path: self.path.join(name),
            })
        }

        #[cfg(not(target_os = "linux"))]
        pub(in crate::context) fn open_unchanged_folder(
            &self,
            name: &OsStr,
            before: Entry,
        ) -> io::Result<Option<Self>> {
            let folder = self.open_folder(name)?;
            let is_same = folder.own_entry()?.is_unchanged_from(before);
            Ok(is_same.then_some(folder))
        }

        pub(in crate::context) fn identity(&self) -> io::Result<[u64; 2]> {
            let meta = self.folder.metadata()?;
            Ok([meta.dev(), meta.ino()])
        }

        /// Opens the folder again, with the permission to list, lock and sync
        /// it.
        ///
        /// # Errors
        ///
        /// The folder does not permit a list.
        pub fn open_to_list(&self) -> io::Result<File> {
            let flags = OFlag::O_RDONLY | OFlag::O_DIRECTORY | OFlag::O_CLOEXEC;
            Ok(openat(&self.folder, ".", flags, Mode::empty())?.into())
        }

        pub(in crate::context) fn names(&self) -> io::Result<Vec<OsString>> {
            let mut names = Vec::new();
            for entry in rustix::fs::Dir::new(self.open_to_list()?)? {
                let entry = entry?;
                let name = entry.file_name().to_bytes();
                if name != b"." && name != b".." {
                    names.push(OsStr::from_bytes(name).to_os_string());
                }
            }
            weavon_ast::SortCold::sort_cold(names.as_mut_slice());
            Ok(names)
        }

        pub(in crate::context) fn own_entry(&self) -> io::Result<Entry> {
            Ok(Entry(fstat(&self.folder)?))
        }

        #[cfg(target_os = "linux")]
        pub(in crate::context) fn open_entry(&self, name: &OsStr) -> io::Result<File> {
            Ok(openat(&self.folder, single_name(name)?, ENTRY, Mode::empty())?.into())
        }

        pub(in crate::context) fn entry(&self, name: &OsStr) -> io::Result<Option<Entry>> {
            let name = single_name(name)?;
            match fstatat(&self.folder, name, AtFlags::AT_SYMLINK_NOFOLLOW) {
                Ok(stat) => Ok(Some(Entry(stat))),
                Err(Errno::ENOENT) => Ok(None),
                Err(error) => Err(error.into()),
            }
        }

        /// Tells what the entry `name` is.
        ///
        /// # Errors
        ///
        /// The system does not give the facts of the entry.
        pub fn kind(&self, name: &OsStr) -> io::Result<PathKind> {
            Ok(self.entry(name)?.map_or(PathKind::Missing, Entry::kind))
        }

        /// Opens the regular file `name` to read it.
        ///
        /// # Errors
        ///
        /// The entry is not a regular file, or does not open.
        pub fn open_file(&self, name: &OsStr) -> io::Result<File> {
            let name = single_name(name)?;
            open_regular_in(&self.folder, name, &self.path.join(name))
        }

        /// Makes the new file `name`, with the permission bits `mode` that
        /// the process permits, and opens it to write.
        ///
        /// # Errors
        ///
        /// The entry exists, or the folder permits no new file.
        pub fn create_file(&self, name: &OsStr, mode: u32) -> io::Result<File> {
            let flags = OFlag::O_WRONLY
                | OFlag::O_CREAT
                | OFlag::O_EXCL
                | OFlag::O_NOFOLLOW
                | OFlag::O_CLOEXEC;
            Ok(openat(&self.folder, single_name(name)?, flags, bits(mode))?.into())
        }

        pub(in crate::context) fn write_file(
            &self,
            name: &OsStr,
            contents: &[u8],
        ) -> io::Result<()> {
            use std::io::Write as _;
            let name = single_name(name)?;
            let flags = OFlag::O_WRONLY | OFlag::O_CREAT | OFlag::O_NOFOLLOW | OFlag::O_CLOEXEC;
            let file = open_nonblock(
                |nonblock| Ok(openat(&self.folder, name, flags | nonblock, bits(0o666))?.into()),
                || matches!(self.entry(name), Ok(Some(entry)) if entry.is_regular_file()),
            )?;
            let mut file = require_regular(file, &self.path.join(name))?;
            file.set_len(0)?;
            file.write_all(contents)
        }

        /// Gives the file `from` the name `to` in this folder. A file with
        /// the name `to` is replaced.
        ///
        /// # Errors
        ///
        /// The entry `from` does not exist, or the folder permits no change.
        pub fn rename(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
            self.rename_to(from, self, to)
        }

        pub(in crate::context) fn rename_to(
            &self,
            from: &OsStr,
            folder: &OpenFolder,
            to: &OsStr,
        ) -> io::Result<()> {
            let (from, to) = (single_name(from)?, single_name(to)?);
            Ok(renameat(&self.folder, from, &folder.folder, to)?)
        }

        /// Makes `new`, a second name for the file `existing`.
        ///
        /// # Errors
        ///
        /// The entry `new` exists, or the file system has no hard links.
        pub fn hard_link(&self, existing: &OsStr, new: &OsStr) -> io::Result<()> {
            let (existing, new) = (single_name(existing)?, single_name(new)?);
            let no_flags = AtFlags::empty();
            Ok(linkat(&self.folder, existing, &self.folder, new, no_flags)?)
        }

        /// Removes the file or the link `name`.
        ///
        /// # Errors
        ///
        /// The entry does not exist or is a folder, or the folder permits no
        /// change.
        pub fn remove_file(&self, name: &OsStr) -> io::Result<()> {
            let flag = UnlinkatFlags::NoRemoveDir;
            Ok(unlinkat(&self.folder, single_name(name)?, flag)?)
        }

        pub(in crate::context) fn remove_folder(
            &self,
            name: &OsStr,
            recursive: bool,
        ) -> io::Result<()> {
            if recursive {
                if self.kind(name)? == PathKind::SymbolicLink {
                    return self.remove_file(name);
                }
                let folder = self.open_folder(name)?;
                for name in folder.names()? {
                    match folder.kind(&name)? {
                        PathKind::Missing => {}
                        PathKind::Directory => folder.remove_folder(&name, true)?,
                        PathKind::File | PathKind::SymbolicLink => folder.remove_file(&name)?,
                    }
                }
            }
            let flag = UnlinkatFlags::RemoveDir;
            Ok(unlinkat(&self.folder, single_name(name)?, flag)?)
        }

        pub(in crate::context) fn create_folder(&self, name: &OsStr, mode: u32) -> io::Result<()> {
            Ok(mkdirat(&self.folder, single_name(name)?, bits(mode))?)
        }

        pub(in crate::context) fn open_or_create_folder(
            &self,
            name: &OsStr,
            mode: u32,
        ) -> io::Result<Self> {
            match self.create_folder(name, mode) {
                Err(error) if error.kind() != io::ErrorKind::AlreadyExists => Err(error),
                _ => self.open_folder(name),
            }
        }

        pub(in crate::context) fn link_target(&self, name: &OsStr) -> io::Result<PathBuf> {
            let target = readlinkat(&self.folder, single_name(name)?)?;
            Ok(OsString::from_vec(target.into_vec()).into())
        }
    }

    fn permission_bits(mode: impl Into<u32>) -> u32 {
        mode.into() & 0o7777
    }

    fn bits(mode: u32) -> Mode {
        Mode::from_bits_truncate(mode as nix::libc::mode_t)
    }

    #[cfg(all(test, target_os = "macos"))]
    #[test]
    fn an_entry_with_a_different_generation_number_is_not_the_same_entry() {
        let before = Entry::at_path("/").unwrap();
        let mut later = before;
        assert!(later.is_unchanged_from(before));
        later.0.st_gen += 1;
        assert!(!later.is_unchanged_from(before));
    }
}

#[cfg(not(unix))]
#[expect(
    clippy::disallowed_methods,
    reason = "these functions are the native file system adapter of an open folder"
)]
mod other {
    use std::ffi::OsStr;
    use std::fs::File;
    use std::io;
    use std::path::{Path, PathBuf};

    use super::{OpenFolder, PathKind, single_name};
    use crate::context::files::real_path_kind;

    impl OpenFolder {
        pub(in crate::context) fn open(path: &Path) -> io::Result<Self> {
            if !std::fs::metadata(path)?.is_dir() {
                return Err(io::Error::from(io::ErrorKind::NotADirectory));
            }
            Ok(OpenFolder {
                path: path.to_path_buf(),
            })
        }

        pub(in crate::context) fn open_in(
            canonical_root: &Path,
            path: &Path,
        ) -> io::Result<Option<Self>> {
            let path = std::fs::canonicalize(path)?;
            if path.starts_with(canonical_root) {
                Self::open(&path).map(Some)
            } else {
                Ok(None)
            }
        }

        fn at(&self, name: &OsStr) -> io::Result<PathBuf> {
            single_name(name).map(|name| self.path.join(name))
        }

        /// Tells what the entry `name` is.
        ///
        /// # Errors
        ///
        /// The system does not give the facts of the entry.
        pub fn kind(&self, name: &OsStr) -> io::Result<PathKind> {
            real_path_kind(&self.at(name)?.to_string_lossy(), false)
        }

        /// Opens the regular file `name` to read it.
        ///
        /// # Errors
        ///
        /// The entry is not a regular file, or does not open.
        pub fn open_file(&self, name: &OsStr) -> io::Result<File> {
            crate::context::open_regular_nofollow(&self.at(name)?)
        }

        /// Makes the new file `name` and opens it to write. `mode` has an
        /// effect only on Unix.
        ///
        /// # Errors
        ///
        /// The entry exists, or the folder permits no new file.
        pub fn create_file(&self, name: &OsStr, mode: u32) -> io::Result<File> {
            let _ = mode;
            std::fs::OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(self.at(name)?)
        }

        /// Gives the file `from` the name `to` in this folder. A file with
        /// the name `to` is replaced.
        ///
        /// # Errors
        ///
        /// The entry `from` does not exist, or the folder permits no change.
        pub fn rename(&self, from: &OsStr, to: &OsStr) -> io::Result<()> {
            std::fs::rename(self.at(from)?, self.at(to)?)
        }

        /// Makes `new`, a second name for the file `existing`.
        ///
        /// # Errors
        ///
        /// The entry `new` exists, or the file system has no hard links.
        pub fn hard_link(&self, existing: &OsStr, new: &OsStr) -> io::Result<()> {
            std::fs::hard_link(self.at(existing)?, self.at(new)?)
        }

        /// Removes the file or the link `name`.
        ///
        /// # Errors
        ///
        /// The entry does not exist or is a folder, or the folder permits no
        /// change.
        pub fn remove_file(&self, name: &OsStr) -> io::Result<()> {
            std::fs::remove_file(self.at(name)?)
        }
    }
}

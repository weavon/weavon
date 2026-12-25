use std::ffi::OsString;
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};

use weavon_ast::Text;

#[cfg(target_os = "linux")]
use super::super::access::open_entry_access;
#[cfg(not(target_os = "linux"))]
use super::super::access::{open_acl_writers, open_volume, unmoved_entry_access};
use super::super::files::{
    media_root, name_text, replace_media_file, temporary_folder_names, validate_relative_media_path,
};
use super::super::native::path_text;
use super::super::open_folder::{Entry, OpenFolder};
use super::super::{EntryAccess, Host, PathKind, PathTimes, Timestamp};
use super::pinned_folder::{PinnedFolder, names, open_folders};
use super::{Access, Rule, changed, denied, not_a_regular_file, not_found, permitted_dyn, resolve};

pub(super) struct RealFiles<'a> {
    pub(super) inner: &'a mut dyn Host,
    pub(super) read_rules: &'a [Rule],
    pub(super) write_rules: &'a [Rule],
}

enum Place {
    Root(OpenFolder),
    In(OpenFolder, OsString),
}

impl Place {
    fn entry(&self) -> io::Result<Option<Entry>> {
        match self {
            Place::Root(folder) => folder.own_entry().map(Some),
            Place::In(folder, name) => folder.entry(name),
        }
    }

    fn into_folder(self) -> io::Result<OpenFolder> {
        match self {
            Place::Root(folder) => Ok(folder),
            Place::In(folder, name) => folder.open_folder(&name),
        }
    }

    #[cfg(target_os = "linux")]
    fn access(&self, _path: &str) -> io::Result<EntryAccess> {
        use std::os::fd::AsFd as _;
        match self {
            Place::Root(folder) => open_entry_access(folder.as_fd()),
            Place::In(folder, name) => open_entry_access(folder.open_entry(name)?.as_fd()),
        }
    }

    #[cfg(not(target_os = "linux"))]
    fn access(&self, path: &str) -> io::Result<EntryAccess> {
        use std::ffi::OsStr;
        use std::os::fd::AsFd as _;
        let entry = || self.entry()?.ok_or_else(|| not_found(path));
        let volume = |before: Entry| match self {
            Place::In(folder, name) if !before.is_on_device_of(folder.own_entry()?) => {
                let unchanged = folder.open_unchanged_folder(name, before)?;
                open_volume(unchanged.ok_or_else(|| changed(path))?)
            }
            Place::Root(folder) | Place::In(folder, _) => open_volume(folder),
        };
        let acl_writers = |before: Entry, volume: &_| {
            let (folder, name) = match self {
                Place::Root(folder) => (folder, OsStr::new(".")),
                Place::In(folder, name) => (folder, name.as_os_str()),
            };
            open_acl_writers(folder.as_fd(), name, before, volume)?.ok_or_else(|| changed(path))
        };
        unmoved_entry_access(entry, volume, acl_writers)?.ok_or_else(|| changed(path))
    }
}

impl RealFiles<'_> {
    fn rules(&self, access: Access) -> &[Rule] {
        match access {
            Access::Read => self.read_rules,
            Access::Write => self.write_rules,
        }
    }

    fn permits(&self, path: &Path, access: Access) -> bool {
        self.rules(access).iter().any(|rule| rule.permits(path))
    }

    fn permitted(&mut self, path: &str, access: Access) -> io::Result<PathBuf> {
        let rules = match access {
            Access::Read => self.read_rules,
            Access::Write => self.write_rules,
        };
        let permits = |path: &Path| rules.iter().any(|rule| rule.permits(path));
        permitted_dyn(self.inner, &permits, path, access).map(PathBuf::from)
    }

    fn pinned<'p>(
        &self,
        canonical: &'p Path,
        access: Access,
    ) -> io::Result<(&PinnedFolder, &'p Path)> {
        let rule = self
            .rules(access)
            .iter()
            .find(|rule| rule.permits(canonical));
        rule.and_then(|rule| {
            let folder = rule.folder.as_ref()?;
            Some((folder, canonical.strip_prefix(&folder.path).ok()?))
        })
        .ok_or_else(|| changed(&canonical.to_string_lossy()))
    }

    fn place(&self, canonical: &Path, access: Access) -> io::Result<Place> {
        let (pinned, below) = self.pinned(canonical, access)?;
        let folder = pinned.open()?;
        Ok(match (below.parent(), below.file_name()) {
            (Some(parent), Some(name)) => {
                Place::In(open_folders(folder, parent)?, name.to_os_string())
            }
            _ => Place::Root(folder),
        })
    }

    /// `None` for a path that names the target of a final link, such as `a/`.
    fn unfollowed_path(&mut self, path: &str) -> Option<PathBuf> {
        if path.ends_with('/') || path.ends_with("/.") {
            return None;
        }
        let given = Path::new(path);
        let name = given.file_name()?;
        let parent = given.parent()?.to_str()?;
        let parent = if parent.is_empty() { "." } else { parent };
        Some(resolve(self.inner, parent)?.join(name))
    }

    fn own_place(&mut self, path: &str, access: Access) -> io::Result<Place> {
        let canonical = self.permitted(path, access)?;
        let own = self
            .unfollowed_path(path)
            .unwrap_or_else(|| canonical.clone());
        if self.permits(&own, access) {
            return self.place(&own, access);
        }
        // A file system can accept more than one spelling of a permitted file
        // name, such as `A.md` for `a.md`.
        if access == Access::Read
            && own.parent() == canonical.parent()
            && let Some(name) = own.file_name()
            && let Place::In(folder, permitted_name) = self.place(&canonical, access)?
            && folder.kind(name)? == PathKind::File
        {
            return Ok(Place::In(folder, permitted_name));
        }
        Err(denied(path, access.name()))
    }

    fn target_entry(&mut self, path: &str) -> io::Result<Option<Entry>> {
        let canonical = self.permitted(path, Access::Read)?;
        let entry = existing(self.place(&canonical, Access::Read))?;
        match entry {
            Some(entry) if entry.kind() == PathKind::SymbolicLink => Err(changed(path)),
            entry => Ok(entry),
        }
    }

    pub(super) fn open_regular_file(&self, canonical: &str) -> io::Result<File> {
        let place = self.place(Path::new(canonical), Access::Read)?;
        match (place.entry()?, place) {
            (None, _) => Err(not_found(canonical)),
            (Some(entry), Place::In(folder, name)) if entry.is_regular_file() => {
                folder.open_file(&name)
            }
            (Some(entry), _) if entry.kind() == PathKind::Directory => {
                Err(io::Error::from(io::ErrorKind::IsADirectory))
            }
            _ => Err(not_a_regular_file(canonical)),
        }
    }

    pub(super) fn file_exists(&mut self, path: &str) -> bool {
        matches!(self.target_entry(path), Ok(Some(entry)) if entry.is_regular_file())
    }

    pub(super) fn path_kind(&mut self, path: &str, follow_links: bool) -> io::Result<PathKind> {
        let entry = if follow_links {
            self.target_entry(path)?
        } else {
            existing(self.own_place(path, Access::Read))?
        };
        Ok(entry.map_or(PathKind::Missing, Entry::kind))
    }

    pub(super) fn is_regular_file(&mut self, path: &str) -> io::Result<bool> {
        let entry = existing(self.own_place(path, Access::Read))?;
        Ok(entry.is_some_and(Entry::is_regular_file))
    }

    pub(super) fn path_times(&mut self, path: &str) -> io::Result<PathTimes> {
        let entry = self.target_entry(path)?.ok_or_else(|| not_found(path))?;
        Ok(entry.times())
    }

    pub(super) fn canonical_path(&mut self, path: &str) -> io::Result<Text> {
        let canonical = self.permitted(path, Access::Read)?;
        let canonical = path_text(&canonical)?;
        match self.path_kind(&canonical, false)? {
            PathKind::Missing => Err(not_found(path)),
            PathKind::SymbolicLink => Err(changed(path)),
            _ => Ok(canonical),
        }
    }

    pub(super) fn read_link(&mut self, path: &str) -> io::Result<Text> {
        match self.own_place(path, Access::Read)? {
            Place::In(folder, name) => path_text(&folder.link_target(&name)?),
            Place::Root(_) => Err(io::Error::from(io::ErrorKind::InvalidInput)),
        }
    }

    pub(super) fn list_directory(&mut self, path: &str) -> io::Result<Vec<Text>> {
        let canonical = self.permitted(path, Access::Read)?;
        let folder = self.place(&canonical, Access::Read)?.into_folder()?;
        folder.names()?.into_iter().map(name_text).collect()
    }

    pub(super) fn entry_access(&mut self, paths: &[&str]) -> io::Result<Vec<EntryAccess>> {
        let mut found = Vec::with_capacity(paths.len());
        for path in paths {
            found.push(self.own_place(path, Access::Read)?.access(path)?);
        }
        Ok(found)
    }

    pub(super) fn write_file(&mut self, path: &str, contents: &[u8]) -> io::Result<()> {
        let canonical = self.permitted(path, Access::Write)?;
        let (folder, name) = writable(self.place(&canonical, Access::Write)?)?;
        folder.write_file(&name, contents)
    }

    pub(super) fn write_media_file(
        &mut self,
        root_dir: &str,
        rel_path: &str,
        contents: &[u8],
    ) -> io::Result<()> {
        let (name, _) = validate_relative_media_path(rel_path)?;
        let root_dir = media_root(root_dir)?;
        let full = Path::new(root_dir).join(rel_path);
        self.permitted(full.to_str().unwrap_or(root_dir), Access::Write)?;
        let root = self
            .unfollowed_path(root_dir)
            .or_else(|| resolve(self.inner, root_dir))
            .ok_or_else(|| denied(root_dir, Access::Write.name()))?;
        let target = root.join(rel_path);
        let (pinned, below) = self.pinned(&target, Access::Write)?;
        let folders_of_root = root
            .strip_prefix(&pinned.path)
            .map_or(0, |below| names(below).count());
        let folders = below.parent().map(names).into_iter().flatten();
        let mut folder = pinned.open()?;
        for (depth, name) in folders.enumerate() {
            let mode = if depth < folders_of_root {
                0o777
            } else {
                0o755
            };
            folder = folder.open_or_create_folder(name, mode)?;
        }
        let (folder, name) = writable(Place::In(folder, name.into()))?;
        replace_media_file(&folder, &name, contents)
    }

    pub(super) fn create_directory(&mut self, path: &str, parents: bool) -> io::Result<()> {
        let canonical = self.permitted(path, Access::Write)?;
        let (pinned, below) = self.pinned(&canonical, Access::Write)?;
        let mut folder = pinned.open()?;
        let mut folders = names(below);
        let Some(last) = folders.next_back() else {
            return if parents {
                Ok(())
            } else {
                Err(io::Error::from(io::ErrorKind::AlreadyExists))
            };
        };
        for name in folders {
            folder = if parents {
                folder.open_or_create_folder(name, 0o777)?
            } else {
                folder.open_folder(name)?
            };
        }
        match folder.create_folder(last, 0o777) {
            Err(error)
                if parents
                    && error.kind() == io::ErrorKind::AlreadyExists
                    && folder.kind(last)? == PathKind::Directory =>
            {
                Ok(())
            }
            created => created,
        }
    }

    pub(super) fn create_temporary_directory(
        &mut self,
        parent: &str,
        template: &str,
    ) -> io::Result<Text> {
        let refused = || denied(parent, Access::Write.name());
        let folder = if parent.is_empty() { "." } else { parent };
        let real = resolve(self.inner, folder).ok_or_else(refused)?;
        for name in temporary_folder_names(template) {
            let entry = real.join(&name);
            if !self.permits(&entry, Access::Write) {
                return Err(refused());
            }
            let Place::In(folder, own_name) = self.place(&entry, Access::Write)? else {
                return Err(refused());
            };
            match folder.create_folder(&own_name, 0o700) {
                Err(error) if error.kind() == io::ErrorKind::AlreadyExists => {}
                created => return created.and_then(|()| path_text(&Path::new(parent).join(&name))),
            }
        }
        Err(io::Error::from(io::ErrorKind::AlreadyExists))
    }

    pub(super) fn remove_file(&mut self, path: &str) -> io::Result<()> {
        match self.own_place(path, Access::Write)? {
            Place::In(folder, name) => folder.remove_file(&name),
            Place::Root(_) => Err(io::Error::from(io::ErrorKind::IsADirectory)),
        }
    }

    pub(super) fn remove_directory(&mut self, path: &str, recursive: bool) -> io::Result<()> {
        let (folder, name) = self.removable(path)?;
        folder.remove_folder(&name, recursive)
    }

    pub(super) fn rename(&mut self, from: &str, to: &str) -> io::Result<()> {
        let (from_folder, from_name) = self.removable(from)?;
        match self.own_place(to, Access::Write)? {
            Place::In(folder, name) => from_folder.rename_to(&from_name, &folder, &name),
            Place::Root(_) => Err(denied(to, "removal or rename")),
        }
    }

    pub(super) fn copy_file(&mut self, from: &str, to: &str) -> io::Result<()> {
        let canonical = self.permitted(from, Access::Read)?;
        let input = self.open_regular_file(&canonical.to_string_lossy())?;
        let (folder, name) = writable(self.own_place(to, Access::Write)?)?;
        folder.copy_file(input, &name)
    }

    fn removable(&mut self, path: &str) -> io::Result<(OpenFolder, OsString)> {
        let refused = || denied(path, "removal or rename");
        let is_below = |path: &Path| {
            let mut rules = self.write_rules.iter();
            rules.any(|rule| path != rule.path && rule.permits(path))
        };
        let canonical = self.permitted(path, Access::Write).map_err(|_| refused())?;
        let own = self
            .unfollowed_path(path)
            .unwrap_or_else(|| canonical.clone());
        if !is_below(&canonical) || !is_below(&own) {
            return Err(refused());
        }
        match self.place(&own, Access::Write)? {
            Place::In(folder, name) => Ok((folder, name)),
            Place::Root(_) => Err(refused()),
        }
    }
}

fn existing(place: io::Result<Place>) -> io::Result<Option<Entry>> {
    match place.and_then(|place| place.entry()) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        entry => entry,
    }
}

fn writable(place: Place) -> io::Result<(OpenFolder, OsString)> {
    match (place.entry()?, place) {
        (Some(entry), _) if entry.kind() == PathKind::Directory => {
            Err(io::Error::from(io::ErrorKind::IsADirectory))
        }
        (Some(entry), _) if !entry.is_regular_file() => {
            Err(io::Error::from(io::ErrorKind::InvalidInput))
        }
        (_, Place::In(folder, name)) => Ok((folder, name)),
        (_, Place::Root(_)) => Err(io::Error::from(io::ErrorKind::IsADirectory)),
    }
}

impl Entry {
    fn times(self) -> PathTimes {
        let stat = self.stat();
        PathTimes {
            modified: timestamp(stat.st_mtime, stat.st_mtime_nsec),
            accessed: timestamp(stat.st_atime, stat.st_atime_nsec),
        }
    }
}

fn timestamp(seconds: impl Into<i64>, nanoseconds: impl TryInto<u32>) -> Timestamp {
    Timestamp {
        unix_seconds: seconds.into(),
        nanoseconds: nanoseconds.try_into().unwrap_or_default(),
        utc_offset_minutes: 0,
    }
}

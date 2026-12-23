use std::io;
use std::path::{Path, PathBuf};

use super::super::files::verbatim_canonical_path;
use super::super::open_folder::OpenFolder;
#[cfg(unix)]
use super::pinned_folder::{PinnedFolder, open_folders};
use super::{changed, denied};

/// A root folder that a program permits to more than one
/// [`PolicyHost`](super::PolicyHost).
///
/// A host that gets this root after a different folder took its path gives no
/// access to that folder. On Unix, the root is the folder with the device and
/// the inode number that [`PinnedRoot::new`] found, and each access through a
/// native host checks them again. On other systems, only the canonical path
/// of the root is compared.
///
/// ```
/// use weavon_core::{CapabilityPolicy, NativeHost, PinnedRoot, PolicyHost};
///
/// let root = PinnedRoot::new(&std::env::temp_dir())?;
/// let host = PolicyHost::new(NativeHost, CapabilityPolicy::deny_all());
/// let host = host.allow_pinned_read_root(&root);
/// assert_eq!(host.policy().read_roots.len(), 1);
/// # Ok::<(), std::io::Error>(())
/// ```
#[derive(Debug, Clone)]
pub struct PinnedRoot {
    path: PathBuf,
    #[cfg(unix)]
    folder: PinnedFolder,
}

impl PinnedRoot {
    /// Records the canonical path and the identity of the folder `root`.
    ///
    /// # Errors
    ///
    /// The path does not name a folder, or a folder of the path does not open.
    pub fn new(root: &Path) -> io::Result<Self> {
        let path = verbatim_canonical_path(root)?;
        #[cfg(unix)]
        let folder = PinnedFolder::nearest_existing(&path)?;
        #[cfg(unix)]
        let is_folder = folder.path == path;
        #[cfg(not(unix))]
        #[expect(
            clippy::disallowed_methods,
            reason = "the access policy checks the root folder of the native host"
        )]
        let is_folder = path.is_dir();
        if !is_folder {
            return Err(io::Error::from(io::ErrorKind::NotADirectory));
        }
        Ok(PinnedRoot {
            path,
            #[cfg(unix)]
            folder,
        })
    }

    /// Makes the root that a different process recorded, from its
    /// [`PinnedRoot::path`] and its [`PinnedRoot::identity`].
    pub fn from_parts(path: PathBuf, identity: [u64; 2]) -> Self {
        #[cfg(not(unix))]
        let _ = identity;
        PinnedRoot {
            #[cfg(unix)]
            folder: PinnedFolder {
                path: path.clone(),
                id: identity,
            },
            path,
        }
    }

    /// The canonical path of the root.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// The device and the inode number of the root on Unix, and zeros on
    /// other systems.
    pub fn identity(&self) -> [u64; 2] {
        #[cfg(unix)]
        return self.folder.id;
        #[cfg(not(unix))]
        [0; 2]
    }

    /// Opens the folder at the canonical path `path`, which is the root or a
    /// folder below it.
    ///
    /// # Errors
    ///
    /// The root is not in its place, `path` is not in the root, or a folder of
    /// `path` does not open. On Unix, a link in `path` does not open.
    pub fn open_folder(&self, path: &Path) -> io::Result<OpenFolder> {
        let outside = || denied(&path.to_string_lossy(), "access");
        #[cfg(unix)]
        {
            let below = path.strip_prefix(&self.path).map_err(|_| outside())?;
            open_folders(self.folder.open()?, below)
        }
        #[cfg(not(unix))]
        {
            if !self.is_in_place() {
                return Err(outside());
            }
            OpenFolder::open_in(&self.path, path)?.ok_or_else(outside)
        }
    }

    /// Checks that `folder` is still at the path where
    /// [`PinnedRoot::open_folder`] opened it.
    ///
    /// # Errors
    ///
    /// A link is at that path or above it. On Unix, also a different folder.
    pub fn check_place(&self, folder: &OpenFolder) -> io::Result<()> {
        let changed = || changed(&folder.path().to_string_lossy());
        let now = self
            .open_folder(folder.path())
            .map_err(|error| match error.kind() {
                io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => changed(),
                _ => error,
            })?;
        #[cfg(unix)]
        let is_same = now.identity()? == folder.identity()?;
        #[cfg(not(unix))]
        let is_same = now.path() == folder.path();
        if is_same { Ok(()) } else { Err(changed()) }
    }

    pub(super) fn rule(&self) -> Option<Rule> {
        self.is_in_place().then(|| Rule {
            path: self.path.clone(),
            is_root: true,
            #[cfg(unix)]
            folder: Some(self.folder.clone()),
        })
    }

    fn is_in_place(&self) -> bool {
        #[cfg(unix)]
        return self.folder.open().is_ok();
        #[cfg(not(unix))]
        verbatim_canonical_path(&self.path).is_ok_and(|path| path == self.path)
    }
}

#[derive(Debug)]
pub(super) struct Rule {
    pub(super) path: PathBuf,
    is_root: bool,
    #[cfg(unix)]
    pub(super) folder: Option<PinnedFolder>,
}

impl Rule {
    pub(super) fn new(path: PathBuf, is_root: bool, has_real_files: bool) -> Self {
        #[cfg(not(unix))]
        let _ = has_real_files;
        Rule {
            #[cfg(unix)]
            folder: has_real_files
                .then(|| PinnedFolder::nearest_existing(&path).ok())
                .flatten(),
            path,
            is_root,
        }
    }

    pub(super) fn permits(&self, path: &Path) -> bool {
        path == self.path || (self.is_root && path.starts_with(&self.path))
    }
}

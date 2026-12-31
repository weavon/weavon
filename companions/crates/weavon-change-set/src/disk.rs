use crate::{R, V};
use alloc::{string::String, sync::Arc, vec::Vec};
use weavon_base::Fuel;

pub type Bytes = Arc<Vec<u8>>;

/// Two names of one file have equal values. Use [`Disk::same_file`] to
/// distinguish copies on systems without stable file indices.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct FileId(pub u64, pub u64);

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub bytes: Bytes,
    /// The link count when the file system exposes it.
    pub links: Option<u64>,
    pub id: FileId,
}

/// The file operations that publication needs.
///
/// A path is relative to the managed root and uses `/`. The empty path is the
/// root. [`crate::Managed`] builds each path. An `Err` from an operation that
/// writes says nothing about its effect, so the operation may have happened.
/// [`crate::Error::Budget`] is the exception. An operation charges the memory
/// that it keeps before it changes anything.
///
/// The compare and swap of the pointer is [`Disk::link`]. It must refuse an
/// existing target in the same step that creates a new one. Publication stays
/// correct when [`Disk::lock`] fails to exclude another writer.
pub trait Disk {
    /// `None` when nothing has this path. A directory gives
    /// [`crate::Error::Unmanaged`].
    fn read(&mut self, path: &str, f: &mut Fuel) -> R<Option<Found>>;
    /// Whether two names and their observed identities refer to the same file.
    fn same_file(&mut self, left: (&str, FileId), right: (&str, FileId)) -> R<bool> {
        Ok(left.1 == right.1)
    }
    /// At most `limit` entry names of a directory, in any order.
    fn list(&mut self, path: &str, limit: usize, f: &mut Fuel) -> R<V<String>>;
    /// Create a file with these bytes. `false` when the path is taken.
    fn create(&mut self, path: &str, bytes: &[u8], f: &mut Fuel) -> R<bool>;
    /// `false` when the path is taken.
    fn make_dir(&mut self, path: &str, f: &mut Fuel) -> R<bool>;
    /// Make the bytes of a file, or the entries of a directory, survive a
    /// power loss.
    fn flush(&mut self, path: &str) -> R<()>;
    /// Give a file a second name. `false` when `to` is taken.
    fn link(&mut self, from: &str, to: &str, f: &mut Fuel) -> R<bool>;
    /// Move a directory. A directory with entries at `to` is an error.
    fn rename(&mut self, from: &str, to: &str, f: &mut Fuel) -> R<()>;
    /// Wait until no other writer holds the project.
    fn lock(&mut self) -> R<()>;
    fn unlock(&mut self);
}

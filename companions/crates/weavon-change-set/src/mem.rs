use crate::{Bytes, Disk, Error, FileId, Found, Managed, R, V, text};
use alloc::{string::String, sync::Arc, vec::Vec};
use core::mem::size_of;
use weavon_base::{Fuel, reserve_bounded};

#[derive(Debug)]
enum Node {
    File(Bytes),
    Dir(Entries),
}

/// A directory in name order. The budget covers each entry and its name.
#[derive(Debug, Default)]
struct Entries(V<(String, Node)>);

impl Entries {
    /// The place of a name, or the place where it belongs.
    fn find(&self, name: &str) -> Result<usize, usize> {
        self.0.binary_search_by(|(x, _)| x.as_str().cmp(name))
    }
    fn get(&self, name: &str) -> Option<&Node> {
        self.find(name).ok().map(|at| &self.0[at].1)
    }
    fn insert(&mut self, name: String, node: Node, f: &mut Fuel) -> R<()> {
        match self.find(&name) {
            Ok(at) => self.0[at].1 = node,
            Err(at) => {
                self.0.push((name, node), f)?;
                self.0[at..].rotate_right(1);
            }
        }
        Ok(())
    }
    fn remove(&mut self, name: &str) -> Option<Node> {
        let at = self.find(name).ok()?;
        self.0[at..].rotate_left(1);
        self.0.pop().map(|(_, node)| node)
    }
}

/// A file tree in memory. It keeps each generation until you drop it.
#[derive(Debug)]
pub struct MemDisk {
    root: Node,
}
pub type MemStore = Managed<MemDisk>;

impl Default for MemDisk {
    fn default() -> Self {
        Self {
            root: Node::Dir(Entries::default()),
        }
    }
}

fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

impl MemDisk {
    fn dir(&mut self, path: &str) -> R<&mut Entries> {
        let mut at = &mut self.root;
        for part in path.split('/').filter(|p| !p.is_empty()) {
            let Node::Dir(entries) = at else {
                return Err(Error::Io);
            };
            let i = entries.find(part).map_err(|_| Error::Io)?;
            at = &mut entries.0[i].1;
        }
        match at {
            Node::Dir(entries) => Ok(entries),
            Node::File(_) => Err(Error::Io),
        }
    }
    /// `false` when the path is taken.
    fn insert(
        &mut self,
        path: &str,
        f: &mut Fuel,
        node: impl FnOnce(&mut Fuel) -> R<Node>,
    ) -> R<bool> {
        let (parent, name) = split(path);
        let entries = self.dir(parent)?;
        if entries.find(name).is_ok() {
            return Ok(false);
        }
        let node = node(f)?;
        entries.insert(text::own(name, f)?, node, f)?;
        Ok(true)
    }
}

impl Disk for MemDisk {
    fn read(&mut self, path: &str, f: &mut Fuel) -> R<Option<Found>> {
        f.step(path.len())?;
        let (parent, name) = split(path);
        match self.dir(parent)?.get(name) {
            None => Ok(None),
            Some(Node::Dir(_)) => Err(Error::Unmanaged),
            Some(Node::File(bytes)) => Ok(Some(Found {
                bytes: bytes.clone(),
                links: Some(1),
                id: FileId(0, Arc::as_ptr(bytes).addr() as u64),
            })),
        }
    }
    fn list(&mut self, path: &str, limit: usize, f: &mut Fuel) -> R<V<String>> {
        let mut out = V::new();
        for (name, _) in self.dir(path)?.0.iter().take(limit) {
            out.push(text::own(name, f)?, f)?;
        }
        Ok(out)
    }
    fn create(&mut self, path: &str, bytes: &[u8], f: &mut Fuel) -> R<bool> {
        self.insert(path, f, |f| {
            // The two counters and the vector of an `Arc<Vec<u8>>`.
            f.reserve(2 * size_of::<usize>() + size_of::<Vec<u8>>())?;
            let mut copy = Vec::new();
            reserve_bounded(&mut copy, bytes.len(), f)?;
            copy.extend_from_slice(bytes);
            Ok(Node::File(Bytes::new(copy)))
        })
    }
    fn make_dir(&mut self, path: &str, f: &mut Fuel) -> R<bool> {
        self.insert(path, f, |_| Ok(Node::Dir(Entries::default())))
    }
    fn flush(&mut self, path: &str) -> R<()> {
        let (parent, name) = split(path);
        if name.is_empty() || self.dir(parent)?.find(name).is_ok() {
            Ok(())
        } else {
            Err(Error::Io)
        }
    }
    fn link(&mut self, from: &str, to: &str, f: &mut Fuel) -> R<bool> {
        let (parent, name) = split(from);
        let Some(Node::File(bytes)) = self.dir(parent)?.get(name) else {
            return Err(Error::Io);
        };
        let bytes = bytes.clone();
        self.insert(to, f, |_| Ok(Node::File(bytes)))
    }
    fn rename(&mut self, from: &str, to: &str, f: &mut Fuel) -> R<()> {
        let (parent, name) = split(from);
        let (target, renamed) = split(to);
        let key = text::own(renamed, f)?;
        let entries = self.dir(target)?;
        if matches!(entries.get(renamed), Some(Node::Dir(old)) if !old.0.is_empty()) {
            return Err(Error::Io);
        }
        // With this place, the budget cannot stop the move halfway.
        entries.0.try_reserve_exact(1, f)?;
        let node = self.dir(parent)?.remove(name).ok_or(Error::Io)?;
        self.dir(target)?.insert(key, node, f)
    }
    /// The exclusive borrow of the store already excludes other writers.
    fn lock(&mut self) -> R<()> {
        Ok(())
    }
    fn unlock(&mut self) {}
}

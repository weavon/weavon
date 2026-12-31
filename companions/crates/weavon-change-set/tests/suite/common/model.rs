use std::collections::BTreeMap;
use weavon_base::Fuel;
use weavon_change_set::*;

type Entries = BTreeMap<String, usize>;

/// What a file or a directory holds now, and what the last flush made durable.
enum Node {
    File { now: Vec<u8>, safe: Vec<u8> },
    Dir { now: Entries, safe: Entries },
}

/// A disk that forgets at a power loss what no flush made durable.
///
/// Each unflushed directory entry can survive or disappear on its own. An
/// unflushed file can keep all of its bytes or a part of them.
pub struct Model {
    nodes: Vec<Node>,
}

impl Default for Model {
    fn default() -> Self {
        Self {
            nodes: vec![Node::Dir {
                now: Entries::new(),
                safe: Entries::new(),
            }],
        }
    }
}

fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

impl Model {
    fn find(&self, path: &str) -> Option<usize> {
        path.split('/')
            .filter(|p| !p.is_empty())
            .try_fold(0, |at, part| match &self.nodes[at] {
                Node::Dir { now, .. } => now.get(part).copied(),
                Node::File { .. } => None,
            })
    }
    fn dir(&mut self, path: &str) -> R<&mut Entries> {
        let at = self.find(path).ok_or(Error::Io)?;
        match &mut self.nodes[at] {
            Node::Dir { now, .. } => Ok(now),
            Node::File { .. } => Err(Error::Io),
        }
    }
    fn insert(&mut self, path: &str, node: impl FnOnce(&mut Self) -> usize) -> R<bool> {
        let (parent, name) = split(path);
        if self.dir(parent)?.contains_key(name) {
            return Ok(false);
        }
        let id = node(self);
        self.dir(parent)?.insert(name.into(), id);
        Ok(true)
    }
    fn add(&mut self, node: Node) -> usize {
        self.nodes.push(node);
        self.nodes.len() - 1
    }

    /// Cut the power. `survives` decides for each change that no flush covers.
    pub fn power_loss(&mut self, mut survives: impl FnMut() -> bool) {
        for node in &mut self.nodes {
            match node {
                Node::Dir { now, safe } => {
                    let names: Vec<_> = now.keys().chain(safe.keys()).cloned().collect();
                    for name in names {
                        if now.get(&name) == safe.get(&name) {
                            continue;
                        }
                        let from = if survives() { &*now } else { &*safe };
                        match from.get(&name).copied() {
                            Some(id) => {
                                now.insert(name.clone(), id);
                                safe.insert(name, id);
                            }
                            None => {
                                now.remove(&name);
                                safe.remove(&name);
                            }
                        }
                    }
                }
                Node::File { now, safe } => {
                    if now != safe && !survives() {
                        now.truncate(now.len() / 2);
                    }
                    *safe = now.clone();
                }
            }
        }
    }
}

impl Disk for Model {
    fn read(&mut self, path: &str, _: &mut Fuel) -> R<Option<Found>> {
        let Some(at) = self.find(path) else {
            return Ok(None);
        };
        match &self.nodes[at] {
            Node::File { now, .. } => Ok(Some(Found {
                bytes: Bytes::new(now.clone()),
                links: Some(1),
                id: FileId(0, at as u64),
            })),
            Node::Dir { .. } => Err(Error::Unmanaged),
        }
    }
    fn list(&mut self, path: &str, limit: usize, f: &mut Fuel) -> R<V<String>> {
        let mut out = V::new();
        for name in self.dir(path)?.keys().take(limit) {
            out.push(name.clone(), f)?;
        }
        Ok(out)
    }
    fn create(&mut self, path: &str, bytes: &[u8], _: &mut Fuel) -> R<bool> {
        self.insert(path, |s| {
            s.add(Node::File {
                now: bytes.to_vec(),
                safe: Vec::new(),
            })
        })
    }
    fn make_dir(&mut self, path: &str, _: &mut Fuel) -> R<bool> {
        self.insert(path, |s| {
            s.add(Node::Dir {
                now: Entries::new(),
                safe: Entries::new(),
            })
        })
    }
    fn flush(&mut self, path: &str) -> R<()> {
        let at = self.find(path).ok_or(Error::Io)?;
        match &mut self.nodes[at] {
            Node::File { now, safe } => safe.clone_from(now),
            Node::Dir { now, safe } => safe.clone_from(now),
        }
        Ok(())
    }
    fn link(&mut self, from: &str, to: &str, _: &mut Fuel) -> R<bool> {
        let at = self.find(from).ok_or(Error::Io)?;
        self.insert(to, |_| at)
    }
    fn rename(&mut self, from: &str, to: &str, _: &mut Fuel) -> R<()> {
        let at = self.find(from).ok_or(Error::Io)?;
        if let Some(old) = self.find(to)
            && matches!(&self.nodes[old], Node::Dir { now, .. } if !now.is_empty())
        {
            return Err(Error::Io);
        }
        let (target, renamed) = split(to);
        self.dir(target)?.insert(renamed.into(), at);
        let (parent, name) = split(from);
        self.dir(parent)?.remove(name);
        Ok(())
    }
    fn lock(&mut self) -> R<()> {
        Ok(())
    }
    fn unlock(&mut self) {}
}

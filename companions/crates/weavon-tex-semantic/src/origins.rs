use crate::{BudgetError, Digest32, Error, Files, Fuel, Result, Sha256, charge, field, path};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Origin {
    pub file: u32,
    pub lo: u64,
    pub hi: u64,
    pub caller: Option<u64>,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct Frame {
    pub parent: Option<u64>,
    pub call_site: Origin,
    pub definition: Origin,
    pub args: Vec<Origin>,
}

#[derive(Debug, Clone, Eq, PartialEq)]
pub struct Source {
    pub path: String,
    pub digest: Digest32,
    pub size: u64,
}

#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct Origins {
    pub files: BTreeMap<u32, Source>,
    pub frames: Vec<Frame>,
}

/// Interns expansion frames and checks each origin against the files of one pass.
///
/// File IDs follow one order. The job files come first, then the resource
/// members, then the auxiliary files that the pass reads. Each group is sorted
/// by name.
#[derive(Default)]
pub(crate) struct Interner<'a> {
    pub origins: Origins,
    pub pending: bool,
    texts: Vec<Option<&'a str>>,
    ids: BTreeMap<Frame, u64>,
}

impl<'a> Interner<'a> {
    pub fn pin(
        files: &'a Files,
        resources: &'a ResourceInventory,
        auxiliary: &'a Files,
        f: &mut Fuel,
    ) -> Result<Self> {
        let mut result = Self::default();
        let text = |files: &'a Files| {
            files
                .iter()
                .map(|(name, s)| (name, s.as_bytes(), Some(&**s)))
        };
        let members = resources
            .members
            .iter()
            .map(|(name, m)| (name, &m.data[..], std::str::from_utf8(&m.data).ok()));
        for (name, bytes, content) in text(files).chain(members).chain(text(auxiliary)) {
            path(name)?;
            charge(f, 1, 1024)?;
            f.step(bytes.len().saturating_mul(2))?;
            let id = u32::try_from(result.texts.len()).map_err(|_| BudgetError::Overflow)?;
            result.origins.files.insert(
                id,
                Source {
                    path: name.clone(),
                    digest: Sha256::digest(bytes),
                    size: bytes.len() as u64,
                },
            );
            result.texts.push(content);
        }
        Ok(result)
    }

    pub fn file_id(&self, name: &str) -> Option<u32> {
        let mut found = self.origins.files.iter().rev();
        found.find(|(_, s)| s.path == name).map(|(&id, _)| id)
    }

    pub fn validate(&mut self, o: Origin) -> Result<()> {
        if o.lo > o.hi
            || o.caller
                .is_some_and(|i| i >= self.origins.frames.len() as u64)
        {
            return Err(Error::Origin);
        }
        let Some(source) = self.origins.files.get(&o.file) else {
            self.pending = true;
            return Ok(());
        };
        let splits = |text: &str| {
            [o.lo, o.hi]
                .iter()
                .any(|&n| !usize::try_from(n).is_ok_and(|n| text.is_char_boundary(n)))
        };
        let text = self.texts.get(o.file as usize).copied().flatten();
        if o.hi > source.size || text.is_some_and(splits) {
            return Err(Error::Origin);
        }
        Ok(())
    }

    pub fn intern(&mut self, frame: Frame, f: &mut Fuel) -> Result<u64> {
        f.step(32)?;
        if frame.parent != frame.call_site.caller {
            return Err(Error::Origin);
        }
        self.validate(frame.definition)?;
        self.validate(frame.call_site)?;
        for &arg in &frame.args {
            f.step(64)?;
            self.validate(arg)?;
        }
        if let Some(id) = self.ids.get(&frame) {
            return Ok(*id);
        }
        charge(f, 1, 2048)?;
        charge(f, frame.args.len(), 2 * size_of::<Origin>())?;
        let id = self.origins.frames.len() as u64;
        self.ids.insert(frame.clone(), id);
        self.origins.frames.push(frame);
        Ok(id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Licence {
    Permissive,
    ReviewedLppl13c,
}

#[derive(Debug)]
pub struct Member {
    pub work: String,
    pub version: String,
    pub origin: String,
    pub notice: String,
    pub licence: Licence,
    pub review: String,
    pub dependencies: BTreeSet<String>,
    pub digest: Digest32,
    pub data: Vec<u8>,
}

#[derive(Debug, Default)]
pub struct ResourceInventory {
    pub members: BTreeMap<String, Member>,
    pub required_works: BTreeSet<String>,
    pub trusted_manifest: Option<Digest32>,
}

impl ResourceInventory {
    pub fn manifest(&self, f: &mut Fuel) -> Result<Digest32> {
        let mut hash = Sha256::new();
        for (name, m) in &self.members {
            path(name)?;
            let licence = match m.licence {
                Licence::Permissive => "permissive",
                Licence::ReviewedLppl13c => "LPPL-1.3c",
            };
            for v in [
                name.as_str(),
                &m.work,
                &m.version,
                &m.origin,
                &m.notice,
                licence,
                &m.review,
            ] {
                field(&mut hash, v.as_bytes(), f)?;
                if v.trim().is_empty() {
                    return Err(Error::Resource);
                }
            }
            field(&mut hash, &(m.dependencies.len() as u64).to_be_bytes(), f)?;
            for dep in &m.dependencies {
                field(&mut hash, dep.as_bytes(), f)?;
            }
            field(&mut hash, &(m.data.len() as u64).to_be_bytes(), f)?;
            field(&mut hash, m.digest.as_bytes(), f)?;
            f.step(m.data.len())?;
            if Sha256::digest(&m.data) != m.digest {
                return Err(Error::Resource);
            }
        }
        Ok(hash.finalize())
    }

    pub fn validate(&self, f: &mut Fuel) -> Result<Digest32> {
        let digest = self.manifest(f)?;
        if (!self.members.is_empty() || self.trusted_manifest.is_some())
            && self.trusted_manifest != Some(digest)
        {
            return Err(Error::Resource);
        }
        charge(f, self.members.len(), 256)?;
        let mut works = BTreeMap::new();
        for m in self.members.values() {
            let info = (&m.version, m.licence, &m.origin);
            f.step(m.work.len().saturating_mul(64))?;
            if works.insert(&m.work, info).is_some_and(|old| old != info) {
                return Err(Error::Resource);
            }
        }
        for work in self
            .required_works
            .iter()
            .chain(self.members.values().flat_map(|m| &m.dependencies))
        {
            f.step(work.len().saturating_mul(64).saturating_add(1))?;
            if !works.contains_key(work) {
                return Err(Error::Resource);
            }
        }
        Ok(digest)
    }
}

use crate::{
    Attempt, D, Disk, Error, FileId, Managed, R, Readback, Snapshot, Stage, V,
    manifest::{Manifest, Pointer},
    snapshot::{GenerationLease, Head},
    text::{hash, own, text},
};
use alloc::{string::String, sync::Arc};
use core::fmt::Write as _;
use weavon_base::Fuel;

/// A private generation that no pointer names yet.
pub(crate) struct Candidate {
    pointer: Pointer,
    pub dir: String,
    manifest: String,
}

/// The pointer record of a candidate that survives a power loss.
pub(crate) struct Durable {
    pub path: String,
    pub id: FileId,
}

/// Where a disk failure stopped a candidate.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Broken {
    /// This many writes are staged and the next one failed.
    Stage(usize),
    /// Each write is staged. A later step failed.
    Swap,
}

/// The error of a host callback. It publishes nothing.
pub(crate) fn host(e: Error) -> Error {
    match e {
        Error::Budget(e) => Error::Budget(e),
        _ => Error::Reanalyze,
    }
}

/// Separate a disk failure from an exhausted budget.
pub(crate) fn soft<X>(result: R<X>) -> R<Option<X>> {
    match result {
        Ok(x) => Ok(Some(x)),
        Err(Error::Budget(e)) => Err(Error::Budget(e)),
        Err(_) => Ok(None),
    }
}

impl<T: Disk> Managed<T> {
    /// Make a new private directory for this manifest.
    pub(crate) fn claim(&mut self, m: &Manifest, f: &mut Fuel) -> R<Candidate> {
        let manifest = m.encode(f)?;
        let mut pointer = Pointer {
            generation: m.generation,
            manifest: hash(manifest.as_bytes(), f)?,
            revision: own(&m.revision, f)?,
            slot: 0,
        };
        let parent = text(f, |w| write!(w, "generations/{:020}", m.generation))?;
        self.disk.make_dir(&parent, f)?;
        loop {
            let dir = pointer.dir(f)?;
            if self.disk.make_dir(&dir, f)? {
                return Ok(Candidate {
                    pointer,
                    dir,
                    manifest,
                });
            }
            pointer.slot += 1;
        }
    }

    fn write_new(&mut self, path: &str, bytes: &[u8], f: &mut Fuel) -> R<()> {
        f.step(bytes.len())?;
        if self.disk.create(path, bytes, f)? {
            Ok(())
        } else {
            Err(Error::Io)
        }
    }

    pub(crate) fn make_files(&mut self, c: &Candidate, f: &mut Fuel) -> R<()> {
        let files = text(f, |w| write!(w, "{}/files", c.dir))?;
        self.disk.make_dir(&files, f).map(drop)
    }

    pub(crate) fn put(
        &mut self,
        c: &Candidate,
        name: &str,
        bytes: &[u8],
        f: &mut Fuel,
    ) -> R<String> {
        let path = text(f, |w| write!(w, "{}/files/{name}", c.dir))?;
        self.write_new(&path, bytes, f)?;
        Ok(path)
    }

    /// Write the manifest and the pointer record, and open the candidate as a
    /// reader would. This checks the bytes of each file.
    pub(crate) fn reopen(&mut self, c: &Candidate, absent: &[String], f: &mut Fuel) -> R<Snapshot> {
        let path = text(f, |w| write!(w, "{}/manifest.json", c.dir))?;
        self.write_new(&path, c.manifest.as_bytes(), f)?;
        let path = c.record(f)?;
        let record = c.pointer.encode(f)?;
        self.write_new(&path, record.as_bytes(), f)?;
        let head = self.record(&path, f)?.ok_or(Error::Io)?;
        let manifest = self.manifest(&head.pointer, f)?;
        self.load(head, manifest, absent.iter(), f)
    }

    pub(crate) fn load<'n>(
        &mut self,
        head: Head,
        manifest: Manifest,
        absent: impl ExactSizeIterator<Item = &'n String>,
        f: &mut Fuel,
    ) -> R<Snapshot> {
        let mut files = V::new();
        self.files(&head.pointer, &manifest, f, |x, f| Ok(files.push(x, f)?))?;
        let mut names = V::new();
        names.try_reserve_exact(absent.len(), f)?;
        for name in absent {
            names.push(own(name, f)?, f)?;
        }
        f.reserve(size_of::<GenerationLease>())?;
        Ok(Snapshot {
            inner: Arc::new(GenerationLease {
                head,
                manifest,
                files,
                absent: names.into_vec(),
            }),
        })
    }

    /// Make a whole candidate durable. `id` is the file of its pointer record.
    pub(crate) fn harden(
        &mut self,
        c: &Candidate,
        names: &[String],
        id: FileId,
        f: &mut Fuel,
    ) -> R<Durable> {
        let dir = &c.dir;
        for name in names {
            let path = text(f, |w| write!(w, "{dir}/files/{name}"))?;
            self.disk.flush(&path)?;
        }
        let manifest = text(f, |w| write!(w, "{dir}/manifest.json"))?;
        let path = c.record(f)?;
        let files = text(f, |w| write!(w, "{dir}/files"))?;
        let parent = text(f, |w| write!(w, "generations/{:020}", c.pointer.generation))?;
        for path in [&manifest, &path, &files, dir, &parent, "generations"] {
            self.disk.flush(path)?;
        }
        Ok(Durable { path, id })
    }

    /// Store the recovery key. An earlier run of the same attempt may have
    /// stored it already. Its candidate then has another slot and the same
    /// content. Another record under this key would hide the commit from
    /// [`crate::Store::recover`].
    fn index(&mut self, c: &Candidate, record: &str, binding: D, f: &mut Fuel) -> R<()> {
        let key = text(f, |w| write!(w, "attempts/{binding}"))?;
        if !self.disk.link(record, &key, f)? {
            let old = self.record(&key, f)?.ok_or(Error::Io)?.pointer;
            let new = &c.pointer;
            if (old.generation, old.manifest) != (new.generation, new.manifest)
                || old.revision != new.revision
            {
                return Err(Error::Unmanaged);
            }
        }
        self.disk.flush("attempts")
    }

    /// Build, check and flush the candidate of one attempt.
    pub(crate) fn stage(
        &mut self,
        a: &Attempt<'_>,
        c: &Candidate,
        (next, binding): (&Manifest, D),
        check: &mut dyn Readback,
        f: &mut Fuel,
    ) -> R<Result<Durable, Broken>> {
        let base = a.base.snapshot();
        let stages: &[Stage] = &next.stages;
        if soft(self.make_files(c, f))?.is_none() {
            return Ok(Err(Broken::Stage(0)));
        }
        for (i, (w, stage)) in a.writes.iter().zip(stages).enumerate() {
            let staged = self
                .put(c, w.source_id, w.bytes, f)
                .and_then(|path| self.file(&path, stage.after, f));
            if soft(staged)?.is_none() {
                return Ok(Err(Broken::Stage(i)));
            }
        }
        let Some(candidate) = soft(self.complete(c, base, next, f))? else {
            return Ok(Err(Broken::Swap));
        };
        check.validate(&candidate, stages, f).map_err(host)?;
        let id = candidate.inner.head.id;
        drop(candidate);
        let Some(durable) = soft(self.harden(c, &next.names, id, f))? else {
            return Ok(Err(Broken::Swap));
        };
        match self.index(c, &durable.path, binding, f) {
            Ok(()) => Ok(Ok(durable)),
            Err(Error::Io) => Ok(Err(Broken::Swap)),
            Err(e) => Err(e),
        }
    }

    /// Add the files that the attempt does not change, and open the result.
    fn complete(
        &mut self,
        c: &Candidate,
        base: &Snapshot,
        next: &Manifest,
        f: &mut Fuel,
    ) -> R<Snapshot> {
        let mut stages = next.stages.iter().peekable();
        for (name, bytes) in next.names.iter().zip(base.inner.files.iter()) {
            if stages.next_if(|s| s.source_id == *name).is_none() {
                self.put(c, name, bytes, f)?;
            }
        }
        self.reopen(c, base.absent(), f)
    }
}

impl Candidate {
    fn record(&self, f: &mut Fuel) -> R<String> {
        text(f, |w| write!(w, "{}/pointer.json", self.dir))
    }
}

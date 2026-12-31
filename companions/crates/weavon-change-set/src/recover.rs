use crate::{
    Bytes, Commit, D, Disk, Error, Found, Gate, Managed, Outcome, R, V,
    attempt::binding as bind_attempt,
    manifest::{Manifest, Pointer, revision_of},
    snapshot::Head,
    text::{hash, managed, own, text},
};
use alloc::string::String;
use core::fmt::Write as _;
use weavon_base::Fuel;

pub(crate) const FIRST: &str = "heads/first";
/// The byte and step limit of one cleanup. It has its own budget, so an
/// attempt that ran out of fuel can still clean up.
pub(crate) const CLEANUP: usize = 1 << 16;
/// How many names one cleanup lists. Names of 255 bytes still fit in
/// [`CLEANUP`].
const BATCH: usize = 64;

/// A number that nothing uses. Numbers are given out in order, so this needs
/// about `2 * log2(n)` questions when `n` numbers are taken.
fn first_free(mut taken: impl FnMut(u64) -> R<bool>) -> R<u64> {
    let (mut low, mut high) = (0, 0_u64);
    while taken(high)? {
        low = high.saturating_add(1);
        high = high.saturating_mul(2).saturating_add(1);
    }
    while low < high {
        let middle = low + (high - low) / 2;
        if taken(middle)? {
            low = middle + 1;
        } else {
            high = middle;
        }
    }
    Ok(high)
}

impl<T: Disk> Managed<T> {
    pub(crate) fn head(&self, generation: u64, f: &mut Fuel) -> R<String> {
        if generation == self.first {
            return own(FIRST, f);
        }
        text(f, |w| write!(w, "heads/{generation:020}"))
    }

    fn exists(&mut self, path: &str, f: &mut Fuel) -> R<bool> {
        match self.disk.read(path, f) {
            Ok(found) => Ok(found.is_some()),
            // The path names a directory.
            Err(Error::Unmanaged) => Ok(true),
            Err(e) => Err(e),
        }
    }

    pub(crate) fn record(&mut self, path: &str, f: &mut Fuel) -> R<Option<Head>> {
        let Some(found) = self.disk.read(path, f)? else {
            return Ok(None);
        };
        let pointer = Pointer::decode(&found.bytes, f).map_err(foreign)?;
        Ok(Some(Head {
            pointer,
            id: found.id,
        }))
    }

    /// The entry in `heads/` and the `pointer.json` of its generation are one
    /// file. A copy with the same bytes did not come from a publication.
    pub(crate) fn attached(&mut self, name: &str, head: Head, f: &mut Fuel) -> R<Head> {
        let dir = head.pointer.dir(f)?;
        let path = text(f, |w| write!(w, "{dir}/pointer.json"))?;
        let own = self.disk.read(&path, f)?.ok_or(Error::Unmanaged)?;
        let expected = head.pointer.encode(f)?;
        if own.bytes.as_slice() != expected.as_bytes()
            || !self.disk.same_file((name, head.id), (&path, own.id))?
        {
            return Err(Error::Unmanaged);
        }
        Ok(head)
    }

    /// The head of one generation, or `None` when nobody published it.
    pub(crate) fn published(&mut self, generation: u64, f: &mut Fuel) -> R<Option<Head>> {
        let path = self.head(generation, f)?;
        let Some(head) = self.record(&path, f)? else {
            return Ok(None);
        };
        if head.pointer.generation != generation {
            return Err(Error::Unmanaged);
        }
        self.attached(&path, head, f).map(Some)
    }

    /// The last head.
    ///
    /// Entries in `heads/` have consecutive numbers and stay forever. The
    /// flush comes after the last of them was seen and before the answer. No
    /// reader and no later generation can then depend on an entry that a power
    /// loss removes.
    pub(crate) fn current(&mut self, f: &mut Fuel) -> R<Head> {
        while self.advance(f)? {}
        self.disk.flush("heads")?;
        self.published(self.tip, f)?.ok_or(Error::Unmanaged)
    }

    fn advance(&mut self, f: &mut Fuel) -> R<bool> {
        let Some(next) = self.tip.checked_add(1) else {
            return Ok(false);
        };
        let path = self.head(next, f)?;
        if self.disk.read(&path, f)?.is_some() {
            self.tip = next;
            return Ok(true);
        }
        let Some(after) = next.checked_add(1) else {
            return Ok(false);
        };
        // A writer makes this directory after it saw the head of `next`. Then
        // `next` was published a moment ago, or its head is lost.
        let parent = text(f, |w| write!(w, "generations/{after:020}"))?;
        Ok(self.exists(&parent, f)? && self.scan(f)?)
    }

    /// Move the tip to the last entry of `heads/` and refuse a gap anywhere
    /// before it. Returns whether the tip moved.
    pub(crate) fn scan(&mut self, f: &mut Fuel) -> R<bool> {
        let start = self.tip;
        let mut listed = V::new();
        for name in self.disk.list("heads", usize::MAX, f)?.iter() {
            if name == "first" {
                listed.push(self.first, f)?;
            } else if let Ok(n) = name.parse()
                && n > self.first
            {
                listed.push(n, f)?;
            }
        }
        f.step(
            listed
                .len()
                .saturating_mul(1 + listed.len().max(1).ilog2() as usize),
        )?;
        listed.sort_unstable();
        let last = listed.last().map_or(start, |n| start.max(*n));
        let mut listed = listed.iter().peekable();
        for n in self.first..=last {
            // A listing can miss an entry that another writer adds meanwhile.
            if listed.next_if_eq(&&n).is_none() {
                let path = self.head(n, f)?;
                self.disk.read(&path, f)?.ok_or(Error::Unmanaged)?;
            }
        }
        self.tip = last;
        Ok(last > start)
    }

    pub(crate) fn manifest(&mut self, p: &Pointer, f: &mut Fuel) -> R<Manifest> {
        let dir = p.dir(f)?;
        let path = text(f, |w| write!(w, "{dir}/manifest.json"))?;
        let found = self.disk.read(&path, f)?.ok_or(Error::Unmanaged)?;
        if hash(&found.bytes, f)? != p.manifest {
            return Err(Error::Unmanaged);
        }
        let m = Manifest::decode(&found.bytes, f).map_err(foreign)?;
        if m.generation != p.generation || m.revision != p.revision {
            return Err(Error::Unmanaged);
        }
        Ok(m)
    }

    /// Read one managed file and check its identity and its bytes.
    pub(crate) fn file(&mut self, path: &str, digest: D, f: &mut Fuel) -> R<Found> {
        let found = self.disk.read(path, f)?.ok_or(Error::Unmanaged)?;
        if found.links.is_some_and(|count| count != 1) {
            return Err(Error::Alias);
        }
        if hash(&found.bytes, f)? != digest {
            return Err(Error::Unmanaged);
        }
        Ok(found)
    }

    /// Check every file of a generation. `keep` receives each file in name
    /// order.
    pub(crate) fn files(
        &mut self,
        p: &Pointer,
        m: &Manifest,
        f: &mut Fuel,
        mut keep: impl FnMut(Bytes, &mut Fuel) -> R<()>,
    ) -> R<()> {
        if m.project != self.project {
            return Err(Error::Unmanaged);
        }
        let dir = p.dir(f)?;
        let files = text(f, |w| write!(w, "{dir}/files"))?;
        for name in self.disk.list(&files, usize::MAX, f)?.iter() {
            if managed(name) && m.position(name).is_none() {
                return Err(Error::Unmanaged);
            }
        }
        let mut unchecked = V::new();
        for (name, row) in m.names.iter().zip(m.rows.iter()) {
            let path = text(f, |w| write!(w, "{files}/{name}"))?;
            let found = self.file(&path, row.digest, f)?;
            if found.links.is_none() {
                unchecked.push((found.id, path), f)?;
            }
            keep(found.bytes, f)?;
        }
        f.step(
            unchecked
                .len()
                .saturating_mul(unchecked.len().max(1).ilog2() as usize),
        )?;
        unchecked.sort_unstable_by_key(|(id, _)| *id);
        for (i, (id, path)) in unchecked.iter().enumerate() {
            for (other, name) in &unchecked[i + 1..] {
                if other != id {
                    break;
                }
                f.step(1)?;
                if self.disk.same_file((path, *id), (name, *other))? {
                    return Err(Error::Alias);
                }
            }
        }
        Ok(())
    }

    /// Check a whole generation without keeping its bytes.
    pub(crate) fn verify(&mut self, p: &Pointer, f: &mut Fuel) -> R<Manifest> {
        let m = self.manifest(p, f)?;
        self.files(p, &m, f, |_, _| Ok(()))?;
        Ok(m)
    }

    /// Rebuild the commit of a published binding from its own generation.
    ///
    /// Call [`Managed::current`] first. It makes every head up to the tip
    /// durable, and a later head does not count here. A disk error leaves the
    /// question open, because an earlier run may have published the binding.
    pub(crate) fn lookup(&mut self, binding: D, f: &mut Fuel) -> R<Option<Commit>> {
        self.find(binding, f).map_err(unresolved)
    }

    fn find(&mut self, binding: D, f: &mut Fuel) -> R<Option<Commit>> {
        let record = text(f, |w| write!(w, "attempts/{binding}"))?;
        let Some(record) = self.record(&record, f)? else {
            return Ok(None);
        };
        let key = record.pointer;
        if key.revision != revision_of(binding, f)? {
            return Err(Error::Unmanaged);
        }
        if key.generation > self.tip {
            return Ok(None);
        }
        let head = self.published(key.generation, f)?;
        let head = head.ok_or(Error::Unmanaged)?.pointer;
        if head.revision != key.revision {
            return Ok(None);
        }
        let m = self.verify(&head, f)?;
        let origin = m.origin.ok_or(Error::Unmanaged)?;
        let (tree, plan) = (origin.tree, origin.plan);
        if bind_attempt(&m.project, tree, Gate::Ready, plan, &m.stages, f)? != binding {
            return Err(Error::Unmanaged);
        }
        Ok(Some(Commit {
            outcome: Outcome::Published,
            rechecked_tree: tree,
            visible_generation: m.generation,
            visible: visible(&m, f)?,
            staged: m.stages,
        }))
    }

    /// Move a private candidate out of the generations. A failure leaves it
    /// where it is, and no pointer names it. The next [`Managed::sweep`] of
    /// this generation tries again.
    pub(crate) fn quarantine(&mut self, dir: &str) -> R<()> {
        let f = &mut Fuel::new(CLEANUP, CLEANUP, 0);
        let (parent, name) = dir.rsplit_once('/').ok_or(Error::Invalid)?;
        let generation = parent.trim_start_matches("generations/");
        let place = |n, f: &mut Fuel| text(f, |w| write!(w, "quarantine/{generation}-{name}.{n}"));
        let n = first_free(|n| self.exists(&place(n, f)?, f))?;
        self.disk.rename(dir, &place(n, f)?, f)?;
        self.disk.flush("quarantine")?;
        self.disk.flush(parent)
    }

    /// Quarantine a batch of the candidates that lost this generation. Returns
    /// whether one of them moved.
    ///
    /// The pointer for that generation exists, so no other candidate for it can
    /// ever publish. A candidate for a later generation can belong to a live
    /// writer and stays.
    pub(crate) fn sweep(&mut self, generation: u64, f: &mut Fuel) -> R<bool> {
        let winner = self.published(generation, f)?.ok_or(Error::Unmanaged)?;
        let winner = winner.pointer.dir(f)?;
        let (parent, winner) = winner.rsplit_once('/').ok_or(Error::Invalid)?;
        let mut moved = false;
        for name in self.disk.list(parent, BATCH, f)?.iter() {
            if name != winner {
                let loser = text(f, |w| write!(w, "{parent}/{name}"))?;
                moved |= self.quarantine(&loser).is_ok();
            }
        }
        Ok(moved)
    }

    /// Quarantine every candidate that lost this generation, in batches. This
    /// ends when none is left or when no more of them move.
    fn clear(&mut self, generation: u64) -> R<()> {
        loop {
            let f = &mut Fuel::new(CLEANUP, CLEANUP, 8);
            let parent = text(f, |w| write!(w, "generations/{generation:020}"))?;
            if self.disk.list(&parent, 2, f)?.len() < 2 || !self.sweep(generation, f)? {
                return Ok(());
            }
        }
    }

    /// Clean up after every writer that died, in each generation with a head.
    /// A failure leaves its candidates to the next recovery.
    pub(crate) fn clear_all(&mut self) {
        for generation in self.first..=self.tip {
            self.clear(generation).ok();
        }
    }
}

/// No store wrote a record that does not decode.
fn foreign(e: Error) -> Error {
    match e {
        Error::Invalid => Error::Unmanaged,
        e => e,
    }
}

/// A disk error says nothing about an earlier publication.
pub(crate) fn unresolved(e: Error) -> Error {
    match e {
        Error::Io => Error::Indeterminate,
        e => e,
    }
}

pub(crate) fn visible(m: &Manifest, f: &mut Fuel) -> R<V<(String, D)>> {
    let mut out = V::new();
    out.try_reserve_exact(m.names.len(), f)?;
    for (name, row) in m.names.iter().zip(m.rows.iter()) {
        out.push((own(name, f)?, row.digest), f)?;
    }
    Ok(out)
}

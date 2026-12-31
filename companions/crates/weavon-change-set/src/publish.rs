use crate::{
    Attempt, Commit, D, Disk, Error, Gate, GenerationSummary, Outcome, R, Readback, Refusal,
    Snapshot, Source, Stage, Store, V,
    manifest::{FILES, Manifest, Origin},
    recover::{CLEANUP, FIRST, unresolved, visible},
    snapshot::{GenerationLease, Head},
    stage::{Broken, Candidate, Durable, soft},
    text::{fold, managed, own},
};
use alloc::string::String;
use weavon_base::Fuel;

/// The generations of one project on one disk.
///
/// Open one value for each writer or reader. Each value can run in its own
/// thread or process.
#[derive(Debug)]
pub struct Managed<T> {
    pub(crate) disk: T,
    pub(crate) project: String,
    pub(crate) first: u64,
    /// A generation that this value has seen, with a head for each generation
    /// before it. The search for the last one starts here.
    pub(crate) tip: u64,
}

enum Swap {
    Won,
    /// Another candidate has this generation.
    Lost,
    Failed,
}

/// Why an attempt ends without a new pointer from this call.
enum End {
    /// An earlier run published it, or the contract stops it.
    Commit(Commit),
    /// The base is no longer current. This is the current generation.
    Stale(Snapshot),
}

/// The first rule that stops an attempt on the current generation, in the
/// order of RFC 11.
fn blocker(gate: Gate, writes: usize, generation: u64) -> Option<Outcome> {
    Some(match gate {
        Gate::StaleWorkbook => Outcome::Refused(Refusal::StaleWorkbook),
        Gate::UnevaluatedFormula => Outcome::Refused(Refusal::UnevaluatedFormula),
        Gate::ReviewRequired => Outcome::Refused(Refusal::ReviewRequired),
        Gate::Ready if writes == 0 => Outcome::Unchanged,
        Gate::Ready if generation == u64::MAX => Outcome::Refused(Refusal::GenerationExhausted),
        Gate::Ready => return None,
    })
}

/// A commit that left the pointer where it was.
fn kept(
    base: &GenerationLease,
    tree: D,
    outcome: Outcome,
    staged: V<Stage>,
    f: &mut Fuel,
) -> R<Commit> {
    Ok(Commit {
        outcome,
        rechecked_tree: tree,
        staged,
        visible_generation: base.manifest.generation,
        visible: visible(&base.manifest, f)?,
    })
}

fn copies(stages: &[Stage], f: &mut Fuel) -> R<V<Stage>> {
    let mut out = V::new();
    out.try_reserve_exact(stages.len(), f)?;
    for s in stages {
        let source_id = own(&s.source_id, f)?;
        out.push(Stage { source_id, ..*s }, f)?;
    }
    Ok(out)
}

fn in_order<'a, 'b>(files: &'a [Source<'b>], f: &mut Fuel) -> R<V<&'a Source<'b>>> {
    if files.len() > FILES {
        return Err(Error::Invalid);
    }
    let mut order = V::new();
    order.try_reserve_exact(files.len(), f)?;
    for file in files {
        order.push(file, f)?;
    }
    f.step(
        files
            .len()
            .saturating_mul(1 + files.len().max(1).ilog2() as usize),
    )?;
    order.sort_unstable_by_key(|s| s.source_id);
    Ok(order)
}

impl<T: Disk> Managed<T> {
    /// Create the first generation on an empty disk.
    ///
    /// A second call with the same arguments finishes an interrupted first
    /// call or opens the project. Another project on this disk gives
    /// [`Error::Invalid`].
    pub fn create(
        mut disk: T,
        project: &str,
        revision: &str,
        generation: u64,
        files: &[Source<'_>],
        f: &mut Fuel,
    ) -> R<Self> {
        let files = in_order(files, f)?;
        let manifest = Manifest::import([project, revision], generation, &files, f)?;
        for dir in ["attempts", "generations", "heads", "quarantine"] {
            disk.make_dir(dir, f)?;
        }
        disk.flush("")?;
        let mut store = Self {
            disk,
            project: own(project, f)?,
            first: generation,
            tip: generation,
        };
        // A later head needs a first one. The listing comes before the read,
        // because another writer can add both meanwhile.
        let heads = store.disk.list("heads", usize::MAX, f)?;
        let later = heads.iter().any(|name| name.parse::<u64>().is_ok());
        if later && store.record(FIRST, f)?.is_none() {
            return Err(Error::Unmanaged);
        }
        store.import(&manifest, &files, f).map_err(|e| match e {
            Error::Reanalyze => Error::Invalid,
            e => e,
        })?;
        store.scan(f)?;
        Ok(store)
    }

    /// Open a project that [`Managed::create`] made.
    ///
    /// This reads the names of all pointers one time. A pointer that is missing
    /// before the last one gives [`Error::Unmanaged`].
    pub fn open(disk: T, f: &mut Fuel) -> R<Self> {
        let mut store = Self {
            disk,
            project: String::new(),
            first: 0,
            tip: 0,
        };
        let first = store.record(FIRST, f)?.ok_or(Error::Unmanaged)?;
        store.first = first.pointer.generation;
        store.tip = store.first;
        store.project = store.manifest(&first.pointer, f)?.project;
        store.scan(f)?;
        Ok(store)
    }

    pub fn disk(&self) -> &T {
        &self.disk
    }

    /// Replace the whole project with files from the host, as the generation
    /// after `base`.
    ///
    /// Use it when a file appears, disappears or changes outside an attempt,
    /// or when its analysis changes. [`Error::Reanalyze`] says that `base` is
    /// no longer the current generation.
    pub fn admit(
        &mut self,
        base: &Snapshot,
        revision: &str,
        files: &[Source<'_>],
        f: &mut Fuel,
    ) -> R<()> {
        if base.project_id() != self.project {
            return Err(Error::Unmanaged);
        }
        let files = in_order(files, f)?;
        let next = base.generation().checked_add(1).ok_or(Error::Invalid)?;
        let manifest = Manifest::import([base.project_id(), revision], next, &files, f)?;
        self.current(f)?;
        if self.published(base.generation(), f)?.as_ref() != Some(&base.inner.head) {
            return Err(Error::Unmanaged);
        }
        soft(self.sweep(base.generation(), f))?;
        self.import(&manifest, &files, f)
    }

    /// Publish host files as one generation. An equal manifest in that place
    /// means that an earlier call did it.
    fn import(&mut self, m: &Manifest, files: &[&Source<'_>], f: &mut Fuel) -> R<()> {
        let path = self.head(m.generation, f)?;
        let digest = m.digest(f)?;
        loop {
            if let Some(old) = self.record(&path, f)? {
                if old.pointer.manifest != digest {
                    return Err(Error::Reanalyze);
                }
                self.disk.flush("heads").map_err(unresolved)?;
                let old = self.attached(&path, old, f)?;
                self.verify(&old.pointer, f)?;
                break;
            }
            let c = self.claim(m, f)?;
            let result = self
                .fill(&c, m, files, f)
                .and_then(|durable| self.locked(|s| s.swap(&durable, m.generation, f)));
            if !matches!(result, Ok(Swap::Won) | Err(Error::Indeterminate)) {
                self.quarantine(&c.dir).ok();
            }
            match result? {
                Swap::Won => break,
                Swap::Failed => return Err(Error::Io),
                Swap::Lost => {}
            }
        }
        self.tidy(m.generation);
        Ok(())
    }

    /// Clean up after a publication. The result of the call is already certain,
    /// so this has its own budget and cannot fail the call.
    fn tidy(&mut self, generation: u64) {
        self.sweep(generation, &mut Fuel::new(CLEANUP, CLEANUP, 8))
            .ok();
    }

    fn fill(
        &mut self,
        c: &Candidate,
        m: &Manifest,
        files: &[&Source<'_>],
        f: &mut Fuel,
    ) -> R<Durable> {
        self.make_files(c, f)?;
        for file in files {
            self.put(c, file.source_id, file.bytes, f)?;
        }
        let id = self.reopen(c, &[], f)?.inner.head.id;
        self.harden(c, &m.names, id, f)
    }

    fn locked<X>(&mut self, work: impl FnOnce(&mut Self) -> R<X>) -> R<X> {
        self.disk.lock()?;
        let result = work(self);
        self.disk.unlock();
        result
    }

    /// Compare and swap the pointer in one disk operation.
    ///
    /// The link fails when the next generation already has a pointer, so it
    /// succeeds only on top of the generation that the caller observed. After
    /// it, only [`Error::Indeterminate`] is possible.
    ///
    /// The link says nothing about other generations. A head can disappear
    /// after this value saw it, so the whole history is checked first. A new
    /// project has no history.
    fn swap(&mut self, durable: &Durable, generation: u64, f: &mut Fuel) -> R<Swap> {
        if generation != self.first {
            self.scan(f)?;
        }
        let head = &self.head(generation, f)?;
        match self.disk.link(&durable.path, head, f) {
            Ok(true) => {}
            Err(Error::Budget(e)) => return Err(Error::Budget(e)),
            Ok(false) | Err(_) => {
                let f = &mut Fuel::new(1 << 12, 1 << 12, 0);
                let Some(found) = self.disk.read(head, f).map_err(|_| Error::Indeterminate)? else {
                    return Ok(Swap::Failed);
                };
                if !self
                    .disk
                    .same_file((head, found.id), (&durable.path, durable.id))
                    .map_err(|_| Error::Indeterminate)?
                {
                    return Ok(Swap::Lost);
                }
            }
        }
        match self.disk.flush("heads") {
            Ok(()) => Ok(Swap::Won),
            Err(_) => Err(Error::Indeterminate),
        }
    }

    /// Observe the project again and apply the rules that come before staging.
    /// `None` lets the attempt continue.
    fn recheck(&mut self, a: &Attempt<'_>, binding: D, f: &mut Fuel) -> R<Option<End>> {
        let base = &a.base.snapshot().inner;
        let head = self.current(f)?;
        if head == base.head {
            self.verify(&head.pointer, f)?;
            let blocker = blocker(a.gate, a.writes.len(), head.pointer.generation);
            return blocker
                .map(|outcome| kept(base, a.base.digest(), outcome, V::new(), f))
                .transpose()
                .map(|commit| commit.map(End::Commit));
        }
        // The same attempt may have moved the pointer. It has to be found
        // before the base counts as stale.
        if let Some(done) = self.lookup(binding, f)? {
            return Ok(Some(End::Commit(done)));
        }
        let manifest = self.manifest(&head.pointer, f)?;
        let mut absent = V::new();
        for name in &base.absent {
            if !manifest.holds(name, f)? {
                absent.push(name, f)?;
            }
        }
        let now = self.load(head, manifest, absent.iter().copied(), f)?;
        Ok(Some(End::Stale(now)))
    }

    /// Observe the project a last time under the lock and move the pointer.
    fn finish(
        &mut self,
        a: &Attempt<'_>,
        (next, binding): (&Manifest, D),
        staged: &Result<Durable, Broken>,
        f: &mut Fuel,
    ) -> R<End> {
        let base = &a.base.snapshot().inner;
        loop {
            if let Some(end) = self.recheck(a, binding, f)? {
                return Ok(end);
            }
            let (outcome, count) = match staged {
                Err(Broken::Stage(n)) => {
                    let failed_file = own(&next.stages[*n].source_id, f)?;
                    (Outcome::StageFailure { failed_file }, *n)
                }
                _ => (Outcome::SwapFailure, next.stages.len()),
            };
            let stages = copies(&next.stages[..count], f)?;
            let mut commit = kept(base, a.base.digest(), outcome, stages, f)?;
            let Ok(durable) = staged else {
                return Ok(End::Commit(commit));
            };
            let after = visible(next, f)?;
            match self.swap(durable, next.generation, f)? {
                Swap::Won => {
                    commit.outcome = Outcome::Published;
                    commit.visible_generation = next.generation;
                    commit.visible = after;
                    return Ok(End::Commit(commit));
                }
                Swap::Failed => return Ok(End::Commit(commit)),
                Swap::Lost => {}
            }
        }
    }

    /// The commit of an attempt that has ended. This runs without the lock,
    /// because the analysis of the host can take long.
    fn conclude(a: &Attempt<'_>, end: End, check: &mut dyn Readback, f: &mut Fuel) -> R<Commit> {
        let now = match end {
            End::Commit(commit) => return Ok(commit),
            End::Stale(now) => now,
        };
        let tree = a.base.observe(&now, check, f)?;
        if tree == a.base.digest() {
            // Two heads of one generation and one revision.
            return Err(Error::Unmanaged);
        }
        let outcome = Outcome::Refused(Refusal::StaleRead);
        kept(&a.base.snapshot().inner, tree, outcome, V::new(), f)
    }
    fn pin_head(&mut self, head: Head, absent: &[&str], f: &mut Fuel) -> R<Snapshot> {
        let manifest = self.manifest(&head.pointer, f)?;
        if manifest.names.len() + absent.len() > FILES {
            return Err(Error::Invalid);
        }
        let mut names = V::new();
        for name in absent {
            if !managed(name) {
                return Err(Error::Unmanaged);
            }
            names.push(own(name, f)?, f)?;
        }
        fold(names.iter().map(String::as_str), f)?;
        names.sort_unstable();
        for name in absent {
            if manifest.holds(name, f)? {
                return Err(manifest.stranger(name, f)?);
            }
        }
        self.load(head, manifest, names.iter(), f)
    }
}

impl<T: Disk> Store for Managed<T> {
    fn pin(&mut self, project: &str, absent: &[&str], f: &mut Fuel) -> R<Snapshot> {
        if project != self.project {
            return Err(Error::Unmanaged);
        }
        if absent.len() >= FILES {
            return Err(Error::Invalid);
        }
        let head = self.current(f)?;
        self.pin_head(head, absent, f)
    }

    fn pin_generation(
        &mut self,
        project: &str,
        generation: u64,
        absent: &[&str],
        f: &mut Fuel,
    ) -> R<Snapshot> {
        if project != self.project {
            return Err(Error::Unmanaged);
        }
        if absent.len() >= FILES {
            return Err(Error::Invalid);
        }
        self.current(f)?;
        if generation < self.first || generation > self.tip {
            return Err(Error::Invalid);
        }
        let head = self.published(generation, f)?.ok_or(Error::Unmanaged)?;
        self.pin_head(head, absent, f)
    }

    fn history(&mut self, project: &str, f: &mut Fuel) -> R<V<GenerationSummary>> {
        if project != self.project {
            return Err(Error::Unmanaged);
        }
        self.current(f)?;
        let mut out = V::new();
        for g in self.first..=self.tip {
            f.step(64)?;
            f.reserve(256)?;
            let head = self.published(g, f)?.ok_or(Error::Unmanaged)?;
            let m = self.manifest(&head.pointer, f)?;
            out.push(
                GenerationSummary {
                    generation: m.generation,
                    revision_id: m.revision,
                    manifest_digest: head.pointer.manifest,
                    staged_files: m.stages.len(),
                },
                f,
            )?;
        }
        Ok(out)
    }

    fn commit(&mut self, a: Attempt<'_>, check: &mut dyn Readback, f: &mut Fuel) -> R<Commit> {
        let base = &a.base.snapshot().inner;
        if base.manifest.project != self.project {
            return Err(Error::Unmanaged);
        }
        let stages = a.stages(f)?;
        let binding = a.key(&stages, f)?;
        let end = self.locked(|s| {
            let end = s.recheck(&a, binding, f)?;
            if end.is_none() {
                soft(s.sweep(base.manifest.generation, f))?;
            }
            Ok(end)
        })?;
        if let Some(end) = end {
            return Self::conclude(&a, end, check, f);
        }
        let origin = Origin {
            plan: a.plan_digest,
            tree: a.base.digest(),
        };
        let next = base.manifest.successor(binding, origin, stages, f)?;
        let plan = (&next, binding);
        let c = soft(self.claim(&next, f))?;
        let result = match &c {
            Some(c) => self.stage(&a, c, plan, check, f),
            None => Ok(Err(Broken::Stage(0))),
        }
        .and_then(|staged| self.locked(|s| s.finish(&a, plan, &staged, f)));
        match (&result, c) {
            (Ok(End::Commit(commit)), _) if commit.outcome == Outcome::Published => {
                self.tidy(next.generation);
            }
            (Err(Error::Indeterminate), _) | (_, None) => {}
            (_, Some(c)) => {
                self.quarantine(&c.dir).ok();
            }
        }
        Self::conclude(&a, result?, check, f)
    }

    fn recover(&mut self, project: &str, binding: D, f: &mut Fuel) -> R<Option<Commit>> {
        if project != self.project {
            return Err(Error::Unmanaged);
        }
        self.current(f).map_err(unresolved)?;
        let found = self.lookup(binding, f)?;
        self.clear_all();
        Ok(found)
    }
}

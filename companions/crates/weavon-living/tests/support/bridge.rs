use std::collections::BTreeMap;
use weavon_base::{Fuel, hash::Digest32, reserve_bounded};
use weavon_change_set::{self as change_set, Disk, Error, Found, FsDisk, Managed, R, Source, V};
use weavon_living as living;

/// A disk that fails to create or link each path that contains `fails`.
#[derive(Debug)]
pub struct Failing {
    disk: FsDisk,
    fails: &'static str,
}

impl Failing {
    pub fn new(disk: FsDisk, fails: &'static str) -> Self {
        Self { disk, fails }
    }
    fn check(&self, path: &str) -> R<()> {
        if !self.fails.is_empty() && path.contains(self.fails) {
            return Err(Error::Io);
        }
        Ok(())
    }
}

impl Disk for Failing {
    fn read(&mut self, path: &str, f: &mut Fuel) -> R<Option<Found>> {
        self.disk.read(path, f)
    }
    fn list(&mut self, path: &str, limit: usize, f: &mut Fuel) -> R<V<String>> {
        self.disk.list(path, limit, f)
    }
    fn create(&mut self, path: &str, bytes: &[u8], f: &mut Fuel) -> R<bool> {
        self.check(path)?;
        self.disk.create(path, bytes, f)
    }
    fn make_dir(&mut self, path: &str, f: &mut Fuel) -> R<bool> {
        self.disk.make_dir(path, f)
    }
    fn flush(&mut self, path: &str) -> R<()> {
        self.disk.flush(path)
    }
    fn link(&mut self, from: &str, to: &str, f: &mut Fuel) -> R<bool> {
        self.check(to)?;
        self.disk.link(from, to, f)
    }
    fn rename(&mut self, from: &str, to: &str, f: &mut Fuel) -> R<()> {
        self.disk.rename(from, to, f)
    }
    fn lock(&mut self) -> R<()> {
        self.disk.lock()
    }
    fn unlock(&mut self) {
        self.disk.unlock();
    }
}

pub fn living_error(e: Error) -> living::Error {
    match e {
        Error::Budget(e) => living::Error::Budget(e),
        Error::Alias => living::Error::Alias,
        Error::Reanalyze => living::Error::Reanalyze,
        Error::Indeterminate => living::Error::Indeterminate,
        Error::Unmanaged | Error::Invalid | Error::Io => living::Error::Invalid,
    }
}

pub fn bytes_of(files: &living::Snapshot) -> living::Result<Vec<Source<'_>>> {
    let source = |id: &'_ String| {
        let row = files.revision(id)?;
        Ok(Source {
            source_id: row.source_id,
            bytes: files.bytes(row.source_id)?,
            segmentation_version: row.segmentation_version,
            fingerprint: row.fingerprint,
        })
    };
    files.present().iter().map(source).collect()
}

fn snapshot(s: &change_set::Snapshot, f: &mut Fuel) -> living::Result<living::Snapshot> {
    let mut files = BTreeMap::new();
    for id in s.present() {
        let row = s.revision(id).map_err(living_error)?;
        let bytes = s.bytes(id).map_err(living_error)?;
        let mut copy = Vec::new();
        reserve_bounded(&mut copy, bytes.len(), f)?;
        copy.extend_from_slice(bytes);
        let file = living::File::new(copy, row.segmentation_version, row.fingerprint, f)?;
        files.insert(id.clone(), file);
    }
    let absent = s.absent().to_vec();
    living::Snapshot::new(
        s.project_id(),
        s.revision_id(),
        s.generation(),
        files,
        absent,
        f,
    )
}

fn stages(stages: &[change_set::Stage]) -> Vec<living::Stage> {
    let stage = |s: &change_set::Stage| living::Stage {
        source_id: s.source_id.clone(),
        before: s.before,
        after: s.after,
        receipt: s.receipt,
    };
    stages.iter().map(stage).collect()
}

fn commit(c: change_set::Commit) -> living::Commit {
    use change_set::{Outcome, Refusal};
    let outcome = match c.outcome {
        Outcome::Refused(why) => living::Outcome::Refused(match why {
            Refusal::StaleRead => living::Refusal::StaleRead,
            Refusal::StaleWorkbook => living::Refusal::StaleWorkbook,
            Refusal::UnevaluatedFormula => living::Refusal::UnevaluatedFormula,
            Refusal::ReviewRequired => living::Refusal::ReviewRequired,
            Refusal::GenerationExhausted => living::Refusal::GenerationExhausted,
        }),
        Outcome::Unchanged => living::Outcome::Unchanged,
        Outcome::StageFailure { failed_file } => living::Outcome::StageFailure { failed_file },
        Outcome::SwapFailure => living::Outcome::SwapFailure,
        Outcome::Published => living::Outcome::Published,
    };
    living::Commit {
        outcome,
        rechecked_tree: c.rechecked_tree,
        staged: stages(&c.staged),
        visible_generation: c.visible_generation,
        visible: c.visible.into_vec(),
    }
}

fn host_error(e: living::Error) -> Error {
    match e {
        living::Error::Budget(e) => Error::Budget(e),
        _ => Error::Reanalyze,
    }
}

/// Runs the analysis of a plan on another generation and returns its canonical
/// read set.
pub type Analysis = Box<dyn FnMut(&living::Snapshot, &mut Fuel) -> living::Result<String>>;

struct Check<'a> {
    living: &'a mut dyn living::Readback,
    analysis: &'a mut Analysis,
}

impl change_set::Readback for Check<'_> {
    fn validate(
        &mut self,
        candidate: &change_set::Snapshot,
        staged: &[change_set::Stage],
        f: &mut Fuel,
    ) -> R<()> {
        snapshot(candidate, f)
            .and_then(|candidate| self.living.validate(&candidate, &stages(staged), f))
            .map_err(host_error)
    }
    fn reanalyze(&mut self, now: &change_set::Snapshot, f: &mut Fuel) -> R<String> {
        snapshot(now, f)
            .and_then(|now| (self.analysis)(&now, f))
            .map_err(host_error)
    }
}

/// The `Store` of `weavon-living` on top of a managed directory.
///
/// It keeps each generation that it pinned, because a plan can commit after a
/// later pin.
pub struct Bridge {
    pub store: Managed<Failing>,
    pins: V<(living::Snapshot, change_set::Snapshot)>,
    analysis: Analysis,
}

impl Bridge {
    pub fn new(store: Managed<Failing>, analysis: Analysis) -> Self {
        Self {
            store,
            pins: V::new(),
            analysis,
        }
    }
}

impl living::Store for Bridge {
    fn pin(
        &mut self,
        project: &str,
        absent: &[&str],
        f: &mut Fuel,
    ) -> living::Result<living::Snapshot> {
        let pin =
            change_set::Store::pin(&mut self.store, project, absent, f).map_err(living_error)?;
        let files = snapshot(&pin, f)?;
        if self.pins.iter().all(|(_, old)| *old != pin) {
            self.pins.push((files.clone(), pin), f)?;
        }
        Ok(files)
    }

    fn pin_generation(
        &mut self,
        project: &str,
        generation: u64,
        absent: &[&str],
        f: &mut Fuel,
    ) -> living::Result<living::Snapshot> {
        let pin = change_set::Store::pin_generation(&mut self.store, project, generation, absent, f)
            .map_err(living_error)?;
        let files = snapshot(&pin, f)?;
        if self.pins.iter().all(|(_, old)| *old != pin) {
            self.pins.push((files.clone(), pin), f)?;
        }
        Ok(files)
    }

    fn commit(
        &mut self,
        a: living::Attempt<'_>,
        check: &mut dyn living::Readback,
        f: &mut Fuel,
    ) -> living::Result<living::Commit> {
        let own = |(files, _): &&(living::Snapshot, _)| files == a.base.snapshot();
        let (_, pin) = self.pins.iter().find(own).ok_or(living::Error::Invalid)?;
        let reads = a.base.canonical();
        let base = pin.bind(reads.as_bytes(), f).map_err(living_error)?;
        let writes: Vec<_> = a
            .writes
            .iter()
            .map(|w| change_set::Write {
                source_id: w.source_id,
                before: w.before,
                bytes: w.bytes,
                receipt: w.receipt,
            })
            .collect();
        let attempt = change_set::Attempt {
            base: &base,
            writes: &writes,
            gate: match a.gate {
                living::Gate::Ready => change_set::Gate::Ready,
                living::Gate::StaleWorkbook => change_set::Gate::StaleWorkbook,
                living::Gate::UnevaluatedFormula => change_set::Gate::UnevaluatedFormula,
                living::Gate::ReviewRequired => change_set::Gate::ReviewRequired,
            },
            plan_digest: a.plan_digest,
        };
        assert_eq!(attempt.binding(f).map_err(living_error)?, a.binding(f)?);
        let mut check = Check {
            living: check,
            analysis: &mut self.analysis,
        };
        change_set::Store::commit(&mut self.store, attempt, &mut check, f)
            .map(commit)
            .map_err(living_error)
    }

    fn recover(
        &mut self,
        project: &str,
        binding: Digest32,
        f: &mut Fuel,
    ) -> living::Result<Option<living::Commit>> {
        let found = change_set::Store::recover(&mut self.store, project, binding, f);
        Ok(found.map_err(living_error)?.map(commit))
    }
}

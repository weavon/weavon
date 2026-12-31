use crate::*;
use Error::Invalid;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct File {
    bytes: Arc<[u8]>,
    digest: Digest32,
    segmentation_version: String,
    fingerprint: Option<Digest32>,
}
impl File {
    pub fn new(
        bytes: Vec<u8>,
        version: &str,
        fingerprint: Option<Digest32>,
        f: &mut Fuel,
    ) -> Result<Self> {
        if !graph::item(version) {
            return Err(Invalid);
        }
        f.reserve(bytes.len() + 256)?;
        Ok(Self {
            digest: wire::hash(&bytes, f)?,
            bytes: bytes.into(),
            segmentation_version: version.into(),
            fingerprint,
        })
    }
}

#[derive(Debug, Clone, Copy)]
pub struct Revision<'a> {
    pub source_id: &'a str,
    pub digest: Digest32,
    pub segmentation_version: &'a str,
    pub fingerprint: Option<Digest32>,
}

#[derive(Debug, PartialEq, Eq)]
struct Generation {
    project: String,
    revision: String,
    generation: u64,
    files: BTreeMap<String, File>,
    present: Vec<String>,
    absent: Vec<String>,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Snapshot(Arc<Generation>);
impl Snapshot {
    pub fn new(
        project: &str,
        revision: &str,
        generation: u64,
        files: BTreeMap<String, File>,
        mut absent: Vec<String>,
        f: &mut Fuel,
    ) -> Result<Self> {
        if files.is_empty()
            || files.len() > 4096
            || absent.len() > 4096 - files.len()
            || !graph::item(project)
            || !graph::item(revision)
        {
            return Err(Invalid);
        }
        let mut folded = BTreeSet::new();
        let count = files.len() + absent.len();
        f.reserve(count * 1024)?;
        f.step(count * 1024)?;
        for name in files.keys().chain(&absent) {
            if !graph::file_id(name) {
                return Err(Invalid);
            }
            if !folded.insert(name.to_ascii_lowercase()) {
                return Err(Error::Alias);
            }
        }
        absent.sort_unstable();
        let present = files.keys().cloned().collect();
        Ok(Self(Arc::new(Generation {
            project: project.into(),
            revision: revision.into(),
            generation,
            files,
            present,
            absent,
        })))
    }
    pub fn project_id(&self) -> &str {
        &self.0.project
    }
    pub fn revision_id(&self) -> &str {
        &self.0.revision
    }
    pub fn generation(&self) -> u64 {
        self.0.generation
    }
    pub fn present(&self) -> &[String] {
        &self.0.present
    }
    pub fn absent(&self) -> &[String] {
        &self.0.absent
    }
    pub fn revision(&self, id: &str) -> Result<Revision<'_>> {
        let (source_id, file) = self.0.files.get_key_value(id).ok_or(Invalid)?;
        Ok(Revision {
            source_id,
            digest: file.digest,
            segmentation_version: &file.segmentation_version,
            fingerprint: file.fingerprint,
        })
    }
    pub fn bytes(&self, id: &str) -> Result<&[u8]> {
        Ok(&self.0.files.get(id).ok_or(Invalid)?.bytes)
    }
    fn same_reads(&self, other: &Self) -> bool {
        self.absent() == other.absent()
            && self.present() == other.present()
            && self
                .0
                .files
                .values()
                .zip(other.0.files.values())
                .all(|(a, b)| {
                    a.digest == b.digest
                        && a.segmentation_version == b.segmentation_version
                        && a.fingerprint == b.fingerprint
                })
    }
    fn with_absent<'a>(&self, absent: impl Iterator<Item = &'a str>, f: &mut Fuel) -> Result<Self> {
        let mut names = Vec::new();
        for id in absent {
            if !graph::file_id(id) || names.len() + self.present().len() >= 4096 {
                return Err(Invalid);
            }
            f.reserve(256)?;
            names.push(id.to_owned());
        }
        names.sort_unstable();
        if names == self.absent() {
            return Ok(self.clone());
        }
        f.reserve(self.present().len() * 512)?;
        Self::new(
            self.project_id(),
            self.revision_id(),
            self.generation(),
            self.0.files.clone(),
            names,
            f,
        )
    }
    pub(crate) fn visible(&self) -> Vec<(String, Digest32)> {
        self.0
            .files
            .iter()
            .map(|(k, v)| (k.clone(), v.digest))
            .collect()
    }
    pub(crate) fn bind(&self, metadata: String, f: &mut Fuel) -> Result<ReadSet> {
        let canonical = wire::reads(self, &metadata, f)?;
        let digest = wire::snapshot(self, &canonical, f)?;
        Ok(ReadSet {
            snapshot: self.clone(),
            canonical,
            digest,
        })
    }
}

#[derive(Debug, Clone)]
pub struct ReadSet {
    snapshot: Snapshot,
    pub(crate) canonical: String,
    digest: Digest32,
}
impl ReadSet {
    pub fn snapshot(&self) -> &Snapshot {
        &self.snapshot
    }
    pub fn digest(&self) -> Digest32 {
        self.digest
    }
    pub fn canonical(&self) -> &str {
        &self.canonical
    }
    pub fn recheck(
        &self,
        observed: &Snapshot,
        check: &mut dyn Readback,
        f: &mut Fuel,
    ) -> Result<Digest32> {
        if self.snapshot.project_id() != observed.project_id() {
            return Err(Invalid);
        }
        let now = observed.with_absent(
            self.snapshot
                .absent()
                .iter()
                .filter(|id| !observed.0.files.contains_key(*id))
                .map(String::as_str),
            f,
        )?;
        f.step(now.present().len() * 128)?;
        if self.snapshot.same_reads(&now) {
            return wire::snapshot(&now, &self.canonical, f);
        }
        let reads = check.reanalyze(&now, f)?;
        wire::snapshot(&now, &reads, f)
    }
}
pub struct Write<'a> {
    pub source_id: &'a str,
    pub before: Digest32,
    pub bytes: &'a [u8],
    pub receipt: Digest32,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Gate {
    Ready,
    StaleWorkbook,
    UnevaluatedFormula,
    ReviewRequired,
}
impl Gate {
    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Ready => "ready",
            Self::StaleWorkbook => "stale_workbook",
            Self::UnevaluatedFormula => "unevaluated_formula",
            Self::ReviewRequired => "review_required",
        }
    }
}
pub struct Attempt<'a> {
    pub base: &'a ReadSet,
    pub writes: &'a [Write<'a>],
    pub gate: Gate,
    pub plan_digest: Digest32,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stage {
    pub source_id: String,
    pub before: Digest32,
    pub after: Digest32,
    pub receipt: Digest32,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Refusal {
    StaleRead,
    StaleWorkbook,
    UnevaluatedFormula,
    ReviewRequired,
    GenerationExhausted,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Refused(Refusal),
    Unchanged,
    StageFailure { failed_file: String },
    SwapFailure,
    Published,
}
impl Outcome {
    pub fn reason(&self) -> &'static str {
        match self {
            Self::Refused(Refusal::StaleRead) => "stale_read",
            Self::Refused(Refusal::StaleWorkbook) => "stale_workbook",
            Self::Refused(Refusal::UnevaluatedFormula) => "unevaluated_formula",
            Self::Refused(Refusal::ReviewRequired) => "review_required",
            Self::Refused(Refusal::GenerationExhausted) => "generation_exhausted",
            Self::StageFailure { .. } => "stage_failure",
            Self::SwapFailure => "swap_failure",
            _ => "none",
        }
    }
    pub fn resolution_code(&self) -> Option<&'static str> {
        match self {
            Self::Refused(Refusal::StaleWorkbook) => Some("E_STALE_WORKBOOK"),
            Self::Refused(Refusal::UnevaluatedFormula) => Some("E_FORMULA_UNEVALUATED"),
            _ => None,
        }
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Commit {
    pub outcome: Outcome,
    pub rechecked_tree: Digest32,
    pub staged: Vec<Stage>,
    pub visible_generation: u64,
    pub visible: Vec<(String, Digest32)>,
}
impl Attempt<'_> {
    pub(crate) fn stages(&self, f: &mut Fuel) -> Result<Vec<Stage>> {
        if self.writes.len() > 4096 || (self.gate != Gate::Ready && !self.writes.is_empty()) {
            return Err(Invalid);
        }
        f.reserve(1024 * self.writes.len())?;
        let mut last = "";
        let mut stages = Vec::new();
        for w in self.writes {
            if w.source_id <= last || self.base.snapshot.revision(w.source_id)?.digest != w.before {
                return Err(Invalid);
            }
            if w.source_id.ends_with(".xhtml") {
                return Err(Error::ReadOnly);
            }
            let after = wire::hash(w.bytes, f)?;
            if after == w.before {
                return Err(Error::Reanalyze);
            }
            stages.push(Stage {
                source_id: w.source_id.into(),
                before: w.before,
                after,
                receipt: w.receipt,
            });
            last = w.source_id;
        }
        Ok(stages)
    }
    pub fn binding(&self, f: &mut Fuel) -> Result<Digest32> {
        let stages = self.stages(f)?;
        wire::binding(self, &stages, f)
    }
}
pub trait Readback {
    fn reanalyze(&mut self, _now: &Snapshot, _f: &mut Fuel) -> Result<String> {
        Err(Error::Reanalyze)
    }
    fn validate(&mut self, candidate: &Snapshot, stages: &[Stage], f: &mut Fuel) -> Result<()>;
}
pub trait Store {
    fn pin(&mut self, project: &str, absent: &[&str], f: &mut Fuel) -> Result<Snapshot>;
    fn pin_generation(
        &mut self,
        project: &str,
        generation: u64,
        absent: &[&str],
        f: &mut Fuel,
    ) -> Result<Snapshot>;
    fn commit(
        &mut self,
        attempt: Attempt<'_>,
        check: &mut dyn Readback,
        f: &mut Fuel,
    ) -> Result<Commit>;
    fn recover(&mut self, project: &str, binding: Digest32, f: &mut Fuel)
    -> Result<Option<Commit>>;
}
pub use Store as ChangeSetStore;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Fault {
    Stage(String),
    Swap,
    AfterSwap,
}
pub struct MemoryStore {
    visible: Snapshot,
    history: BTreeMap<u64, Snapshot>,
    commits: BTreeMap<Digest32, Commit>,
    fault: Option<Fault>,
}
impl MemoryStore {
    pub fn new(base: Snapshot) -> Self {
        let mut history = BTreeMap::new();
        history.insert(base.generation(), base.clone());
        Self {
            visible: base,
            history,
            commits: BTreeMap::new(),
            fault: None,
        }
    }
    pub fn inject_fault(&mut self, fault: Fault) {
        self.fault = Some(fault);
    }
    pub fn visible(&self) -> &Snapshot {
        &self.visible
    }
}
impl Store for MemoryStore {
    fn pin(&mut self, project: &str, absent: &[&str], f: &mut Fuel) -> Result<Snapshot> {
        f.step(absent.len() + 1)?;
        if project != self.visible.project_id() || absent.len() >= 4096 {
            return Err(Invalid);
        }
        self.visible.with_absent(absent.iter().copied(), f)
    }
    fn pin_generation(
        &mut self,
        project: &str,
        generation: u64,
        absent: &[&str],
        f: &mut Fuel,
    ) -> Result<Snapshot> {
        f.step(absent.len() + 1)?;
        if project != self.visible.project_id() || absent.len() >= 4096 {
            return Err(Invalid);
        }
        let found = self.history.get(&generation).ok_or(Invalid)?;
        found.with_absent(absent.iter().copied(), f)
    }
    fn recover(
        &mut self,
        project: &str,
        binding: Digest32,
        f: &mut Fuel,
    ) -> Result<Option<Commit>> {
        f.step(64)?;
        if project != self.visible.project_id() {
            return Err(Invalid);
        }
        if let Some(record) = self.commits.get(&binding) {
            f.reserve(512 * (record.visible.len() + record.staged.len()))?;
            return Ok(Some(record.clone()));
        }
        Ok(None)
    }
    fn commit(&mut self, a: Attempt<'_>, check: &mut dyn Readback, f: &mut Fuel) -> Result<Commit> {
        let base = a.base.snapshot();
        let mut stages = a.stages(f)?;
        let key = wire::binding(&a, &stages, f)?;
        if let Some(committed) = self.recover(base.project_id(), key, f)? {
            return Ok(committed);
        }
        f.reserve(base.present().len() * 2048)?;
        let mut result = Commit {
            outcome: Outcome::Unchanged,
            rechecked_tree: a.base.digest(),
            staged: Vec::new(),
            visible_generation: base.generation(),
            visible: base.visible(),
        };
        result.rechecked_tree = a.base.recheck(&self.visible, check, f)?;
        if result.rechecked_tree != a.base.digest() {
            result.outcome = Outcome::Refused(Refusal::StaleRead);
            return Ok(result);
        }
        let refusal = match a.gate {
            Gate::StaleWorkbook => Some(Refusal::StaleWorkbook),
            Gate::UnevaluatedFormula => Some(Refusal::UnevaluatedFormula),
            Gate::ReviewRequired => Some(Refusal::ReviewRequired),
            Gate::Ready if stages.is_empty() => return Ok(result),
            Gate::Ready if base.generation() == u64::MAX => Some(Refusal::GenerationExhausted),
            Gate::Ready => None,
        };
        if let Some(reason) = refusal {
            result.outcome = Outcome::Refused(reason);
            return Ok(result);
        }
        let mut files = base.0.files.clone();
        for (i, w) in a.writes.iter().enumerate() {
            if matches!(&self.fault,Some(Fault::Stage(id)) if id==w.source_id) {
                stages.truncate(i);
                result.staged = stages;
                result.outcome = Outcome::StageFailure {
                    failed_file: w.source_id.into(),
                };
                return Ok(result);
            }
            let file = files.get_mut(w.source_id).ok_or(Invalid)?;
            f.reserve(w.bytes.len())?;
            file.bytes = Arc::from(w.bytes);
            file.digest = stages[i].after;
        }
        let next = base.generation().checked_add(1).ok_or(Invalid)?;
        let candidate = Snapshot::new(
            base.project_id(),
            &format!("rev_{key}"),
            next,
            files,
            base.absent().to_vec(),
            f,
        )?;
        check.validate(&candidate, &stages, f)?;
        result.staged = stages;
        if self.fault == Some(Fault::Swap) {
            result.outcome = Outcome::SwapFailure;
            return Ok(result);
        }
        result.outcome = Outcome::Published;
        result.visible_generation = next;
        result.visible = candidate.visible();
        self.commits.insert(key, result.clone());
        self.history.insert(next, candidate.clone());
        self.visible = candidate;
        if self.fault == Some(Fault::AfterSwap) {
            return Err(Error::Indeterminate);
        }
        Ok(result)
    }
}

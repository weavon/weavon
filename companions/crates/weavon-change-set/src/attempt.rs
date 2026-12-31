use crate::{
    D, Error, R, ReadSet, Snapshot, V,
    snapshot::write_stages,
    text::{hash, own, text},
};
use alloc::string::String;
use core::fmt::Write as _;
use weavon_base::Fuel;

/// New bytes for one managed file.
#[derive(Debug, Clone, Copy)]
pub struct Write<'a> {
    pub source_id: &'a str,
    /// The digest of this file in the base.
    pub before: D,
    pub bytes: &'a [u8],
    pub receipt: D,
}

/// What the plan says about its own alerts.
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

/// One request to replace files of one pinned generation.
#[derive(Debug, Clone, Copy)]
pub struct Attempt<'a> {
    pub base: &'a ReadSet,
    /// In ascending order of `source_id`.
    pub writes: &'a [Write<'a>],
    pub gate: Gate,
    pub plan_digest: D,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Stage {
    pub source_id: String,
    pub before: D,
    pub after: D,
    pub receipt: D,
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

#[derive(Debug, PartialEq, Eq)]
pub struct Commit {
    pub outcome: Outcome,
    /// `H([revision, generation, read set])` of the generation that the store
    /// last observed.
    pub rechecked_tree: D,
    pub staged: V<Stage>,
    /// For each outcome except `Published`, the generation of the base.
    pub visible_generation: u64,
    pub visible: V<(String, D)>,
}

pub(crate) fn binding(
    project: &str,
    tree: D,
    gate: Gate,
    plan: D,
    stages: &[Stage],
    f: &mut Fuel,
) -> R<D> {
    let gate = gate.name();
    let row = text(f, |w| {
        write!(w, r#"["{project}","{tree}","{gate}","{plan}","#)?;
        write_stages(w, stages)?;
        w.write_char(']')
    })?;
    hash(row.as_bytes(), f)
}

impl Attempt<'_> {
    /// The key that finds this attempt again after a crash.
    pub fn binding(&self, f: &mut Fuel) -> R<D> {
        let stages = self.stages(f)?;
        self.key(&stages, f)
    }
    pub(crate) fn key(&self, stages: &[Stage], f: &mut Fuel) -> R<D> {
        let project = self.base.snapshot().project_id();
        let tree = self.base.digest();
        binding(project, tree, self.gate, self.plan_digest, stages, f)
    }
    pub(crate) fn stages(&self, f: &mut Fuel) -> R<V<Stage>> {
        if self.writes.len() > self.base.snapshot().present().len() {
            return Err(Error::Invalid);
        }
        let mut stages = V::<Stage>::new();
        stages.try_reserve_exact(self.writes.len(), f)?;
        for w in self.writes {
            let old = self.base.snapshot().revision(w.source_id)?.digest;
            let sorted = stages.last().is_none_or(|s| *s.source_id < *w.source_id);
            let end = w.source_id.as_bytes().last_chunk::<6>();
            let filing = end.is_some_and(|x| x.eq_ignore_ascii_case(b".xhtml"));
            if !sorted || filing || old != w.before {
                return Err(Error::Invalid);
            }
            let after = hash(w.bytes, f)?;
            if after == w.before {
                return Err(Error::Reanalyze);
            }
            let stage = Stage {
                source_id: own(w.source_id, f)?,
                before: w.before,
                after,
                receipt: w.receipt,
            };
            stages.push(stage, f)?;
        }
        Ok(stages)
    }
}

/// What the store asks the host during a commit.
///
/// A budget error returns to the caller as it is. Each other error becomes
/// [`Error::Reanalyze`].
pub trait Readback {
    /// Check a complete private candidate. An error stops publication.
    fn validate(&mut self, candidate: &Snapshot, stages: &[Stage], f: &mut Fuel) -> R<()>;
    /// The canonical read set of the same analysis over `now`, the generation
    /// that replaced the base.
    ///
    /// A stale commit needs it for [`Commit::rechecked_tree`]. The store asks
    /// when the files, their analysis or the absent names of `now` differ from
    /// the base. It checks the answer in the same way as [`Snapshot::bind`].
    /// Without an answer, the commit gives [`Error::Reanalyze`].
    fn reanalyze(&mut self, _now: &Snapshot, _f: &mut Fuel) -> R<String> {
        Err(Error::Reanalyze)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GenerationSummary {
    pub generation: u64,
    pub revision_id: String,
    pub manifest_digest: D,
    pub staged_files: usize,
}

pub trait Store {
    /// Read the pointer one time and keep that generation. `absent` names the
    /// optional inputs that the analysis looked for and did not find.
    fn pin(&mut self, project: &str, absent: &[&str], f: &mut Fuel) -> R<Snapshot>;
    /// Pin one previously committed generation by number without mutating
    /// history.
    fn pin_generation(
        &mut self,
        project: &str,
        generation: u64,
        absent: &[&str],
        f: &mut Fuel,
    ) -> R<Snapshot>;
    /// Return summaries for every committed generation in ascending order.
    fn history(&mut self, project: &str, f: &mut Fuel) -> R<V<GenerationSummary>>;
    /// Publish one attempt, or say why it did not publish. A retry of a
    /// published attempt returns the original commit.
    fn commit(&mut self, attempt: Attempt<'_>, check: &mut dyn Readback, f: &mut Fuel)
    -> R<Commit>;
    /// The commit that this binding published, or `None` when it did not.
    fn recover(&mut self, project: &str, binding: D, f: &mut Fuel) -> R<Option<Commit>>;
}

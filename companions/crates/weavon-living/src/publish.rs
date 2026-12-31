use crate::*;
use weavon_resolve::resolution::UniqueResolution;

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Decision {
    pub reviewer: String,
    pub digest: Digest32,
}

pub struct Projection<'a> {
    pub base: &'a Snapshot,
    pub file: &'a str,
    pub before: &'a Nodes,
    pub after: &'a Nodes,
    pub sources: &'a BTreeMap<String, Vec<u8>>,
    pub raw_text: &'a BTreeMap<String, String>,
    pub edits: Vec<&'a UniqueResolution>,
}

impl Projection<'_> {
    pub fn replacement(&self, id: &str) -> Result<String> {
        number::replacement(
            self.after.get(id).ok_or(Error::Invalid)?,
            self.raw_text.get(id),
        )
    }
}

pub trait Formats {
    fn support_span(
        &mut self,
        _edition: Revision<'_>,
        _support: Digest32,
        _f: &mut Fuel,
    ) -> Result<Option<std::ops::Range<usize>>> {
        Ok(None)
    }
    fn inventory(&mut self, snapshot: &Snapshot, f: &mut Fuel) -> Result<Inventory>;
    fn rewrite(&mut self, projection: Projection<'_>, f: &mut Fuel) -> Result<Vec<u8>>;
    fn verify_derived(
        &mut self,
        source: &str,
        output: &str,
        candidate: &Snapshot,
        f: &mut Fuel,
    ) -> Result<()>;
    fn authenticate(&mut self, decision: &Decision, f: &mut Fuel) -> Result<()>;
}

pub struct Request<'a> {
    pub snapshot: &'a Snapshot,
    pub edges: &'a [Edge],
    pub changes: &'a BTreeMap<String, Value>,
}

pub struct Plan {
    pub(crate) reads: ReadSet,
    pub(crate) eval: Evaluation,
    pub(crate) body: wire::Body,
    edges: Vec<Edge>,
    derivations: Derivations,
    number_graph: String,
    raw_text: BTreeMap<String, String>,
    approvals: BTreeMap<(String, Alert), Decision>,
    review: String,
}
impl Plan {
    pub fn reads(&self) -> &ReadSet {
        &self.reads
    }
    pub fn evaluation(&self) -> &Evaluation {
        &self.eval
    }
    pub fn review_bytes(&self) -> &[u8] {
        self.review.as_bytes()
    }
    pub fn number_graph(&self) -> &[u8] {
        self.number_graph.as_bytes()
    }
    pub fn resolutions(&self, f: &mut Fuel) -> Result<Vec<UniqueResolution>> {
        bind::resolutions(self.reads.snapshot(), &self.eval, &self.raw_text, f)
    }
    pub fn confirmations(&self) -> &[Decision] {
        &self.body.confirmations
    }
    pub fn decision(
        &self,
        id: &str,
        kind: Alert,
        reviewer: &str,
        f: &mut Fuel,
    ) -> Result<Decision> {
        if !graph::item(id)
            || !graph::item(reviewer)
            || !kind.reviewable()
            || !self.eval.alerts.contains(&(id.into(), kind))
        {
            return Err(Error::Invalid);
        }
        Ok(Decision {
            reviewer: reviewer.into(),
            digest: self
                .body
                .review(self.reads.digest(), id, kind, reviewer, f)?,
        })
    }
    pub fn approve(
        &mut self,
        id: &str,
        kind: Alert,
        decision: Decision,
        f: &mut Fuel,
    ) -> Result<()> {
        if self.decision(id, kind, &decision.reviewer, f)? != decision {
            return Err(Error::MissingEvidence);
        }
        let key = (id.into(), kind);
        if self.approvals.contains_key(&key) {
            return Err(Error::Invalid);
        }
        self.approvals.insert(key, decision);
        self.body.reviewed(&self.approvals);
        Ok(())
    }
    fn gate(&self) -> Gate {
        if self
            .eval
            .alerts
            .iter()
            .any(|(_, k)| *k == Alert::StaleWorkbookCache)
        {
            Gate::StaleWorkbook
        } else if self
            .eval
            .alerts
            .iter()
            .any(|(_, k)| *k == Alert::UnsupportedFormula)
        {
            Gate::UnevaluatedFormula
        } else if self.eval.alerts.len() != self.approvals.len() {
            Gate::ReviewRequired
        } else {
            Gate::Ready
        }
    }
    fn changed(&self) -> BTreeSet<&str> {
        let mut files = BTreeSet::new();
        for (id, node) in &self.eval.after {
            if self.eval.before[id].value != node.value {
                files.insert(node.site.file());
            }
        }
        for (src, output) in &self.derivations {
            if files.contains(src.as_str()) {
                files.insert(output);
            }
        }
        files
    }
}
fn citations(s: &Snapshot, nodes: &Nodes, io: &mut dyn Formats, f: &mut Fuel) -> Result<()> {
    for node in nodes.values() {
        let Value::Citation {
            edition, support, ..
        } = node.value
        else {
            continue;
        };
        f.step(s.present().len())?;
        let file = s
            .present()
            .iter()
            .find(|id| s.revision(id).is_ok_and(|r| r.digest == edition))
            .ok_or(Error::MissingEvidence)?;
        let bytes = s.bytes(file)?;
        if bytes.is_empty() || wire::hash(bytes, f)? != edition {
            return Err(Error::MissingEvidence);
        }
        if let Some(span) = io.support_span(s.revision(file)?, support, f)? {
            let excerpt = bytes.get(span).ok_or(Error::MissingEvidence)?;
            if excerpt.is_empty() || wire::hash(excerpt, f)? != support {
                return Err(Error::MissingEvidence);
            }
        } else if support != edition {
            f.step(bytes.len())?;
            let mut matched = false;
            for line in bytes.split(|c| *c == b'\n') {
                let line = line.strip_suffix(b"\r").unwrap_or(line);
                if !line.is_empty() && wire::hash(line, f)? == support {
                    matched = true;
                    break;
                }
            }
            if !matched {
                return Err(Error::MissingEvidence);
            }
        }
    }
    Ok(())
}
fn is_derivation_source(name: &str) -> bool {
    matches!(
        name.rsplit_once('.').map(|(_, ext)| ext),
        Some("tex" | "docx" | "pptx" | "md")
    )
}

pub(crate) fn inventory(io: &mut dyn Formats, s: &Snapshot, f: &mut Fuel) -> Result<Inventory> {
    let mut inv = io.inventory(s, f)?;
    if inv.derivations.len() > 1_000_000 {
        return Err(Error::Invalid);
    }
    for (source, derived) in &inv.derivations {
        f.step(128)?;
        if !is_derivation_source(source) || !derived.ends_with(".pdf") {
            return Err(Error::Invalid);
        }
        s.revision(source)?;
        s.revision(derived)?;
    }
    for file in s.present() {
        let Some(base) = file.strip_suffix(".pdf") else {
            continue;
        };
        if inv.derivations.iter().any(|(_, derived)| derived == file) {
            continue;
        }
        let mut candidates = Vec::new();
        for ext in ["tex", "docx", "pptx", "md"] {
            let candidate = format!("{base}.{ext}");
            if s.revision(&candidate).is_ok() {
                candidates.push(candidate);
            }
        }
        if candidates.len() == 1 {
            inv.derivations
                .insert((candidates[0].clone(), file.clone()));
        }
    }
    let mut quoted = 0;
    for (id, node) in &inv.nodes {
        s.revision(node.site.file())?;
        if matches!(node.value, Value::Number(_)) {
            if inv.raw_text.get(id).is_none_or(String::is_empty) {
                return Err(Error::MissingEvidence);
            }
            quoted += 1;
        }
    }
    if inv.raw_text.len() != quoted {
        return Err(Error::Invalid);
    }
    citations(s, &inv.nodes, io, f)?;
    Ok(inv)
}

pub fn prepare(req: Request<'_>, io: &mut dyn Formats, f: &mut Fuel) -> Result<Plan> {
    let inv = inventory(io, req.snapshot, f)?;
    let eval = evaluate(&inv.nodes, req.edges, req.changes, f)?;
    citations(req.snapshot, &eval.after, io, f)?;
    let number_graph = bind::number_graph(req.snapshot, &inv, f)?;
    let reads = wire::bind(req.snapshot, &inv, &number_graph, f)?;
    let mut edges = req.edges.to_vec();
    edges.sort_unstable_by(|a, b| a.target.cmp(&b.target));
    let pairs = history::verify(req.snapshot, &inv, &edges, io, f)?;
    let body = wire::Body::new(&eval, &edges, reads.digest(), &pairs, f)?;
    let review = format!(r#"["{}",{}]"#, reads.digest(), body.projection());
    Ok(Plan {
        reads,
        eval,
        edges,
        body,
        derivations: inv.derivations,
        number_graph,
        raw_text: inv.raw_text,
        approvals: BTreeMap::new(),
        review,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub wire: Vec<u8>,
    pub commit: Commit,
    pub binding: Digest32,
}

struct Replay<'a> {
    plan: &'a Plan,
    io: &'a mut dyn Formats,
    wire: Option<(Commit, Vec<u8>)>,
}
impl Readback for Replay<'_> {
    fn reanalyze(&mut self, now: &Snapshot, f: &mut Fuel) -> Result<String> {
        let inv = inventory(self.io, now, f)?;
        graph::sites(&inv.nodes, f)?;
        let graph = bind::number_graph(now, &inv, f)?;
        Ok(wire::bind(now, &inv, &graph, f)?.canonical)
    }
    fn validate(&mut self, candidate: &Snapshot, stages: &[Stage], f: &mut Fuel) -> Result<()> {
        let base = self.plan.reads.snapshot();
        let changed = self.plan.changed();
        if base.present() != candidate.present()
            || base.absent() != candidate.absent()
            || base.project_id() != candidate.project_id()
            || base.generation().checked_add(1) != Some(candidate.generation())
            || !changed
                .iter()
                .copied()
                .eq(stages.iter().map(|s| s.source_id.as_str()))
        {
            return Err(Error::Readback);
        }
        let mut visible = Vec::new();
        for id in base.present() {
            let before = base.revision(id)?;
            let after = candidate.revision(id)?;
            if before.segmentation_version != after.segmentation_version
                || before.fingerprint != after.fingerprint
                || (before.digest != after.digest) != changed.contains(id.as_str())
            {
                return Err(Error::Readback);
            }
            visible.push((id.clone(), after.digest));
        }
        for stage in stages {
            let id = &stage.source_id;
            if stage.before != base.revision(id)?.digest
                || stage.after != candidate.revision(id)?.digest
                || stage.receipt
                    != self.plan.body.receipt(
                        self.plan.reads.digest(),
                        id,
                        stage.before,
                        stage.after,
                        f,
                    )?
            {
                return Err(Error::Readback);
            }
        }
        for (source, output) in &self.plan.derivations {
            if changed.contains(output.as_str()) {
                self.io.verify_derived(source, output, candidate, f)?;
            }
        }
        let observed = inventory(self.io, candidate, f)?;
        if observed.nodes != self.plan.eval.after || observed.derivations != self.plan.derivations {
            return Err(Error::Readback);
        }
        for (id, raw) in &self.plan.raw_text {
            let new = &self.plan.eval.after[id];
            let expected = if new == &self.plan.eval.before[id] {
                raw.clone()
            } else {
                number::replacement(new, Some(raw))?
            };
            if observed.raw_text.get(id) != Some(&expected) {
                return Err(Error::Readback);
            }
        }
        let replay = evaluate(&observed.nodes, &self.plan.edges, &BTreeMap::new(), f)?;
        if !replay.alerts.is_empty()
            || replay.before != observed.nodes
            || replay.after != observed.nodes
        {
            return Err(Error::Readback);
        }
        bind::number_graph(candidate, &observed, f)?;
        let commit = Commit {
            outcome: Outcome::Published,
            rechecked_tree: self.plan.reads.digest(),
            staged: stages.to_vec(),
            visible_generation: candidate.generation(),
            visible,
        };
        self.wire = Some((commit.clone(), wire::record(self.plan, &commit, f)?));
        Ok(())
    }
}

fn render(plan: &Plan, io: &mut dyn Formats, f: &mut Fuel) -> Result<BTreeMap<String, Vec<u8>>> {
    let base = plan.reads.snapshot();
    for decision in plan.confirmations().iter().chain(plan.approvals.values()) {
        io.authenticate(decision, f)?;
    }
    let gate = plan.gate();
    let mut outputs = BTreeMap::new();
    if gate == Gate::Ready {
        let edits = plan.resolutions(f)?;
        let mut files = plan.changed().into_iter().collect::<Vec<_>>();
        files.sort_by_key(|id| id.ends_with(".pdf"));
        for file in files {
            if file.ends_with(".pdf") && !plan.derivations.iter().any(|(_, output)| output == file)
            {
                return Err(Error::MissingEvidence);
            }
            if file.ends_with(".xhtml") {
                return Err(Error::ReadOnly);
            }
            f.step(edits.len() + 1)?;
            let selected = edits
                .iter()
                .filter(|e| e.op().target().locator().path() == file)
                .collect();
            let bytes = io.rewrite(
                Projection {
                    base,
                    file,
                    before: &plan.eval.before,
                    after: &plan.eval.after,
                    sources: &outputs,
                    raw_text: &plan.raw_text,
                    edits: selected,
                },
                f,
            )?;
            if bytes.is_empty() || bytes == base.bytes(file)? {
                return Err(Error::Readback);
            }
            outputs.insert(file.to_owned(), bytes);
        }
    }
    Ok(outputs)
}
fn writes_for<'a>(
    plan: &Plan,
    outputs: &'a BTreeMap<String, Vec<u8>>,
    f: &mut Fuel,
) -> Result<Vec<Write<'a>>> {
    let base = plan.reads.snapshot();
    let mut writes = Vec::new();
    for (id, bytes) in outputs {
        let before = base.revision(id)?.digest;
        let after = wire::hash(bytes, f)?;
        let receipt = plan
            .body
            .receipt(plan.reads.digest(), id, before, after, f)?;
        writes.push(Write {
            source_id: id,
            before,
            bytes,
            receipt,
        });
    }
    Ok(writes)
}
fn attempt<'a>(plan: &'a Plan, writes: &'a [Write<'a>], f: &mut Fuel) -> Result<Attempt<'a>> {
    let plan_digest = wire::hash(format!("[{}]", plan.body.projection()).as_bytes(), f)?;
    Ok(Attempt {
        base: &plan.reads,
        writes,
        gate: plan.gate(),
        plan_digest,
    })
}
pub fn publish(
    plan: &Plan,
    store: &mut dyn Store,
    io: &mut dyn Formats,
    f: &mut Fuel,
) -> Result<Record> {
    let outputs = render(plan, io, f)?;
    let writes = writes_for(plan, &outputs, f)?;
    let attempt = attempt(plan, &writes, f)?;
    let binding = attempt.binding(f)?;
    let mut replay = Replay {
        plan,
        io,
        wire: None,
    };
    let commit = store.commit(attempt, &mut replay, f)?;
    let wire = match replay.wire {
        Some((predicted, bytes)) if commit.outcome == Outcome::Published => {
            if predicted != commit {
                return Err(Error::Indeterminate);
            }
            bytes
        }
        _ => wire::record(plan, &commit, f)?,
    };
    Ok(Record {
        wire,
        commit,
        binding,
    })
}

pub fn verify(
    record: &Record,
    plan: &Plan,
    observed: &Snapshot,
    io: &mut dyn Formats,
    f: &mut Fuel,
) -> Result<()> {
    let base = plan.reads.snapshot();
    let changes = plan
        .eval
        .after
        .iter()
        .filter(|(id, n)| {
            matches!(
                n.site.kind,
                Kind::XlsxCell | Kind::DocxProseClaim | Kind::Citation
            ) && plan.eval.before[*id].value != n.value
        })
        .map(|(id, n)| (id.clone(), n.value.clone()))
        .collect();
    let mut rebuilt = prepare(
        Request {
            snapshot: base,
            edges: &plan.edges,
            changes: &changes,
        },
        io,
        f,
    )?;
    for ((id, kind), decision) in &plan.approvals {
        rebuilt.approve(id, *kind, decision.clone(), f)?;
    }
    if rebuilt.review != plan.review || rebuilt.number_graph != plan.number_graph {
        return Err(Error::Reanalyze);
    }
    let outputs = render(&rebuilt, io, f)?;
    let writes = writes_for(&rebuilt, &outputs, f)?;
    let attempt = attempt(&rebuilt, &writes, f)?;
    if attempt.binding(f)? != record.binding {
        return Err(Error::Readback);
    }
    let mut stages = attempt.stages(f)?;
    let c = &record.commit;
    let published = c.outcome == Outcome::Published;
    let checked = if published {
        rebuilt.reads.digest()
    } else {
        rebuilt.reads.recheck(
            observed,
            &mut Replay {
                plan: &rebuilt,
                io,
                wire: None,
            },
            f,
        )?
    };
    let expected = if checked != rebuilt.reads.digest() {
        Outcome::Refused(Refusal::StaleRead)
    } else if attempt.gate == Gate::StaleWorkbook {
        Outcome::Refused(Refusal::StaleWorkbook)
    } else if attempt.gate == Gate::UnevaluatedFormula {
        Outcome::Refused(Refusal::UnevaluatedFormula)
    } else if attempt.gate == Gate::ReviewRequired {
        Outcome::Refused(Refusal::ReviewRequired)
    } else if stages.is_empty() {
        Outcome::Unchanged
    } else if base.generation() == u64::MAX {
        Outcome::Refused(Refusal::GenerationExhausted)
    } else {
        match &c.outcome {
            Outcome::StageFailure { failed_file } => {
                if stages
                    .get(c.staged.len())
                    .is_none_or(|s| &s.source_id != failed_file)
                {
                    return Err(Error::Readback);
                }
                stages.truncate(c.staged.len());
                c.outcome.clone()
            }
            Outcome::SwapFailure => Outcome::SwapFailure,
            _ => Outcome::Published,
        }
    };
    if matches!(expected, Outcome::Refused(_)) {
        stages.clear();
    }
    if c.outcome != expected || c.rechecked_tree != checked || c.staged != stages {
        return Err(Error::Readback);
    }
    if published {
        let mut replay = Replay {
            plan: &rebuilt,
            io,
            wire: None,
        };
        replay.validate(observed, &stages, f)?;
        let (commit, wire) = replay.wire.ok_or(Error::Readback)?;
        if commit != *c || wire != record.wire {
            return Err(Error::Readback);
        }
    } else if c.visible_generation != base.generation()
        || c.visible != base.visible()
        || wire::record(&rebuilt, c, f)? != record.wire
    {
        return Err(Error::Readback);
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UndoTarget {
    Previous,
    Generation(u64),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoPlan {
    pub base_generation: u64,
    pub target_generation: u64,
    pub restored_files: BTreeMap<String, Digest32>,
    pub plan_digest: Digest32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UndoRecord {
    pub wire: Vec<u8>,
    pub commit: Commit,
    pub binding: Digest32,
    pub restored_from_generation: u64,
}

pub fn prepare_undo(current: &Snapshot, target: &Snapshot, f: &mut Fuel) -> Result<UndoPlan> {
    if current.project_id() != target.project_id()
        || target.generation() >= current.generation()
        || current.present() != target.present()
    {
        return Err(Error::Invalid);
    }
    let mut restored_files = BTreeMap::new();
    for id in target.present() {
        let cur_bytes = current.bytes(id)?;
        let tgt_bytes = target.bytes(id)?;
        f.step(cur_bytes.len().max(tgt_bytes.len()) + 16)?;
        if cur_bytes != tgt_bytes {
            f.reserve(id.len() + 64)?;
            restored_files.insert(id.clone(), target.revision(id)?.digest);
        }
    }
    let files_json = wire::restored_files_json(&restored_files);
    let plan_digest = wire::hash(
        format!(
            r#"["undo","{}",{},{},{}]"#,
            current.project_id(),
            current.generation(),
            target.generation(),
            files_json
        )
        .as_bytes(),
        f,
    )?;
    Ok(UndoPlan {
        base_generation: current.generation(),
        target_generation: target.generation(),
        restored_files,
        plan_digest,
    })
}

struct UndoReadback<'a> {
    current: &'a Snapshot,
    target: &'a Snapshot,
    plan_digest: Digest32,
}

impl Readback for UndoReadback<'_> {
    fn reanalyze(&mut self, now: &Snapshot, f: &mut Fuel) -> Result<String> {
        let metadata = format!(r#""undo_plan_sha256":"{}""#, self.plan_digest);
        Ok(now.bind(metadata, f)?.canonical)
    }

    fn validate(&mut self, candidate: &Snapshot, _stages: &[Stage], f: &mut Fuel) -> Result<()> {
        if candidate.project_id() != self.current.project_id()
            || self.current.generation().checked_add(1) != Some(candidate.generation())
            || candidate.present() != self.target.present()
        {
            return Err(Error::Readback);
        }
        for id in self.target.present() {
            let expected = self.target.bytes(id)?;
            f.step(expected.len() + 16)?;
            if candidate.bytes(id)? != expected {
                return Err(Error::Readback);
            }
        }
        Ok(())
    }
}

pub fn publish_undo(
    plan: &UndoPlan,
    current: &Snapshot,
    target: &Snapshot,
    store: &mut dyn Store,
    f: &mut Fuel,
) -> Result<UndoRecord> {
    if current.project_id() != target.project_id()
        || plan.base_generation != current.generation()
        || plan.target_generation != target.generation()
        || target.generation() >= current.generation()
        || current.present() != target.present()
    {
        return Err(Error::Invalid);
    }
    let metadata = format!(r#""undo_plan_sha256":"{}""#, plan.plan_digest);
    let base_reads = current.bind(metadata, f)?;
    let mut writes = Vec::with_capacity(plan.restored_files.len());
    for (id, &expected_digest) in &plan.restored_files {
        let before = current.revision(id)?.digest;
        let bytes = target.bytes(id)?;
        if target.revision(id)?.digest != expected_digest || bytes == current.bytes(id)? {
            return Err(Error::Invalid);
        }
        let receipt = wire::hash(
            format!(
                r#"["undo-stage","{}","{}","{}","{}"]"#,
                base_reads.digest(),
                id,
                before,
                expected_digest
            )
            .as_bytes(),
            f,
        )?;
        writes.push(Write {
            source_id: id,
            before,
            bytes,
            receipt,
        });
    }
    let attempt = Attempt {
        base: &base_reads,
        writes: &writes,
        gate: Gate::Ready,
        plan_digest: plan.plan_digest,
    };
    let binding = attempt.binding(f)?;
    let mut readback = UndoReadback {
        current,
        target,
        plan_digest: plan.plan_digest,
    };
    let commit = store.commit(attempt, &mut readback, f)?;
    let wire = wire::undo_record(plan, &commit, f)?;
    Ok(UndoRecord {
        wire,
        commit,
        binding,
        restored_from_generation: plan.target_generation,
    })
}

pub fn verify_undo(
    record: &UndoRecord,
    target: &Snapshot,
    observed: &Snapshot,
    f: &mut Fuel,
) -> Result<()> {
    if record.commit.outcome != Outcome::Published
        || record.restored_from_generation != target.generation()
        || observed.project_id() != target.project_id()
        || observed.generation() != record.commit.visible_generation
        || observed.present() != target.present()
    {
        return Err(Error::Readback);
    }
    for id in target.present() {
        let expected = target.bytes(id)?;
        f.step(expected.len() + 16)?;
        if observed.bytes(id)? != expected
            || observed.revision(id)?.digest != target.revision(id)?.digest
        {
            return Err(Error::Readback);
        }
    }
    let wire_text = std::str::from_utf8(&record.wire).map_err(|_| Error::Readback)?;
    if wire::canon(wire_text, f)?.as_bytes() != record.wire {
        return Err(Error::Readback);
    }
    Ok(())
}

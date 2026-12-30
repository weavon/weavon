use crate::*;
use Error::{Ambiguous, MissingEvidence};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct History {
    base: Snapshot,
    periods: [Snapshot; 3],
    target: String,
    inputs: Vec<String>,
    rule: Rule,
}
impl History {
    pub fn bind(base: &Snapshot, edge: &Edge, periods: [Snapshot; 3]) -> Result<Authority> {
        let mut revisions = BTreeSet::from([base.revision_id()]);
        let mut last = None;
        for previous in &periods {
            if previous.project_id() != base.project_id()
                || !revisions.insert(previous.revision_id())
                || previous.generation() >= base.generation()
                || last.is_some_and(|n| previous.generation() <= n)
            {
                return Err(MissingEvidence);
            }
            last = Some(previous.generation());
        }
        Ok(Authority::History(Box::new(Self {
            base: base.clone(),
            periods,
            target: edge.target.clone(),
            inputs: edge.inputs.clone(),
            rule: edge.rule,
        })))
    }
    pub(crate) fn matches(&self, edge: &Edge) -> bool {
        self.target == edge.target && self.inputs == edge.inputs && self.rule == edge.rule
    }
}

pub(crate) type Pairs = BTreeMap<String, [Digest32; 3]>;

pub(crate) fn verify(
    base: &Snapshot,
    current: &Inventory,
    edges: &[Edge],
    io: &mut dyn Formats,
    f: &mut Fuel,
) -> Result<Pairs> {
    let mut proofs = Pairs::new();
    if !edges
        .iter()
        .any(|e| matches!(e.authority, Authority::History(_)))
    {
        return Ok(proofs);
    }
    let mut dependents = BTreeMap::<&String, Vec<&String>>::new();
    for e in edges {
        f.reserve(64 + e.inputs.len() * 64)?;
        for input in &e.inputs {
            dependents.entry(input).or_default().push(&e.target);
        }
    }
    for e in edges {
        let Authority::History(history) = &e.authority else {
            continue;
        };
        if &history.base != base || !history.matches(e) {
            return Err(MissingEvidence);
        }
        let mut periods = Vec::new();
        let mut digests = Vec::new();
        let mut identities = BTreeSet::new();
        let files: BTreeSet<_> = e
            .inputs
            .iter()
            .chain([&e.target])
            .map(|id| current.nodes[id].site.file())
            .collect();
        for snapshot in &history.periods {
            for file in &files {
                let row = snapshot.revision(file)?;
                let now = base.revision(file)?;
                if row.segmentation_version != now.segmentation_version
                    || row.fingerprint != now.fingerprint
                    || row.digest == now.digest
                    || !identities.insert((*file, row.digest))
                {
                    return Err(MissingEvidence);
                }
            }
            let inv = publish::inventory(io, snapshot, f)?;
            if inv.nodes.len() != current.nodes.len()
                || current
                    .nodes
                    .iter()
                    .any(|(id, n)| inv.nodes.get(id).is_none_or(|old| old.site != n.site))
            {
                return Err(MissingEvidence);
            }
            let replay = evaluate(&inv.nodes, edges, &BTreeMap::new(), f)?;
            if !replay.alerts.is_empty() || replay.before != inv.nodes {
                return Err(MissingEvidence);
            }
            let graph = bind::number_graph(snapshot, &inv, f)?;
            digests.push(wire::bind(snapshot, &inv, &graph, f)?.digest());
            periods.push(inv.nodes);
        }
        for (index, source) in e.inputs.iter().enumerate() {
            let original = &current.nodes[source].site;
            let mut derived = BTreeSet::new();
            let mut pending = vec![source];
            while let Some(id) = pending.pop() {
                f.step(1)?;
                if derived.insert(id) {
                    f.reserve(64)?;
                    if let Some(children) = dependents.get(id) {
                        f.reserve(children.len() * 16)?;
                        pending.extend(children);
                    }
                }
            }
            let mut rival = e.clone();
            for (id, node) in &current.nodes {
                f.step(1 + e.inputs.len())?;
                if derived.contains(id)
                    || e.inputs.contains(id)
                    || node.site.unit_id != original.unit_id
                    || node.site.scale != original.scale
                    || node.site.kind.numeric() != original.kind.numeric()
                {
                    continue;
                }
                rival.inputs[index] = id.clone();
                let mut survives = true;
                for nodes in &periods {
                    if !graph::supports(&rival, nodes, f)? {
                        survives = false;
                        break;
                    }
                }
                if survives {
                    return Err(Ambiguous);
                }
            }
        }
        proofs.insert(
            e.target.clone(),
            digests.try_into().map_err(|_| MissingEvidence)?,
        );
    }
    Ok(proofs)
}

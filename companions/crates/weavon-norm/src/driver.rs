use crate::consolidate::History;
use crate::*;
use weavon_base::json::{JsonKind, JsonValue};

#[derive(Debug)]
pub enum NormOutcome<T = Report> {
    BlockedConsolidation {
        sources: Vec<Source>,
        resolutions: Vec<Resolution>,
    },
    Unresolved(Box<Inventory>),
    Complete(Box<T>),
}

pub fn inspect(room: &Room, f: &mut Fuel) -> Result<NormOutcome<Inventory>> {
    metered(f, |f| {
        let (sources, history) = consolidate::prepare(room, f)?;
        let (document, edits, lines, floor) = match history {
            History::Blocked(resolutions) => {
                return Ok(NormOutcome::BlockedConsolidation {
                    sources,
                    resolutions,
                });
            }
            History::Complete {
                document,
                edits,
                lines,
                floor,
            } => (document, edits, lines, floor),
        };
        let inventory = Box::new(inventory::build(
            room, sources, *document, edits, lines, floor, f,
        )?);
        if inventory
            .clauses
            .iter()
            .any(|c| c.diagnostics.contains(&Diagnostic::PriorityCycle))
        {
            Ok(NormOutcome::Unresolved(inventory))
        } else {
            Ok(NormOutcome::Complete(inventory))
        }
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Conditional {
    Clash {
        checkpoint: Checkpoint,
        clauses: Vec<String>,
        unread: Vec<(String, String)>,
    },
    Unknown {
        checkpoint: Checkpoint,
    },
}

#[derive(Debug)]
struct Trial {
    evidence: Evidence,
    analysis: weavon_smt::Analysis,
}

#[derive(Debug)]
pub struct Report {
    pub evidence: Evidence,
    pub inventory: Box<Inventory>,
    pub instance: proof::Instance,
    pub analysis: weavon_smt::Analysis,
    pub defeats: Vec<Defeat>,
    pub conditional: Vec<Conditional>,
    room: Room,
    trial: Option<Trial>,
}

fn check_unreachable(ctx: &proof::Context, f: &mut Fuel) -> Result<()> {
    let mut state = ctx.initial;
    let mut blocked = false;
    for edge in ctx.edges.iter() {
        f.step(1)?;
        if edge.from != state {
            return Err(Error::Provenance);
        }
        state = edge.to;
        let values = &ctx.states[state as usize].valuation.values;
        let read = |var| {
            values
                .binary_search_by_key(&var, |(name, _)| *name)
                .map(|i| values[i].1)
                .map_err(|_| Error::Provenance)
        };
        for test in edge.guards.iter() {
            f.step(128)?;
            let right = match test.rhs {
                proof::Right::Var(var) => read(var)?,
                proof::Right::Literal(value) => value,
            };
            blocked |= (read(test.lhs)? == right) == test.negated;
        }
    }
    if !blocked || *ctx.targets != [state] {
        return Err(Error::Provenance);
    }
    Ok(())
}

fn replay(
    instance: &proof::Instance,
    analysis: &weavon_smt::Analysis,
    inputs: &mut lower::Inputs<'_>,
    f: &mut Fuel,
) -> Result<()> {
    charge(f, analysis.answers.len(), 32, 4)?;
    if instance.contexts().len() != analysis.answers.len() {
        return Err(Error::Provenance);
    }
    let mut bundles = Vec::new();
    let mut complete = true;
    for (i, answer) in analysis.answers.iter().enumerate() {
        let context = match answer {
            Answer::Clash { context, bundle } => {
                proof::replay(instance, bundle, inputs, f)?;
                bundles.push(bundle);
                context
            }
            Answer::Sat {
                context,
                path,
                model,
            } => {
                let edge = path
                    .edges
                    .last()
                    .and_then(|id| instance.contexts()[i].edges.get(*id as usize))
                    .ok_or(Error::Provenance)?;
                proof::check_model(instance, *context, path, &edge.active, model, f)?;
                context
            }
            Answer::Unknown { context, .. } => {
                complete = false;
                context
            }
            Answer::Unreachable { context } => {
                check_unreachable(&instance.contexts()[i], f)?;
                context
            }
        };
        if context.0 as usize != i {
            return Err(Error::Provenance);
        }
    }
    match (&analysis.graph, complete) {
        (Some(bytes), true) => {
            f.step(bytes.len())?;
            if proof::graph(instance, &bundles, f)? != *bytes {
                return Err(Error::Provenance);
            }
        }
        (None, false) => {}
        _ => return Err(Error::Provenance),
    }
    Ok(())
}

fn core(finding: &[u8], f: &mut Fuel) -> Result<Vec<String>> {
    let finding = JsonValue::parse_bytes(finding, f).map_err(proof::Error::from)?;
    let ids = finding.root().get("core_clause_ids");
    let ids = ids.ok_or(Error::Provenance)?;
    let ids = (0..).map_while(|i| ids.element(i));
    ids.map(|id| match id.kind() {
        JsonKind::String(id) => Ok(id.to_owned()),
        _ => Err(Error::Provenance),
    })
    .collect()
}

fn conditional(
    inv: &Inventory,
    trial: &Trial,
    evidence: &Evidence,
    analysis: &weavon_smt::Analysis,
    f: &mut Fuel,
) -> Result<Vec<Conditional>> {
    let mut open = BTreeSet::new();
    for (at, answer) in evidence.checkpoints.iter().zip(analysis.answers.iter()) {
        charge(f, 1, 64, 32)?;
        if matches!(answer, Answer::Unknown { .. }) {
            open.insert((at.context.as_str(), at.event));
        }
    }
    let mut out = Vec::new();
    let answers = trial.analysis.answers.iter();
    for (at, answer) in trial.evidence.checkpoints.iter().zip(answers) {
        charge(f, 1, 1024, 32)?;
        let checkpoint = at.clone();
        match answer {
            Answer::Unknown { .. } if !open.contains(&(at.context.as_str(), at.event)) => {
                out.push(Conditional::Unknown { checkpoint });
            }
            Answer::Clash { bundle, .. } => {
                let clauses = core(&bundle.finding, f)?;
                let mut unread = BTreeMap::new();
                for id in &clauses {
                    f.step(sum(inv.clauses.len(), 1)?)?;
                    let clause = inv.clauses.iter().find(|c| c.id == *id);
                    if let Some(cause) = clause.ok_or(Error::Provenance)?.doubt {
                        let cause = &inv.clauses[cause];
                        let line = inv.text(&cause.anchor).ok_or(Error::Provenance)?;
                        let text = cause.unread.as_deref().unwrap_or(line);
                        charge(f, sum(cause.id.len(), text.len())?, 4, 1)?;
                        unread.insert(cause.id.clone(), text.to_owned());
                    }
                }
                if !unread.is_empty() {
                    out.push(Conditional::Clash {
                        checkpoint,
                        clauses,
                        unread: unread.into_iter().collect(),
                    });
                }
            }
            _ => {}
        }
    }
    Ok(out)
}

fn same_case(a: &proof::Instance, b: &proof::Instance) -> bool {
    let all = || 0..u32::MAX;
    let symbols = |i| (a.name(proof::Symbol(i)).ok(), b.name(proof::Symbol(i)).ok());
    let clauses = |i| {
        let id = proof::ClauseId(i);
        (a.clause_name(id).ok(), b.clause_name(id).ok())
    };
    let rows = |i| {
        let id = proof::RowId(i);
        (a.row_name(id).ok(), b.row_name(id).ok())
    };
    let vars = |i| {
        (
            a.var_name(proof::Var(i)).ok(),
            b.var_name(proof::Var(i)).ok(),
        )
    };
    let known = |pair: &(Option<&str>, Option<&str>)| *pair != (None, None);
    a.rows() == b.rows()
        && a.sorts() == b.sorts()
        && a.contexts() == b.contexts()
        && all().map(symbols).take_while(known).all(|(a, b)| a == b)
        && all().map(clauses).take_while(known).all(|(a, b)| a == b)
        && all().map(rows).take_while(known).all(|(a, b)| a == b)
        && all().map(vars).take_while(known).all(|(a, b)| a == b)
}

fn doubted(inv: &Inventory) -> bool {
    let read = |c: &Clause| c.doubt.is_some() && !c.atoms.is_empty();
    inv.clauses.iter().any(read)
}

impl Report {
    pub fn source_clause(&self, id: proof::ClauseId) -> Option<&Clause> {
        let name = self.instance.clause_name(id).ok()?;
        self.inventory.clauses.iter().find(|c| c.id == name)
    }

    pub fn replay(&self, f: &mut Fuel) -> Result<()> {
        metered(f, |f| {
            let NormOutcome::Complete(inventory) = inspect(&self.room, f)? else {
                return Err(Error::Provenance);
            };
            let (evidence, defeats) = lower::lower(&self.room, &inventory, true, f)?;
            f.step(product(
                sum(evidence.graph.len(), evidence.policy.len())?,
                4,
            )?)?;
            if *self.inventory != *inventory
                || self.evidence != evidence
                || self.defeats != defeats
                || self.trial.is_some() != doubted(&inventory)
            {
                return Err(Error::Provenance);
            }
            let sources = &inventory.sources;
            let mut pins = lower::Inputs {
                sources,
                evidence: &evidence,
            };
            let case = pins.decode(f)?;
            if !same_case(&case, &self.instance) {
                return Err(Error::Provenance);
            }
            replay(&case, &self.analysis, &mut pins, f)?;
            let mut clashes = Vec::new();
            if let Some(trial) = &self.trial {
                let (second, _) = lower::lower(&self.room, &inventory, false, f)?;
                if second != trial.evidence {
                    return Err(Error::Provenance);
                }
                let mut pins = lower::Inputs {
                    sources,
                    evidence: &second,
                };
                let case = pins.decode(f)?;
                replay(&case, &trial.analysis, &mut pins, f)?;
                clashes = conditional(&inventory, trial, &evidence, &self.analysis, f)?;
            }
            if clashes != self.conditional {
                return Err(Error::Provenance);
            }
            Ok(())
        })
    }
}

fn search(instance: &proof::Instance, f: &mut Fuel) -> Result<weavon_smt::Analysis> {
    match weavon_smt::analyze(instance, f) {
        Ok(analysis) => return Ok(analysis),
        Err(Stop::Invalid(proof::Error::Transition)) => {}
        Err(stop) => return Err(stop.into()),
    }
    let mut answers = weavon_base::BoundedVec::new();
    for (i, ctx) in instance.contexts().iter().enumerate() {
        f.step(ctx.edges.len())?;
        let context = proof::ContextId(u32::try_from(i).map_err(|_| Error::WireRange)?);
        let answer = match weavon_smt::solve(instance, context, f) {
            Ok(answer) => answer,
            Err(Stop::Invalid(proof::Error::Transition))
                if ctx.edges.iter().any(|edge| edge.active.is_empty()) =>
            {
                Answer::Unknown {
                    context,
                    cause: Stop::NoReplay,
                }
            }
            Err(stop) => return Err(stop.into()),
        };
        answers.push(answer, f)?;
    }
    Ok(weavon_smt::Analysis {
        answers,
        graph: None,
    })
}

fn solve(
    evidence: &Evidence,
    inventory: &Inventory,
    f: &mut Fuel,
) -> Result<(proof::Instance, weavon_smt::Analysis)> {
    let mut pins = lower::Inputs {
        evidence,
        sources: &inventory.sources,
    };
    let instance = pins.decode(f)?;
    let analysis = search(&instance, f)?;
    replay(&instance, &analysis, &mut pins, f)?;
    Ok((instance, analysis))
}

pub fn analyze(room: &Room, f: &mut Fuel) -> Result<NormOutcome> {
    metered(f, |f| {
        let inventory = match inspect(room, f)? {
            NormOutcome::BlockedConsolidation {
                sources,
                resolutions,
            } => {
                return Ok(NormOutcome::BlockedConsolidation {
                    sources,
                    resolutions,
                });
            }
            NormOutcome::Unresolved(inv) => return Ok(NormOutcome::Unresolved(inv)),
            NormOutcome::Complete(inv) => inv,
        };
        let (evidence, defeats) = lower::lower(room, &inventory, true, f)?;
        let (instance, analysis) = solve(&evidence, &inventory, f)?;
        let mut trial = None;
        let mut clashes = Vec::new();
        if doubted(&inventory) {
            let (evidence, _) = lower::lower(room, &inventory, false, f)?;
            let (_, analysis) = solve(&evidence, &inventory, f)?;
            trial = Some(Trial { evidence, analysis });
        }
        if let Some(trial) = &trial {
            clashes = conditional(&inventory, trial, &evidence, &analysis, f)?;
        }
        for source in &inventory.sources {
            charge(f, source.text.len(), 16, 2)?;
        }
        Ok(NormOutcome::Complete(Box::new(Report {
            inventory,
            evidence,
            instance,
            analysis,
            defeats,
            conditional: clashes,
            room: room.clone(),
            trial,
        })))
    })
}

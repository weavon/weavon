use crate::parse::{Names, guard, iso_day, literal};
use crate::wire::{self, array, canonical, q};
use crate::*;
use proof::{CaseBytes, Instance, Pins};
use weavon_base::BoundedBuf;

const UNSIGNED: &str = "ng_00000000000000000000000000000000";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Checkpoint {
    pub id: String,
    pub context: String,
    pub event: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Defeat {
    pub checkpoint: Checkpoint,
    pub clause: String,
    pub by: String,
}

#[derive(Debug, PartialEq, Eq)]
pub struct Evidence {
    pub graph_id: String,
    pub graph: String,
    pub policy: String,
    pub manifest: String,
    pub inventory: String,
    pub generation: u64,
    pub checkpoints: Vec<Checkpoint>,
}

pub(crate) struct Inputs<'a> {
    pub evidence: &'a Evidence,
    pub sources: &'a [Source],
}

impl Pins for Inputs<'_> {
    fn load(
        &mut self,
        role: &str,
        id: &str,
        digest: Digest32,
        f: &mut Fuel,
    ) -> proof::R<BoundedBuf> {
        let e = self.evidence;
        let unknown = proof::Error::Evidence;
        let text = match role {
            "contract_source" => {
                f.step(self.sources.len())?;
                let source = self
                    .sources
                    .iter()
                    .find(|s| s.id == id && s.digest == digest)
                    .ok_or(unknown)?;
                &source.text
            }
            "policy" if id == "norm.replay" => &e.policy,
            "norm_graph" if id == e.graph_id => &e.graph,
            "manifest" if id == e.graph_id => &e.manifest,
            "inventory" if id == e.graph_id => &e.inventory,
            _ => return Err(unknown),
        };
        let mut bytes = BoundedBuf::new();
        bytes.extend_from_slice(text.as_bytes(), f)?;
        Ok(bytes)
    }
    fn observe(&mut self, _: &str, _: Digest32, _: &mut Fuel) -> proof::R<BoundedBuf> {
        Err(proof::Error::Evidence)
    }
}

impl Inputs<'_> {
    pub fn decode(&mut self, f: &mut Fuel) -> Result<Instance> {
        let e = self.evidence;
        let raw = CaseBytes {
            graph: e.graph.as_bytes(),
            inventory: e.inventory.as_bytes(),
            manifest: e.manifest.as_bytes(),
            policy: e.policy.as_bytes(),
            generation: e.generation,
        };
        Ok(Instance::decode(raw, self, f)?)
    }
}

#[derive(Default)]
struct Calendar<'a> {
    days: BTreeMap<(&'a str, &'a str, u32), usize>,
    windows: Vec<String>,
}
impl<'a> Calendar<'a> {
    fn add(&mut self, id: &str, atom: &'a Atom, f: &mut Fuel) -> Result<()> {
        if let Atom::Duty {
            actor,
            action,
            first,
            last,
            ..
        } = atom
        {
            let length = usize::try_from(last - first + 1).map_err(|_| Error::WireRange)?;
            charge(f, length, 640, sum(actor.len(), 96)?)?;
            let choices = array((*first..=*last).map(|day| {
                let next = self.days.len();
                let at = self.days.entry((actor, action, day)).or_insert(next);
                format!("\"_occ_{at}\"")
            }));
            self.windows.push(format!(
                r#"{{"row":"{id}","first_day":"{}","last_day":"{}","choices":{choices}}}"#,
                iso_day(*first),
                iso_day(*last)
            ));
        }
        Ok(())
    }
}

fn assignment(name: &str, value: &Literal) -> String {
    let field = match value {
        Literal::Number(x) => format!(r#""rational":{}"#, wire::rational(*x)),
        Literal::Bool(b) => format!(r#""bool_val":{b}"#),
        Literal::Enum(s) => format!(r#""enum_val":{}"#, q(s)),
    };
    format!(r#"{{"var":{},{field}}}"#, q(name))
}

fn truth(g: &Guard, facts: &BTreeMap<&str, Literal>) -> Result<bool> {
    let read = |s: &str| facts.get(s).ok_or(Error::InvalidContext);
    let rhs = match &g.rhs {
        Operand::Literal(value) => value,
        Operand::Variable(name) => read(name)?,
    };
    Ok((read(&g.lhs)? == rhs) != g.negated)
}

struct Stage {
    state: String,
    edge: String,
    active: Vec<usize>,
    view: (Vec<usize>, Vec<String>),
    open: bool,
}

fn used(atoms: &[Atom]) -> impl Iterator<Item = &str> {
    atoms.iter().flat_map(|atom| {
        let (terms, guard) = match atom {
            Atom::Linear { terms, .. } => (Some(terms), None),
            Atom::Equality(guard) => (None, Some(guard)),
            Atom::Duty { .. } => (None, None),
        };
        let right = guard.and_then(|guard| match &guard.rhs {
            Operand::Variable(name) => Some(name),
            Operand::Literal(_) => None,
        });
        terms
            .into_iter()
            .flat_map(BTreeMap::keys)
            .chain(guard.map(|guard| &guard.lhs))
            .chain(right)
            .map(String::as_str)
    })
}

fn stages(
    events: &[Event],
    room: &Room,
    inv: &Inventory,
    certain: bool,
    f: &mut Fuel,
) -> Result<Vec<Stage>> {
    let names = Names {
        vars: &room.variables,
        terms: &[],
    };
    let mut out = Vec::new();
    let mut prior = events.first().ok_or(Error::InvalidContext)?.day;
    let mut from = "initial".to_owned();
    let mut open = true;
    for (i, event) in events.iter().enumerate() {
        let day = event.day;
        charge(f, 1, 4096, 48)?;
        charge(f, event.name.len(), 24, 4)?;
        consolidate::valid_day(day)?;
        if !line(&event.name) || day < prior {
            return Err(Error::InvalidContext);
        }
        let mut facts = BTreeMap::new();
        let mut tests = BTreeSet::new();
        for (name, value) in &event.facts {
            charge(f, sum(name.len(), value.len())?, 32, 4)?;
            charge(f, 1, 2048, 48)?;
            let ty = room.variables.get(name).ok_or(Error::InvalidContext)?;
            facts.insert(
                name.as_str(),
                literal(ty, value).ok_or(Error::InvalidContext)?,
            );
        }
        for raw in &event.guards {
            charge(f, sum(raw.len(), 1)?, 96, 16)?;
            let g = guard(raw, &names).map_err(|_| Error::InvalidContext)?;
            open &= truth(&g, &facts)?;
            tests.insert(wire::predicate(&g));
        }
        if inv.effective_floor.is_some_and(|floor| day < floor) {
            return Err(Error::InvalidContext);
        }
        let mut active = Vec::new();
        let mut needed = BTreeMap::new();
        for (n, c) in inv.clauses.iter().enumerate() {
            f.step(1)?;
            if c.atoms.is_empty() || (certain && c.doubt.is_some()) {
                continue;
            }
            let mut applies = true;
            for g in &c.guards {
                charge(f, 1, 2048, 48)?;
                charge(f, c.body.len(), 24, 2)?;
                let mut fact = g.clone();
                if !truth(g, &facts)? {
                    fact.negated = !fact.negated;
                    applies = false;
                }
                tests.insert(wire::predicate(&fact));
            }
            if applies {
                charge(f, 1, 640, 32)?;
                charge(f, c.body.len(), 32, 8)?;
                active.push(n);
                needed.extend(used(&c.atoms).filter_map(|name| facts.get_key_value(name)));
            }
        }
        let to = format!("s{i}");
        let valuation = array(facts.iter().map(|(name, value)| assignment(name, value)));
        let guards = array(tests.into_iter().map(|s| format!("{{{s}}}")));
        let names = array(active.iter().map(|n| q(&inv.clauses[*n].id)));
        out.push(Stage {
            state: format!(r#"{{"key":"{to}","day":"{day}","valuation":{valuation}}}"#),
            edge: format!(
                r#"{{"from":"{from}","to":"{to}","event":{},"guards":{guards},"active":{names}}}"#,
                q(&event.name),
            ),
            view: (
                active.clone(),
                needed.into_iter().map(|(k, v)| assignment(k, v)).collect(),
            ),
            active,
            open,
        });
        from = to;
        prior = day;
    }
    Ok(out)
}

fn checkpoints(
    room: &Room,
    inv: &Inventory,
    windows: &str,
    certain: bool,
    f: &mut Fuel,
) -> Result<(String, Vec<Checkpoint>, Vec<Defeat>)> {
    let mut contexts = BTreeMap::new();
    let mut taken: BTreeSet<String> = room.contexts.keys().cloned().collect();
    let effective;
    let traces: Vec<(&str, &[Event])> = if room.contexts.is_empty() {
        effective = [Event {
            day: room.effective_date,
            name: "effective".into(),
            facts: BTreeMap::new(),
            guards: Vec::new(),
        }];
        vec![("default", &effective)]
    } else {
        let traces = room.contexts.iter();
        traces
            .map(|(id, events)| (id.as_str(), &events[..]))
            .collect()
    };
    let mut targets = BTreeMap::new();
    for (i, c) in inv.clauses.iter().enumerate() {
        charge(f, 1, 64, 16)?;
        targets.insert(c.id.as_str(), i);
    }
    let mut defeats = Vec::new();
    for (context, events) in traces {
        if !slug(context, 128) {
            return Err(Error::InvalidContext);
        }
        let stages = stages(events, room, inv, certain, f)?;
        let last = stages.len() - 1;
        let mut seen = BTreeSet::new();
        for i in std::iter::once(last).chain(0..last) {
            let stage = &stages[i];
            let size = sum(stage.view.0.len(), stage.view.1.len())?;
            charge(f, sum(size, 1)?, 32, 32)?;
            let fresh = stage.open && seen.insert(&stage.view);
            if i != last && (!fresh || stage.active.is_empty()) {
                continue;
            }
            let mut id = context.to_owned();
            if i != last {
                id = format!("{context}:{i}");
                for n in 0.. {
                    f.step(1)?;
                    if id.len() <= 128 && !taken.contains(&id) {
                        break;
                    }
                    id = format!("event:{n}");
                }
                taken.insert(id.clone());
            }
            let checkpoint = Checkpoint {
                id: id.clone(),
                context: context.into(),
                event: i,
            };
            let path = &stages[..=i];
            let mut size = sum(windows.len(), 4096)?;
            for stage in path {
                size = sum(size, sum(stage.state.len(), stage.edge.len())?)?;
            }
            charge(f, size, 8, 2)?;
            for (n, by) in stage.active.iter().map(|n| (*n, &inv.clauses[*n])) {
                let over = by
                    .overrides
                    .as_ref()
                    .and_then(|id| targets.get(id.as_str()));
                f.step(32)?;
                if let Some(over) = over.filter(|over| stage.active.binary_search(over).is_ok()) {
                    charge(f, 1, 1024, 16)?;
                    defeats.push(Defeat {
                        checkpoint: checkpoint.clone(),
                        clause: inv.clauses[*over].id.clone(),
                        by: inv.clauses[n].id.clone(),
                    });
                }
            }
            let initial = format!(
                r#"{{"key":"initial","day":"{}","valuation":[]}}"#,
                events[0].day
            );
            let states = path.iter().map(|stage| stage.state.clone());
            let body = format!(
                r#"{{"id":{},"states":{},"edges":{},"targets":["s{i}"],"windows":{windows}}}"#,
                q(&id),
                array(std::iter::once(initial).chain(states)),
                array(path.iter().map(|stage| stage.edge.clone())),
            );
            contexts.insert(id, (body, checkpoint));
        }
    }
    let (bodies, checkpoints): (Vec<_>, Vec<_>) = contexts.into_values().unzip();
    Ok((array(bodies), checkpoints, defeats))
}

pub(crate) fn lower(
    room: &Room,
    inv: &Inventory,
    certain: bool,
    f: &mut Fuel,
) -> Result<(Evidence, Vec<Defeat>)> {
    f.reserve(16384)?;
    let (manifest, chain) = wire::documents(inv, f)?;
    let inventory = array(inv.population.iter().map(|s| q(s)));
    let mut links = wire::Links::default();
    let mut calendar = Calendar::default();
    let mut clauses = Vec::new();
    let mut rows = Vec::new();
    for (i, c) in inv.clauses.iter().enumerate() {
        charge(f, 1, 8192, 96)?;
        charge(f, sum(c.anchor.address.len(), c.body.len())?, 48, 4)?;
        charge(f, c.scope.len(), 512, 8)?;
        clauses.push(wire::clause(c, inv));
        links.append(i, inv, f)?;
        for (j, a) in c.atoms.iter().enumerate() {
            charge(f, 1, 4096, 64)?;
            if let Atom::Linear { terms, .. } = a {
                charge(f, terms.len(), 1536, 64)?;
            }
            let id = format!("c_{i:08}_{j:04}");
            rows.push(wire::row(&id, &c.id, a, &room.variables));
            calendar.add(&id, a, f)?;
        }
    }
    let clauses = array(clauses);
    let coverage = proof::coverage(
        clauses.as_bytes(),
        inventory.as_bytes(),
        "norm.inventory.v1",
        f,
    )?;
    let coverage = std::str::from_utf8(&coverage).map_err(|_| Error::WireRange)?;
    let declared = room
        .variables
        .iter()
        .map(|(name, ty)| wire::variable(name, ty));
    let occurrences =
        (0..calendar.days.len()).map(|i| wire::variable(&format!("_occ_{i}"), &Type::Bool));
    let variables = array(declared.chain(occurrences));
    let windows = array(calendar.windows);
    let (contexts, checkpoints, defeats) = checkpoints(room, inv, &windows, certain, f)?;
    let policy = canonical(&format!(r#"{{"contexts":{contexts}}}"#), f)?;
    let body = format!(
        r#"{{"graph_id":"{UNSIGNED}","schema":"weavon.norm_graph","schema_version":"1.0","producer":"weavon-norm","solver_version":"0.4.0","policy_id":"norm.replay","documents":{manifest}{chain},"clauses":{clauses},"coverage":{coverage},"defined_terms":{},"term_references":{},"overrides":{},"cross_references":{},"variables":{variables},"constraints":{},"findings":{}}}"#,
        array(links.terms),
        array(links.refs),
        array(links.overrides),
        array(links.crosses),
        array(rows),
        array(links.findings)
    );
    charge(f, sum(body.len(), policy.len())?, 4, 2)?;
    let graph = canonical(&body, f)?;
    let mut hash = Sha256::new();
    hash.update(UNICODE_VERSION.as_bytes());
    hash.update(graph.as_bytes());
    hash.update(policy.as_bytes());
    let graph_id = format!("ng_{}", &hash.finalize().to_string()[..32]);
    let member = format!(r#""graph_id":"{graph_id}""#);
    let graph = graph.replacen(&format!(r#""graph_id":"{UNSIGNED}""#), &member, 1);
    let generation = u64::try_from(room.amendments.len()).map_err(|_| Error::WireRange)?;
    let evidence = Evidence {
        graph_id,
        graph,
        policy,
        manifest,
        inventory,
        generation,
        checkpoints,
    };
    Ok((evidence, defeats))
}

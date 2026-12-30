//! RFC 10 findings and their RFC 7 certificates.

use super::{
    Branch, Clash, ClauseId, ContextId, Dual, Edge, Expr, Formula, Instance, Modal, Path,
    Predicate, Proof, Right, RowId, Rule, Step, System, Value, Var, check_clash,
    input::{Status, read_modal},
};
use crate::{
    Buf, D, Error, R, V,
    coverage::{Blob, Pins, Tally, load},
    envelope::{CHECKER, CertificateName, utf8},
    grammar::{charge, date, rounds, unique},
    json::{self, Emit, Fields, Quotient, Writer, canonical, each, hash, items, open},
    wire::{
        Certificate, ClaimKind, CoverageUnit, Evidence, PolicyBinding, RevisionBinding,
        System as WireSystem, Version, WireRow, read_split,
    },
};
use weavon_base::{Fuel, json::JsonRef};

const POLICY: &str = "norm.replay";

/// One replayed clash as canonical bytes.
#[derive(Debug, PartialEq, Eq)]
pub struct Bundle {
    /// The RFC 10 finding.
    pub finding: Buf,
    /// An RFC 7 certificate. RFC 7 has no evidence kind for a derivation.
    pub certificate: Option<Buf>,
    /// The `[row_id, assignment]` pairs of the row deletions.
    pub deletion_inputs: Buf,
}

struct Assignment<'a>(&'a Instance, &'a [(Var, Value)]);

impl Emit for Assignment<'_> {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.array(|w| {
            self.1.iter().try_for_each(|(var, x)| {
                w.object(|w| {
                    match x {
                        Value::Bool(x) => w.field("bool_val", x)?,
                        Value::Enum(x) => w.field("enum_val", self.0.name(*x)?)?,
                        Value::Number(x) => w.field("rational", x)?,
                    }
                    w.field("var", self.0.var_name(*var)?)
                })
            })
        })
    }
}

fn write_predicate(case: &Instance, p: &Predicate, w: &mut Writer<'_>) -> R<()> {
    w.field("lhs", case.var_name(p.lhs)?)?;
    w.field("negated", &p.negated)?;
    match p.rhs {
        Right::Var(var) => w.field("rhs_var", case.var_name(var)?),
        Right::Literal(Value::Bool(x)) => w.field("rhs_literal", if x { "true" } else { "false" }),
        Right::Literal(Value::Enum(x)) => w.field("rhs_literal", case.name(x)?),
        Right::Literal(Value::Number(x)) => w.field("rhs_literal", &Quotient(x)),
    }
}

fn write_guards(case: &Instance, guards: &[Predicate], w: &mut Writer<'_>) -> R<()> {
    w.array(|w| {
        let mut guards = guards.iter();
        guards.try_for_each(|p| w.object(|w| write_predicate(case, p, w)))
    })
}

fn write_norm(
    case: &Instance,
    x: &Modal,
    guards: Option<&[Predicate]>,
    w: &mut Writer<'_>,
) -> R<()> {
    w.field("action", case.name(x.action)?)?;
    w.field("actor", case.name(x.actor)?)?;
    w.field("deontic_op", &x.op)?;
    match guards {
        Some(guards) => {
            w.field("formula_kind", "guarded_modality")?;
            w.key("guards")?;
            write_guards(case, guards, w)
        }
        None => w.field("formula_kind", "modality"),
    }
}

struct Derived<'a>(&'a Instance, &'a [Step]);

impl Derived<'_> {
    fn formula(&self, x: &Formula, w: &mut Writer<'_>) -> R<()> {
        let case = self.0;
        w.object(|w| match x {
            Formula::Eq(p) => {
                w.field("formula_kind", "eq")?;
                write_predicate(case, p, w)
            }
            Formula::Modal(x) => write_norm(case, x, None, w),
            Formula::Guarded(x, guards) => write_norm(case, x, Some(guards), w),
            Formula::Overridden(id, source, target) => {
                w.field("formula_kind", "overridden")?;
                w.field("override_id", case.name(*id)?)?;
                w.field("source_clause_id", case.clause_name(*source)?)?;
                w.field("target_clause_id", case.clause_name(*target)?)
            }
            Formula::False => w.field("formula_kind", "false"),
        })
    }
}

/// `dstep_` and the position of the step.
struct StepId(usize);

impl Emit for StepId {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        if self.0 > 999_999 {
            return Err(Error::Range);
        }
        let mut text = *b"dstep_000000";
        let mut rest = self.0;
        for digit in text[6..].iter_mut().rev() {
            *digit += (rest % 10) as u8;
            rest /= 10;
        }
        w.item(utf8(&text)?)
    }
}

const RULES: [(Rule, &str); 6] = [
    (Rule::Symmetry, "symmetry_eq"),
    (Rule::Transitivity, "transitivity_eq"),
    (Rule::Congruence, "congruence_eq"),
    (Rule::ModusPonens, "modus_ponens"),
    (Rule::ObligationBan, "deontic_obligation_prohibition_clash"),
    (Rule::PermissionBan, "deontic_permission_prohibition_clash"),
];

impl Emit for Derived<'_> {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.array(|w| {
            self.1.iter().enumerate().try_for_each(|(at, step)| {
                w.object(|w| {
                    w.key("conclusion")?;
                    self.formula(&step.conclusion, w)?;
                    if let Rule::Override(id) = step.rule {
                        w.field("override_id", self.0.name(id)?)?;
                    }
                    w.key("premises")?;
                    let rule = match step.rule {
                        Rule::Axiom(row) => {
                            w.array(|w| w.item(self.0.row_name(row)?))?;
                            "axiom_from_constraint"
                        }
                        rule => {
                            let mut earlier = step.earlier.iter();
                            w.array(|w| earlier.try_for_each(|&x| w.item(&StepId(x as usize))))?;
                            let named = RULES.iter().find(|x| x.0 == rule);
                            named.map_or("notwithstanding_override", |x| x.1)
                        }
                    };
                    w.field("rule", rule)?;
                    w.field("step_id", &StepId(at))
                })
            })
        })
    }
}

struct Transition<'a> {
    case: &'a Instance,
    context: ContextId,
    at: usize,
    edge: &'a Edge,
}

impl Emit for Transition<'_> {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        let (case, edge) = (self.case, self.edge);
        let states = &case.context(self.context)?.states;
        let (from, to) = (&states[edge.from as usize], &states[edge.to as usize]);
        if edge.active.is_empty() {
            return Err(Error::Transition);
        }
        w.object(|w| {
            w.key("active_clause_ids")?;
            w.array(|w| {
                edge.active
                    .iter()
                    .try_for_each(|&x| w.item(case.clause_name(x)?))
            })?;
            w.field("day", utf8(&date(to.day))?)?;
            w.field("event", case.name(edge.event)?)?;
            w.field("from_state", case.name(from.key)?)?;
            w.key("guard_expr")?;
            write_guards(case, &edge.guards, w)?;
            w.field("guard_satisfied", &true)?;
            if !to.valuation.values.is_empty() {
                w.field("state_valuation", &Assignment(case, &to.valuation.values))?;
            }
            w.field("step_index", &(self.at as u64))?;
            w.field("to_state", case.name(to.key)?)
        })
    }
}

struct Finding<'a> {
    case: &'a Instance,
    clash: &'a Clash,
    id: &'a str,
    /// The linear proof. A derivation has none.
    evidence: Option<&'a Evidence<'a>>,
    /// Whether the core has no variable, so that its deletion models are empty.
    free: bool,
    /// The digest of each clause deletion.
    drops: &'a [D],
    certificate: Option<D>,
}

impl Emit for Finding<'_> {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        let (case, clash) = (self.case, self.clash);
        let rows = each(|w| {
            clash
                .rows
                .iter()
                .try_for_each(|&x| w.item(case.row_name(x)?))
        });
        w.object(|w| {
            w.optional("certificate_digest_sha256", &self.certificate)?;
            w.field("context_id", case.context_name(clash.context)?)?;
            w.key("core_clause_ids")?;
            w.array(|w| {
                clash
                    .clauses
                    .iter()
                    .try_for_each(|&x| w.item(case.clause_name(x)?))
            })?;
            w.field("core_constraint_ids", &rows)?;
            w.key("dropped_witness_checks")?;
            w.array(|w| {
                let mut all = clash.clause_drops.iter().zip(self.drops);
                all.try_for_each(|((clause, model), digest)| {
                    w.object(|w| {
                        w.field("dropped_clause_id", case.clause_name(*clause)?)?;
                        w.field("remaining_sat_witness_digest_sha256", digest)?;
                        w.field(
                            "witness_assignment",
                            &Assignment(case, if self.free { &[] } else { &model.values }),
                        )
                    })
                })
            })?;
            w.field("finding_id", self.id)?;
            w.field("kind", "norm_clash")?;
            w.field("minimal_deletion_checked", &true)?;
            w.key("refutation")?;
            match (self.evidence, &clash.proof) {
                (Some(evidence), _) => evidence.write(true, w)?,
                (None, Proof::Derive(steps)) => w.object(|w| {
                    w.field("core_ids", &rows)?;
                    w.field("kind", "euf_deontic_derivation")?;
                    w.field("steps", &Derived(case, steps))
                })?,
                _ => return Err(Error::Evidence),
            }
            w.key("witness_timeline")?;
            w.array(|w| {
                let mut edges = clash.path.edges.iter().enumerate();
                edges.try_for_each(|(at, &edge)| {
                    w.item(&case.transition(clash.context, at, edge)?)
                })
            })
        })
    }
}

impl Instance {
    fn context_name(&self, id: ContextId) -> R<&str> {
        self.name(*self.context_ids.get(id.at()).ok_or(Error::Unbound)?)
    }
    fn transition(&self, context: ContextId, at: usize, edge: u32) -> R<Transition<'_>> {
        let edges = &self.context(context)?.edges;
        Ok(Transition {
            case: self,
            context,
            at,
            edge: edges.get(edge as usize).ok_or(Error::Transition)?,
        })
    }
}

/// Copy a linear proof into the certificate form, which names columns by position.
fn evidence<'a>(
    case: &'a Instance,
    clash: &Clash,
    days: &'a [[u8; 10]],
    f: &mut Fuel,
) -> R<Option<Evidence<'a>>> {
    let system = match clash.proof {
        Proof::Derive(_) => return Ok(None),
        _ => System::of(case, clash, f)?,
    };
    let mut wire = WireSystem {
        variables: V::new(),
        rows: V::new(),
        core: V::new(),
        timeline: V::new(),
    };
    for &var in clash.columns.iter() {
        wire.variables.push(case.var_name(var)?, f)?;
    }
    for (&edge, day) in clash.path.edges.iter().zip(days) {
        let edge = case.transition(clash.context, 0, edge)?.edge;
        wire.timeline
            .push((utf8(day)?, case.name(edge.event)?), f)?;
    }
    let copy = |dual: &Dual, f: &mut Fuel| {
        let mut multipliers = V::new();
        multipliers.extend_from_slice(&dual.multipliers, f)?;
        Ok::<_, Error>(Dual {
            multipliers,
            rhs: dual.rhs,
            strict: dual.strict,
        })
    };
    let mut tree = V::new();
    if let Proof::Split { postorder } = &clash.proof {
        for branch in postorder.iter() {
            let branch = match *branch {
                Branch::Leaf(ref dual) => Branch::Leaf(copy(dual, f)?),
                Branch::Split {
                    var,
                    bound,
                    left,
                    right,
                } => Branch::Split {
                    var: Var::of(system.column(var)?)?,
                    bound,
                    left,
                    right,
                },
            };
            tree.push(branch, f)?;
        }
    }
    let mut inequalities = system.into_rows();
    while let Some(inequality) = inequalities.pop() {
        let id = case.row_name(clash.rows[inequalities.len()])?;
        wire.rows.push(WireRow { id, inequality }, f)?;
        wire.core.push(id, f)?;
    }
    wire.rows.reverse();
    wire.core.reverse();
    Ok(Some(match &clash.proof {
        Proof::Farkas(dual) => Evidence::Farkas(wire, copy(dual, f)?),
        _ => Evidence::Split(wire, tree),
    }))
}

/// Whether no core clause and no window of its rows names a variable.
fn variable_free(case: &Instance, clash: &Clash, f: &mut Fuel) -> R<bool> {
    let context = case.context(clash.context)?;
    for &id in case.rows_of(&case.marked(&clash.clauses, f)?, f)?.iter() {
        let bare = matches!(&case.row(id)?.expr, Expr::Modal { guards, .. } if guards.is_empty());
        if !bare || context.window(id).is_some() {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Replay a clash and write its finding, its certificate and its deletion inputs.
pub fn emit(case: &Instance, clash: &Clash, f: &mut Fuel) -> R<Bundle> {
    check_clash(case, clash, f)?;
    let graph = case.name(case.graph_id)?;
    let context = case.context_name(clash.context)?;
    let rows = each(|w| {
        clash
            .rows
            .iter()
            .try_for_each(|&x| w.item(case.row_name(x)?))
    });
    let name = CertificateName::with("fnd_", &(graph, context, &rows), f)?;
    let free = variable_free(case, clash, f)?;
    let deletion_inputs = canonical(
        &each(|w| {
            let mut all = clash.row_drops.iter();
            all.try_for_each(|(row, m)| {
                w.item(&(case.row_name(*row)?, Assignment(case, &m.values)))
            })
        }),
        f,
    )?;
    let mut drops = V::new();
    for (clause, model) in clash.clause_drops.iter() {
        let digest = hash(
            &each(|w| {
                w.item(graph)?;
                w.item(context)?;
                w.array(|w| {
                    clash
                        .clauses
                        .iter()
                        .try_for_each(|&x| w.item(case.clause_name(x)?))
                })?;
                w.item(case.clause_name(*clause)?)?;
                w.item(&Assignment(case, if free { &[] } else { &model.values }))
            }),
            f,
        )?;
        drops.push(digest, f)?;
    }
    let mut days = V::new();
    for &edge in clash.path.edges.iter() {
        let to = case.transition(clash.context, 0, edge)?.edge.to;
        days.push(
            date(case.context(clash.context)?.states[to as usize].day),
            f,
        )?;
    }
    let evidence = evidence(case, clash, &days, f)?;
    let finding = |evidence: Option<&Evidence<'_>>, certificate, f: &mut Fuel| {
        let finding = Finding {
            case,
            clash,
            id: name.text()?,
            evidence,
            free,
            drops: &drops,
            certificate,
        };
        canonical(&finding, f)
    };
    let mut body = finding(evidence.as_ref(), None, f)?;
    let certificate = match evidence {
        Some(evidence) => {
            let output = Blob {
                digest: json::sha256(&body, f)?,
                size: body.len() as u64,
            };
            let inputs = Blob {
                digest: json::sha256(&deletion_inputs, f)?,
                size: deletion_inputs.len() as u64,
            };
            let manifest = case.pinned.manifest.digest;
            let id = CertificateName::new(&(ClaimKind::NormClash, manifest, output.digest), f)?;
            let names = [id.text()?, name.text()?];
            let certificate = certify(case, clash, names, [output, inputs], evidence, f)?;
            let bytes = certificate.encode(f)?;
            let digest = json::sha256(&bytes, f)?;
            body = finding(Some(&certificate.evidence), Some(digest), f)?;
            Some(bytes)
        }
        None => None,
    };
    Ok(Bundle {
        finding: body,
        certificate,
        deletion_inputs,
    })
}

fn certify<'a>(
    case: &'a Instance,
    clash: &Clash,
    [id, finding]: [&'a str; 2],
    [output, deletions]: [Blob; 2],
    evidence: Evidence<'a>,
    f: &mut Fuel,
) -> R<Certificate<'a>> {
    let graph = case.name(case.graph_id)?;
    let pinned = &case.pinned;
    let mut inputs = V::new();
    for &(document, blob) in pinned.sources.iter() {
        inputs.push(blob.artifact("contract_source", case.name(document)?), f)?;
    }
    for (role, id, blob) in pinned.shared(graph) {
        inputs.push(blob.artifact(role, id), f)?;
    }
    inputs.push(deletions.artifact("deletion_inputs", finding), f)?;
    let formalized = |x: &&ClauseId| case.clauses[x.at()].status == Status::Formalized;
    let population = case.doc.root().get("coverage").ok_or(Error::Syntax)?;
    let coverage = Tally {
        unit: CoverageUnit::Norm,
        source: open(population)?.text("population_source")?,
        population: case.population,
        covered: clash.clauses.iter().filter(formalized).count() as u64,
        total: case.total,
    };
    Ok(Certificate {
        version: Version::V1_0,
        certificate_id: id,
        claim: ClaimKind::NormClash,
        inputs,
        output: output.artifact("norm_finding", finding),
        policy: PolicyBinding {
            policy_id: POLICY,
            policy_version: CHECKER,
            digest: pinned.policy.digest,
        },
        revision: RevisionBinding {
            revision_id: graph,
            source_tree: pinned.manifest.digest,
            generation: Some(case.generation),
        },
        checker_version: CHECKER,
        producer: "weavon-smt",
        coverage: coverage.coverage(),
        evidence,
    })
}

impl super::input::Pinned {
    /// The role, the identifier and the pin of each file that is not a contract.
    fn shared<'a>(&self, graph: &'a str) -> [(&'static str, &'a str, Blob); 4] {
        [
            ("norm_graph", graph, self.graph),
            ("inventory", graph, self.inventory),
            ("policy", POLICY, self.policy),
            ("manifest", graph, self.manifest),
        ]
    }
}

/// Load each pinned file again, then replay the finding and its certificate.
pub fn replay(case: &Instance, bundle: &Bundle, pins: &mut dyn Pins, f: &mut Fuel) -> R<()> {
    let pinned = &case.pinned;
    for &(document, blob) in pinned.sources.iter() {
        let id = ("contract_source", case.name(document)?);
        load(pins, id, blob.digest, Some(blob.size), f)?;
    }
    for (role, id, blob) in pinned.shared(case.name(case.graph_id)?) {
        load(pins, (role, id), blob.digest, Some(blob.size), f)?;
    }
    recheck(case, bundle, f)
}

/// Read the clash back, replay it and require the same bytes.
fn recheck(case: &Instance, bundle: &Bundle, f: &mut Fuel) -> R<()> {
    let finding = json::parse(&bundle.finding, f)?;
    let deletions = json::parse(&bundle.deletion_inputs, f)?;
    let clash = read_clash(case, finding.root(), deletions.root(), f)?;
    let replayed = emit(case, &clash, f)?;
    f.step(bundle.finding.len() + bundle.deletion_inputs.len())?;
    f.step(bundle.certificate.as_ref().map_or(0, |x| x.len()))?;
    if replayed == *bundle {
        Ok(())
    } else {
        Err(Error::Mismatch)
    }
}

/// Insert replayed clashes after the structural findings of the graph.
///
/// The result does not claim that the search for clashes was complete.
pub fn graph(case: &Instance, bundles: &[&Bundle], f: &mut Fuel) -> R<Buf> {
    let mut clashes = V::new();
    for bundle in bundles {
        recheck(case, bundle, f)?;
        clashes.push(json::parse(&bundle.finding, f)?, f)?;
    }
    let mut findings = V::new();
    for x in clashes.iter() {
        let id = open(x.root())?.text("finding_id")?;
        findings.push((id, x.root()), f)?;
    }
    charge(findings.len(), rounds(findings.len()), f)?;
    findings.sort_unstable_by_key(|x| x.0);
    let root = case.doc.root();
    let structural = root.get("findings").ok_or(Error::Syntax)?;
    let mut ids = V::new();
    for x in items(structural)? {
        ids.push(open(x)?.text("finding_id")?, f)?;
    }
    unique(ids.iter().copied().chain(findings.iter().map(|x| x.0)), f)?;
    let all = each(|w| {
        items(structural)?.try_for_each(|x| w.item(&x))?;
        findings.iter().try_for_each(|x| w.item(&x.1))
    });
    canonical(&Replaced(root, &all), f)
}

/// The graph with a new list of findings.
struct Replaced<'a, T>(JsonRef<'a>, &'a T);

impl<T: Emit> Emit for Replaced<'_, T> {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        w.object(|w| {
            let mut fields = (0..).map_while(|i| self.0.field(i));
            fields.try_for_each(|(key, x)| match key {
                "findings" => w.field(key, self.1),
                _ => w.field(key, &x),
            })
        })
    }
}

fn read_clash(
    case: &Instance,
    finding: JsonRef<'_>,
    deletions: JsonRef<'_>,
    f: &mut Fuel,
) -> R<Clash> {
    let names = &case.types.names;
    let o = open(finding)?;
    let context = ContextId::of(names.index(&case.context_ids, o.text("context_id")?, f)?)?;
    let clause =
        |id: &str, f: &mut Fuel| names.index(&case.clause_ids, id, f).and_then(ClauseId::of);
    let row = |id: &str, f: &mut Fuel| names.index(&case.row_ids, id, f).and_then(RowId::of);
    let mut clauses = V::new();
    for id in o.items("core_clause_ids")? {
        clauses.push(clause(json::text(id)?, f)?, f)?;
    }
    let mut rows = V::new();
    for id in o.items("core_constraint_ids")? {
        rows.push(row(json::text(id)?, f)?, f)?;
    }
    let mut clause_drops = V::new();
    for x in o.items("dropped_witness_checks")? {
        let o = open(x)?;
        let model = case.types.model(o.at("witness_assignment")?, f)?;
        clause_drops.push((clause(o.text("dropped_clause_id")?, f)?, model), f)?;
    }
    let mut row_drops = V::new();
    for pair in items(deletions)? {
        let mut pair = items(pair)?;
        let (Some(id), Some(model), None) = (pair.next(), pair.next(), pair.next()) else {
            return Err(Error::Syntax);
        };
        row_drops.push((row(json::text(id)?, f)?, case.types.model(model, f)?), f)?;
    }
    let path = read_path(case, context, o.at("witness_timeline")?, f)?;
    let o = open(o.at("refutation")?)?;
    let mut columns = V::new();
    if let Some(list) = o.find("variables") {
        for name in items(list)? {
            columns.push(case.types.var(json::text(name)?, f)?, f)?;
        }
    }
    let proof = match o.text("kind")? {
        "farkas" => Proof::Farkas(Dual::read(o, f)?),
        "split_farkas" => {
            let mut postorder = V::new();
            let var = |name: &str, f: &mut Fuel| case.types.var(name, f);
            let root = read_split(o, 0, &var, &mut postorder, f)?;
            postorder.push(root, f)?;
            Proof::Split { postorder }
        }
        "euf_deontic_derivation" => Proof::Derive(read_steps(case, o, f)?),
        _ => return Err(Error::Syntax),
    };
    Ok(Clash {
        context,
        path,
        clauses,
        rows,
        columns,
        proof,
        clause_drops,
        row_drops,
    })
}

/// Find the policy edge that writes each transition of the timeline.
fn read_path(case: &Instance, context: ContextId, node: JsonRef<'_>, f: &mut Fuel) -> R<Path> {
    let states = &case.context(context)?.states;
    let mut edges = V::new();
    let mut from = case.context(context)?.initial;
    for (at, step) in items(node)?.enumerate() {
        let received = canonical(&step, f)?;
        let event = open(step)?.text("event")?;
        let to = open(step)?.text("to_state")?;
        let mut found = None;
        for (i, edge) in case.context(context)?.edges.iter().enumerate() {
            f.step(event.len() + to.len() + 1)?;
            if edge.from != from
                || case.name(edge.event)? != event
                || case.name(states[edge.to as usize].key)? != to
            {
                continue;
            }
            let i = u32::try_from(i).map_err(|_| Error::Range)?;
            if *canonical(&case.transition(context, at, i)?, f)? == *received {
                found = Some((i, edge.to));
                break;
            }
        }
        let (edge, to) = found.ok_or(Error::Transition)?;
        edges.push(edge, f)?;
        from = to;
    }
    Ok(Path { edges })
}

fn read_steps(case: &Instance, o: Fields<'_>, f: &mut Fuel) -> R<V<Step>> {
    let names = &case.types.names;
    let mut steps = V::new();
    for node in o.items("steps")? {
        let o = open(node)?;
        let name = o.text("rule")?;
        let mut earlier = V::new();
        let rule = if name == "axiom_from_constraint" {
            let mut premises = o.items("premises")?;
            let id = json::text(premises.next().ok_or(Error::Derivation)?)?;
            Rule::Axiom(RowId::of(names.index(&case.row_ids, id, f)?)?)
        } else {
            for id in o.items("premises")? {
                let digits = json::text(id)?.strip_prefix("dstep_");
                let at = digits.and_then(|x| x.parse().ok());
                earlier.push(at.ok_or(Error::Derivation)?, f)?;
            }
            match RULES.iter().find(|x| x.1 == name) {
                Some((rule, _)) => *rule,
                None if name == "notwithstanding_override" => {
                    Rule::Override(names.find(o.text("override_id")?, f)?)
                }
                None => return Err(Error::Syntax),
            }
        };
        let step = Step {
            rule,
            earlier,
            conclusion: read_formula(case, o.at("conclusion")?, f)?,
        };
        steps.push(step, f)?;
    }
    Ok(steps)
}

fn read_formula(case: &Instance, node: JsonRef<'_>, f: &mut Fuel) -> R<Formula> {
    let names = &case.types.names;
    let o = open(node)?;
    let clause = |key: &str, f: &mut Fuel| {
        names
            .index(&case.clause_ids, o.text(key)?, f)
            .and_then(ClauseId::of)
    };
    Ok(match o.text("formula_kind")? {
        "eq" => Formula::Eq(case.types.predicate(node, Some("formula_kind"), f)?),
        "modality" => Formula::Modal(read_modal(o, names, f)?),
        "guarded_modality" => Formula::Guarded(
            read_modal(o, names, f)?,
            case.types.predicates(o.at("guards")?, f)?,
        ),
        "overridden" => Formula::Overridden(
            names.find(o.text("override_id")?, f)?,
            clause("source_clause_id", f)?,
            clause("target_clause_id", f)?,
        ),
        "false" => Formula::False,
        _ => return Err(Error::Syntax),
    })
}

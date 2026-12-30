//! One pinned case: its graph, its independent inventory and its policy.

use super::{
    ClauseId, Context, ContextId, Expr, Formula, Linear, Modal, Op, Predicate, Row, RowId, Sort,
    Symbol, Var,
    scope::Scopes,
    transition,
    types::{Listing, Names, Typed},
};
use crate::{
    Buf, D, Error, R, V,
    arithmetic::Fraction,
    coverage::{Blob, Pins, load},
    grammar::{
        self, charge, day, item_id, line, prefixed, require, rounds, row_id, rule_id, semver,
        unique,
    },
    json::{self, Emit, Fields, Share, Writer, canonical, closed, items, scaled, sha256},
    norm::farkas::filled,
    wire::{names, nonempty, optional_flag},
};
use weavon_base::{
    Fuel,
    json::{JsonRef, JsonValue},
};

names! {
    Role {
        MainAgreement = "main_agreement",
        Exhibit = "exhibit",
        Schedule = "schedule",
        Amendment = "amendment",
        Statute = "statute",
        Regulation = "regulation",
        Rider = "rider",
    }
    ClauseKind {
        Definition = "definition",
        Obligation = "obligation",
        Permission = "permission",
        Prohibition = "prohibition",
        Condition = "condition",
        Override = "override",
        NumericLimit = "numeric_limit",
        TemporalRule = "temporal_rule",
        Structural = "structural_non_normative",
    }
    Status {
        Formalized = "formalized",
        Partial = "partially_formalized",
        OutOfFragment = "out_of_fragment",
    }
    Reason {
        OpenTextured = "open_textured_standard",
        Discretionary = "discretionary_judgment",
        ExternalFact = "external_fact_dependent",
        AmbiguousSyntax = "ambiguous_syntax",
        UnsupportedLogic = "unsupported_logic_fragment",
        NonNormative = "non_normative_structure",
    }
    OverrideKind {
        Notwithstanding = "notwithstanding",
        SubjectTo = "subject_to",
        ExceptAsProvided = "except_as_provided",
        Supersedes = "supersedes",
    }
    Theory {
        Lra = "QF_LRA",
        Lia = "QF_LIA",
        Idl = "QF_IDL",
        Euf = "QF_EUF",
        Deontic = "deontic_modality",
    }
}

/// The untrusted files of one case.
#[derive(Debug, Clone, Copy)]
pub struct CaseBytes<'a> {
    /// An RFC 10 graph without clash or reachability findings.
    pub graph: &'a [u8],
    /// The normative clause identifiers from a reader other than the producer.
    pub inventory: &'a [u8],
    /// The states, transitions and windows of each context.
    pub policy: &'a [u8],
    /// The canonical `documents` array of the graph.
    pub manifest: &'a [u8],
    pub generation: u64,
}

/// A case whose files agree with each other and with their sources.
#[derive(Debug)]
pub struct Instance {
    pub(super) doc: JsonValue,
    pub(super) types: Typed,
    pub(super) graph_id: Symbol,
    pub(super) generation: u64,
    pub(super) pinned: Pinned,
    pub(super) population: D,
    /// The number of normative clauses.
    pub(super) total: u64,
    pub(super) clause_ids: V<Symbol>,
    pub(super) clauses: V<Clause>,
    override_ids: V<Symbol>,
    overrides: V<Override>,
    pub(super) row_ids: V<Symbol>,
    rows: V<Row>,
    pub(super) context_ids: V<Symbol>,
    contexts: V<Context>,
}

/// The files that each certificate of the case pins.
#[derive(Debug)]
pub(super) struct Pinned {
    /// In identifier order.
    pub(super) sources: V<(Symbol, Blob)>,
    pub(super) graph: Blob,
    pub(super) inventory: Blob,
    pub(super) policy: Blob,
    pub(super) manifest: Blob,
}

pub(super) struct Document {
    pub(super) role: Role,
    day: Option<i128>,
    /// One flag for each document that this amendment replaces.
    replaces: V<bool>,
}

pub(super) struct Documents {
    pub(super) all: V<Document>,
    /// The base document of the amendment chain.
    pub(super) base: Option<usize>,
}

impl Documents {
    pub(super) fn replaces(&self, a: usize, b: usize) -> bool {
        self.all[a].replaces.get(b) == Some(&true)
    }
}

#[derive(Debug)]
pub(super) struct Clause {
    pub(super) document: usize,
    pub(super) kind: ClauseKind,
    pub(super) status: Status,
    /// The first day on which the clause can be active.
    pub(super) floor: Option<i128>,
    /// The enclosing nodes, from the outside in.
    pub(super) scope: V<Symbol>,
}

#[derive(Debug)]
struct Override {
    kind: OverrideKind,
    source: ClauseId,
    /// Empty when the target is dangling.
    targets: V<ClauseId>,
}

/// Reject a cycle in a graph with `len` nodes.
pub(super) fn acyclic(len: usize, mut edges: V<(usize, usize)>, f: &mut Fuel) -> R<()> {
    charge(edges.len(), rounds(edges.len()), f)?;
    edges.sort_unstable();
    let mut incoming = filled(len, 0usize, f)?;
    for &(_, to) in edges.iter() {
        incoming[to] += 1;
    }
    let mut open = V::new();
    for (at, &count) in incoming.iter().enumerate() {
        if count == 0 {
            open.push(at, f)?;
        }
    }
    let mut done = 0;
    while let Some(at) = open.pop() {
        done += 1;
        let start = edges.partition_point(|x| x.0 < at);
        for &(_, to) in edges[start..].iter().take_while(|x| x.0 == at) {
            f.step(1)?;
            incoming[to] -= 1;
            if incoming[to] == 0 {
                open.push(to, f)?;
            }
        }
    }
    require(done == len)
}

impl Instance {
    /// Check the files of a case and read each contract source again.
    pub fn decode(raw: CaseBytes<'_>, source: &mut dyn Pins, f: &mut Fuel) -> R<Self> {
        let doc = json::parse(raw.graph, f)?;
        let policy = json::parse(raw.policy, f)?;
        let required = [
            "schema",
            "schema_version",
            "graph_id",
            "producer",
            "solver_version",
            "documents",
            "defined_terms",
            "term_references",
            "clauses",
            "cross_references",
            "overrides",
            "variables",
            "constraints",
            "findings",
            "coverage",
        ];
        let o = closed(doc.root(), &required, &["policy_id", "amendment_chain"], f)?;
        o.tag("schema", "weavon.norm_graph")?;
        o.tag("schema_version", "1.0")?;
        require(line(o.text("producer")?) && semver(o.text("solver_version")?))?;
        let policy_id = o.find("policy_id").map(json::text).transpose()?;
        require(policy_id.is_none_or(rule_id))?;
        let hex = |s: &str| s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        let id = o.text("graph_id")?;
        let suffix = id.strip_prefix("ng_").ok_or(Error::Syntax)?;
        require((16..=32).contains(&suffix.len()) && hex(suffix))?;

        let names = Names::collect([doc.root(), policy.root()], f)?;
        let graph_id = names.find(id, f)?;
        let ids = Listing::read(
            nonempty(o.at("documents")?)?,
            "artifact_id",
            item_id,
            &names,
            f,
        )?;
        let (documents, sources, mut digests) = read_documents(&ids, &names, source, f)?;
        let documents = amend(o.find("amendment_chain"), &ids, documents, &names, f)?;
        if let Some(chain) = o.find("amendment_chain")
            && let Some(node) = chain.get("consolidated_digest_sha256")
        {
            digests.push(json::digest(node)?, f)?;
        }
        let list = |key: &str, id: &str, prefix: &str, f: &mut Fuel| {
            Listing::read(o.items(key)?, id, |s| prefixed(s, prefix), &names, f)
        };
        let clauses = list("clauses", "clause_id", "cl_", f)?;
        let terms = list("defined_terms", "term_id", "term_", f)?;
        let references = list("term_references", "ref_id", "tref_", f)?;
        let crossings = list("cross_references", "xref_id", "xref_", f)?;
        let overriding = list("overrides", "override_id", "ovr_", f)?;
        let findings = list("findings", "finding_id", "fnd_", f)?;
        let constraints =
            Listing::read(o.items("constraints")?, "constraint_id", row_id, &names, f)?;
        let clause_facts = read_clauses(&clauses, &ids, &documents, &names, f)?;
        let scopes = Scopes {
            names: &names,
            documents: &documents,
            clause_ids: &clauses.ids,
            clauses: &clause_facts,
        };
        scopes.check(&terms, &references, f)?;
        check_crossings(&crossings, &clauses.ids, &names, f)?;
        let overrides = read_overrides(&overriding, &clauses.ids, &names, f)?;
        check_findings(
            &findings,
            [&terms, &references, &crossings, &overriding],
            &names,
            f,
        )?;

        let mut digest = |bytes: &[u8]| {
            Ok::<_, Error>(Blob {
                digest: sha256(bytes, f)?,
                size: bytes.len() as u64,
            })
        };
        let pinned = Pinned {
            sources,
            graph: digest(raw.graph)?,
            inventory: digest(raw.inventory)?,
            policy: digest(raw.policy)?,
            manifest: digest(raw.manifest)?,
        };
        if *canonical(&o.at("documents")?, f)? != *raw.manifest {
            return Err(Error::Inventory);
        }
        let coverage = o.at("coverage")?;
        let total = check_coverage(coverage, &clause_facts, f)?;
        let population = pinned.inventory.digest;
        let claimed = coverage.get("population_digest_sha256");
        if json::digest(claimed.ok_or(Error::Syntax)?)? != population
            || digests.contains(&population)
        {
            return Err(Error::Inventory);
        }
        let mut normative = V::new();
        for (id, x) in clauses.ids.iter().zip(clause_facts.iter()) {
            if x.kind != ClauseKind::Structural {
                normative.push(names.get(*id)?, f)?;
            }
        }
        check_inventory(raw.inventory, normative.iter().copied(), f)?;

        let mut types = Typed {
            names,
            vars: V::new(),
            sorts: V::new(),
        };
        types.declare(o.items("variables")?, f)?;
        let rows = read_rows(&constraints, &clauses.ids, &clause_facts, &types, f)?;
        let mut case = Self {
            types,
            graph_id,
            generation: raw.generation,
            pinned,
            population,
            total,
            clause_ids: clauses.ids,
            clauses: clause_facts,
            override_ids: overriding.ids,
            overrides,
            row_ids: constraints.ids,
            rows,
            context_ids: V::new(),
            contexts: V::new(),
            doc,
        };
        (case.context_ids, case.contexts) = transition::read(&case, policy.root(), f)?;
        Ok(case)
    }

    /// Rows in identifier order.
    pub fn rows(&self) -> &[Row] {
        &self.rows
    }
    /// Sorts in variable order.
    pub fn sorts(&self) -> &[Sort] {
        &self.types.sorts
    }
    /// Contexts in identifier order.
    pub fn contexts(&self) -> &[Context] {
        &self.contexts
    }
    pub fn name(&self, s: Symbol) -> R<&str> {
        self.types.names.get(s)
    }
    pub fn clause_name(&self, c: ClauseId) -> R<&str> {
        self.name(*self.clause_ids.get(c.at()).ok_or(Error::Unbound)?)
    }
    pub fn row_name(&self, r: RowId) -> R<&str> {
        self.name(*self.row_ids.get(r.at()).ok_or(Error::Unbound)?)
    }
    pub fn var_name(&self, v: Var) -> R<&str> {
        self.name(*self.types.vars.get(v.at()).ok_or(Error::Unbound)?)
    }

    pub(super) fn row(&self, id: RowId) -> R<&Row> {
        self.rows.get(id.at()).ok_or(Error::Unbound)
    }
    pub(super) fn sort(&self, var: Var) -> R<&Sort> {
        self.types.sort(var)
    }
    pub(super) fn context(&self, id: ContextId) -> R<&Context> {
        self.contexts.get(id.at()).ok_or(Error::Unbound)
    }
    pub(super) fn check_predicate(&self, p: Predicate, f: &mut Fuel) -> R<()> {
        self.types.check_predicate(p, f)
    }

    /// Mark each named clause once.
    pub(super) fn marked(&self, clauses: &[ClauseId], f: &mut Fuel) -> R<V<bool>> {
        let mut marks = filled(self.clauses.len(), false, f)?;
        f.step(clauses.len())?;
        for clause in clauses {
            let mark = marks.get_mut(clause.at()).ok_or(Error::Unbound)?;
            if core::mem::replace(mark, true) {
                return Err(Error::Support);
            }
        }
        Ok(marks)
    }
    /// Each row of the marked clauses.
    pub(super) fn rows_of(&self, marks: &[bool], f: &mut Fuel) -> R<V<RowId>> {
        f.step(self.rows.len())?;
        let mut out = V::new();
        for (at, row) in self.rows.iter().enumerate() {
            if marks[row.clause.at()] {
                out.push(RowId::of(at)?, f)?;
            }
        }
        Ok(out)
    }
    /// Unmark each clause that an active override defeats.
    pub(super) fn defeat(&self, live: &mut [bool], f: &mut Fuel) -> R<()> {
        let mut lost = V::new();
        for x in self.overrides.iter() {
            f.step(x.targets.len() + 1)?;
            if x.kind == OverrideKind::SubjectTo {
                if x.targets.iter().any(|target| live[target.at()]) {
                    lost.push(x.source, f)?;
                }
            } else if live[x.source.at()] {
                lost.extend_from_slice(&x.targets, f)?;
            }
        }
        for clause in lost.iter() {
            live[clause.at()] = false;
        }
        Ok(())
    }
    /// The source of the override that a derived formula states.
    pub(super) fn override_source(&self, id: Symbol, x: &Formula, f: &mut Fuel) -> R<ClauseId> {
        f.step(rounds(self.override_ids.len()))?;
        let at = self.override_ids.binary_search(&id);
        let found = &self.overrides[at.map_err(|_| Error::Derivation)?];
        f.step(found.targets.len())?;
        let kind = matches!(
            found.kind,
            OverrideKind::Notwithstanding | OverrideKind::Supersedes
        );
        match x {
            Formula::Overridden(named, source, target)
                if kind
                    && *named == id
                    && *source == found.source
                    && found.targets.contains(target) =>
            {
                Ok(found.source)
            }
            _ => Err(Error::Derivation),
        }
    }
}

type Sources = (V<Document>, V<(Symbol, Blob)>, V<D>);

fn read_documents(
    ids: &Listing<'_>,
    names: &Names,
    source: &mut dyn Pins,
    f: &mut Fuel,
) -> R<Sources> {
    let (mut all, mut blobs, mut digests) = (V::new(), V::new(), V::new());
    for (&id, &node) in ids.ids.iter().zip(ids.nodes.iter()) {
        let required = ["artifact_id", "role", "digest_sha256", "source_id"];
        let o = closed(node, &required, &["effective_date", "byte_size"], f)?;
        require(line(o.text("source_id")?))?;
        let size = match o.find("byte_size") {
            Some(node) => Some(json::count(node, f)?),
            None => None,
        };
        require(size != Some(0))?;
        let digest = o.digest("digest_sha256")?;
        let bytes = load(source, ("contract_source", names.get(id)?), digest, size, f)?;
        let blob = Blob {
            digest,
            size: bytes.len() as u64,
        };
        blobs.push((id, blob), f)?;
        digests.push(digest, f)?;
        let document = Document {
            role: Role::read(o.at("role")?)?,
            day: optional_day(o, "effective_date")?,
            replaces: V::new(),
        };
        all.push(document, f)?;
    }
    Ok((all, blobs, digests))
}

fn optional_day(o: Fields<'_>, key: &str) -> R<Option<i128>> {
    match o.find(key) {
        Some(node) => day(json::text(node)?).map(Some),
        None => Ok(None),
    }
}

/// Replay the amendment chain and record what each amendment replaces.
fn amend(
    chain: Option<JsonRef<'_>>,
    ids: &Listing<'_>,
    mut all: V<Document>,
    names: &Names,
    f: &mut Fuel,
) -> R<Documents> {
    let amends = |x: &Document| x.role == Role::Amendment;
    let count = all.iter().filter(|x| amends(x)).count();
    let Some(chain) = chain else {
        require(count == 0)?;
        return Ok(Documents { all, base: None });
    };
    let required = ["base_artifact_id", "steps"];
    let o = closed(chain, &required, &["consolidated_digest_sha256"], f)?;
    let base = names.index(&ids.ids, o.text("base_artifact_id")?, f)?;
    require(!amends(&all[base]))?;
    let mut latest = all[base].day;
    let mut seen = filled(all.len(), false, f)?;
    for (at, step) in nonempty(o.at("steps")?)?.enumerate() {
        let required = [
            "sequence",
            "amendment_artifact_id",
            "effective_date",
            "supersedes_artifact_ids",
        ];
        let o = closed(step, &required, &[], f)?;
        let own = names.index(&ids.ids, o.text("amendment_artifact_id")?, f)?;
        let today = day(o.text("effective_date")?)?;
        require(
            o.count("sequence", f)? == at as u64 + 1
                && amends(&all[own])
                && !seen[own]
                && all[own].day.is_none_or(|x| x == today)
                && latest.is_none_or(|x| x <= today),
        )?;
        latest = Some(today);
        let mut replaces = filled(all.len(), false, f)?;
        let mut direct = V::new();
        for id in nonempty(o.at("supersedes_artifact_ids")?)? {
            let at = names.index(&ids.ids, json::text(id)?, f)?;
            require(
                at != own
                    && (!amends(&all[at]) || seen[at])
                    && all[at].day.is_none_or(|x| x <= today),
            )?;
            direct.push(at, f)?;
            replaces[at] = true;
            f.step(all[at].replaces.len())?;
            for (flag, &x) in replaces.iter_mut().zip(all[at].replaces.iter()) {
                *flag |= x;
            }
        }
        unique(direct.iter(), f)?;
        all[own].replaces = replaces;
        seen[own] = true;
    }
    require(seen.iter().filter(|x| **x).count() == count)?;
    Ok(Documents {
        all,
        base: Some(base),
    })
}

fn read_clauses(
    list: &Listing<'_>,
    ids: &Listing<'_>,
    documents: &Documents,
    names: &Names,
    f: &mut Fuel,
) -> R<V<Clause>> {
    let mut all = V::new();
    for &node in list.nodes.iter() {
        let status = Status::read(node.get("formalization_status").ok_or(Error::Syntax)?)?;
        let required = [
            "clause_id",
            "artifact_id",
            "section_ref",
            "clause_kind",
            "formalization_status",
            "out_of_fragment_reason",
        ];
        let len = required.len() - usize::from(status == Status::Formalized);
        let optional = ["retroactive_date", "scope_path"];
        let o = closed(node, &required[..len], &optional, f)?;
        require(line(o.text("section_ref")?))?;
        let kind = ClauseKind::read(o.at("clause_kind")?)?;
        let reason = o.find("out_of_fragment_reason").map(Reason::read);
        let structural = kind == ClauseKind::Structural;
        require(
            structural == (reason.transpose()? == Some(Reason::NonNormative))
                && (!structural || status == Status::OutOfFragment),
        )?;
        let document = names.index(&ids.ids, o.text("artifact_id")?, f)?;
        let start = documents.all[document].day;
        let early = optional_day(o, "retroactive_date")?;
        if early.is_some_and(|early| start.is_some_and(|start| early > start)) {
            return Err(Error::Range);
        }
        let mut scope = V::new();
        if let Some(path) = o.find("scope_path") {
            for x in nonempty(path)? {
                let x = json::text(x)?;
                require(item_id(x))?;
                scope.push(names.find(x, f)?, f)?;
            }
        }
        unique(scope.iter(), f)?;
        let clause = Clause {
            document,
            kind,
            status,
            floor: early.or(start),
            scope,
        };
        all.push(clause, f)?;
    }
    Ok(all)
}

/// Read an edge that names its target or states that the target is dangling.
fn target<'a>(node: JsonRef<'a>, shared: &[&str], key: &str, f: &mut Fuel) -> R<Fields<'a>> {
    let mut required = V::new();
    required.extend_from_slice(shared, f)?;
    let dangling = node.get("dangling_target").is_some();
    required.push(if dangling { "dangling_target" } else { key }, f)?;
    let o = closed(node, &required, &[], f)?;
    if dangling {
        require(line(o.text("dangling_target")?))?;
    }
    Ok(o)
}

fn check_crossings(list: &Listing<'_>, clauses: &[Symbol], names: &Names, f: &mut Fuel) -> R<()> {
    for &node in list.nodes.iter() {
        let o = target(node, &["xref_id", "from_clause_id"], "to_clause_id", f)?;
        let from = names.index(clauses, o.text("from_clause_id")?, f)?;
        if let Some(to) = o.find("to_clause_id") {
            require(names.index(clauses, json::text(to)?, f)? != from)?;
        }
    }
    Ok(())
}

fn read_overrides(
    list: &Listing<'_>,
    clauses: &[Symbol],
    names: &Names,
    f: &mut Fuel,
) -> R<V<Override>> {
    let mut all = V::new();
    let mut edges = V::new();
    for &node in list.nodes.iter() {
        let shared = ["override_id", "source_clause_id", "override_kind"];
        let o = target(node, &shared, "target_clause_ids", f)?;
        let kind = OverrideKind::read(o.at("override_kind")?)?;
        let source = names.index(clauses, o.text("source_clause_id")?, f)?;
        let mut targets = V::new();
        if let Some(ids) = o.find("target_clause_ids") {
            for id in nonempty(ids)? {
                let target = names.index(clauses, json::text(id)?, f)?;
                require(target != source)?;
                targets.push(ClauseId::of(target)?, f)?;
                let edge = if kind == OverrideKind::SubjectTo {
                    (target, source)
                } else {
                    (source, target)
                };
                edges.push(edge, f)?;
            }
        }
        unique(targets.iter(), f)?;
        let source = ClauseId::of(source)?;
        all.push(
            Override {
                kind,
                source,
                targets,
            },
            f,
        )?;
    }
    acyclic(clauses.len(), edges, f)?;
    Ok(all)
}

/// Require one finding for each gap of the graph and compare it with its source.
///
/// A clash belongs in a [`super::Bundle`]. A claim that no path reaches a clause
/// has no proof format.
fn check_findings(
    findings: &Listing<'_>,
    [terms, references, crossings, overrides]: [&Listing<'_>; 4],
    names: &Names,
    f: &mut Fuel,
) -> R<()> {
    let mut reported = V::new();
    for &node in findings.nodes.iter() {
        let kind = json::text(node.get("kind").ok_or(Error::Syntax)?)?;
        // The list, the key of its item and the facts that the finding repeats.
        let (list, id, same): (_, _, &[&str]) = match kind {
            "undefined_term" => {
                let same = &["clause_id", "surface_text", "unresolved_reason"];
                (references, "ref_id", same)
            }
            "shadowed_term" => (terms, "term_id", &["definition_clause_id"]),
            "dangling_reference" => (crossings, "xref_id", &["from_clause_id", "dangling_target"]),
            "dangling_override" => {
                let same = &["source_clause_id", "dangling_target", "override_kind"];
                (overrides, "override_id", same)
            }
            "norm_clash" | "unreachable_obligation" => return Err(Error::Evidence),
            _ => return Err(Error::Syntax),
        };
        let shadows = ["shadowed_term_id", "canonical_term", "shadowed_clause_id"];
        let mut required = V::new();
        required.extend_from_slice(&["finding_id", "kind", id], f)?;
        required.extend_from_slice(same, f)?;
        if kind == "shadowed_term" {
            required.extend_from_slice(&shadows, f)?;
        }
        let o = closed(node, &required, &["certificate_digest_sha256"], f)?;
        o.find("certificate_digest_sha256")
            .map(json::digest)
            .transpose()?;
        let at = names.index(&list.ids, o.text(id)?, f)?;
        let item = list.nodes[at];
        for key in same {
            f.step(o.text(key)?.len())?;
            if item.get(key).map(json::text).transpose()? != Some(o.text(key)?) {
                return Err(Error::Inventory);
            }
        }
        if kind == "shadowed_term" {
            let shadowed = names.index(&terms.ids, o.text("shadowed_term_id")?, f)?;
            let fact = |node: JsonRef<'_>, key: &str, s: &str| {
                Ok::<_, Error>(node.get(key).map(json::text).transpose()? == Some(s))
            };
            let source = terms.nodes[shadowed];
            let text = o.text("canonical_term")?;
            require(line(text))?;
            let own = json::text(item.get("canonical_term").ok_or(Error::Syntax)?)?;
            if !fact(item, "shadows_term_id", o.text("shadowed_term_id")?)?
                || !fact(
                    source,
                    "definition_clause_id",
                    o.text("shadowed_clause_id")?,
                )?
                || *crate::text::term_key(text, f)? != *crate::text::term_key(own, f)?
            {
                return Err(Error::Inventory);
            }
        } else {
            reported.push(names.find(o.text(id)?, f)?, f)?;
        }
    }
    charge(reported.len(), rounds(reported.len()), f)?;
    reported.sort_unstable();
    for list in [references, crossings, overrides] {
        for (id, node) in list.ids.iter().zip(list.nodes.iter()) {
            f.step(8)?;
            let undefined = node.get("unresolved_reason").map(json::text).transpose()?;
            let gap = node.get("dangling_target").is_some() || undefined == Some("undefined_term");
            if gap && reported.binary_search(id).is_err() {
                return Err(Error::Inventory);
            }
        }
    }
    Ok(())
}

/// The normative clauses of one graph, by status.
#[derive(Default)]
struct Census {
    formalized: u64,
    partial: u64,
    outside: u64,
}

const FULL: u64 = 10_000_000;

impl Census {
    fn add(&mut self, status: Status) {
        *match status {
            Status::Formalized => &mut self.formalized,
            Status::Partial => &mut self.partial,
            Status::OutOfFragment => &mut self.outside,
        } += 1;
    }
    fn total(&self) -> u64 {
        self.formalized + self.partial + self.outside
    }
    /// Whether a share in ten-millionths is the rounded one. Only an exact 0 or 1
    /// has that value.
    fn has(&self, share: i128) -> bool {
        let (part, total) = (i128::from(self.formalized), i128::from(self.total()));
        let full = i128::from(FULL);
        if total == 0 {
            return share == 0;
        }
        (0..=full).contains(&share)
            && 2 * (share * total - part * full).abs() <= total
            && (share == 0) == (part == 0)
            && (share == full) == (part == total)
    }
    /// The share in ten-millionths. A tie goes to the even neighbor.
    fn share(&self) -> R<u64> {
        let total = u128::from(self.total().max(1));
        let wide = u128::from(self.formalized) * u128::from(FULL);
        let (low, rest) = (wide / total, 2 * (wide % total));
        let up = rest > total || rest == total && low % 2 == 1;
        let share = (low + u128::from(up)) as u64;
        // A share of less than half a unit has no representation in RFC 10.
        if self.has(share.into()) {
            Ok(share)
        } else {
            Err(Error::Range)
        }
    }
}

/// Write the RFC 10 coverage of a clause array over its independent inventory.
///
/// The inventory names each normative clause once. [`Instance::decode`] counts the
/// clauses again.
pub fn coverage(clauses: &[u8], inventory: &[u8], source: &str, f: &mut Fuel) -> R<Buf> {
    f.step(source.len())?;
    require(line(source))?;
    let doc = json::parse(clauses, f)?;
    let mut census = Census::default();
    let mut ids = V::new();
    for x in items(doc.root())? {
        let kind = ClauseKind::read(x.get("clause_kind").ok_or(Error::Syntax)?)?;
        let status = Status::read(x.get("formalization_status").ok_or(Error::Syntax)?)?;
        let id = json::text(x.get("clause_id").ok_or(Error::Syntax)?)?;
        if kind != ClauseKind::Structural {
            census.add(status);
            ids.push(id, f)?;
        }
    }
    check_inventory(
        inventory,
        unique(ids.iter().copied(), f)?.iter().copied(),
        f,
    )?;
    let block = Block {
        share: census.share()?,
        census,
        inventory: sha256(inventory, f)?,
        source,
    };
    canonical(&block, f)
}

/// The coverage object of RFC 10.
struct Block<'a> {
    census: Census,
    share: u64,
    inventory: D,
    source: &'a str,
}

impl Emit for Block<'_> {
    fn emit(&self, w: &mut Writer<'_>) -> R<()> {
        let Census {
            formalized,
            partial,
            outside,
        } = &self.census;
        let total = self.census.total();
        let (applicability, reason) = match total {
            0 => ("inapplicable", Some("no_normative_clauses")),
            _ => ("applicable", None),
        };
        w.object(|w| {
            w.field("applicability", applicability)?;
            w.field("formalized_clauses", formalized)?;
            w.field("formalized_share", &Share(self.share))?;
            w.optional("inapplicable_reason", &reason)?;
            w.field("out_of_fragment_clauses", outside)?;
            w.field("partially_formalized_clauses", partial)?;
            w.field("population_digest_sha256", &self.inventory)?;
            w.field("population_source", self.source)?;
            w.field("total_normative_clauses", &total)
        })
    }
}

/// Count the normative clauses again and return their number.
fn check_coverage(node: JsonRef<'_>, clauses: &[Clause], f: &mut Fuel) -> R<u64> {
    f.step(clauses.len())?;
    let mut census = Census::default();
    for x in clauses.iter().filter(|x| x.kind != ClauseKind::Structural) {
        census.add(x.status);
    }
    let total = census.total();
    let required = [
        "applicability",
        "population_digest_sha256",
        "population_source",
        "total_normative_clauses",
        "formalized_clauses",
        "partially_formalized_clauses",
        "out_of_fragment_clauses",
        "formalized_share",
        "inapplicable_reason",
    ];
    let len = required.len() - usize::from(total > 0);
    let o = closed(node, &required[..len], &[], f)?;
    require(line(o.text("population_source")?))?;
    let applicability = if total > 0 {
        "applicable"
    } else {
        "inapplicable"
    };
    o.tag("applicability", applicability)?;
    if total == 0 {
        match o.text("inapplicable_reason")? {
            "no_normative_clauses" => {}
            "empty_corpus" if clauses.is_empty() => {}
            _ => return Err(Error::Inventory),
        }
    }
    if !census.has(scaled(o.at("formalized_share")?, 7, f)?)
        || o.count("total_normative_clauses", f)? != total
        || o.count("formalized_clauses", f)? != census.formalized
        || o.count("partially_formalized_clauses", f)? != census.partial
        || o.count("out_of_fragment_clauses", f)? != census.outside
    {
        return Err(Error::Inventory);
    }
    Ok(total)
}

/// Require the independent inventory to name each normative clause once.
fn check_inventory<'a>(
    bytes: &[u8],
    mut normative: impl Iterator<Item = &'a str>,
    f: &mut Fuel,
) -> R<()> {
    let doc = json::parse(bytes, f)?;
    let mut listed = V::new();
    for id in items(doc.root())? {
        listed.push(json::text(id)?, f)?;
    }
    for id in unique(listed.iter().copied(), f)?.iter() {
        f.step(id.len())?;
        if normative.next() != Some(*id) {
            return Err(Error::Inventory);
        }
    }
    if normative.next().is_some() {
        return Err(Error::Inventory);
    }
    Ok(())
}

fn read_rows(
    list: &Listing<'_>,
    clause_ids: &[Symbol],
    clauses: &[Clause],
    types: &Typed,
    f: &mut Fuel,
) -> R<V<Row>> {
    let mut backed = filled(clauses.len(), false, f)?;
    let mut rows = V::new();
    for &node in list.nodes.iter() {
        let required = [
            "constraint_id",
            "clause_id",
            "theory",
            "modality",
            "expression",
        ];
        let o = closed(node, &required, &[], f)?;
        let clause = types.names.index(clause_ids, o.text("clause_id")?, f)?;
        require(clauses[clause].status != Status::OutOfFragment)?;
        backed[clause] = true;
        let theory = Theory::read(o.at("theory")?)?;
        let modality = o.text("modality")?;
        require(modality == "factual" || Op::read(o.at("modality")?).is_ok())?;
        let expr = read_expr(o.at("expression")?, theory, modality, types, f)?;
        let row = Row {
            clause: ClauseId::of(clause)?,
            expr,
        };
        rows.push(row, f)?;
    }
    for (clause, backed) in clauses.iter().zip(backed.iter()) {
        use ClauseKind as K;
        let binding = matches!(
            clause.kind,
            K::Obligation | K::Permission | K::Prohibition | K::NumericLimit | K::TemporalRule
        );
        if binding && clause.status == Status::Formalized && !backed {
            return Err(Error::Inventory);
        }
    }
    Ok(rows)
}

fn read_expr(
    node: JsonRef<'_>,
    theory: Theory,
    modality: &str,
    types: &Typed,
    f: &mut Fuel,
) -> R<Expr> {
    match json::text(node.get("expr_kind").ok_or(Error::Syntax)?)? {
        "linear_ineq" => {
            let o = closed(node, &["expr_kind", "terms", "rhs"], &["strict"], f)?;
            let linear = read_linear(o, theory, types, f)?;
            match theory {
                Theory::Lra => Ok(Expr::Lra(linear)),
                Theory::Lia => Ok(Expr::Lia(linear)),
                Theory::Idl => Ok(Expr::Idl(linear)),
                _ => Err(Error::Type),
            }
        }
        "modality_atom" => {
            let required = ["expr_kind", "actor", "action", "deontic_op"];
            let o = closed(node, &required, &["guards"], f)?;
            let guards = match o.find("guards") {
                Some(node) => {
                    nonempty(node)?;
                    types.predicates(node, f)?
                }
                None => V::new(),
            };
            let atom = read_modal(o, &types.names, f)?;
            match theory {
                Theory::Euf => {}
                Theory::Deontic if atom.op.name() == modality => {}
                _ => return Err(Error::Type),
            }
            Ok(Expr::Modal { atom, guards })
        }
        "equality_atom" if theory == Theory::Euf => {
            Ok(Expr::Eq(types.predicate(node, Some("expr_kind"), f)?))
        }
        "equality_atom" => Err(Error::Type),
        _ => Err(Error::Syntax),
    }
}

/// Read the actor, the action and the operator of one norm.
pub(super) fn read_modal(o: Fields<'_>, names: &Names, f: &mut Fuel) -> R<Modal> {
    let (actor, action) = (o.text("actor")?, o.text("action")?);
    require(line(actor) && grammar::variable(action))?;
    Ok(Modal {
        actor: names.find(actor, f)?,
        action: names.find(action, f)?,
        op: Op::read(o.at("deontic_op")?)?,
    })
}

fn read_linear(o: Fields<'_>, theory: Theory, types: &Typed, f: &mut Fuel) -> R<Linear> {
    let mut terms = V::new();
    for node in nonempty(o.at("terms")?)? {
        let o = closed(node, &["var", "coeff"], &[], f)?;
        let var = types.var(o.text("var")?, f)?;
        match types.sort(var)? {
            Sort::Int | Sort::TimeDay => {}
            Sort::Real if theory == Theory::Lra => {}
            _ => return Err(Error::Type),
        }
        let coeff = types.number(o.at("coeff")?, f)?;
        if coeff.num == 0 {
            return Err(Error::Range);
        }
        terms.push((var, coeff), f)?;
    }
    let terms = unique(terms.iter().copied(), f)?;
    require(terms.is_sorted_by(|a, b| a.0 < b.0))?;
    let rhs = types.number(o.at("rhs")?, f)?;
    let unit = |x: &(Var, Fraction)| x.1.den == 1 && (x.1.num == 1 || x.1.num == -1);
    if theory == Theory::Idl
        && !(terms.iter().all(unit)
            && rhs.den == 1
            && match &*terms {
                [_] => true,
                [a, b] => a.1 != b.1,
                _ => false,
            })
    {
        return Err(Error::Type);
    }
    Ok(Linear {
        terms,
        rhs,
        strict: optional_flag(o, "strict")?,
    })
}

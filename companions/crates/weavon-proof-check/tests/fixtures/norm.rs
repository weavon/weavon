//! Small contracts with one known clash each.

use super::{Host, hex, json::Json, v};
use weavon_base::Fuel;
use weavon_proof_check::{
    R,
    arithmetic::Fraction,
    norm::{
        Branch, CaseBytes, Clash, ClauseId, ContextId, Dual, Expr, Formula, Instance, Modal, Model,
        Path, Predicate, Proof, Right, RowId, Rule, Step, Value, Var,
    },
};

pub const CONTRACT: &[u8] = b"Synthetic agreement between Buyer and Seller.\n";

/// The editable files of one case.
#[derive(Clone)]
pub struct Case {
    pub graph: Json,
    pub inventory: String,
    pub policy: Json,
    pub manifest: String,
}

impl Case {
    /// Clauses are `(id, kind)`. Every clause is formalized and becomes active in one step.
    pub fn new(
        clauses: &[(&str, &str)],
        variables: &str,
        rows: &[String],
        overrides: &str,
    ) -> Self {
        let mut ids: Vec<_> = clauses.iter().map(|x| x.0).collect();
        let clause = |(id, kind): &(&str, &str)| {
            format!(
                r#"{{"clause_id":"{id}","artifact_id":"agreement.txt","section_ref":"{id}",
                "clause_kind":"{kind}","formalization_status":"formalized"}}"#
            )
        };
        let clauses: Vec<_> = clauses.iter().map(clause).collect();
        ids.sort_unstable();
        let active = format!("[\"{}\"]", ids.join("\",\""));
        let total = ids.len();
        let graph = format!(
            r#"{{"schema":"weavon.norm_graph","schema_version":"1.0",
            "graph_id":"ng_00112233445566778899aabbccddeeff","producer":"fixture 1.0",
            "solver_version":"1.0.0","documents":[{{"artifact_id":"agreement.txt",
            "role":"main_agreement","digest_sha256":"{}","source_id":"agreement.txt",
            "effective_date":"2026-01-01","byte_size":{}}}],"defined_terms":[],
            "term_references":[],"clauses":[{}],"cross_references":[],"overrides":{overrides},
            "variables":{variables},"constraints":[{}],"findings":[],
            "coverage":{{"applicability":"applicable","population_digest_sha256":"",
            "population_source":"independent.norms","total_normative_clauses":{total},
            "formalized_clauses":{total},"partially_formalized_clauses":0,
            "out_of_fragment_clauses":0,"formalized_share":1}}}}"#,
            hex(CONTRACT),
            CONTRACT.len(),
            clauses.join(","),
            rows.join(",")
        );
        let policy = format!(
            r#"{{"contexts":[{{"id":"default","states":[
            {{"key":"initial","day":"2026-01-01","valuation":[]}},
            {{"key":"closing","day":"2026-03-01","valuation":[]}}],"targets":["closing"],
            "edges":[{{"from":"initial","to":"closing","event":"closing_due","guards":[],
            "active":{active}}}]}}]}}"#
        );
        let mut case = Self {
            graph: Json::parse(&graph),
            inventory: active,
            policy: Json::parse(&policy),
            manifest: String::new(),
        };
        case.pin();
        case
    }
    /// Pin the inventory and the documents again after an edit.
    pub fn pin(&mut self) {
        self.graph["coverage"]["population_digest_sha256"] =
            hex(self.inventory.as_bytes()).as_str().into();
        self.manifest = self.graph["documents"].write();
    }
    pub fn decode(&self, host: &mut Host, f: &mut Fuel) -> R<Instance> {
        let (graph, policy) = (self.graph.write(), self.policy.write());
        host.add(CONTRACT);
        for file in [&graph, &self.inventory, &policy, &self.manifest] {
            host.add(file.as_bytes());
        }
        let raw = CaseBytes {
            graph: graph.as_bytes(),
            inventory: self.inventory.as_bytes(),
            policy: policy.as_bytes(),
            manifest: self.manifest.as_bytes(),
            generation: 7,
        };
        Instance::decode(raw, host, f)
    }
}

pub fn row(id: &str, clause: &str, theory: &str, modality: &str, expression: &str) -> String {
    format!(
        r#"{{"constraint_id":"{id}","clause_id":"{clause}","theory":"{theory}",
        "modality":"{modality}","expression":{expression}}}"#
    )
}
/// `terms <= rhs`. A number is `p` or `p/q`.
pub fn leq(terms: &[(&str, &str)], rhs: &str) -> String {
    let number = |s: &str| {
        let (num, den) = s.split_once('/').unwrap_or((s, "1"));
        format!(r#"{{"num":"{num}","den":"{den}"}}"#)
    };
    let term = |x: &(&str, &str)| format!(r#"{{"var":"{}","coeff":{}}}"#, x.0, number(x.1));
    let terms: Vec<_> = terms.iter().map(term).collect();
    format!(
        r#"{{"expr_kind":"linear_ineq","terms":[{}],"rhs":{},"strict":false}}"#,
        terms.join(","),
        number(rhs)
    )
}
/// A norm on the seller's shipment. Each guard is one complete predicate.
pub fn norm(id: &str, clause: &str, op: &str, guards: &[&str]) -> String {
    let guards = match guards {
        [] => String::new(),
        all => format!(r#","guards":[{}]"#, all.join(",")),
    };
    let expression = format!(
        r#"{{"expr_kind":"modality_atom","actor":"Seller","action":"ship",
        "deontic_op":"{op}"{guards}}}"#
    );
    row(id, clause, "deontic_modality", op, &expression)
}

pub fn whole(n: i128) -> Fraction {
    Fraction::integer(n)
}
fn dual(multipliers: &[i128], rhs: i128) -> Dual {
    Dual {
        multipliers: v(multipliers.iter().map(|&n| whole(n))),
        rhs: whole(rhs),
        strict: false,
    }
}
pub fn model(values: &[Value]) -> Model {
    let values = values.iter().enumerate();
    Model {
        values: v(values.map(|(at, &x)| (Var(at as u32), x))),
    }
}
pub fn numbers(values: &[i128]) -> Model {
    let values: Vec<_> = values.iter().map(|&n| Value::Number(whole(n))).collect();
    model(&values)
}

/// Fill the fields that every fixture shares. Core clauses and rows have equal indices.
pub fn clash(
    clauses: &[u32],
    rows: &[u32],
    columns: u32,
    proof: Proof,
    clause_drops: Vec<Model>,
    row_drops: Vec<Model>,
) -> Clash {
    let clauses = || clauses.iter().map(|&x| ClauseId(x));
    let rows = || rows.iter().map(|&x| RowId(x));
    Clash {
        context: ContextId(0),
        path: Path { edges: v([0]) },
        clauses: v(clauses()),
        rows: v(rows()),
        columns: v((0..columns).map(Var)),
        proof,
        clause_drops: v(clauses().zip(clause_drops)),
        row_drops: v(rows().zip(row_drops)),
    }
}

/// `buyer >= 60`, `tax >= 50` and `buyer + tax <= 100`.
pub fn escrow() -> (Case, Clash) {
    let case = Case::new(
        &[
            ("cl_1_buyer", "obligation"),
            ("cl_2_tax", "obligation"),
            ("cl_3_cap", "numeric_limit"),
        ],
        r#"[{"name":"buyer","var_type":"Real"},{"name":"tax","var_type":"Real"}]"#,
        &[
            row(
                "c_1",
                "cl_1_buyer",
                "QF_LRA",
                "obligatory",
                &leq(&[("buyer", "-1")], "-60"),
            ),
            row(
                "c_2",
                "cl_2_tax",
                "QF_LRA",
                "obligatory",
                &leq(&[("tax", "-1")], "-50"),
            ),
            row(
                "c_3",
                "cl_3_cap",
                "QF_LRA",
                "prohibited",
                &leq(&[("buyer", "1"), ("tax", "1")], "100"),
            ),
        ],
        "[]",
    );
    let drops = vec![numbers(&[50, 50]), numbers(&[60, 40]), numbers(&[60, 50])];
    let proof = Proof::Farkas(dual(&[1, 1, 1], -10));
    (case, clash(&[0, 1, 2], &[0, 1, 2], 2, proof, drops, vec![]))
}

/// `2n <= 1` and `2n >= 1` have a rational solution and no integer one.
pub fn half() -> (Case, Clash) {
    let case = Case::new(
        &[
            ("cl_1_high", "numeric_limit"),
            ("cl_2_low", "numeric_limit"),
        ],
        r#"[{"name":"n","var_type":"Int"}]"#,
        &[
            row(
                "c_1",
                "cl_1_high",
                "QF_LIA",
                "obligatory",
                &leq(&[("n", "2")], "1"),
            ),
            row(
                "c_2",
                "cl_2_low",
                "QF_LIA",
                "obligatory",
                &leq(&[("n", "-2")], "-1"),
            ),
        ],
        "[]",
    );
    let postorder = v([
        Branch::Leaf(dual(&[0, 1, 2], -1)),
        Branch::Leaf(dual(&[1, 0, 2], -1)),
        Branch::Split {
            var: Var(0),
            bound: 0,
            left: 0,
            right: 1,
        },
    ]);
    let drops = || vec![numbers(&[1]), numbers(&[0])];
    let proof = Proof::Split { postorder };
    (case, clash(&[0, 1], &[0, 1], 1, proof, drops(), drops()))
}

/// A ban and a permission that a VIP order unlocks.
pub fn unlocked() -> (Case, Clash) {
    let vip = r#"{"lhs":"vip","rhs_literal":"true","negated":false}"#;
    let fact = vip.replace('{', r#"{"expr_kind":"equality_atom","#);
    let case = Case::new(
        &[
            ("cl_1_ban", "prohibition"),
            ("cl_2_grant", "permission"),
            ("cl_3_vip", "condition"),
        ],
        r#"[{"name":"vip","var_type":"Bool"}]"#,
        &[
            norm("c_1", "cl_1_ban", "prohibited", &[]),
            norm("c_2", "cl_2_grant", "permitted", &[vip]),
            row("c_3", "cl_3_vip", "QF_EUF", "factual", &fact),
        ],
        "[]",
    );
    let proof = unlock(&case);
    let drop = |vip| model(&[Value::Bool(vip)]);
    let drops = vec![drop(true), drop(true), drop(false)];
    (case, clash(&[0, 1, 2], &[0, 1, 2], 0, proof, drops, vec![]))
}

/// Unlock row 1 with the fact in row 2, then let the ban in row 0 refuse it.
pub fn unlock(case: &Case) -> Proof {
    let instance = case
        .decode(&mut Host::default(), &mut super::fuel())
        .unwrap();
    let vip = Predicate {
        lhs: Var(0),
        rhs: Right::Literal(Value::Bool(true)),
        negated: false,
    };
    let (ban, grant) = (atom(&instance, 0), atom(&instance, 1));
    Proof::Derive(v([
        step(Rule::Axiom(RowId(2)), &[], Formula::Eq(vip)),
        step(
            Rule::Axiom(RowId(1)),
            &[],
            Formula::Guarded(grant, v([vip])),
        ),
        step(Rule::ModusPonens, &[0, 1], Formula::Modal(grant)),
        step(Rule::Axiom(RowId(0)), &[], Formula::Modal(ban)),
        step(Rule::PermissionBan, &[2, 3], Formula::False),
    ]))
}

/// The norm in one row. Its symbols belong to this instance only.
pub fn atom(instance: &Instance, row: usize) -> Modal {
    match instance.rows()[row].expr {
        Expr::Modal { atom, .. } => atom,
        _ => panic!("row {row} is not a norm"),
    }
}
pub fn step(rule: Rule, earlier: &[u32], conclusion: Formula) -> Step {
    Step {
        rule,
        earlier: v(earlier.iter().copied()),
        conclusion,
    }
}

/// One override between two clauses.
pub fn overriding(kind: &str, source: &str, target: &str) -> Json {
    Json::parse(&format!(
        r#"[{{"override_id":"ovr_1","source_clause_id":"{source}",
        "target_clause_ids":["{target}"],"override_kind":"{kind}"}}]"#
    ))
}

/// The examples of RFC 10 with short documents in place of the missing ones.
pub fn examples() -> Vec<Case> {
    let lines = include_str!("../data/norm.jsonl").lines();
    let example = |line: &str| {
        let mut case = escrow().0;
        case.graph = Json::parse(line);
        for document in case.graph["documents"].list() {
            document["digest_sha256"] = hex(CONTRACT).as_str().into();
            document["byte_size"] = (CONTRACT.len() as i64).into();
        }
        case.graph["findings"]
            .list()
            .retain(|x| x["kind"].text() != "norm_clash");
        let clauses = case.graph["clauses"].list().iter();
        let normative = clauses.filter(|x| x["clause_kind"].text() != "structural_non_normative");
        let mut ids: Vec<_> = normative.map(|x| x["clause_id"].text()).collect();
        ids.sort_unstable();
        case.inventory = Json::List(ids.into_iter().map(Json::from).collect()).write();
        case.policy["contexts"][0]["edges"][0]["active"] = Json::List(vec![]);
        case.policy["contexts"][0]["states"][1]["day"] = "2027-03-01".into();
        case.pin();
        case
    };
    lines.map(example).collect()
}

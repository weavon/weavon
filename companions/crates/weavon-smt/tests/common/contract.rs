use crate::common::*;
use weavon_base::hash::Sha256;
use weavon_smt::proof_bridge::*;
pub const BAN: &str = "prohibited";
pub const DUTY: &str = "obligatory";

#[derive(Default)]
pub struct Contract {
    documents: Vec<[&'static str; 3]>,
    chain: String,
    clauses: Vec<[String; 4]>,
    variables: Vec<String>,
    rows: Vec<String>,
    pub overrides: String,
    pub terms: String,
    pub references: String,
    windows: Vec<String>,
    pub ends: Vec<String>,
}
impl Contract {
    pub fn new() -> Self {
        Self {
            documents: vec![["base", "main_agreement", "2026-01-01"]],
            ends: vec![String::new()],
            ..Self::default()
        }
    }
    pub fn var(mut self, name: &str, sort: &str) -> Self {
        let domain = match sort {
            "Enum" => r#","enum_values":["Open","Shut"],"enum_domain_id":"door""#,
            _ => "",
        };
        self.variables.push(format!(
            r#"{{"name":"{name}","var_type":"{sort}"{domain}}}"#
        ));
        self
    }
    pub fn row(
        mut self,
        clause: &str,
        kind: &str,
        theory: &str,
        modality: &str,
        body: &str,
    ) -> Self {
        if !self.clauses.iter().any(|c| c[0] == clause) {
            self.clauses
                .push([clause, kind, "base", clause].map(String::from));
        }
        self.rows.push(format!(
            r#"{{"constraint_id":"r{}","clause_id":"{clause}","theory":"{theory}","modality":"{modality}","expression":{{{body}}}}}"#,
            self.rows.len()
        ));
        self
    }
    pub fn limit(self, clause: &str, terms: &[(&str, i32)], rhs: i32, strict: bool) -> Self {
        let terms: Vec<_> = terms
            .iter()
            .map(|(v, a)| format!(r#"{{"var":"{v}","coeff":{{"num":"{a}","den":"1"}}}}"#))
            .collect();
        let body = format!(
            r#""expr_kind":"linear_ineq","terms":[{}],"rhs":{{"num":"{rhs}","den":"1"}},"strict":{strict}"#,
            terms.join(",")
        );
        self.row(clause, "numeric_limit", "QF_LIA", "factual", &body)
    }
    pub fn norm(self, clause: &str, op: &str, guard: &str) -> Self {
        let kind = match op {
            DUTY => "obligation",
            BAN => "prohibition",
            _ => "permission",
        };
        let guards = match guard {
            "" => String::new(),
            _ => format!(r#","guards":[{{{guard}}}]"#),
        };
        let body = format!(
            r#""expr_kind":"modality_atom","actor":"Buyer","action":"notify","deontic_op":"{op}"{guards}"#
        );
        self.row(clause, kind, "deontic_modality", op, &body)
    }
    pub fn fact(self, clause: &str, atom: &str) -> Self {
        let body = format!(r#""expr_kind":"equality_atom",{atom}"#);
        self.row(clause, "condition", "QF_EUF", "factual", &body)
    }
    pub fn on(self, row: usize, day: u8) -> Self {
        self.window(row, day, day)
    }
    pub fn window(mut self, row: usize, first: u8, last: u8) -> Self {
        let choices = (first..=last)
            .map(|day| format!(r#""d{day}""#))
            .collect::<Vec<_>>()
            .join(",");
        self.windows.push(format!(
            r#"{{"row":"r{row}","first_day":"2026-12-0{first}","last_day":"2026-12-0{last}","choices":[{choices}]}}"#
        ));
        self
    }
    pub fn amended(mut self) -> Self {
        self.documents.push(["amend", "amendment", "2026-06-01"]);
        self.chain = r#""amendment_chain":{"base_artifact_id":"base","steps":[{"sequence":1,"amendment_artifact_id":"amend","effective_date":"2026-06-01","supersedes_artifact_ids":["base"]}]},"#.into();
        for clause in &mut self.clauses {
            clause[3] = "5.1".into();
        }
        self.clauses.last_mut().unwrap()[2] = "amend".into();
        self
    }
    pub fn room(&self) -> Room {
        let quoted = |ids: Vec<&String>| {
            let ids: Vec<_> = ids.iter().map(|x| format!("\"{x}\"")).collect();
            ids.join(",")
        };
        let mut ids: Vec<_> = self.clauses.iter().map(|c| &c[0]).collect();
        ids.sort();
        let active = quoted(ids);
        let inventory = format!("[{active}]");
        let documents: Vec<_> = self
            .documents
            .iter()
            .map(|[id, role, date]| {
                let (digest, size) = (Sha256::digest(id.as_bytes()), id.len());
                format!(r#"{{"artifact_id":"{id}","role":"{role}","source_id":"{id}","effective_date":"{date}","digest_sha256":"{digest}","byte_size":{size}}}"#)
            })
            .collect();
        let manifest = canonical(&format!("[{}]", documents.join(",")));
        let clauses: Vec<_> = self
            .clauses
            .iter()
            .map(|[id, kind, document, section]| format!(r#"{{"clause_id":"{id}","artifact_id":"{document}","section_ref":"{section}","clause_kind":"{kind}","formalization_status":"formalized"}}"#))
            .collect();
        let clauses = format!("[{}]", clauses.join(","));
        let source = "independent_norm_inventory_v1";
        let covered = coverage(
            clauses.as_bytes(),
            inventory.as_bytes(),
            source,
            &mut fuel(),
        )
        .unwrap();
        let graph = canonical(&format!(
            r#"{{"schema":"weavon.norm_graph","schema_version":"1.0","graph_id":"ng_00000000000000ff","producer":"weavon-smt","solver_version":"0.4.0","documents":{manifest},{}"defined_terms":[{}],"term_references":[{}],"cross_references":[],"overrides":[{}],"clauses":{clauses},"variables":[{}],"constraints":[{}],"findings":[],"coverage":{}}}"#,
            self.chain,
            self.terms,
            self.references,
            self.overrides,
            self.variables.join(","),
            self.rows.join(","),
            std::str::from_utf8(&covered).unwrap()
        ));
        let (mut states, mut edges, mut targets) = (String::new(), vec![], vec![]);
        for (i, facts) in self.ends.iter().enumerate() {
            states += &format!(r#",{{"key":"end{i}","day":"2026-11-30","valuation":[{facts}]}}"#);
            edges.push(format!(r#"{{"from":"initial","to":"end{i}","event":"event{i}","guards":[],"active":[{active}]}}"#));
            targets.push(format!("\"end{i}\""));
        }
        let policy = canonical(&format!(
            r#"{{"contexts":[{{"id":"default","states":[{{"key":"initial","day":"2026-11-30","valuation":[]}}{states}],"edges":[{}],"targets":[{}],"windows":[{}]}}]}}"#,
            edges.join(","),
            targets.join(","),
            self.windows.join(",")
        ));
        let sources = self.documents.iter().map(|d| d[0].to_string()).collect();
        Room {
            graph,
            inventory,
            manifest,
            policy,
            sources,
        }
    }
}
pub fn pair() -> Contract {
    Contract::new()
        .var("x", "Int")
        .limit("cl_a", &[("x", 1)], 0, false)
        .limit("cl_b", &[("x", -1)], -1, false)
}

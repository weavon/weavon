use weavon_base::{
    BoundedBuf, Fuel,
    hash::{Digest32, Sha256},
    json::JsonValue,
};
use weavon_smt::{Analysis, Answer, analyze, proof_bridge::*};
pub const BYTES: usize = 268_435_456;
pub const STEPS: usize = 200_000_000;
pub fn fuel() -> Fuel {
    Fuel::new(BYTES, STEPS, 96)
}
pub fn canonical(s: &str) -> String {
    let f = &mut fuel();
    JsonValue::parse(s, f).unwrap().canonical(f).unwrap()
}
pub struct Room {
    pub graph: String,
    pub inventory: String,
    pub manifest: String,
    pub policy: String,
    pub sources: Vec<String>,
}
impl Pins for Room {
    fn load(&mut self, role: &str, id: &str, _: Digest32, f: &mut Fuel) -> R<BoundedBuf> {
        let bytes = match role {
            "contract_source" => self
                .sources
                .iter()
                .find(|s| s.as_str() == id)
                .ok_or(Error::Unbound)?,
            "policy" => &self.policy,
            "manifest" => &self.manifest,
            "inventory" => &self.inventory,
            "norm_graph" => &self.graph,
            _ => return Err(Error::Unbound),
        };
        let mut b = BoundedBuf::new();
        b.extend_from_slice(bytes.as_bytes(), f)?;
        Ok(b)
    }
    fn observe(&mut self, _: &str, _: Digest32, _: &mut Fuel) -> R<BoundedBuf> {
        Err(Error::Unbound)
    }
}
impl Room {
    pub fn decode(&self, f: &mut Fuel) -> R<Instance> {
        let mut pins = Room {
            graph: self.graph.clone(),
            inventory: self.inventory.clone(),
            manifest: self.manifest.clone(),
            policy: self.policy.clone(),
            sources: self.sources.clone(),
        };
        Instance::decode(
            CaseBytes {
                graph: self.graph.as_bytes(),
                inventory: self.inventory.as_bytes(),
                manifest: self.manifest.as_bytes(),
                policy: self.policy.as_bytes(),
                generation: 1,
            },
            &mut pins,
            f,
        )
    }
    pub fn run(&mut self, f: &mut Fuel) -> Analysis {
        let case = self.decode(f).unwrap();
        let out = analyze(&case, f).unwrap();
        for a in out.answers.iter() {
            match a {
                Answer::Clash { bundle, .. } => {
                    weavon_proof_check::norm::replay(&case, bundle, self, f).unwrap()
                }
                Answer::Sat {
                    context,
                    path,
                    model,
                } => {
                    let ctx = &case.contexts()[context.0 as usize];
                    let keep = &ctx.edges[*path.edges.last().unwrap() as usize].active;
                    check_model(&case, *context, path, keep, model, f).unwrap();
                }
                _ => {}
            }
        }
        out
    }
}
pub fn snapshot(name: &str, analysis: &Analysis) -> String {
    fn text(bytes: Option<&[u8]>) -> &str {
        std::str::from_utf8(bytes.unwrap_or(b"null")).unwrap()
    }
    let graph = std::str::from_utf8(analysis.graph.as_ref().unwrap()).unwrap();
    let (cert, drops) = match &analysis.answers[0] {
        Answer::Clash { bundle, .. } => (
            bundle.certificate.as_deref(),
            Some(&bundle.deletion_inputs[..]),
        ),
        _ => (None, None),
    };
    format!(
        r#"{{"certificate":{},"deletion_inputs":{},"graph":{graph},"name":"{name}"}}"#,
        text(cert),
        text(drops)
    )
}

fn variable(name: &str, t: &str) -> String {
    format!(r#"{{"name":"{name}","var_type":"{t}"}}"#)
}
fn linear(id: &str, theory: &str, terms: &[(&str, i32)], b: i32, strict: bool) -> String {
    let ts = terms
        .iter()
        .map(|(v, a)| format!(r#"{{"var":"{v}","coeff":{{"num":"{a}","den":"1"}}}}"#))
        .collect::<Vec<_>>()
        .join(",");
    format!(
        r#"{{"constraint_id":"c_{id}","clause_id":"cl_{id}","modality":"factual","theory":"QF_{theory}","expression":{{"expr_kind":"linear_ineq","terms":[{ts}],"rhs":{{"num":"{b}","den":"1"}},"strict":{strict}}}}}"#
    )
}
fn modal(id: &str, op: &str, guards: &str) -> String {
    format!(
        r#"{{"constraint_id":"c_{id}","clause_id":"cl_{id}","theory":"deontic_modality","modality":"{op}","expression":{{"expr_kind":"modality_atom","actor":"Buyer","action":"notify","deontic_op":"{op}"{guards}}}}}"#
    )
}
fn eq(id: &str, lhs: &str, rhs: &str) -> String {
    format!(
        r#"{{"constraint_id":"c_{id}","clause_id":"cl_{id}","theory":"QF_EUF","modality":"factual","expression":{{"expr_kind":"equality_atom","lhs":"{lhs}",{rhs},"negated":false}}}}"#
    )
}
pub const VALID: &[&str] = &[
    "escrow",
    "integer",
    "nested",
    "strict",
    "day",
    "real",
    "duty",
    "permission",
    "guard",
    "override",
    "subject",
    "amendment",
    "december",
    "january",
    "unreachable",
    "empty",
];
pub fn room(name: &str) -> Room {
    let mut docs = vec![("base", "main_agreement", "2026-01-01")];
    let mut vars = vec![];
    let mut rows = vec![];
    let mut extra = "";
    let mut defs = "";
    let mut refs = "";
    let mut ov = "";
    let mut opaque = false;
    let mut windows = String::new();
    let mut active = Vec::new();
    let mut clauses = Vec::new();
    let mut inventory = Vec::new();
    let mut add = |id: &str, kind: &str, row: String| {
        let art = if name == "amendment" && id == "b" {
            "amend"
        } else {
            "base"
        };
        let retro = if art == "amend" {
            r#","retroactive_date":"2026-11-01""#
        } else {
            ""
        };
        clauses.push(format!(r#"{{"clause_id":"cl_{id}","artifact_id":"{art}","section_ref":"{id}","clause_kind":"{kind}","formalization_status":"formalized"{retro}}}"#));
        active.push(format!(r#""cl_{id}""#));
        inventory.push(format!(r#""cl_{id}""#));
        rows.push(row);
    };
    match name {
        "escrow" => {
            vars.extend([
                variable("buyer", "Real"),
                variable("tax", "Real"),
                variable("audit", "Bool"),
                variable("q4", "Bool"),
            ]);
            add(
                "a",
                "numeric_limit",
                linear("a", "LRA", &[("buyer", -1)], -60, false),
            );
            add(
                "b",
                "numeric_limit",
                linear("b", "LRA", &[("tax", -1)], -50, false),
            );
            add(
                "c",
                "numeric_limit",
                linear("c", "LRA", &[("buyer", 1), ("tax", 1)], 100, false),
            );
            opaque = true;
        }
        "integer" | "real" | "strict" | "day" | "nested" => {
            let (sort, theory) = match name {
                "real" | "strict" => ("Real", "LRA"),
                "day" => ("TimeDay", "IDL"),
                _ => ("Int", "LIA"),
            };
            vars.push(variable("x", sort));
            let a = if name == "day" { 1 } else { 2 };
            if name == "nested" {
                vars.push(variable("y", sort));
                add(
                    "a",
                    "numeric_limit",
                    linear("a", theory, &[("x", -4)], -1, false),
                );
                add(
                    "b",
                    "numeric_limit",
                    linear("b", theory, &[("y", -4)], -1, false),
                );
                add(
                    "c",
                    "numeric_limit",
                    linear("c", theory, &[("x", 2), ("y", 2)], 3, false),
                );
            } else {
                add(
                    "a",
                    "numeric_limit",
                    linear("a", theory, &[("x", a)], 1, name == "strict"),
                );
                add(
                    "b",
                    "numeric_limit",
                    linear(
                        "b",
                        theory,
                        &[("x", -a)],
                        if name == "day" { -2 } else { -1 },
                        false,
                    ),
                );
            }
        }
        "empty" => {}
        _ => {
            let p = name == "permission";
            let guards = if name == "guard" {
                for x in ["x", "y"] {
                    vars.push(format!(r#"{{"name":"{x}","var_type":"Enum","enum_values":["Open","Shut"],"enum_domain_id":"door"}}"#));
                }
                add("c", "condition", eq("c", "y", r#""rhs_var":"x""#));
                add("d", "condition", eq("d", "y", r#""rhs_literal":"Open""#));
                r#","guards":[{"lhs":"x","rhs_literal":"Open","negated":false}]"#
            } else {
                ""
            };
            let op = if p { "permitted" } else { "obligatory" };
            add(
                "a",
                if p { "permission" } else { "obligation" },
                modal("a", op, guards),
            );
            add("b", "prohibition", modal("b", "prohibited", ""));
            if matches!(name, "override" | "subject" | "amendment") {
                ov = if name == "subject" {
                    r#"{"override_id":"ovr_1","override_kind":"subject_to","source_clause_id":"cl_a","target_clause_ids":["cl_b"]}"#
                } else {
                    r#"{"override_id":"ovr_1","override_kind":"notwithstanding","source_clause_id":"cl_b","target_clause_ids":["cl_a"]}"#
                };
            }
            if name == "unreachable" {
                vars.push(variable("audit", "Bool"));
            }
            if matches!(name, "december" | "january") {
                let (count, end) = if name == "december" {
                    (30, "2026-12-30")
                } else {
                    (32, "2027-01-01")
                };
                for i in 1..=32 {
                    vars.push(variable(&format!("day{i}"), "Bool"));
                }
                let choices = |n| {
                    (1..=n)
                        .map(|i| format!(r#""day{i}""#))
                        .collect::<Vec<_>>()
                        .join(",")
                };
                windows = format!(
                    r#"{{"row":"c_a","first_day":"2026-12-01","last_day":"{end}","choices":[{}]}},{{"row":"c_b","first_day":"2026-12-01","last_day":"2026-12-31","choices":[{}]}}"#,
                    choices(count),
                    choices(31)
                );
            }
            if name == "amendment" {
                docs.extend([
                    ("exhibit", "exhibit", "2026-01-01"),
                    ("peer", "main_agreement", "2026-01-01"),
                    ("amend", "amendment", "2027-01-01"),
                ]);
                extra = r#""amendment_chain":{"base_artifact_id":"base","steps":[{"sequence":1,"amendment_artifact_id":"amend","effective_date":"2027-01-01","supersedes_artifact_ids":["base"]}]},"#;
                defs = r#"{"term_id":"term_a","canonical_term":"Café Straße","scope_kind":"document_wide","scope_node_id":"doc:base","definition_clause_id":"cl_base"},{"term_id":"term_b","canonical_term":"CAFÉ STRASSE","scope_kind":"exhibit_scoped","scope_node_id":"exh:B","definition_clause_id":"cl_exhibit"},{"term_id":"term_peer","canonical_term":"Café Straße","scope_kind":"document_wide","scope_node_id":"doc:peer","definition_clause_id":"cl_peer"}"#;
                refs = r#"{"ref_id":"tref_b","clause_id":"cl_use","surface_text":" Cafe\u0301 STRASSE ","resolved_term_id":"term_b"},{"ref_id":"tref_amend","clause_id":"cl_b","surface_text":"Café Straße","resolved_term_id":"term_a"}"#;
                for (id, art) in [
                    ("base", "base"),
                    ("exhibit", "exhibit"),
                    ("peer", "peer"),
                    ("use", "exhibit"),
                ] {
                    inventory.push(format!(r#""cl_{id}""#));
                    clauses.push(format!(r#"{{"clause_id":"cl_{id}","artifact_id":"{art}","section_ref":"{id}","clause_kind":"definition","formalization_status":"formalized"}}"#));
                }
                opaque = true;
            }
        }
    }
    if name == "amendment" {
        inventory.push(r#""cl_open""#.into());
        clauses.push(r#"{"clause_id":"cl_open","artifact_id":"peer","section_ref":"9","clause_kind":"condition","formalization_status":"out_of_fragment","out_of_fragment_reason":"open_textured_standard"}"#.into());
    }
    if opaque {
        for (id, status) in [
            ("opaque", "out_of_fragment"),
            ("partial", "partially_formalized"),
        ] {
            inventory.push(format!(r#""cl_{id}""#));
            clauses.push(format!(r#"{{"clause_id":"cl_{id}","artifact_id":"base","section_ref":"{id}","clause_kind":"condition","formalization_status":"{status}","out_of_fragment_reason":"ambiguous_syntax"}}"#));
        }
    }
    if name == "empty" {
        clauses.push(r#"{"clause_id":"cl_title","artifact_id":"base","section_ref":"Title","clause_kind":"structural_non_normative","formalization_status":"out_of_fragment","out_of_fragment_reason":"non_normative_structure"}"#.into());
    }
    inventory.sort();
    let inventory = format!("[{}]", inventory.join(","));
    let sources = docs.iter().map(|(a, _, _)| a.to_string()).collect();
    let manifest=canonical(&format!("[{}]",docs.iter().map(|(a,r,d)|format!(r#"{{"artifact_id":"{a}","role":"{r}","source_id":"{a}","effective_date":"{d}","digest_sha256":"{}","byte_size":{}}}"#,Sha256::digest(a.as_bytes()),a.len())).collect::<Vec<_>>().join(",")));
    let cs = format!("[{}]", clauses.join(","));
    let cov = coverage(
        cs.as_bytes(),
        inventory.as_bytes(),
        "independent_norm_inventory_v1",
        &mut fuel(),
    )
    .unwrap();
    let graph = canonical(&format!(
        r#"{{"schema":"weavon.norm_graph","schema_version":"1.0","graph_id":"ng_{:016x}","producer":"weavon-smt","solver_version":"0.4.0","documents":{manifest},{extra}"defined_terms":[{defs}],"term_references":[{refs}],"cross_references":[],"overrides":[{ov}],"clauses":{cs},"variables":[{}],"constraints":[{}],"findings":[],"coverage":{}}}"#,
        VALID.iter().position(|&x| x == name).unwrap(),
        vars.join(","),
        rows.join(","),
        std::str::from_utf8(&cov).unwrap()
    ));
    let (states, edges) = if name == "escrow" {
        (r#"{"key":"initial","day":"2026-10-01","valuation":[]},{"key":"funded","day":"2026-10-01","valuation":[]},{"key":"audit","day":"2026-11-30","valuation":[{"var":"audit","bool_val":true}]},{"key":"close","day":"2026-12-01","valuation":[{"var":"q4","bool_val":true},{"var":"audit","bool_val":true}]}"#.into(),
    r#"{"from":"initial","to":"funded","event":"deposit","guards":[],"active":["cl_c"]},{"from":"funded","to":"audit","event":"tax_audit","guards":[{"lhs":"audit","rhs_literal":"true","negated":false}],"active":["cl_b","cl_c"]},{"from":"audit","to":"close","event":"q4","guards":[{"lhs":"q4","rhs_literal":"true","negated":false},{"lhs":"audit","rhs_literal":"true","negated":false}],"active":["cl_a","cl_b","cl_c"]}"#.into())
    } else {
        let (vals, guards) = if name == "unreachable" {
            (
                r#"{"var":"audit","bool_val":false}"#,
                r#"{"lhs":"audit","rhs_literal":"true","negated":false}"#,
            )
        } else {
            ("", "")
        };
        (
            format!(
                r#"{{"key":"initial","day":"2026-11-30","valuation":[]}},{{"key":"close","day":"2026-11-30","valuation":[{vals}]}}"#
            ),
            format!(
                r#"{{"from":"initial","to":"close","event":"trigger","guards":[{guards}],"active":[{}]}}"#,
                active.join(",")
            ),
        )
    };
    let policy = canonical(&format!(
        r#"{{"contexts":[{{"id":"default","states":[{states}],"edges":[{edges}],"targets":["close"],"windows":[{windows}]}}]}}"#
    ));
    Room {
        graph,
        manifest,
        policy,
        sources,
        inventory,
    }
}

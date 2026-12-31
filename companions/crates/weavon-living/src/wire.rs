use crate::*;
use weavon_base::json::{JsonError, JsonValue};

pub const CHECKER_VERSION: &str = "1.0.0";

pub(crate) fn hash(bytes: &[u8], f: &mut Fuel) -> Result<Digest32> {
    f.step(bytes.len())?;
    Ok(Sha256::digest(bytes))
}
pub(crate) fn canon(text: &str, f: &mut Fuel) -> Result<String> {
    JsonValue::parse(text, f)
        .and_then(|doc| doc.canonical(f))
        .map_err(|e| match e {
            JsonError::Budget(b) => Error::Budget(b),
            _ => Error::Invalid,
        })
}
fn array(items: impl IntoIterator<Item = String>) -> String {
    let mut result = String::from("[");
    for (i, v) in items.into_iter().enumerate() {
        if i > 0 {
            result.push(',')
        }
        result.push_str(&v)
    }
    result.push(']');
    result
}
pub(crate) fn names<'a>(items: impl IntoIterator<Item = &'a String>) -> String {
    array(items.into_iter().map(|id| format!(r#""{id}""#)))
}
pub(crate) fn reads(s: &Snapshot, metadata: &str, f: &mut Fuel) -> Result<String> {
    f.reserve(s.present().len() * 1024 + metadata.len())?;
    let mut revisions = Vec::new();
    for id in s.present() {
        let r = s.revision(id)?;
        let fp = r
            .fingerprint
            .map_or_else(String::new, |d| format!(r#","fingerprint":"{d}""#));
        revisions.push(format!(r#"{{"source_id":"{id}","digest":"{}","analysis":{{"segmentation_version":"{}"{fp}}}}}"#,r.digest,r.segmentation_version));
    }
    canon(
        &format!(
            r#"{{"revisions":{},"absent":{},"project_id":"{}",{metadata}}}"#,
            array(revisions),
            names(s.absent()),
            s.project_id()
        ),
        f,
    )
}
pub(crate) fn snapshot(s: &Snapshot, reads: &str, f: &mut Fuel) -> Result<Digest32> {
    hash(
        format!(r#"["{}",{},{reads}]"#, s.revision_id(), s.generation()).as_bytes(),
        f,
    )
}
fn stage_rows(stages: &[Stage]) -> String {
    array(stages.iter().map(|r|format!(r#"{{"after_sha256":"{}","before_sha256":"{}","receipt_sha256":"{}","source_id":"{}"}}"#,r.after,r.before,r.receipt,r.source_id)))
}
pub(crate) fn binding(a: &Attempt<'_>, stages: &[Stage], f: &mut Fuel) -> Result<Digest32> {
    hash(
        format!(
            r#"["{}","{}","{}","{}",{}]"#,
            a.base.snapshot().project_id(),
            a.base.digest(),
            a.gate.name(),
            a.plan_digest,
            stage_rows(stages)
        )
        .as_bytes(),
        f,
    )
}

pub(crate) fn value(v: &Value) -> String {
    match v {
        Value::Number(x) => format!(r#""{x}""#),
        Value::Unavailable => "null".into(),
        Value::Claim {
            text,
            direction,
            claims_significance,
        } => format!(
            r#"{{"claims_significance":{claims_significance},"direction":"{}","text_sha256":"{}"}}"#,
            direction.name(),
            Sha256::digest(text.as_bytes())
        ),
        Value::Citation {
            text,
            edition,
            support,
        } => format!(
            r#"{{"edition_sha256":"{edition}","support_sha256":"{support}","text_sha256":"{}"}}"#,
            Sha256::digest(text.as_bytes())
        ),
        Value::Test(t) => format!(
            r#"{{"ci_high":"{}","ci_low":"{}","direction":"{}","p":{{"den":"{}","num":"{}"}},"significant":{}}}"#,
            t.ci_high,
            t.ci_low,
            t.direction.name(),
            t.den,
            t.num,
            t.significant
        ),
    }
}

pub(crate) fn bind(
    s: &Snapshot,
    inv: &Inventory,
    number_graph: &str,
    f: &mut Fuel,
) -> Result<ReadSet> {
    let mut inventory = Vec::new();
    for (id, n) in &inv.nodes {
        if matches!(n.value, Value::Claim { .. } | Value::Citation { .. }) {
            inventory.push(format!(
                r#"{{"node_id":"{id}","locator":"{}","before_sha256":"{}"}}"#,
                n.site.locator,
                hash(value(&n.value).as_bytes(), f)?
            ));
        }
    }
    let ids = names(
        inv.nodes
            .iter()
            .filter(|(_, v)| !v.site.kind.root())
            .map(|(id, _)| id),
    );
    let derivations = array(
        inv.derivations
            .iter()
            .map(|(a, b)| format!(r#"{{"source_id":"{a}","derived_id":"{b}"}}"#)),
    );
    s.bind(format!(r#""number_graph_sha256":"{}","dependent_ids":{ids},"derivations":{derivations},"text_inventory":{}"#,hash(number_graph.as_bytes(),f)?,array(inventory)),f)
}

pub(crate) struct Body {
    pub nodes: String,
    pub edges: String,
    pub alerts: String,
    pub reviews: String,
    pub confirmations: Vec<Decision>,
}
impl Body {
    pub fn new(
        eval: &Evaluation,
        dependencies: &[Edge],
        s: Digest32,
        pairs: &history::Pairs,
        f: &mut Fuel,
    ) -> Result<Self> {
        let mut rows = BTreeMap::new();
        for (id, n) in &eval.before {
            let site = &n.site;
            let mut extra = if site.kind.numeric() {
                format!(
                    r#","unit_id":"{}","scale_pow10":{}"#,
                    site.unit_id, site.scale
                )
            } else {
                String::new()
            };
            match site.kind {
                Kind::PptxChartPoint { series, point } => {
                    extra.push_str(&format!(r#","series":{series},"point":{point}"#))
                }
                Kind::StatisticalAssertion => extra.push_str(r#","test":"paired_sign_95""#),
                _ => {}
            }
            rows.insert(id,canon(&format!(r#"{{"id":"{id}","kind":"{}","locator":"{}","before":{},"after":{}{extra}}}"#,
                site.kind.wire(),site.locator.replace('"',"\\\""),value(&n.value),value(&eval.after[id].value)),f)?);
        }
        let mut edges = Vec::new();
        let mut confirmations = Vec::new();
        for e in dependencies {
            let target = &e.target;
            let rounding = match e.rule {
                Rule::Rounded {
                    precision,
                    display_scale_pow10,
                    tie_rule,
                } => format!(
                    r#","rounding":{{"precision":{precision},"display_scale_pow10":{display_scale_pow10},"tie_rule":"{}"}}"#,
                    if tie_rule == Tie::HalfEven {
                        "half_even"
                    } else {
                        "half_away_from_zero"
                    }
                ),
                _ => String::new(),
            };
            let fields = format!(
                r#""target":"{target}","inputs":{},"rule":"{}"{rounding}"#,
                names(&e.inputs),
                if eval
                    .alerts
                    .contains(&(target.clone(), Alert::UnsupportedFormula))
                {
                    Rule::Unsupported.name()
                } else {
                    e.rule.name()
                }
            );
            let auth = match &e.authority {
                Authority::Formula => {
                    let Kind::Formula(raw) = &eval.before[target].site.kind else {
                        return Err(Error::Invalid);
                    };
                    format!(
                        r#"{{"kind":"formula","formula_sha256":"{}"}}"#,
                        hash(raw.as_bytes(), f)?
                    )
                }
                Authority::History(_) => {
                    let binding = canon(&format!("{{{fields}}}"), f)?;
                    let sites = array(e.inputs.iter().chain([target]).map(|k| rows[k].clone()));
                    let mut periods = Vec::new();
                    for period in pairs.get(target).ok_or(Error::MissingEvidence)? {
                        let digest = hash(
                            format!(r#"["history","{s}",{binding},{sites},"{period}"]"#).as_bytes(),
                            f,
                        )?;
                        periods.push(format!(r#""{digest}""#));
                    }
                    format!(
                        r#"{{"kind":"history","period_pairs":{},"rivals":0}}"#,
                        array(periods)
                    )
                }
                Authority::Confirmed { reviewer } => {
                    let binding = canon(&format!("{{{fields}}}"), f)?;
                    let sites = array(e.inputs.iter().chain([target]).map(|k| rows[k].clone()));
                    let digest = hash(
                        format!(r#"["confirm","{s}",{binding},{sites},"{reviewer}"]"#).as_bytes(),
                        f,
                    )?;
                    confirmations.push(Decision {
                        reviewer: reviewer.clone(),
                        digest,
                    });
                    format!(
                        r#"{{"kind":"confirmed","reviewer":"{reviewer}","decision_sha256":"{digest}"}}"#
                    )
                }
            };
            edges.push(canon(&format!(r#"{{{fields},"authority":{auth}}}"#), f)?)
        }
        let alerts = array(
            eval.alerts
                .iter()
                .map(|(id, k)| format!(r#"{{"kind":"{}","node_id":"{id}"}}"#, k.name())),
        );
        Ok(Self {
            nodes: array(rows.into_values()),
            edges: array(edges),
            alerts,
            reviews: "[]".into(),
            confirmations,
        })
    }
    pub fn review(
        &self,
        s: Digest32,
        id: &str,
        kind: Alert,
        reviewer: &str,
        f: &mut Fuel,
    ) -> Result<Digest32> {
        let len = self.nodes.len() + self.edges.len() + self.alerts.len();
        f.reserve(len + 1024)?;
        hash(
            format!(
                r#"["approve","{s}","{id}","{}","{reviewer}",{},{},{}]"#,
                kind.name(),
                self.nodes,
                self.edges,
                self.alerts
            )
            .as_bytes(),
            f,
        )
    }
    pub fn reviewed(&mut self, reviews: &BTreeMap<(String, Alert), Decision>) {
        self.reviews=array(reviews.iter().map(|((id,k),d)|format!(r#"{{"decision":"approved","decision_sha256":"{}","kind":"{}","node_id":"{id}","reviewer":"{}"}}"#,d.digest,k.name(),d.reviewer)));
    }
    pub fn projection(&self) -> String {
        format!(
            "{},{},{},{}",
            self.nodes, self.edges, self.alerts, self.reviews
        )
    }
    pub fn receipt(
        &self,
        s: Digest32,
        id: &str,
        before: Digest32,
        after: Digest32,
        f: &mut Fuel,
    ) -> Result<Digest32> {
        f.reserve(
            (self.nodes.len() + self.edges.len() + self.alerts.len() + self.reviews.len() + 1024)
                * 2,
        )?;
        hash(
            format!(
                r#"["stage","{s}","{id}","{before}","{after}",{}]"#,
                self.projection()
            )
            .as_bytes(),
            f,
        )
    }
}

fn commit(c: &Commit, f: &mut Fuel) -> Result<String> {
    let (outcome, failed) = match &c.outcome {
        Outcome::Published => ("published", "null".into()),
        Outcome::Unchanged => ("unchanged", "null".into()),
        Outcome::Refused(_) => ("refused", "null".into()),
        Outcome::SwapFailure => ("rolled_back", "null".into()),
        Outcome::StageFailure { failed_file } => ("rolled_back", format!(r#""{failed_file}""#)),
    };
    let visible = array(
        c.visible
            .iter()
            .map(|(id, d)| format!(r#"{{"source_id":"{id}","digest_sha256":"{d}"}}"#)),
    );
    canon(
        &format!(
            r#"{{"outcome":"{outcome}","failed_file":{failed},"visible":{visible},"visible_generation":{},"reason":"{}","staged":{},"rechecked_tree_sha256":"{}"}}"#,
            c.visible_generation,
            c.outcome.reason(),
            stage_rows(&c.staged),
            c.rechecked_tree
        ),
        f,
    )
}

pub(crate) fn record(plan: &Plan, c: &Commit, f: &mut Fuel) -> Result<Vec<u8>> {
    let base = plan.reads.snapshot();
    let rev = base.revision_id();
    let generation = base.generation();
    let body = &plan.body;
    let reads = plan.reads.canonical();
    let result = commit(c, f)?;
    let order = names(&plan.eval.evaluation_order);
    let fields = format!(
        r#""schema":"weavon.living_graph","schema_version":"1.0","revision_id":"{rev}","generation":{generation},"read_set":{reads},"nodes":{},"edges":{},"evaluation_order":{order},"alerts":{},"reviews":{},"commit":{result}"#,
        body.nodes, body.edges, body.alerts, body.reviews
    );
    let artifact = canon(&format!("{{{fields}}}"), f)?;
    let digest = hash(artifact.as_bytes(), f)?;
    let claim = "all_dependents_accounted";
    let cid = hash(format!(r#"["{claim}","{digest}"]"#).as_bytes(), f)?.to_string();
    let source = hash(reads.as_bytes(), f)?;
    let output = hash(result.as_bytes(), f)?;
    let ids = plan
        .eval
        .before
        .iter()
        .filter(|(_, n)| !n.site.kind.root())
        .map(|(id, _)| id)
        .collect::<Vec<_>>();
    let total = ids.len();
    let population = hash(names(ids).as_bytes(), f)?;
    let applicable = if total == 0 {
        r#""inapplicable","inapplicable_reason":"empty_population""#
    } else {
        r#""applicable""#
    };
    let policy = hash(br#""living.atomic""#, f)?;
    let cert = format!(
        r#"{{
        "schema":"weavon.certificate","schema_version":"1.0","certificate_id":"cert_{}","claim":"{claim}",
        "inputs":[{{"role":"source","artifact_id":"{rev}","digest_sha256":"{source}","byte_size":{}}}],
        "output":{{"role":"result","artifact_id":"{claim}","digest_sha256":"{output}","byte_size":{}}},
        "policy":{{"policy_id":"living.atomic","policy_version":"1.0.0","policy_digest_sha256":"{policy}"}},
        "revision":{{"revision_id":"{rev}","generation":{generation},"source_tree_digest_sha256":"{source}"}},
        "checker_version":"{CHECKER_VERSION}","producer":"weavon-living",
        "coverage":{{"applicability":{applicable},"covered":{total},"total":{total},"unit":"dependent","population_source":"independent.dependents","population_digest":"{population}"}},
        "evidence":{{"kind":"digest_binding","artifact_schema":"weavon.living_graph","artifact_digest_sha256":"{digest}",
        "artifact_bytes":{},"proof_profile":"replay.{claim}","bound_digests":[{{"label":"source","digest_sha256":"{source}"}},{{"label":"result","digest_sha256":"{output}"}}]}}
    }}"#,
        &cid[..32],
        reads.len(),
        result.len(),
        artifact.len()
    );
    Ok(canon(&format!(r#"{{{fields},"certificate":{cert}}}"#), f)?.into_bytes())
}

pub(crate) fn restored_files_json(files: &BTreeMap<String, Digest32>) -> String {
    let mut out = String::from("{");
    for (i, (id, digest)) in files.iter().enumerate() {
        if i > 0 {
            out.push(',');
        }
        out.push_str(&format!(r#""{id}":"{digest}""#));
    }
    out.push('}');
    out
}

pub(crate) fn undo_record(plan: &UndoPlan, c: &Commit, f: &mut Fuel) -> Result<Vec<u8>> {
    let result = commit(c, f)?;
    let files = restored_files_json(&plan.restored_files);
    Ok(canon(
        &format!(
            r#"{{"schema":"weavon.living_undo","schema_version":"1.0","base_generation":{},"target_generation":{},"restored_from_generation":{},"plan_digest":"{}","restored_files":{files},"commit":{result}}}"#,
            plan.base_generation, plan.target_generation, plan.target_generation, plan.plan_digest
        ),
        f,
    )?
    .into_bytes())
}

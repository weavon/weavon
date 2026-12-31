use crate::*;
use proof::Fraction;
use weavon_base::json::JsonValue;

pub(crate) fn canonical(s: &str, f: &mut Fuel) -> Result<String> {
    let parsed = JsonValue::parse(s, f).map_err(proof::Error::from)?;
    Ok(parsed.canonical(f).map_err(proof::Error::from)?)
}

pub(crate) fn q(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        match c {
            '"' | '\\' => {
                out.push('\\');
                out.push(c);
            }
            '\0'..='\u{1f}' => out.push_str(&format!("\\u{:04x}", c as u32)),
            _ => out.push(c),
        }
    }
    out.push('"');
    out
}

pub(crate) fn array(items: impl IntoIterator<Item = String>) -> String {
    let mut wire = String::from("[");
    for item in items {
        if wire.len() > 1 {
            wire.push(',');
        }
        wire.push_str(&item);
    }
    wire.push(']');
    wire
}

pub(crate) fn rational(value: Fraction) -> String {
    format!(r#"{{"den":"{}","num":"{}"}}"#, value.den, value.num)
}

pub(crate) fn predicate(g: &Guard) -> String {
    let right = match &g.rhs {
        Operand::Variable(name) => format!(r#""rhs_var":{}"#, q(name)),
        Operand::Literal(value) => {
            let raw = match value {
                Literal::Number(x) if x.den == 1 => x.num.to_string(),
                Literal::Number(x) => format!("{}/{}", x.num, x.den),
                Literal::Bool(b) => b.to_string(),
                Literal::Enum(s) => s.clone(),
            };
            format!(r#""rhs_literal":{}"#, q(&raw))
        }
    };
    format!(r#""lhs":{},"negated":{},{}"#, q(&g.lhs), g.negated, right)
}

pub(crate) fn variable(name: &str, ty: &Type) -> String {
    let (kind, more) = match ty {
        Type::Real => ("Real", String::new()),
        Type::Int => ("Int", String::new()),
        Type::Bool => ("Bool", String::new()),
        Type::TimeDay => ("TimeDay", String::new()),
        Type::Enum { domain, values } => {
            let mut more = format!(r#","enum_values":{}"#, array(values.iter().map(|s| q(s))));
            if let Some(domain) = domain {
                more.push_str(&format!(r#","enum_domain_id":{}"#, q(domain)));
            }
            ("Enum", more)
        }
    };
    format!(r#"{{"name":{},"var_type":"{kind}"{more}}}"#, q(name))
}

pub(crate) fn row(id: &str, clause: &str, a: &Atom, vars: &parse::Vars) -> String {
    let (theory, modality, expression) = match a {
        Atom::Duty {
            op, actor, action, ..
        } => (
            "deontic_modality",
            op.name(),
            format!(
                r#"{{"expr_kind":"modality_atom","actor":{},"action":{},"deontic_op":"{}"}}"#,
                q(actor),
                q(action),
                op.name()
            ),
        ),
        Atom::Equality(g) => (
            "QF_EUF",
            "factual",
            format!(r#"{{"expr_kind":"equality_atom",{}}}"#, predicate(g)),
        ),
        Atom::Linear { terms, rhs, strict } => {
            let theory = if terms.keys().any(|name| vars.get(name) == Some(&Type::Real)) {
                "QF_LRA"
            } else {
                "QF_LIA"
            };
            let terms = array(
                terms
                    .iter()
                    .map(|(name, x)| format!(r#"{{"var":{},"coeff":{}}}"#, q(name), rational(*x))),
            );
            (
                theory,
                "factual",
                format!(
                    r#"{{"expr_kind":"linear_ineq","terms":{terms},"rhs":{},"strict":{strict}}}"#,
                    rational(*rhs)
                ),
            )
        }
    };
    format!(
        r#"{{"constraint_id":"{id}","clause_id":{},"theory":"{theory}","modality":"{modality}","expression":{expression}}}"#,
        q(clause)
    )
}

pub(crate) fn documents(inv: &Inventory, f: &mut Fuel) -> Result<(String, String)> {
    let mut docs = Vec::new();
    let mut steps = Vec::new();
    let base = &inv.sources[0].id;
    let mut prior = base;
    for source in &inv.sources {
        charge(f, 1, 4096, 64)?;
        charge(f, source.name.len(), 16, 4)?;
        let id = &source.id;
        let date = source
            .date
            .map(|d| format!(r#","effective_date":"{d}""#))
            .unwrap_or_default();
        docs.push(format!(r#"{{"artifact_id":"{id}","source_id":{},"role":"{}","digest_sha256":"{}","byte_size":{}{date}}}"#,q(&source.name),source.role,source.digest,source.text.len()));
        if source.role == "amendment" {
            let day = source.date.ok_or(Error::InvalidDate)?;
            steps.push(format!(r#"{{"sequence":{},"amendment_artifact_id":"{id}","effective_date":"{day}","supersedes_artifact_ids":["{prior}"]}}"#,steps.len()+1));
            prior = id;
        }
    }
    docs.sort_unstable();
    let chain = if steps.is_empty() {
        String::new()
    } else {
        format!(
            r#","amendment_chain":{{"base_artifact_id":"{base}","steps":{},"consolidated_digest_sha256":"{}"}}"#,
            array(steps),
            inv.consolidated_digest
        )
    };
    Ok((canonical(&array(docs), f)?, chain))
}

fn clause_kind(c: &Clause) -> &'static str {
    use proof::Op;
    if c.status == Status::Structural {
        return "structural_non_normative";
    }
    if c.definition.is_some() {
        return "definition";
    }
    match c.atoms.first() {
        Some(Atom::Duty { op, .. }) => match op {
            Op::O => "obligation",
            Op::F => "prohibition",
            Op::P => "permission",
        },
        Some(Atom::Linear { .. }) => "numeric_limit",
        _ => "condition",
    }
}

pub(crate) fn clause(c: &Clause, inv: &Inventory) -> String {
    let (status, reason) = match c.status {
        Status::Structural => ("out_of_fragment", Some("non_normative_structure")),
        Status::Formalized => ("formalized", None),
        Status::Partial(r) => ("partially_formalized", Some(r.tag())),
        Status::Outside(r) => ("out_of_fragment", Some(r.tag())),
    };
    let mut more = String::new();
    if let Some(reason) = reason {
        more.push_str(&format!(r#","out_of_fragment_reason":"{reason}""#));
    }
    if !c.scope.is_empty() {
        more.push_str(&format!(
            r#","scope_path":{}"#,
            array(c.scope.iter().map(|s| q(s)))
        ));
    }
    let a = &c.anchor;
    let address = a.address.replace(
        |c: char| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}'),
        " ",
    );
    let section = format!(
        "{address} @{}..{}{}",
        a.origin.start,
        a.origin.end,
        if a.edits.is_empty() {
            ""
        } else {
            " as amended"
        }
    );
    format!(
        r#"{{"clause_id":{},"artifact_id":"{}","section_ref":{},"clause_kind":"{}","formalization_status":"{status}"{more}}}"#,
        q(&c.id),
        inv.sources[a.source].id,
        q(&section),
        clause_kind(c)
    )
}

#[derive(Default)]
pub(crate) struct Links {
    pub terms: Vec<String>,
    pub refs: Vec<String>,
    pub crosses: Vec<String>,
    pub overrides: Vec<String>,
    pub findings: Vec<String>,
}
impl Links {
    fn finding(&mut self, kind: &str, body: &str) {
        self.findings.push(format!(
            r#"{{"finding_id":"fnd_link_{}","kind":"{kind}",{body}}}"#,
            self.findings.len()
        ));
    }

    pub fn append(&mut self, i: usize, inv: &Inventory, f: &mut Fuel) -> Result<()> {
        let c = &inv.clauses[i];
        let cid = q(&c.id);
        if let Some(d) = &c.definition {
            let kind = if !c.scope.is_empty() {
                "section_scoped"
            } else if c.anchor.source == 0 {
                "document_wide"
            } else {
                "exhibit_scoped"
            };
            let mut term = format!(
                r#""term_id":"term_{i}","canonical_term":{},"definition_clause_id":{cid}"#,
                q(&d.term)
            );
            if let Some(other) = d.shadows {
                self.finding(
                    "shadowed_term",
                    &format!(
                        r#"{term},"shadowed_term_id":"term_{other}","shadowed_clause_id":{}"#,
                        q(&inv.clauses[other].id)
                    ),
                );
                term.push_str(&format!(r#","shadows_term_id":"term_{other}""#));
            }
            self.terms.push(format!(
                r#"{{{term},"scope_kind":"{kind}","scope_node_id":{}}}"#,
                q(&scope::home(c))
            ));
        }
        for (j, r) in c.references.iter().enumerate() {
            charge(f, 1, 3584, 48)?;
            let mut body = format!(
                r#""ref_id":"tref_{i}_{j}","clause_id":{cid},"surface_text":{}"#,
                q(&r.text)
            );
            match r.target {
                Ok(n) => body.push_str(&format!(r#","resolved_term_id":"term_{n}""#)),
                Err(scope::UNREADABLE) => {
                    body.push_str(r#","unresolved_reason":"ambiguous_shadow""#);
                }
                Err(why) => {
                    body.push_str(&format!(r#","unresolved_reason":"{why}""#));
                    self.finding("undefined_term", &body);
                }
            }
            self.refs.push(format!("{{{body}}}"));
        }
        if let Some(target) = &c.cross_reference {
            let mut body = format!(r#""xref_id":"xref_{i}","from_clause_id":{cid}"#);
            if c.diagnostics
                .iter()
                .any(|d| matches!(d, Diagnostic::MissingReference(_)))
            {
                body.push_str(&format!(r#","dangling_target":{}"#, q(target)));
                self.finding("dangling_reference", &body);
            } else {
                body.push_str(&format!(r#","to_clause_id":{}"#, q(target)));
            }
            self.crosses.push(format!("{{{body}}}"));
        }
        if let Some(target) = &c.overrides {
            let mut body = format!(
                r#""override_id":"ovr_{i}","source_clause_id":{cid},"override_kind":"notwithstanding""#
            );
            if c.diagnostics.iter().any(|d| {
                matches!(
                    d,
                    Diagnostic::DanglingOverride(_) | Diagnostic::HeadingOverride(_)
                )
            }) {
                body.push_str(&format!(r#","dangling_target":{}"#, q(target)));
                self.finding("dangling_override", &body);
            } else {
                body.push_str(&format!(r#","target_clause_ids":[{}]"#, q(target)));
            }
            self.overrides.push(format!("{{{body}}}"));
        }
        Ok(())
    }
}

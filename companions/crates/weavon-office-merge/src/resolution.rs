use super::*;
use Error::InvalidResolution as Bad;

#[derive(Debug, Clone)]
pub enum Authority {
    HumanAttested(String),
    SourceInherited,
    DeterministicRule,
}
#[derive(Debug, Clone)]
pub enum StructuralOp {
    SetRole {
        target_id: StableIdentity,
        role: String,
        previous_role: Option<String>,
    },
    SetAltText {
        target_id: StableIdentity,
        alt_text: String,
        language_tag: String,
    },
    SetReadingOrder {
        container_id: StableIdentity,
        ordered_ids: Vec<StableIdentity>,
    },
    SetTableScope {
        table_id: StableIdentity,
        cell_id: StableIdentity,
        scope: String,
        header_ids: Vec<StableIdentity>,
    },
    MarkArtifact {
        target_id: StableIdentity,
        artifact_subtype: String,
    },
}
#[derive(Debug, Clone)]
pub struct StructuralResolution {
    pub resolution_id: String,
    pub authority: Authority,
    pub source_id: String,
    pub digest: Digest32,
    pub page: u32,
    pub block: Option<u32>,
    pub rule: String,
    pub quote_excerpt: String,
    pub op: StructuralOp,
}

fn role_ok(s: &str) -> bool {
    matches!(
        s,
        "document"
            | "part"
            | "section"
            | "heading_1"
            | "heading_2"
            | "heading_3"
            | "heading_4"
            | "heading_5"
            | "heading_6"
            | "paragraph"
            | "list"
            | "list_item"
            | "table"
            | "table_row"
            | "table_header"
            | "table_cell"
            | "figure"
            | "caption"
            | "formula"
            | "footnote"
            | "blockquote"
            | "code"
            | "artifact"
    )
}
fn lang_ok(s: &str) -> bool {
    let mut fields = s.split('-');
    fields.next().is_some_and(|first| {
        (2..=3).contains(&first.len()) && first.bytes().all(|b| b.is_ascii_alphabetic())
    }) && fields.all(|v| (2..=8).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_alphanumeric()))
}
fn distinct(container: &StableIdentity, ids: &[StableIdentity], w: &mut Wire<'_>) -> Result<()> {
    let mut seen = Set::new();
    w.put("[")?;
    for (i, id) in ids.iter().enumerate() {
        w.fuel.reserve(128)?;
        w.comma(i)?;
        id.wire(w)?;
        let key = (id.kind, &id.id);
        if key == (container.kind, &container.id) || !seen.insert(key) {
            return Err(Bad);
        }
    }
    w.put("]")
}
impl StructuralResolution {
    fn revision(&self, w: &mut Wire<'_>) -> Result<()> {
        w.put(r#"{"source_id":"#)?;
        w.string(&self.source_id)?;
        write!(
            w,
            r#","digest":"{}","analysis":{{"segmentation_version":"opc-1"}}}}"#,
            self.digest
        )
    }
    fn wire(&self, w: &mut Wire<'_>) -> Result<()> {
        for s in [
            &self.resolution_id,
            &self.source_id,
            &self.rule,
            &self.quote_excerpt,
        ] {
            w.fuel.step(s.len())?;
        }
        let Some(id) = self.resolution_id.strip_prefix("sr_") else {
            return Err(Bad);
        };
        if !(1..=60).contains(&id.len())
            || !id
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
            || !line(&self.source_id)
            || self.source_id.contains('#')
            || self.page == 0
            || self.block == Some(0)
            || !self.rule.contains('.')
            || !self.rule.split('.').enumerate().all(|(i, v)| {
                v.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
                    && v.bytes().all(|b| {
                        b.is_ascii_lowercase()
                            || b.is_ascii_digit()
                            || b == b'_'
                            || i > 0 && b == b'-'
                    })
            })
            || !(1..=512).contains(&self.quote_excerpt.chars().count())
        {
            return Err(Bad);
        }
        write!(w, r#"{{"resolution_id":"sr_{id}","vocab_version":"1.0.0","#)?;
        match &self.authority {
            Authority::DeterministicRule => w.put(r#""authority":"deterministic_rule""#)?,
            Authority::SourceInherited => w.put(r#""authority":"source_inherited""#)?,
            Authority::HumanAttested(by) => {
                w.fuel.step(by.len())?;
                if !line(by) {
                    return Err(Bad);
                }
                w.put(r#""authority":"human_attested","attested_by":"#)?;
                w.string(by)?;
            }
        }
        w.put(r#","target_revision":"#)?;
        self.revision(w)?;
        w.put(r#","preconditions":["#)?;
        self.revision(w)?;
        w.put(r#"],"evidence":[{"at":{"locator":""#)?;
        w.escaped(&self.source_id)?;
        write!(w, "#p{}", self.page)?;
        if let Some(block) = self.block {
            write!(w, "/b{block}")?;
        }
        w.put(r#"","revision":"#)?;
        self.revision(w)?;
        write!(w, r#"}},"rule":"{}","quote_excerpt":"#, self.rule)?;
        w.string(&self.quote_excerpt)?;
        write!(w, r#","source_digest":"{}"}}],"op":{{"#, self.digest)?;
        match &self.op {
            StructuralOp::SetRole {
                target_id,
                role,
                previous_role,
            } => {
                if !role_ok(role)
                    || previous_role
                        .as_ref()
                        .is_some_and(|s| !role_ok(s) || s == role)
                {
                    return Err(Bad);
                }
                w.put(r#""op":"set_role","target_id":"#)?;
                target_id.wire(w)?;
                write!(w, r#","role":"{role}""#)?;
                if let Some(previous) = previous_role {
                    write!(w, r#","previous_role":"{previous}""#)?;
                }
            }
            StructuralOp::SetAltText {
                target_id,
                alt_text,
                language_tag,
            } => {
                w.fuel.step(alt_text.len() + language_tag.len())?;
                let text = alt_text.trim();
                if matches!(self.authority, Authority::DeterministicRule)
                    || !lang_ok(language_tag)
                    || [
                        "", "image", "picture", "graphic", "figure", "chart", "photo", "logo",
                        "icon",
                    ]
                    .iter()
                    .any(|s| s.eq_ignore_ascii_case(text))
                {
                    return Err(Bad);
                }
                w.put(r#""op":"set_alt_text","target_id":"#)?;
                target_id.wire(w)?;
                w.put(r#","alt_text":"#)?;
                w.string(alt_text)?;
                write!(w, r#","language_tag":"{language_tag}""#)?;
            }
            StructuralOp::SetReadingOrder {
                container_id,
                ordered_ids,
            } => {
                if ordered_ids.len() < 2 {
                    return Err(Bad);
                }
                w.put(r#""op":"set_reading_order","container_id":"#)?;
                container_id.wire(w)?;
                w.put(r#","ordered_ids":"#)?;
                distinct(container_id, ordered_ids, w)?;
            }
            StructuralOp::SetTableScope {
                table_id,
                cell_id,
                scope,
                header_ids,
            } => {
                if !matches!(scope.as_str(), "row" | "column" | "both" | "none")
                    || (table_id.kind, &table_id.id) == (cell_id.kind, &cell_id.id)
                {
                    return Err(Bad);
                }
                w.put(r#""op":"set_table_scope","table_id":"#)?;
                table_id.wire(w)?;
                w.put(r#","cell_id":"#)?;
                cell_id.wire(w)?;
                write!(w, r#","scope":"{scope}""#)?;
                if !header_ids.is_empty() {
                    w.put(r#","header_ids":"#)?;
                    distinct(cell_id, header_ids, w)?;
                }
            }
            StructuralOp::MarkArtifact {
                target_id,
                artifact_subtype,
            } => {
                if !matches!(
                    artifact_subtype.as_str(),
                    "pagination"
                        | "layout"
                        | "page"
                        | "background"
                        | "decorative_rule"
                        | "header"
                        | "footer"
                        | "watermark"
                ) {
                    return Err(Bad);
                }
                w.put(r#""op":"mark_artifact","target_id":"#)?;
                target_id.wire(w)?;
                write!(w, r#","artifact_subtype":"{artifact_subtype}""#)?;
            }
        }
        w.put("}}")
    }
}
pub(crate) fn wire(ops: &[StructuralResolution], w: &mut Wire<'_>) -> Result<()> {
    if ops.is_empty() {
        return Ok(());
    }
    let mut seen = Set::new();
    w.put(r#","structural_resolutions":["#)?;
    for (i, op) in ops.iter().enumerate() {
        w.fuel.step(1 + i.checked_ilog2().unwrap_or(0) as usize)?;
        w.fuel.reserve(128)?;
        w.comma(i)?;
        op.wire(w)?;
        if !seen.insert(&op.resolution_id) {
            return Err(Bad);
        }
    }
    w.put("]")
}

use super::*;
use std::fmt;
use weavon_base::json::JsonValue;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Side {
    Ours,
    Theirs,
}
impl Side {
    pub(crate) fn prefix(self) -> &'static str {
        match self {
            Self::Ours => "o",
            Self::Theirs => "t",
        }
    }
    fn name(self) -> &'static str {
        match self {
            Self::Ours => "ours",
            Self::Theirs => "theirs",
        }
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConflictReason {
    OrderDivergence,
    StaticCopyMutated,
    DeletedTarget,
    MoveAnchorCollision,
    FormulaProvenanceUncertain,
    StyleRenameCollision,
}
impl ConflictReason {
    fn wire(self) -> (&'static str, &'static str) {
        match self {
            OrderDivergence => (
                "order_divergence",
                "The two orders produce different package bytes.",
            ),
            StaticCopyMutated => (
                "static_copy_mutated",
                "The other branch changed a value used by a static copy.",
            ),
            DeletedTarget => (
                "deleted_target",
                "An edit needs a target that the other branch removed.",
            ),
            MoveAnchorCollision => (
                "move_anchor_collision",
                "The edits do not identify a unique insertion point or surviving node.",
            ),
            FormulaProvenanceUncertain => (
                "formula_provenance_uncertain",
                "The calculation engine could not establish the value in both orders.",
            ),
            StyleRenameCollision => (
                "style_rename_collision",
                "Two changes use incompatible names or identifiers.",
            ),
        }
    }
}

pub(crate) fn line(s: &str) -> bool {
    !s.trim().is_empty() && !s.chars().any(char::is_control)
}
pub(crate) struct Wire<'a> {
    bytes: weavon_base::BoundedBuf,
    pub fuel: &'a mut Fuel,
}
impl Wire<'_> {
    pub fn put(&mut self, s: &str) -> Result<()> {
        self.fuel.step(s.len())?;
        self.bytes.extend_from_slice(s.as_bytes(), self.fuel)?;
        Ok(())
    }
    pub fn write_fmt(&mut self, args: fmt::Arguments<'_>) -> Result<()> {
        struct Sink<'a, 'b>(&'a mut Wire<'b>, Option<Error>);
        impl fmt::Write for Sink<'_, '_> {
            fn write_str(&mut self, s: &str) -> fmt::Result {
                self.0.put(s).map_err(|e| {
                    self.1 = Some(e);
                    fmt::Error
                })
            }
        }
        let mut sink = Sink(self, None);
        fmt::write(&mut sink, args).map_err(|_| sink.1.unwrap_or(Invalid))
    }
    pub fn comma(&mut self, index: usize) -> Result<()> {
        if index != 0 {
            self.put(",")?;
        }
        Ok(())
    }
    pub fn escaped(&mut self, text: &str) -> Result<()> {
        self.fuel.step(text.len())?;
        let mut rest = text;
        while let Some(i) = rest.find(|c: char| c == '"' || c == '\\' || c.is_control()) {
            self.put(&rest[..i])?;
            let c = rest[i..].chars().next().ok_or(Invalid)?;
            write!(self, "\\u{:04x}", c as u32)?;
            rest = &rest[i + c.len_utf8()..];
        }
        self.put(rest)
    }
    pub fn string(&mut self, text: &str) -> Result<()> {
        self.put("\"")?;
        self.escaped(text)?;
        self.put("\"")
    }
}
fn token(s: &str) -> bool {
    s.len() <= 128
        && s.as_bytes().first().is_some_and(u8::is_ascii_alphanumeric)
        && s.bytes()
            .all(|c| c.is_ascii_alphanumeric() || b"_.:/-".contains(&c))
}
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct StableIdentity {
    pub kind: &'static str,
    pub id: String,
    pub part_path: Option<String>,
}
impl StableIdentity {
    pub(crate) fn new(kind: &'static str, id: &str, path: Option<&str>) -> Self {
        let id = if token(id) {
            id.to_owned()
        } else {
            format!("{kind}:sha256:{}", Sha256::digest(id.as_bytes()))
        };
        Self {
            kind,
            id,
            part_path: path.map(str::to_owned),
        }
    }
    pub(crate) fn wire(&self, w: &mut Wire<'_>) -> Result<()> {
        w.fuel
            .step(self.id.len() + self.part_path.as_ref().map_or(0, String::len))?;
        if !token(&self.id)
            || !matches!(
                self.kind,
                "docx_paragraph"
                    | "docx_run"
                    | "docx_table"
                    | "docx_style"
                    | "docx_footnote"
                    | "docx_drawing"
                    | "xlsx_sheet"
                    | "xlsx_row"
                    | "xlsx_column"
                    | "xlsx_cell"
                    | "xlsx_defined_name"
                    | "xlsx_table"
                    | "xlsx_chart"
                    | "pdf_struct_elem"
                    | "package_part"
            )
            || self.part_path.as_deref().is_some_and(|s| !line(s))
        {
            return Err(Error::InvalidResolution);
        }
        write!(w, r#"{{"kind":"{}","id":"{}""#, self.kind, self.id)?;
        if let Some(path) = &self.part_path {
            w.put(r#","part_path":"#)?;
            w.string(path)?;
        }
        w.put("}")
    }
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Disposition {
    Applied,
    Conflicted(usize),
    Recalculated {
        formula_expr: String,
        recalculated_value: String,
    },
    Preserved {
        identical_with: String,
    },
}
#[derive(Debug, Clone)]
pub struct EditDisposition {
    pub edit_id: String,
    pub side: Side,
    pub stable_id: StableIdentity,
    pub change: &'static str,
    pub disposition: Disposition,
}
impl EditDisposition {
    fn wire(&self, w: &mut Wire<'_>) -> Result<()> {
        write!(
            w,
            r#"{{"edit_id":"{}","side":"{}","stable_id":"#,
            self.edit_id,
            self.side.name()
        )?;
        self.stable_id.wire(w)?;
        write!(w, r#","change":"{}","#, self.change)?;
        match &self.disposition {
            Disposition::Applied => w.put(r#""disposition":"applied""#)?,
            Disposition::Conflicted(i) => {
                write!(w, r#""disposition":"conflicted","conflict_id":"c_{i}""#)?
            }
            Disposition::Preserved { identical_with } => write!(
                w,
                r#""disposition":"preserved","preserved_reason":"identical_both_sides","identical_with":"{identical_with}""#
            )?,
            Disposition::Recalculated {
                formula_expr,
                recalculated_value,
            } => {
                w.put(r#""disposition":"recalculated","recalculated_value":"#)?;
                w.string(recalculated_value)?;
                let expr = formula_expr.trim_start_matches('=');
                if !expr.is_empty() && !expr.contains(['\n', '\r']) {
                    w.put(r#","formula_expr":"="#)?;
                    w.escaped(expr)?;
                    w.put("\"")?;
                }
            }
        }
        w.put("}")
    }
}
#[derive(Debug)]
pub struct MergeConflict {
    pub reason: ConflictReason,
    pub conflicting_edit_ids: Vec<String>,
    pub stable_identities: Vec<StableIdentity>,
}
impl MergeConflict {
    fn wire(&self, i: usize, w: &mut Wire<'_>) -> Result<()> {
        let (reason, detail) = self.reason.wire();
        write!(
            w,
            r#"{{"conflict_id":"c_{i}","reason":"{reason}","stable_identities":["#
        )?;
        for (j, id) in self.stable_identities.iter().enumerate() {
            w.comma(j)?;
            id.wire(w)?;
        }
        w.put(r#"],"conflicting_edit_ids":["#)?;
        for (j, id) in self.conflicting_edit_ids.iter().enumerate() {
            w.comma(j)?;
            w.string(id)?;
        }
        write!(w, r#"],"detail":"{detail}"}}"#)
    }
}
#[derive(Debug, Default)]
pub struct CommutationCheck {
    pub ours_then_theirs_digest: Option<Digest32>,
    pub theirs_then_ours_digest: Option<Digest32>,
    pub static_copy_dependencies_clean: bool,
    pub recalculated_formula_count: usize,
    pub checked_static_copies: usize,
    pub untouched_parts_byte_equal: bool,
}
#[derive(Debug)]
pub struct MergeReport {
    pub format: OfficeFormat,
    pub base: DocumentPin,
    pub ours: DocumentPin,
    pub theirs: DocumentPin,
    pub output: Option<DocumentPin>,
    pub commutation_check: CommutationCheck,
    pub dispositions: Vec<EditDisposition>,
    pub conflicts: Vec<MergeConflict>,
    pub(crate) json: String,
}
fn pin(w: &mut Wire<'_>, p: DocumentPin) -> Result<()> {
    write!(
        w,
        r#"{{"digest_sha256":"{}","byte_size":{}}}"#,
        p.digest_sha256, p.byte_size
    )
}
impl MergeReport {
    pub fn canonical_json(&self) -> &str {
        &self.json
    }
    pub(crate) fn encode(&mut self, ops: &[StructuralResolution], f: &mut Fuel) -> Result<()> {
        if self.dispositions.len() > 999_999_999 || self.conflicts.len() > 99_999_999 {
            return Err(Invalid);
        }
        let fmt = match self.format {
            OfficeFormat::Docx => "docx",
            OfficeFormat::Xlsx => "xlsx",
        };
        let mut w = Wire {
            bytes: weavon_base::BoundedBuf::new(),
            fuel: f,
        };
        write!(
            w,
            r#"{{"schema":"weavon.merge_report","schema_version":"1.0","format":"{fmt}","base":"#
        )?;
        pin(&mut w, self.base)?;
        w.put(r#","ours":"#)?;
        pin(&mut w, self.ours)?;
        w.put(r#","theirs":"#)?;
        pin(&mut w, self.theirs)?;
        if let Some(output) = self.output {
            w.put(r#","output":"#)?;
            pin(&mut w, output)?;
        }
        let c = &self.commutation_check;
        w.put(r#","commutation_check":{"#)?;
        for (key, digest) in [
            ("ours_then_theirs_digest", c.ours_then_theirs_digest),
            ("theirs_then_ours_digest", c.theirs_then_ours_digest),
        ] {
            write!(w, r#""{key}":"#)?;
            if let Some(digest) = digest {
                write!(w, r#""{digest}","#)?;
            } else {
                w.put("null,")?;
            }
        }
        write!(
            w,
            r#""static_copy_dependencies_clean":{},"checked_static_copies":{},"recalculated_formula_count":{},"untouched_parts_byte_equal":{}}},"dispositions":["#,
            c.static_copy_dependencies_clean,
            c.checked_static_copies,
            c.recalculated_formula_count,
            c.untouched_parts_byte_equal
        )?;
        for (i, d) in self.dispositions.iter().enumerate() {
            w.comma(i)?;
            d.wire(&mut w)?;
        }
        w.put(r#"],"conflicts":["#)?;
        for (i, c) in self.conflicts.iter().enumerate() {
            w.comma(i)?;
            c.wire(i + 1, &mut w)?;
        }
        w.put("]")?;
        resolution::wire(ops, &mut w)?;
        w.put("}")?;
        self.json = JsonValue::parse_bytes(&w.bytes, w.fuel)?.canonical(w.fuel)?;
        Ok(())
    }
    pub(crate) fn record(
        &mut self,
        side: Side,
        mut id: StableIdentity,
        change: &'static str,
        disposition: Disposition,
    ) -> usize {
        let prefix = match self.format {
            OfficeFormat::Docx => "docx_",
            OfficeFormat::Xlsx => "xlsx_",
        };
        if !id.kind.starts_with(prefix) {
            id.kind = "package_part";
        }
        let i = self.dispositions.len();
        self.dispositions.push(EditDisposition {
            edit_id: format!("{}{}", side.prefix(), i + 1),
            side,
            stable_id: id,
            change,
            disposition,
        });
        i
    }
    pub(crate) fn conflict(&mut self, reason: ConflictReason, indices: &[usize]) {
        let mut ids = Set::new();
        let mut edits = vec![];
        for &i in indices {
            let d = &mut self.dispositions[i];
            ids.insert(d.stable_id.clone());
            edits.push(d.edit_id.clone());
            d.disposition = Disposition::Conflicted(self.conflicts.len() + 1)
        }
        self.conflicts.push(MergeConflict {
            reason,
            stable_identities: ids.into_iter().collect(),
            conflicting_edit_ids: edits,
        })
    }
}
pub fn verify_report(
    base: &[u8],
    ours: &[u8],
    theirs: &[u8],
    options: &Options,
    wire: &[u8],
) -> Result<bool> {
    let mut f = options.limits.fuel();
    let received = JsonValue::parse_bytes(wire, &mut f)?.canonical(&mut f)?;
    Ok(merge_with(base, ours, theirs, options)?
        .report
        .canonical_json()
        == received)
}

use std::num::NonZeroU32;
use weavon_archive::xml::{escape_xml_text, first_invalid_xml_char};
use weavon_archive::zip::{ArchiveLimits, ArchiveOverlay};
use weavon_core::FormatId;
use weavon_core::locator::Part;
use weavon_core::revision::{EditChange, Receipt, Sha256Digest};
use weavon_docx::edit::{
    DocxIndex, DocxParagraph, EditTarget, TextEdit, edit_docx_text, index_docx,
};
use weavon_office::edit::{
    CellTarget, CellValue, EditOptions, PptxEdit, TextTarget, calculation::Calculation, computed,
    edit_pptx, slide_spans,
};

use super::{
    Change, Context, Delta, Document, Failure, Locator, MAX_HEADER_DELTAS, Row, View, invalid,
    stale,
};

fn failed(error: impl std::fmt::Display) -> Failure {
    Failure::Convert(error.to_string())
}

fn cell_text(value: &CellValue) -> Result<(&'static str, String), Failure> {
    Ok(match value {
        CellValue::Empty => ("empty", String::new()),
        CellValue::Text(s) => ("text", s.clone()),
        CellValue::Number(n) => ("number", n.to_string()),
        CellValue::Bool(b) => ("boolean", b.to_string()),
        CellValue::Formula(s) => ("formula", format!("={s}")),
        _ => return Err(invalid("Unsupported cell type.")),
    })
}

fn cell_value(kind: Option<&str>, new: String) -> Result<CellValue, Failure> {
    Ok(match kind {
        Some("text") => CellValue::Text(new),
        Some("empty") if new.is_empty() => CellValue::Empty,
        Some("number") => CellValue::Number(
            new.parse()
                .ok()
                .filter(|n: &f64| n.is_finite())
                .ok_or_else(|| invalid("Enter a finite number."))?,
        ),
        Some("boolean") => CellValue::Bool(
            new.to_ascii_lowercase()
                .parse()
                .map_err(|_| invalid("Enter true or false."))?,
        ),
        Some("formula") => CellValue::Formula(new),
        _ => return Err(invalid("Select a cell type.")),
    })
}

impl Document<'_> {
    fn address(&self, part: Part) -> Result<String, Failure> {
        Ok(Locator::new(self.source, part).map_err(failed)?.to_string())
    }

    pub(super) fn open_office(&self, view: &mut View, context: &Context) -> Result<(), Failure> {
        match self.from {
            FormatId::Docx => {
                let doc = index_docx(
                    self.input,
                    self.source,
                    ArchiveLimits::from_limits(&context.limits),
                )
                .map_err(failed)?;
                for p in doc.paragraphs {
                    if p.locator.path() == self.source {
                        view.push(|| {
                            Ok(Row {
                                address: p.locator.to_string(),
                                text: p.text,
                                kind: "text",
                                display: None,
                            })
                        })?;
                    }
                }
            }
            FormatId::Pptx => {
                let options = EditOptions::new(self.source).with_limits(context.limits);
                for (part, text) in slide_spans(self.input, None, &options).map_err(failed)? {
                    view.push(|| {
                        Ok(Row {
                            address: self.address(part)?,
                            text,
                            kind: "text",
                            display: None,
                        })
                    })?;
                }
            }
            _ => {
                for sheet in computed::sheets(self.input, &context.limits).map_err(failed)? {
                    for cell in &sheet.cells {
                        view.push(|| {
                            let (kind, text) = cell_text(&cell.content)?;
                            Ok(Row {
                                address: self
                                    .address(sheet.address(cell.position).map_err(failed)?)?,
                                text,
                                kind,
                                display: cell.cached.clone(),
                            })
                        })?;
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn apply_office(
        &self,
        at: &Locator,
        new: String,
        kind: Option<&str>,
        context: &Context,
    ) -> Result<Change, Failure> {
        let options = EditOptions::new(self.source).with_limits(context.limits);
        let mut deltas = Vec::new();
        let mut deltas_omitted = 0;
        let outcome = match (self.from, at.part()) {
            (FormatId::Docx, Part::DocBlock { block }) => {
                let limits = ArchiveLimits::from_limits(&context.limits);
                let doc = index_docx(self.input, self.source, limits).map_err(failed)?;
                let old = doc
                    .paragraphs
                    .iter()
                    .find(|p| p.locator == *at)
                    .ok_or_else(stale)?;
                if old.text.is_empty() {
                    return self.set_empty_docx_paragraph(&doc, old, at, &new, limits, context);
                }
                let target = EditTarget::Block(NonZeroU32::new(block.get()).ok_or_else(stale)?);
                let edit = TextEdit::new(target, old.text.clone(), new);
                let result =
                    edit_docx_text(self.input, self.source, &edit, limits).map_err(failed)?;
                return Ok(Change::from_receipt(result.bytes, result.receipt));
            }
            (FormatId::Pptx, Part::Block { .. }) => {
                let edit = PptxEdit::SetText {
                    target: TextTarget::Part(at.part().clone()),
                    text: new,
                };
                edit_pptx(self.input, &edit, &options).map_err(failed)?
            }
            (FormatId::Xlsx, Part::Range { range }) if range.from() == range.to() => {
                let before = computed::sheets(self.input, &context.limits).map_err(failed)?;
                if !before.iter().any(|s| {
                    s.name == range.sheet().as_str()
                        && s.cells.iter().any(|c| c.position == range.from())
                }) {
                    return Err(stale());
                }
                let mut service =
                    Calculation::new(crate::session::editor_calculator(), true, 50_000_000);
                let result = computed::edit_cell(
                    self.input,
                    &CellTarget::Part(at.part().clone()),
                    cell_value(kind, new)?,
                    &options,
                    &mut service,
                )
                .map_err(failed)?;
                let after = computed::sheets(result.bytes(), &context.limits).map_err(failed)?;
                for (old, sheet) in before.iter().zip(&after) {
                    for (a, b) in old.cells.iter().zip(&sheet.cells) {
                        if a.position != b.position || old.name != sheet.name {
                            return Err(stale());
                        }
                        if let Some(after_cached) = &b.cached
                            && a.cached.as_deref() != Some(after_cached.as_str())
                        {
                            if deltas.len() < MAX_HEADER_DELTAS {
                                deltas.push(Delta {
                                    address: self
                                        .address(sheet.address(b.position).map_err(failed)?)?,
                                    before: a.cached.clone().unwrap_or_default(),
                                    after: after_cached.clone(),
                                });
                            } else {
                                deltas_omitted += 1;
                            }
                        }
                    }
                }
                result
            }
            _ => return Err(stale()),
        };
        let (bytes, receipt) = outcome.into_bytes_and_receipt();
        Ok(Change {
            bytes,
            receipt,
            deltas,
            changes_omitted: 0,
            moves_omitted: 0,
            deltas_omitted,
        })
    }

    fn set_empty_docx_paragraph(
        &self,
        doc: &DocxIndex,
        old: &DocxParagraph,
        at: &Locator,
        new: &str,
        limits: ArchiveLimits,
        context: &Context,
    ) -> Result<Change, Failure> {
        if new.is_empty() {
            return Ok(Change::from_receipt(
                self.input.to_vec(),
                Receipt::new(doc.revision.clone(), doc.revision.clone()),
            ));
        }
        if first_invalid_xml_char(new).is_some() || new.contains('\r') {
            return Err(invalid(
                "The replacement contains a character that Word cannot store.",
            ));
        }
        let mut overlay = ArchiveOverlay::open(self.input, limits).map_err(failed)?;
        let part = overlay
            .part(&old.part_path)
            .map_err(failed)?
            .ok_or_else(stale)?
            .into_owned();
        let para = part.get(old.xml_range.clone()).ok_or_else(stale)?;
        let para = std::str::from_utf8(para).map_err(failed)?;
        let rest = para.strip_prefix('<').ok_or_else(stale)?;
        let name_len = rest
            .find(|c: char| c.is_ascii_whitespace() || c == '/' || c == '>')
            .ok_or_else(stale)?;
        let tag_name = &rest[..name_len];
        let prefix = tag_name.rsplit_once(':').map_or("", |(prefix, _)| prefix);
        let qname = |local: &str| {
            if prefix.is_empty() {
                local.to_owned()
            } else {
                format!("{prefix}:{local}")
            }
        };
        let r_tag = qname("r");
        let t_tag = qname("t");
        let br_tag = qname("br");
        let tab_tag = qname("tab");
        let mut run = String::new();
        run.push('<');
        run.push_str(&r_tag);
        run.push('>');
        for (line_idx, line) in new.split('\n').enumerate() {
            if line_idx > 0 {
                run.push('<');
                run.push_str(&br_tag);
                run.push_str("/>");
            }
            for (piece_idx, piece) in line.split('\t').enumerate() {
                if piece_idx > 0 {
                    run.push('<');
                    run.push_str(&tab_tag);
                    run.push_str("/>");
                }
                if piece.is_empty() {
                    continue;
                }
                run.push('<');
                run.push_str(&t_tag);
                if piece.starts_with(' ') || piece.ends_with(' ') {
                    run.push_str(r#" xml:space="preserve""#);
                }
                run.push('>');
                escape_xml_text(piece, &mut run);
                run.push_str("</");
                run.push_str(&t_tag);
                run.push('>');
            }
        }
        run.push_str("</");
        run.push_str(&r_tag);
        run.push('>');
        let new_para = if let Some(head) = para.strip_suffix("/>") {
            format!("{head}>{run}</{tag_name}>")
        } else {
            let close_start = para.rfind("</").ok_or_else(stale)?;
            let mut replaced = String::with_capacity(para.len() + run.len());
            replaced.push_str(&para[..close_start]);
            replaced.push_str(&run);
            replaced.push_str(&para[close_start..]);
            replaced
        };
        let new_part_len = part.len() - old.xml_range.len() + new_para.len();
        if new_part_len as u64 > limits.max_entry {
            return Err(failed("The edited part exceeds the archive limit."));
        }
        let mut new_part = Vec::with_capacity(new_part_len);
        new_part.extend_from_slice(&part[..old.xml_range.start]);
        new_part.extend_from_slice(new_para.as_bytes());
        new_part.extend_from_slice(&part[old.xml_range.end..]);
        overlay
            .replace(old.part_path.clone(), new_part)
            .map_err(failed)?;
        let written = overlay.write().map_err(failed)?;
        if written.bytes.len() as u64 > context.limits.max_output_size {
            return Err(failed("The result exceeds the output limit."));
        }
        let after = index_docx(&written.bytes, self.source, limits).map_err(failed)?;
        if after.paragraphs.len() != doc.paragraphs.len() {
            return Err(failed("The edited Word document changed paragraph count."));
        }
        for (before_p, after_p) in doc.paragraphs.iter().zip(&after.paragraphs) {
            if before_p.locator == *at {
                if after_p.text != new {
                    return Err(failed(
                        "The edited Word paragraph did not match the new text.",
                    ));
                }
            } else if before_p.text_sha256 != after_p.text_sha256 {
                return Err(failed("An unrelated Word paragraph changed."));
            }
        }
        let mut receipt = Receipt::new(doc.revision.clone(), after.revision);
        receipt.changes.push(EditChange::Replaced {
            locator: at.clone(),
            before: old.text_sha256,
            after: Sha256Digest::of(new.as_bytes()),
        });
        Ok(Change::from_receipt(written.bytes, receipt))
    }
}

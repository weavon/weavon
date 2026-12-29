use std::num::NonZeroU32;
use weavon_archive::zip::ArchiveLimits;
use weavon_core::FormatId;
use weavon_core::locator::Part;
use weavon_docx::edit::{EditTarget, TextEdit, edit_docx_text, index_docx};
use weavon_office::edit::{
    CellTarget, CellValue, EditOptions, PptxEdit, TextTarget, calculation::Calculation, computed,
    edit_pptx, slide_spans,
};

use super::{Change, Context, Delta, Document, Failure, Locator, Row, View, invalid, stale};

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
                    if p.locator.path() == self.source && !p.text.is_empty() {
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
        let outcome = match (self.from, at.part()) {
            (FormatId::Docx, Part::DocBlock { block }) => {
                let limits = ArchiveLimits::from_limits(&context.limits);
                let doc = index_docx(self.input, self.source, limits).map_err(failed)?;
                let old = doc
                    .paragraphs
                    .into_iter()
                    .find(|p| p.locator == *at && !p.text.is_empty())
                    .ok_or_else(stale)?;
                let target = EditTarget::Block(NonZeroU32::new(block.get()).ok_or_else(stale)?);
                let edit = TextEdit::new(target, old.text, new);
                let result =
                    edit_docx_text(self.input, self.source, &edit, limits).map_err(failed)?;
                return Ok(Change {
                    bytes: result.bytes,
                    receipt: result.receipt,
                    deltas,
                });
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
                        if a.cached != b.cached {
                            deltas.push(Delta {
                                address: self
                                    .address(sheet.address(b.position).map_err(failed)?)?,
                                before: a.cached.clone().unwrap_or_default(),
                                after: b.cached.clone().unwrap_or_default(),
                            });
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
        })
    }
}

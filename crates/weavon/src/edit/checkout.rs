use super::*;
use crate::FormatId;
use weavon_agent_edit as view;
use weavon_office::edit::{TextTarget, cell_spans, slide_spans};

enum Target {
    Word(NonZeroU32),
    Slide(Part),
    Cell(Part),
}
struct Source<'a> {
    source: &'a str,
    bytes: &'a [u8],
    format: FormatId,
}
impl view::Resolver for Source<'_> {
    type Error = Error;
    fn refuse(reason: view::Refusal) -> Error {
        app(reason)
    }
    type Target = Target;
    #[inline(never)]
    fn resolve(&self, selection: &str) -> Result<Vec<view::Span<Target>>, Error> {
        let options = EditOptions::new(self.source);
        let at = (!selection.is_empty()).then_some(selection);
        let part = || {
            at.map(|at| {
                crate::locator::parse_locator("-", Some(at))
                    .map_err(app)?
                    .1
                    .ok_or_else(crate::error::stale_address)
            })
            .transpose()
        };
        let mut entries = Vec::new();
        match self.format {
            FormatId::Docx => {
                for span in spans(self.bytes, self.source, part()?.as_ref())? {
                    let n = NonZeroU32::new(span.block as u32 + 1)
                        .ok_or_else(crate::error::stale_address)?;
                    entries.push(view::Span {
                        anchor: format!("#p{n:04}"),
                        text: span.text,
                        target: Target::Word(n),
                    });
                }
            }
            FormatId::Pptx => {
                for (part, text) in
                    slide_spans(self.bytes, part()?.as_ref(), &options).map_err(app)?
                {
                    entries.push(view::Span {
                        anchor: format!("#{part}"),
                        text,
                        target: Target::Slide(part),
                    });
                }
            }
            FormatId::Xlsx => {
                let target = at.map(cell_target).transpose()?;
                let mut previous = String::new();
                let mut sheet = 0;
                for (part, value) in
                    cell_spans(self.bytes, target.as_ref(), &options).map_err(app)?
                {
                    let Part::Range { range } = &part else {
                        return Err(crate::error::stale_address());
                    };
                    if previous != range.sheet().as_str() {
                        previous = range.sheet().as_str().to_owned();
                        sheet += 1;
                    }
                    let text = match value {
                        CellValue::Text(text) => format!("text {text}"),
                        CellValue::Formula(text) => format!("formula {text}"),
                        CellValue::Number(number) => format!("number {number}"),
                        CellValue::Bool(flag) => format!("bool {flag}"),
                        CellValue::Empty => "empty".into(),
                        _ => return Err(crate::error::stale_address()),
                    };
                    entries.push(view::Span {
                        anchor: format!("#s{sheet:02}.{}", range.from()),
                        text,
                        target: Target::Cell(part),
                    });
                }
            }
            _ => {
                return Err(app(
                    "Checkout requires a Word document, workbook or slide deck.",
                ));
            }
        }
        Ok(entries)
    }
}
fn resolve(
    source: &str,
    bytes: &[u8],
    selection: &str,
    limit: usize,
) -> Result<view::Checkout<Target>, Error> {
    let format = crate::formats::native_input_format(source, bytes)?;
    let format = FormatId::from_name(format).ok_or_else(crate::error::stale_address)?;
    view::checkout(
        source,
        *Sha256Digest::of(bytes).as_bytes(),
        selection,
        &Source {
            source,
            bytes,
            format,
        },
        limit,
    )
}

/// Render a source-bound selection of paragraphs or typed cells.
///
/// # Errors
///
/// Returns an error for a missing selection, unsupported input or oversized view.
pub fn checkout(
    source: &str,
    bytes: &[u8],
    at: Option<&str>,
    limit: usize,
) -> Result<String, Error> {
    Ok(resolve(source, bytes, at.unwrap_or_default(), limit)?.render())
}

fn typed(text: &str) -> Result<CellValue, Error> {
    let invalid = || app("Use a typed cell value in the checkout.");
    if text == "empty" {
        return Ok(CellValue::Empty);
    }
    let (kind, value) = text.split_once(' ').ok_or_else(invalid)?;
    Ok(match kind {
        "number" => CellValue::Number(value.parse().map_err(|_| invalid())?),
        "bool" => CellValue::Bool(value.parse().map_err(|_| invalid())?),
        "text" => CellValue::Text(value.into()),
        "formula" => CellValue::Formula(value.into()),
        _ => return Err(invalid()),
    })
}

/// Re-resolve every anchor against the current revision before constructing any edit.
///
/// # Errors
///
/// Refuses stale, incomplete, reordered, repeated or invalid selections.
pub fn commit_ops(
    source: &str,
    bytes: &[u8],
    at: Option<&str>,
    text: &str,
    limit: usize,
) -> Result<Vec<Op>, Error> {
    if text.len() > limit {
        return Err(app(view::Refusal::Limit));
    }
    let selection = view::selection(text).map_err(app)?;
    if at.is_some_and(|at| at != selection) {
        return Err(app(view::Refusal::Stale));
    }
    let spans = resolve(source, bytes, selection, limit)?
        .splices(text)
        .map_err(app)?;
    let mut ops = Vec::with_capacity(spans.len());
    for span in spans {
        let op = match span.target {
            Target::Word(n) if span.before.is_empty() => Op::DocxSetText {
                target: Paragraph::Block(n),
                text: span.after,
            },
            Target::Word(n) => Op::DocxReplace {
                target: DocxTarget::Paragraph(Paragraph::Block(n)),
                find: span.before,
                replace: span.after,
                all: false,
                track: None,
            },
            Target::Slide(part) => Op::Pptx(PptxEdit::SetText {
                target: TextTarget::Part(part),
                text: span.after,
            }),
            Target::Cell(part) => Op::Xlsx(XlsxEdit::SetCells {
                target: CellTarget::Part(part),
                values: vec![vec![typed(&span.after)?]],
            }),
        };
        ops.push(op);
    }
    Ok(ops)
}

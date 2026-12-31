//! The host owns the calculator. An edit owns the input, overlay and output.
mod groups;
pub(super) use groups::shared_formulas;
use weavon_archive::xml::Splice;
use weavon_core::revision::Sha256Digest;
use weavon_core::shared::Sha256Hasher;
use weavon_xlsx_adapter as model;

use super::{
    Area, Book, Cell, CellValue, EditError, EditResult, Grid, Parts, Session, Shown, Writes, sheet,
};
use crate::edit::{markup, tree::Vocab};
pub use model::{CellAddress, CellContent, CellPos, FormulaState};
pub use weavon_xlsx_adapter::{
    BudgetExhausted, CellValue as Value, Evaluation, Number, Refusal, UnevaluatedCause, Workbook,
};

/// The service operation in the press companion.
pub const OPERATION: &str = "xlsx.calculate";
/// The edit succeeded but the host could not compute every total.
pub const STALE: &str = "Formula results are stale. Install the calculator with weavon pack install press or recalculate in Excel.";

/// A cell in the candidate workbook, before and after the edit.
#[derive(Debug)]
pub struct Change {
    /// Resolved sheet name and zero based coordinates.
    pub address: CellAddress,
    /// The previous content, including the formula it replaces.
    pub before: Option<CellContent>,
}

/// A bounded request. The original package carries defined names, sheet IDs and shared formulas.
pub struct Request<'a> {
    /// Binds the revision, limits, calendar and ordered writes.
    pub id: Sha256Digest,
    /// The digest of the supplied package.
    pub revision: Sha256Digest,
    /// Original package, borrowed for the duration of the call.
    pub package: &'a [u8],
    /// Candidate values and formula graph.
    pub workbook: &'a Workbook,
    /// Original array extents. Each stored member needs an individual result.
    /// The workbook graph links members to the master for refusal propagation.
    pub arrays: &'a [model::Reference],
    /// The overwritten values, in edit order.
    pub changes: &'a [Change],
    /// Formula refusals of the adapter before calculation.
    pub preflight: &'a [Refusal],
    /// The workbook uses the Mac calendar.
    pub date_1904: bool,
    /// The most cells allowed in a result.
    pub max_cells: usize,
    /// Remaining work for this transaction.
    pub max_steps: u64,
}

/// The response to one request.
pub struct Response {
    /// Copied from the request.
    pub id: Sha256Digest,
    /// Results and typed reasons that individual formulas could not run.
    pub evaluation: Evaluation,
    /// Work charged to the transaction, including probes of overwritten formulas.
    pub steps: u64,
}

/// A host must decode duplicate addresses as an error before constructing an evaluation.
pub trait Calculator {
    /// Calculate without modifying the source. Return `None` for a missing service.
    fn calculate(&self, request: Request<'_>) -> Option<Response>;
}

/// Calculation state after re-opening the candidate.
#[derive(Default, Debug)]
pub struct Report {
    /// Formula results verified in the candidate.
    pub evaluated: usize,
    /// Stale formulas, in workbook order.
    pub refusals: Vec<Refusal>,
    /// A formula needed a calculator and the host had none.
    pub unavailable: bool,
}
/// One calculation budget shared by all operations in a transaction.
#[derive(Default)]
pub struct Calculation<'a> {
    /// The host implementation, when installed.
    pub service: Option<&'a dyn Calculator>,
    /// Fail the edit if any formula cannot be calculated.
    pub required: bool,
    /// The remaining budget.
    pub remaining: u64,
    /// Reports in operation order.
    pub reports: Vec<Report>,
}

impl<'a> Calculation<'a> {
    /// Summary for a human or machine receipt.
    pub fn status(&self) -> Option<&'static str> {
        if self.reports.is_empty() {
            None
        } else if self
            .reports
            .iter()
            .any(|report| !report.refusals.is_empty())
        {
            Some("StaleUncomputed")
        } else {
            Some("Evaluated")
        }
    }
    /// Start a transaction with an explicit limit on engine work.
    pub fn new(service: Option<&'a dyn Calculator>, required: bool, max_steps: u64) -> Self {
        Self {
            service,
            required,
            remaining: max_steps,
            reports: Vec::new(),
        }
    }
}

fn invalid() -> EditError {
    edit_err!(VerifyFailed, "Invalid or stale xlsx.calculate response")
}
fn pos(cell: Cell) -> EditResult<CellPos> {
    CellPos::new(cell.row.get() - 1, u32::from(cell.col.get()) - 1).ok_or_else(invalid)
}
fn value(shown: Shown) -> EditResult<Option<Value>> {
    Ok(Some(match shown {
        Shown::Empty => return Ok(None),
        Shown::Bool(v) => Value::Bool(v),
        Shown::Text(v) => Value::Text(decode_xstring(&v)),
        Shown::Number(v) => Value::Number(
            v.parse()
                .ok()
                .and_then(model::Number::new)
                .ok_or_else(|| edit_err!(Parse, "Invalid numeric cell"))?,
        ),
        Shown::Error(v) => Value::Error(
            model::ErrorValue::parse(&v).ok_or_else(|| edit_err!(Parse, "Invalid error cell"))?,
        ),
        Shown::Formula(_) => return Err(invalid()),
    }))
}

fn is_xstring_escape(text: &str) -> bool {
    text.strip_prefix("_x").is_some_and(|rest| {
        rest.as_bytes().get(4) == Some(&b'_')
            && rest.bytes().take(4).all(|digit| digit.is_ascii_hexdigit())
    })
}

fn encode_xstring(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (at, c) in text.char_indices() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            '\r' => out.push_str("&#13;"),
            '_' if is_xstring_escape(text.get(at..).unwrap_or_default()) => {
                out.push_str("_x005F_");
            }
            _ => out.push(c),
        }
    }
    out
}

fn decode_xstring(text: &str) -> String {
    if !text.contains("_x") {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(at) = rest.find("_x") {
        out.push_str(rest.get(..at).unwrap_or_default());
        let tail = rest.get(at..).unwrap_or_default();
        if is_xstring_escape(tail)
            && let Some(hex) = tail.get(2..6)
            && let Ok(code) = u32::from_str_radix(hex, 16)
            && let Some(ch) = char::from_u32(code)
        {
            out.push(ch);
            rest = tail.get(7..).unwrap_or_default();
            continue;
        }
        out.push_str("_x");
        rest = tail.get(2..).unwrap_or_default();
    }
    out.push_str(rest);
    out
}
fn content(shown: Shown) -> EditResult<Option<CellContent>> {
    if let Shown::Formula(expr) = shown {
        return Ok(Some(CellContent::formula(
            &expr,
            FormulaState::StaleUncomputed,
        )));
    }
    Ok(value(shown)?.map(CellContent::Literal))
}

pub(super) struct Plan {
    workbook: Workbook,
    report: Report,
}

impl Calculation<'_> {
    #[inline(never)]
    pub(super) fn prepare(
        &mut self,
        session: &mut Session<'_>,
        book: &Book,
        writes: &Writes<'_>,
        bytes: &[u8],
    ) -> EditResult<Option<Plan>> {
        if !writes
            .values()
            .flatten()
            .any(|(_, v)| matches!(v, CellValue::Formula(_)))
            && !book.has_formulas(&mut session.parts)?
        {
            return Ok(None);
        }
        let limits = session.options.limits();
        let max_cells = limits.max_table_cells;
        let revision = session.base.digest;
        let tree = &book.workbook.tree;
        let date_1904 = tree
            .child(0, Vocab::Spreadsheet, "workbookPr")
            .and_then(|id| tree.attr(id, "date1904"))
            .is_some_and(|x| matches!(x, "1" | "true" | "on"));
        let mut hash = Sha256Hasher::new();
        hash.update(OPERATION.as_bytes());
        hash.update(revision.as_bytes());
        hash.update(&(max_cells as u64).to_le_bytes());
        hash.update(&self.remaining.to_le_bytes());
        hash.update(&[u8::from(date_1904)]);
        let mut workbook = Workbook::default();
        let mut changes = Vec::new();
        let strings = book.strings(&mut session.parts)?;
        let mut count = 0usize;
        let mut arrays = Vec::new();
        let mut budget = limits.max_archive_size;
        for sheet in book.sheets.iter().filter(|s| s.worksheet) {
            let mut model = model::Sheet::new(&sheet.name);
            let mut groups = groups::Groups::default();
            let xml = session.parts.xml(&sheet.path)?;
            let tree = &xml.tree;
            let grid = Grid::read(tree)?;
            for row in grid.rows {
                for c in row.cells {
                    count += 1;
                    if count > max_cells {
                        return Err(edit_err!(Limit, "Too many cells to calculate"));
                    }
                    let at =
                        CellPos::new(row.number - 1, u32::from(c.col) - 1).ok_or_else(invalid)?;
                    let shown = sheet::show(tree, Some(c.node), &strings)?;
                    let content = if let Shown::Formula(expr) = shown {
                        groups.observe(tree, c.node, at)?;
                        let cached = value(sheet::cached_value(tree, Some(c.node), &strings)?)?;
                        Some(CellContent::formula(
                            &expr,
                            cached.map_or(FormulaState::StaleUncomputed, FormulaState::Cached),
                        ))
                    } else {
                        content(shown)?
                    };
                    let style = tree.attr(c.node, "s").and_then(|s| s.parse().ok());
                    model.cells.insert(at, model::Cell { content, style });
                }
            }
            groups.expand(&mut model, &mut arrays, &mut budget)?;
            if let Some(writes) = writes.get(sheet.name.as_str()) {
                hash.update(&(sheet.name.len() as u64).to_le_bytes());
                hash.update(sheet.name.as_bytes());
                hash.update(&(writes.len() as u64).to_le_bytes());
                for &(at, new) in writes {
                    let at = pos(at)?;
                    let shown = Shown::of(new)?;
                    hash.update(&at.row().to_le_bytes());
                    hash.update(&at.column().to_le_bytes());
                    hash.update(&[match shown {
                        Shown::Empty => 0,
                        Shown::Text(_) => 1,
                        Shown::Number(_) => 2,
                        Shown::Bool(_) => 3,
                        Shown::Formula(_) => 4,
                        Shown::Error(_) => 5,
                    }]);
                    let text = shown.text();
                    hash.update(&(text.len() as u64).to_le_bytes());
                    hash.update(text.as_bytes());
                    let new_content = content(shown)?;
                    let before = match model.cells.get_mut(&at) {
                        Some(cell) => std::mem::replace(&mut cell.content, new_content),
                        None => {
                            model.cells.insert(
                                at,
                                model::Cell {
                                    content: new_content,
                                    style: None,
                                },
                            );
                            None
                        }
                    };
                    changes.push(Change {
                        address: CellAddress::new(&sheet.name, at),
                        before,
                    });
                }
            }
            workbook
                .push(model)
                .map_err(|_| edit_err!(AmbiguousLocator, "Duplicate sheet name"))?;
        }
        let formulas = workbook
            .sheets()
            .iter()
            .flat_map(|s| s.cells.values())
            .filter(|c| matches!(c.content, Some(CellContent::Formula { .. })))
            .count();
        if formulas == 0 {
            return Ok(None);
        }
        let preflight = workbook.preflight();
        let id = Sha256Digest::from_bytes(hash.finish());
        let response = self.service.and_then(|service| {
            service.calculate(Request {
                id,
                revision,
                package: bytes,
                workbook: &workbook,
                arrays: &arrays,
                changes: &changes,
                preflight: &preflight,
                date_1904,
                max_cells,
                max_steps: self.remaining,
            })
        });
        let unavailable = response.is_none();
        let evaluation = if let Some(reply) = response {
            if reply.id != id
                || reply.steps > self.remaining
                || reply
                    .evaluation
                    .budget_exhausted
                    .as_ref()
                    .is_some_and(|b| b.steps_used > reply.steps)
            {
                return Err(invalid());
            }
            self.remaining -= reply.steps;
            validate(
                &reply.evaluation,
                &workbook,
                max_cells,
                limits.max_archive_size,
            )?;
            reply.evaluation
        } else if self.required {
            return Err(edit_err!(
                CalculationUnavailable,
                "Install press with weavon pack install press to recalculate formulas"
            ));
        } else {
            Evaluation::default()
        };
        let refusals = workbook.settle(evaluation);
        if self.required
            && let Some(first) = refusals.first()
        {
            return Err(edit_err!(Unsupported, "Cannot recalculate {}", first));
        }
        let report = Report {
            evaluated: formulas.saturating_sub(refusals.len()),
            refusals,
            unavailable,
        };
        Ok(Some(Plan { workbook, report }))
    }
}

#[inline(never)]
fn validate(
    evaluation: &Evaluation,
    workbook: &Workbook,
    max_cells: usize,
    max_bytes: u64,
) -> EditResult<()> {
    let total = evaluation
        .values
        .len()
        .saturating_add(evaluation.unevaluated.len())
        .saturating_add(
            evaluation
                .budget_exhausted
                .as_ref()
                .map_or(0, |b| b.cells.len()),
        );
    if total > max_cells {
        return Err(invalid());
    }
    let mut seen: Vec<&CellAddress> = Vec::with_capacity(total);
    let mut bytes = 0_u64;
    let addresses = evaluation
        .values
        .keys()
        .chain(evaluation.unevaluated.iter().map(|(a, _)| a))
        .chain(
            evaluation
                .budget_exhausted
                .iter()
                .flat_map(|b| b.cells.iter()),
        );
    for address in addresses {
        seen.push(address);
        if !workbook.sheets().iter().any(|s| {
            s.name() == address.sheet
                && matches!(
                    s.cells.get(&address.pos).and_then(|c| c.content.as_ref()),
                    Some(CellContent::Formula { .. })
                )
        }) {
            return Err(invalid());
        }
        if let Some(Value::Text(text)) = evaluation.values.get(address) {
            bytes = bytes.saturating_add(text.len() as u64);
            if bytes > max_bytes || text.encode_utf16().count() > sheet::MAX_TEXT_CHARS {
                return Err(invalid());
            }
            sheet::check_cell_text(text)?;
        }
    }
    seen.sort_unstable();
    if seen.windows(2).any(|pair| pair[0] == pair[1]) {
        return Err(invalid());
    }
    Ok(())
}

impl Plan {
    #[inline(never)]
    pub(super) fn apply(&self, parts: &mut Parts<'_>, book: &Book, verify: bool) -> EditResult<()> {
        for (sheet, model) in book
            .sheets
            .iter()
            .filter(|s| s.worksheet)
            .zip(self.workbook.sheets())
        {
            if sheet.name != model.name() {
                return Err(invalid());
            }
            let part = parts.xml(&sheet.path)?;
            let tree = &part.tree;
            let grid = Grid::read(tree)?;
            let mut edits = Vec::new();
            for (&at, cell) in &model.cells {
                let Some(CellContent::Formula { state, .. }) = cell.content.as_ref() else {
                    continue;
                };
                let key =
                    sheet::cell_at((at.column() + 1) as u16, at.row() + 1).ok_or_else(invalid)?;
                let node = grid.cell(key).ok_or_else(invalid)?;
                let formula = tree.child(node, Vocab::Spreadsheet, "f");
                let expected = match state {
                    FormulaState::Evaluated(v) => Some(v),
                    FormulaState::StaleUncomputed => None,
                    FormulaState::Cached(_) => return Err(invalid()),
                };
                let old = tree.child(node, Vocab::Spreadsheet, "v");
                if verify {
                    let actual = value(sheet::cached_value(tree, Some(node), &[])?)?;
                    if actual.as_ref() != expected || expected.is_none() && old.is_some() {
                        return Err(invalid());
                    }
                    continue;
                }
                let Some(value) = expected else {
                    if let Some(index) = old {
                        edits.push(markup::remove(tree, index));
                    }
                    continue;
                };
                let (kind, space, text) = match value {
                    Value::Bool(v) => ("b", "", u8::from(*v).to_string()),
                    Value::Number(v) => ("n", "", sheet::number_text(v.get())?),
                    Value::Text(s) => (
                        "str",
                        if sheet::needs_preserve(s) {
                            r#" xml:space="preserve""#
                        } else {
                            ""
                        },
                        encode_xstring(s),
                    ),
                    Value::Error(v) => ("e", "", markup::text(v.as_str())),
                };
                let name = tree.sibling_name(formula.unwrap_or(node), "v");
                let bytes = format!("<{name}{space}>{text}</{name}>").into_bytes();
                let set_type = tree.attr(node, "t").unwrap_or("n") != kind;
                if formula.is_none() && old.is_none() {
                    let attrs = set_type.then(|| ("t", kind.to_owned()));
                    edits.extend(markup::extend(tree, node, attrs.as_slice(), &bytes)?);
                    continue;
                }
                if set_type {
                    edits.push(markup::set_attr(tree, node, "t", kind));
                }
                if let Some(index) = old {
                    let range = tree.outer(index);
                    if tree.slice(range.clone()) != bytes {
                        edits.push(Splice { range, bytes });
                    }
                } else {
                    edits.push(markup::insert(
                        tree.outer(formula.ok_or_else(invalid)?).end,
                        bytes,
                    ));
                }
            }
            if !edits.is_empty() {
                parts.splice(&part, edits)?;
            }
        }
        Ok(())
    }
    pub(super) fn report(self) -> Report {
        self.report
    }
}

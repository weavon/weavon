use crate::{
    Cell, ConfirmedBinding, Decimal, InferredBinding, Number, Pair, RefusalReason, Revision,
    SemanticKey, Slot, StoryFlip, Target, Workbook,
    discover::{Discovery, discover},
    story,
};

/// One observed quantity in the provenance graph.
#[derive(Clone, Debug)]
pub(crate) struct Observation {
    pub revision: Revision,
    pub part: String,
    pub number: Number,
    pub key: SemanticKey,
    pub period: String,
    pub kind: &'static str,
    pub id: String,
    pub quote: String,
}
impl Observation {
    fn report(pair: Pair<'_>, id: String) -> Self {
        let slot = pair.report;
        let quote = if slot.text.chars().count() <= 512 {
            slot.text.clone()
        } else {
            slot.number.raw.clone()
        };
        Self {
            revision: slot.revision.clone(),
            part: slot.part.clone(),
            number: slot.number.clone(),
            key: SemanticKey {
                sheet: "Report".into(),
                row_label_path: vec![slot.label.clone()],
                col_label_path: vec![slot.id.clone()],
            },
            period: pair.workbook.period.clone(),
            kind: match slot.target {
                Target::Table => "table_cell",
                Target::Chart => "chart_label",
                _ => "prose_inline",
            },
            id,
            quote,
        }
    }
    fn source(book: &Workbook, b: &InferredBinding, id: String) -> Result<Self, RefusalReason> {
        let e = b.check_book(book)?;
        let n = e.cell.number()?;
        Ok(Self {
            revision: book.revision.clone(),
            part: e.part,
            number: n.clone(),
            key: b.key.clone(),
            period: book.period.clone(),
            kind: if matches!(e.cell, Cell::Evaluated(_)) {
                "xlsx_formula_evaluated"
            } else {
                "xlsx_value"
            },
            id,
            quote: n.raw.clone(),
        })
    }
}

/// Extracted report and workbook quantities. A rollover does not assert equality across periods.
#[derive(Clone, Debug)]
pub struct NumberGraph {
    pub(crate) revisions: Vec<Revision>,
    pub(crate) quantities: Vec<Observation>,
}

/// An RFC 1 set-number proposal. Only a unique proposal is eligible for execution.
#[derive(Clone, Debug)]
pub struct Proposal {
    pub(crate) binding: InferredBinding,
    pub(crate) target: Slot,
    pub(crate) replacement: String,
    pub(crate) amount: Decimal,
    pub(crate) evidence: Vec<Observation>,
}
impl Proposal {
    /// Return the source key and match count.
    pub fn binding(&self) -> &InferredBinding {
        &self.binding
    }
    /// Return the replacement with the original display format.
    pub fn replacement(&self) -> &str {
        &self.replacement
    }
    /// Return the exact byte range in the old block.
    pub fn range(&self) -> std::ops::Range<usize> {
        self.target.range.clone()
    }
    /// Return the prior report block locator.
    pub fn locator(&self) -> String {
        self.target.locator()
    }
    /// Return the evidence excerpts in wire order.
    pub fn quotes(&self) -> impl Iterator<Item = &str> {
        self.evidence.iter().map(|o| o.quote.as_str())
    }
}

/// A diagnostic with a stable RFC 1 code.
#[derive(Clone, Debug)]
pub struct Refusal {
    pub(crate) reason: RefusalReason,
    pub(crate) target: Option<Slot>,
}
impl Refusal {
    /// Return the structured reason.
    pub fn reason(&self) -> RefusalReason {
        self.reason
    }
    /// Return the RFC 1 diagnostic code.
    pub fn code(&self) -> &'static str {
        self.reason.fields().1
    }
}

/// An edit with a verified binding. Candidates cannot construct this type.
#[derive(Clone, Debug)]
pub struct VerifiedEdit(Box<Proposal>);
impl std::ops::Deref for VerifiedEdit {
    type Target = Proposal;
    fn deref(&self) -> &Proposal {
        &self.0
    }
}

/// A nonempty ranked list of alternatives.
#[derive(Clone, Debug)]
pub struct Candidates(Vec<Proposal>);
impl std::ops::Deref for Candidates {
    type Target = [Proposal];
    fn deref(&self) -> &[Proposal] {
        &self.0
    }
}

/// One decision for one report slot.
#[derive(Clone, Debug)]
pub enum Resolution {
    /// A confirmed or independently proven edit.
    Unique(VerifiedEdit),
    /// Ranked alternatives for explicit review.
    Ask(Candidates),
    /// No operation is safe.
    Refused(Box<Refusal>),
}

/// The decision, provenance, and any prose that requires review.
#[derive(Clone, Debug)]
pub struct Rollover {
    /// Only a unique result authorizes a numeric edit.
    pub resolution: Resolution,
    /// Evidence from the report and source snapshots.
    pub graph: NumberGraph,
    /// Direction statements that became false. The text stays unchanged.
    pub flips: Vec<StoryFlip>,
}

/// Resolve one recurring slot. Supply past pairs in chronological order.
/// Recompute both live revisions from the actual files before calling this function.
/// Recheck the emitted preconditions before the host commits any changes.
pub fn rollover(
    history: &[Pair<'_>],
    current: &Workbook,
    confirmed: Option<&ConfirmedBinding>,
    live_report: &Revision,
    live_book: &Revision,
) -> Rollover {
    let last = history.last().copied();
    let mut graph = NumberGraph {
        revisions: vec![current.revision.clone()],
        quantities: Vec::new(),
    };
    let mut flips = Vec::new();
    let decision = (|| {
        let pair = last.ok_or(RefusalReason::MissingRequiredSource)?;
        let slot = pair.report;
        slot.guard()?;
        if slot.revision != *live_report
            || current.revision != *live_book
            || slot.revision.source == current.revision.source
        {
            return Err(RefusalReason::StaleRevision);
        }
        for (i, p) in history.iter().enumerate() {
            let id = if i + 1 == history.len() {
                slot.id.clone()
            } else {
                graph_id(slot, format!("past-{i}"))
            };
            graph.quantities.push(Observation::report(*p, id));
        }
        let mut propose =
            |binding: InferredBinding, index: usize| -> Result<Proposal, RefusalReason> {
                let mut evidence = graph.quantities[..history.len()].to_vec();
                for (i, p) in history.iter().enumerate() {
                    let id = graph_id(slot, format!("source-{index}-{i}"));
                    let obs = Observation::source(p.workbook, &binding, id)?;
                    graph.quantities.push(obs.clone());
                    evidence.push(obs);
                }
                let obs =
                    Observation::source(current, &binding, graph_id(slot, format!("new-{index}")))?;
                let value = slot.transform(obs.number.value())?;
                let replacement = slot
                    .number
                    .format(value)
                    .map_err(|_| RefusalReason::NoMatch)?;
                let amount = value
                    .round(slot.number.printed.scale, slot.number.display.rounding)
                    .map_err(|_| RefusalReason::NoMatch)?;
                graph.quantities.push(obs.clone());
                evidence.push(obs);
                Ok(Proposal {
                    binding,
                    target: slot.clone(),
                    replacement,
                    amount,
                    evidence,
                })
            };
        match discover(history, current, confirmed)? {
            Discovery::Proven(binding) => {
                let proposal = propose(*binding, 0)?;
                flips = story::for_proposal(&proposal, history.len())
                    .map_err(|_| RefusalReason::NoMatch)?;
                Ok(Resolution::Unique(VerifiedEdit(Box::new(proposal))))
            }
            Discovery::Ask(bindings) => bindings
                .into_iter()
                .enumerate()
                .map(|(i, b)| propose(b, i))
                .collect::<Result<_, _>>()
                .map(|items| Resolution::Ask(Candidates(items))),
        }
    })();
    for q in &graph.quantities {
        if !graph.revisions.contains(&q.revision) {
            graph.revisions.push(q.revision.clone())
        }
    }
    let resolution = decision.unwrap_or_else(|reason| {
        Resolution::Refused(Box::new(Refusal {
            reason,
            target: last.map(|p| p.report.clone()),
        }))
    });
    Rollover {
        resolution,
        graph,
        flips,
    }
}
fn graph_id(slot: &Slot, mut id: String) -> String {
    if id == slot.id {
        id.push('_')
    }
    id
}

/// Apply one atomic batch to an extracted block. The original text stays
/// unchanged on any refusal, unresolved question, overlap, or stale revision.
/// Only numeric spans change. The caller retains the story findings.
pub fn apply_block(
    block: &str,
    locator: &str,
    live_report: &Revision,
    live_book: &Revision,
    decisions: &[Resolution],
) -> Result<String, RefusalReason> {
    use RefusalReason::*;
    let mut edits = Vec::new();
    for decision in decisions {
        let edit = match decision {
            Resolution::Unique(edit) => edit,
            Resolution::Ask(_) => return Err(AmbiguousMatch),
            Resolution::Refused(r) => return Err(r.reason),
        };
        if edit.target.locator() != locator
            || &edit.target.revision != live_report
            || edit.evidence.last().map(|o| &o.revision) != Some(live_book)
            || edit.target.text != block
        {
            return Err(StaleRevision);
        }
        edits.push(edit);
    }
    edits.sort_by_key(|e| e.target.range.start);
    let mut output = String::new();
    let mut end = 0;
    for edit in edits {
        let span = edit.range();
        output.push_str(block.get(end..span.start).ok_or(AmbiguousMatch)?);
        output.push_str(edit.replacement());
        end = span.end;
    }
    output.push_str(&block[end..]);
    Ok(output)
}

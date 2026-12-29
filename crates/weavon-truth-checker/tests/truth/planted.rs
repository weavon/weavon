//! Changes the proven totals of a document one at a time.

use std::collections::BTreeSet;
use std::error::Error;

use weavon_truth_checker::{
    CellRef, Document, Fixed, NumberGraph, Origin, Quantity, Relation, RelationKind,
    RelationStatus, Verdict, check,
};

const OVERFLOW: &str = "a number does not fit";

/// A total, and what the checker says after its number was changed.
pub(crate) struct Planted {
    /// The position of the table in the document.
    pub(crate) table: usize,
    /// The cell in a document that has only this table.
    pub(crate) cell: CellRef,
    /// The changed number, as printed.
    pub(crate) printed: String,
    /// Whether rounding can no longer explain the changed number.
    pub(crate) is_wrong: bool,
    pub(crate) verdict: Option<Verdict>,
    /// Discrepancies on cells that were not changed.
    pub(crate) elsewhere: usize,
}

/// Moves each proven total up and down. The first change is the largest that
/// rounding explains in every sum with this number. The second is `past_edge`
/// printed steps more than rounding explains in the sum of the total itself.
pub(crate) fn plant(document: &Document, past_edge: i128) -> Result<Vec<Planted>, Box<dyn Error>> {
    let mut planted = Vec::new();
    for (index, table) in document.tables.iter().enumerate() {
        let document = Document {
            revision: document.revision.clone(),
            tables: vec![table.clone()],
            passages: Vec::new(),
        };
        let graph = check(&document)?;
        let sums = proven_sums(&graph);
        let outputs: BTreeSet<&str> = sums.iter().map(|sum| sum.output.as_str()).collect();
        for output in outputs {
            let total = Total::read(&graph, output, &sums)?;
            for direction in [1, -1] {
                let edge = total.steps_to_error(direction, true)? - 1 + past_edge;
                let harmless = total.steps_to_error(direction, false)? - 1;
                for steps in [harmless, edge] {
                    let moved = shift(&total.quantity.raw_text, steps * direction);
                    let Some(printed) = moved else { continue };
                    planted.push(Planted {
                        table: index,
                        is_wrong: steps == edge,
                        ..change(&document, total.cell, printed)?
                    });
                }
            }
        }
    }
    Ok(planted)
}

fn proven_sums(graph: &NumberGraph) -> Vec<&Relation> {
    let is_proven = |sum: &&Relation| {
        sum.status == RelationStatus::Proven && sum.kind != RelationKind::Identity
    };
    graph.relations().iter().filter(is_proven).collect()
}

/// A sum that has the changed number as its total or as an addend.
struct Use {
    /// The stated total minus the sum of the addends.
    residual: Fixed,
    tolerance: Fixed,
    is_output: bool,
    /// Whether a larger number makes the residual smaller.
    is_reversed: bool,
}

struct Total<'g> {
    cell: CellRef,
    quantity: &'g Quantity,
    uses: Vec<Use>,
}

impl<'g> Total<'g> {
    fn read(
        graph: &'g NumberGraph,
        output: &str,
        sums: &[&Relation],
    ) -> Result<Self, Box<dyn Error>> {
        let find = |id: &str| graph.quantities().iter().find(|quantity| quantity.id == id);
        let quantity = find(output).ok_or("no such total")?;
        let Origin::Table { cell, .. } = quantity.origin else {
            return Err("the total is not in a table".into());
        };
        let mut uses = Vec::new();
        for sum in sums {
            let own = sum.inputs.iter().find(|(id, _)| id == output);
            if own.is_none() && sum.output != output {
                continue;
            }
            let mut residual = find(&sum.output).ok_or("no such total")?.value;
            for (id, is_subtracted) in &sum.inputs {
                let value = find(id).ok_or("no such addend")?.value;
                let next = if *is_subtracted {
                    residual.checked_add(value)
                } else {
                    residual.checked_sub(value)
                };
                residual = next.ok_or(OVERFLOW)?;
            }
            uses.push(Use {
                residual,
                tolerance: sum.tolerance,
                is_output: sum.output == output,
                is_reversed: own.is_some_and(|(_, is_subtracted)| !is_subtracted),
            });
        }
        Ok(Self {
            cell,
            quantity,
            uses,
        })
    }

    /// The smallest number of printed steps that breaks a sum. With `as_output`,
    /// only the sums that give the number itself count.
    fn steps_to_error(&self, direction: i128, as_output: bool) -> Result<i128, Box<dyn Error>> {
        let rounding = &self.quantity.rounding;
        let step = rounding.header_scale - i32::try_from(rounding.shown_decimals)?;
        for steps in 1.. {
            for one in self.uses.iter().filter(|one| one.is_output || !as_output) {
                let sign = if one.is_reversed {
                    -direction
                } else {
                    direction
                };
                let moved = one.residual.checked_add(Fixed::new(steps * sign, step));
                let size = moved.and_then(Fixed::checked_abs);
                let order = size.and_then(|size| size.checked_cmp(one.tolerance));
                if order.ok_or(OVERFLOW)?.is_gt() {
                    return Ok(steps);
                }
            }
        }
        Err(OVERFLOW.into())
    }
}

fn change(document: &Document, cell: CellRef, printed: String) -> Result<Planted, Box<dyn Error>> {
    let mut changed = document.clone();
    changed
        .tables
        .get_mut(cell.table)
        .and_then(|table| table.rows.get_mut(cell.row))
        .and_then(|row| row.cells.get_mut(cell.column - 1))
        .ok_or("no such cell")?
        .clone_from(&printed);
    let graph = check(&changed)?;
    let verdict = graph.verdict(cell).cloned();
    let own = usize::from(matches!(verdict, Some(Verdict::Discrepancy(_))));
    Ok(Planted {
        table: 0,
        cell,
        printed,
        is_wrong: false,
        elsewhere: graph.discrepancies().count() - own,
        verdict,
    })
}

/// Adds `steps` to the last printed digit, or returns `None` for a number that
/// is not plain digits with commas, a point and a minus sign.
fn shift(printed: &str, steps: i128) -> Option<String> {
    let decimals = printed.split_once('.').map_or(0, |(_, tail)| tail.len());
    let has_commas = printed.contains(',');
    let units: i128 = printed.replace([',', '.'], "").parse().ok()?;
    let moved = units.checked_add(steps)?;
    let digits = format!("{:0>width$}", moved.unsigned_abs(), width = decimals + 1);
    let (whole, tail) = digits.split_at_checked(digits.len() - decimals)?;
    let mut text = String::new();
    for (index, digit) in whole.chars().enumerate() {
        if has_commas && index > 0 && (whole.len() - index) % 3 == 0 {
            text.push(',');
        }
        text.push(digit);
    }
    let sign = if moved < 0 { "-" } else { "" };
    let point = if decimals > 0 { "." } else { "" };
    Some(format!("{sign}{text}{point}{tail}"))
}

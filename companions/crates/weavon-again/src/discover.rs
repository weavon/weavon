use crate::{ConfirmedBinding, InferredBinding, Pair, RefusalReason, SemanticKey, Workbook};
use std::collections::{BTreeMap, BTreeSet};

pub(crate) enum Discovery {
    Proven(Box<InferredBinding>),
    Ask(Vec<InferredBinding>),
}

fn rank(key: &SemanticKey, label: &str) -> u8 {
    let name = label.to_lowercase();
    let mut score = 0;
    for path in [&key.row_label_path, &key.col_label_path] {
        for part in path {
            let part = part.to_lowercase();
            score = score.max(if name == part {
                2
            } else {
                u8::from(name.contains(&part))
            });
        }
    }
    score
}

pub(crate) fn discover(
    history: &[Pair<'_>],
    book: &Workbook,
    confirmed: Option<&ConfirmedBinding>,
) -> Result<Discovery, RefusalReason> {
    use RefusalReason::*;
    let last = history.last().ok_or(MissingRequiredSource)?;
    if history
        .iter()
        .any(|p| p.workbook.period_id == book.period_id)
    {
        return Err(StaleRevision);
    }
    for pair in &history[..history.len() - 1] {
        pair.report.guard()?;
    }
    if let Some(saved) = confirmed {
        for &pair in history {
            saved.validate(pair)?;
        }
        saved.validate_destination(book)?;
        return Ok(Discovery::Proven(Box::new(saved.binding.clone())));
    }

    let mut candidates = BTreeMap::new();
    let mut reports = BTreeSet::new();
    let mut workbooks = BTreeSet::new();
    let mut periods = BTreeSet::new();
    let mut support = 0;
    for (i, &pair) in history.iter().enumerate() {
        let slot = pair.report;
        if slot.id != last.report.id
            || slot.label != last.report.label
            || slot.target != last.report.target
            || slot.number.display != last.report.number.display
        {
            return Err(NoMatch);
        }
        let mut matches = BTreeMap::new();
        let mut failure = MissingRequiredSource;
        for entry in pair.workbook.entries() {
            match InferredBinding::new(slot, &entry) {
                Ok(b) => {
                    pair.workbook.lookup(&entry.key)?;
                    matches.insert(entry.key, b);
                }
                Err(MissingRequiredSource) => {}
                Err(NoMatch) => failure = NoMatch,
                Err(reason) => return Err(reason),
            }
        }
        if matches.is_empty() {
            return Err(failure);
        }
        if matches.len() == 1
            && !reports.contains(&slot.revision.digest)
            && !workbooks.contains(&pair.workbook.revision.digest)
            && !periods.contains(&pair.workbook.period_id)
        {
            reports.insert(slot.revision.digest);
            workbooks.insert(pair.workbook.revision.digest);
            periods.insert(&pair.workbook.period_id);
            support += 1;
        }
        if i == 0 {
            candidates = matches
        } else {
            candidates.retain(|key, b| matches.get(key) == Some(b));
            if candidates.is_empty() {
                return Err(NoMatch);
            }
        }
    }
    let mut ranked = Vec::new();
    let mut failure = MissingRequiredSource;
    let certain = candidates.len() == 1 && support >= 3;
    for (_, mut b) in candidates {
        b.periods = support;
        match b.check_book(book) {
            Ok(_) => ranked.push(b),
            Err(reason) => failure = reason,
        }
    }
    ranked.sort_by_key(|b| std::cmp::Reverse(rank(&b.key, &last.report.label)));
    if ranked.is_empty() {
        return Err(failure);
    }
    if certain {
        return Ok(Discovery::Proven(Box::new(ranked.remove(0))));
    }
    Ok(Discovery::Ask(ranked))
}

use crate::*;
use std::ops::Range;
use weavon_current_engine::{
    Consolidation, Effective, Occurrences, Operation, Outcome, consolidate,
};
use weavon_resolve::CivilDate;

#[derive(Clone)]
pub(crate) struct Line {
    pub origin: Range<usize>,
    pub edits: Vec<usize>,
}

type Span = (Range<usize>, Range<usize>);

pub(crate) fn rows(text: &str) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut next = 0;
    text.split(['\r', '\n']).map(move |line| {
        let start = next;
        next += line.len() + 1;
        start..start + line.len()
    })
}

pub(crate) fn trimmed(text: &str, row: &Range<usize>) -> Range<usize> {
    let line = &text[row.clone()];
    let start = row.end - line.trim_start().len();
    start..start + line.trim().len()
}

pub(crate) fn origins(text: &str, f: &mut Fuel) -> Result<Vec<Line>> {
    charge(f, sum(text.len(), 1)?, 48, 2)?;
    Ok(rows(text)
        .map(|row| trimmed(text, &row))
        .filter(|origin| !origin.is_empty())
        .map(|origin| Line {
            origin,
            edits: Vec::new(),
        })
        .collect())
}

fn breaks(text: &str) -> usize {
    text.matches(['\r', '\n']).count()
}

fn replaced(old: &str, new: &str, find: &str, replace: &str) -> Option<Vec<Span>> {
    let closes = |c: char| c.is_whitespace() || matches!(c, '.' | ',' | ';' | ':' | ')');
    let (mut i, mut j, mut from) = (0, 0, 0);
    let mut found = Vec::new();
    while let Some(at) = old[from..].find(find).map(|at| from + at) {
        let end = at + find.len();
        let gap = &old[i..at];
        let closed = replace.is_empty() && old[end..].chars().next().is_none_or(closes);
        let kept = closed
            .then(|| gap.strip_suffix(' '))
            .flatten()
            .unwrap_or(gap);
        let start = j + kept.len();
        if new.get(j..start) == Some(kept) && new[start..].starts_with(replace) {
            found.push((i + kept.len()..end, start..start + replace.len()));
            (i, j, from) = (end, start + replace.len(), end);
        } else if new[j..].starts_with(gap) {
            (i, j) = (at, j + gap.len());
            from = at + find.chars().next()?.len_utf8();
        } else {
            return None;
        }
    }
    (old[i..] == new[j..]).then_some(found)
}

fn gap(text: &str) -> usize {
    let runs = text.split(|c: char| !c.is_whitespace());
    runs.map(str::len).max().unwrap_or(0)
}

fn reach(find: &str, put: &str, f: &mut Fuel) -> Result<usize> {
    let shared = find.len().min(put.len());
    f.step(sum(
        find.len(),
        sum(put.len(), product(shared, shared)? / 16)?,
    )?)?;
    let inside = |at: &usize| *at > 0 && *at < find.len() && find.is_char_boundary(*at);
    let right = (0..=shared)
        .filter(inside)
        .any(|at| put.ends_with(&find[..at]));
    let left = (find.len() - shared..find.len())
        .filter(inside)
        .any(|at| put.starts_with(&find[at..]));
    let touching = put.matches(find).count() + usize::from(right) + usize::from(left);
    Ok(touching.max(usize::from(find.contains(put))))
}

fn changed(old: &str, new: &str) -> Span {
    let same = |(a, b): &(u8, u8)| a == b;
    let head = old.bytes().zip(new.bytes()).take_while(same).count();
    let tail = old.bytes().rev().zip(new.bytes().rev());
    let tail = tail.take(old.len().min(new.len()) - head);
    let tail = tail.take_while(same).count();
    (head..old.len() - tail, head..new.len() - tail)
}

fn spans(op: &Operation, block: Range<usize>, old: &str, new: &str) -> Vec<Span> {
    if let Operation::ReplaceQuotedSpan { find, replace, .. } = op {
        if breaks(find) == breaks(replace) {
            return rows(old)
                .zip(rows(new))
                .filter(|(a, b)| old[a.clone()] != new[b.clone()])
                .collect();
        }
        let shift = |r: Range<usize>| r.start + block.start..r.end + block.start;
        let tail = old.len() - block.end;
        let part = new.get(block.start..new.len().saturating_sub(tail));
        if let Some(found) =
            part.and_then(|part| replaced(&old[block.clone()], part, find, replace))
        {
            return found
                .into_iter()
                .map(|(a, b)| (shift(a), shift(b)))
                .collect();
        }
    }
    vec![changed(old, new)]
}

fn carry(old: &str, new: &str, spans: Vec<Span>, lines: Vec<Line>, ids: Range<usize>) -> Vec<Line> {
    let filled = |text: &str| -> Vec<_> {
        let rows = rows(text).filter(|row| !text[row.clone()].trim().is_empty());
        rows.collect()
    };
    let (before, after) = (filled(old), filled(new));
    let same = |i: usize, j: usize| old[before[i].clone()].trim() == new[after[j].clone()].trim();
    let mut out = Vec::with_capacity(after.len());
    let mut lines = lines.into_iter();
    let mut spans = spans.into_iter().peekable();
    let (mut a, mut b) = (0, 0);
    while let Some((mut from, mut to)) = spans.next() {
        let ahead = before[a..].iter().take_while(|r| r.end < from.start);
        let ahead = ahead.count();
        out.extend(lines.by_ref().take(ahead));
        (a, b) = (a + ahead, b + ahead);
        let (mut c, mut d) = (a, b);
        loop {
            while before.get(c).is_some_and(|r| r.start <= from.end) {
                c += 1;
            }
            while after.get(d).is_some_and(|r| r.start <= to.end) {
                d += 1;
            }
            let shared = |(x, y): &Span| {
                before[a..c].last().is_some_and(|r| x.start <= r.end)
                    || after[b..d].last().is_some_and(|r| y.start <= r.end)
            };
            match spans.next_if(shared) {
                Some(next) => (from, to) = next,
                None => break,
            }
        }
        let most = (c - a).min(d - b);
        let head = (0..most).take_while(|k| same(a + k, b + k)).count();
        let tail = (1..=most - head).take_while(|k| same(c - k, d - k));
        let tail = tail.count();
        out.extend(lines.by_ref().take(head));
        let gone: Vec<Line> = lines.by_ref().take(c - a - head - tail).collect();
        let start = match gone.first() {
            Some(line) => line.origin.start,
            None => out.last().map_or(0, |line| line.origin.end),
        };
        let end = gone.last().map_or(start, |line| line.origin.end);
        let mut edits: Vec<_> = gone.into_iter().flat_map(|line| line.edits).collect();
        edits.extend(ids.clone());
        edits.sort_unstable();
        edits.dedup();
        let line = Line {
            origin: start..end,
            edits,
        };
        out.extend(std::iter::repeat_n(line, d - b - head - tail));
        out.extend(lines.by_ref().take(tail));
        (a, b) = (c, d);
    }
    out.extend(lines);
    out
}

fn before(room: &Room, last: usize, count: usize) -> Option<Document> {
    let mut amendments = room.amendments[..=last].to_vec();
    amendments[last].instructions.truncate(count);
    match consolidate(&room.baseline, &amendments, room.effective_date) {
        Consolidation::Complete { document, .. } => Some(document),
        Consolidation::Blocked(_) => None,
    }
}

fn history(
    room: &Room,
    last: &Document,
    edits: &[Resolution],
    pass: usize,
    f: &mut Fuel,
) -> Result<Vec<Line>> {
    let mut lines = origins(room.baseline.document.text(), f)?;
    let mut prior = room.baseline.document.clone();
    let mut id = 0;
    for (i, amendment) in room.amendments.iter().enumerate() {
        for (j, instruction) in amendment.instructions.iter().enumerate() {
            let Some(Outcome::Unique(edit)) = edits.get(id).map(|r| &r.outcome) else {
                return Err(Error::Provenance);
            };
            let target = edit.op.target();
            if target.find_in(&prior).is_none() {
                charge(f, product(sum(id, 1)?, pass)?, 160, 48)?;
                prior = before(room, i, j).unwrap_or(prior);
            }
            let (Some(node), Ok(text)) = (target.find_in(&prior), edit.op.apply(&prior)) else {
                let (old, new) = (prior.text(), last.text());
                charge(f, sum(old.len(), new.len())?, 64, 8)?;
                let spans = vec![changed(old, new)];
                return Ok(carry(old, new, spans, lines, id..edits.len()));
            };
            charge(f, sum(prior.text().len(), text.len())?, 64, 8)?;
            let op = &instruction.operation;
            let spans = spans(op, node.span(), prior.text(), &text);
            lines = carry(prior.text(), &text, spans, lines, id..id + 1);
            prior = Document::new(prior.source().clone(), text);
            id += 1;
        }
    }
    if prior.text() != last.text() || id != edits.len() {
        return Err(Error::Provenance);
    }
    Ok(lines)
}

pub(crate) fn valid_day(day: Date) -> Result<()> {
    day.to_string()
        .parse::<CivilDate>()
        .map(|_| ())
        .map_err(|_| Error::InvalidDate)
}

pub(crate) enum History {
    Blocked(Vec<Resolution>),
    Complete {
        document: Box<Document>,
        edits: Vec<Resolution>,
        lines: Vec<Line>,
        floor: Option<Date>,
    },
}

fn growth(room: &Room, f: &mut Fuel) -> Result<usize> {
    let base = room.baseline.document.text();
    let mut extra = 0;
    let mut rows = sum(breaks(base), 1)?;
    let mut puts: Vec<(usize, String)> = Vec::new();
    let mut largest = base.len();
    let mut widest = sum(gap(base), 2)?;
    for i in room.amendments.iter().flat_map(|a| &a.instructions) {
        charge(f, 1, 1024, 32)?;
        if let Some(choice) = &i.choice {
            charge(f, choice.len(), 4, 2)?;
        }
        let (place, put, mut size) = match &i.operation {
            Operation::ReplaceQuotedSpan {
                find,
                replace,
                occurrences,
                within,
                ..
            } => {
                let mut sites = 1;
                if *occurrences == Occurrences::Each {
                    f.step(sum(base.len(), 1)?)?;
                    sites = base.matches(find.as_str()).count();
                    for (copies, put) in &puts {
                        sites = sum(sites, product(*copies, reach(find, put, f)?)?)?;
                    }
                    sites = sites.min(largest / find.len().max(1));
                }
                let growth = product(sites, replace.len().saturating_sub(find.len()))?;
                rows = sum(rows, product(sites, breaks(replace))?)?;
                puts.push((sites, replace.clone()));
                (
                    within,
                    String::new(),
                    sum(growth, sum(find.len(), replace.len())?)?,
                )
            }
            Operation::AddParagraph { target, content }
            | Operation::ReviseParagraph {
                target, content, ..
            }
            | Operation::ReplaceExhibitOrSchedule { target, content } => {
                f.step(product(rows, content.len())?)?;
                rows = sum(rows, sum(breaks(content), 2)?)?;
                (target, content.clone(), content.len())
            }
            Operation::RemoveParagraph { target, .. } => (target, String::new(), 0),
            Operation::RedesignateParagraph { from, to } => (from, to.to_string(), 0),
        };
        if !matches!(i.operation, Operation::ReplaceQuotedSpan { .. }) {
            charge(f, put.len(), 2, 1)?;
            widest = widest.max(gap(&put));
            puts.extend([(1, put), (4, String::new())]);
            size = sum(size, product(widest, 2)?)?;
        }
        largest = sum(largest, sum(size, 2)?)?;
        let size = sum(size, place.to_string().len())?;
        extra = sum(extra, sum(size, sum(i.request_id.len(), i.clause.len())?)?)?;
    }
    Ok(extra)
}

pub(crate) fn prepare(room: &Room, f: &mut Fuel) -> Result<(Vec<Source>, History)> {
    f.reserve(2048)?;
    f.step(1)?;
    valid_day(room.effective_date)?;
    let mut sources = Vec::new();
    let mut ids = BTreeSet::new();
    let mut weight = 0;
    let mut duplicate = false;
    let mut pin = |doc: &Document, role, date: Option<Date>, f: &mut Fuel| -> Result<()> {
        let name = doc.source().as_str();
        charge(f, sum(name.len(), doc.text().len())?, 4, 4)?;
        charge(f, 1, 1024, 32)?;
        if !line(name) || name.trim() != name {
            return Err(Error::InvalidSource);
        }
        duplicate |= !ids.insert(name.to_owned());
        if let Some(date) = date {
            valid_day(date)?;
        }
        let digest = Sha256::digest(doc.text().as_bytes());
        if digest.to_string() != doc.digest().to_string() {
            return Err(Error::Provenance);
        }
        let id = format!("doc_{}", Sha256::digest(name.as_bytes()));
        sources.push(Source {
            id,
            name: name.to_owned(),
            role,
            date,
            digest,
            text: doc.text().to_owned(),
        });
        weight = sum(weight, sum(doc.text().len(), name.len())?)?;
        Ok(())
    };
    let base = &room.baseline;
    pin(
        &base.document,
        match room.role {
            Role::Agreement => "main_agreement",
            Role::Regulation => "regulation",
            Role::Statute => "statute",
        },
        base.text_date,
        f,
    )?;
    for doc in &room.exhibits {
        pin(doc, "exhibit", base.text_date, f)?;
    }
    for a in &room.amendments {
        let date = match a.effective {
            Effective::On(d) => Some(d),
            Effective::DelayedIndefinitely => None,
        };
        pin(&a.document, "amendment", date, f)?;
        for citation in &a.cites {
            charge(f, 1, 256, 32)?;
            if let weavon_current_engine::Citation::Source(id) = citation {
                charge(f, id.as_str().len(), 8, 4)?;
            }
        }
    }
    let count = room.amendments.iter().map(|a| a.instructions.len());
    let count = count.sum::<usize>();
    let bytes = sum(weight, growth(room, f)?)?;
    let passes = sum(count, 1)?;
    charge(
        f,
        product(passes, bytes)?,
        if count == 0 { 8 } else { 160 },
        if count == 0 { 4 } else { 48 },
    )?;
    charge(f, product(base.document.nodes().len(), passes)?, 1024, 16)?;
    charge(
        f,
        product(room.amendments.len(), room.amendments.len())?,
        16,
        16,
    )?;
    let result = consolidate(base, &room.amendments, room.effective_date);
    let (document, edits) = match result {
        Consolidation::Blocked(resolutions) => return Ok((sources, History::Blocked(resolutions))),
        Consolidation::Complete { document, edits } => (document, edits),
    };
    if duplicate || sources.iter().any(|s| s.text.is_empty()) {
        return Err(Error::InvalidSource);
    }
    let mut floor = base.text_date;
    for a in &room.amendments {
        let Effective::On(d) = a.effective else {
            return Err(Error::InvalidDate);
        };
        if floor.is_some_and(|prior| prior > d) || d > room.effective_date {
            return Err(Error::InvalidDate);
        }
        floor = Some(d);
        for i in &a.instructions {
            if let Some(Effective::On(day)) = i.effective {
                valid_day(day)?;
                floor = floor.max(Some(day));
            }
        }
    }
    let lines = history(room, &document, &edits, bytes, f)?;
    Ok((
        sources,
        History::Complete {
            document: Box::new(document),
            edits,
            lines,
            floor,
        },
    ))
}

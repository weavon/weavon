//! Boolean kernel. Positive literals start at one and negation flips the sign.
use super::*;

#[derive(Clone, Copy, Default)]
struct Cell {
    value: i8,
    phase: bool,
    level: usize,
    reason: Option<usize>,
    activity: u64,
}
#[derive(Default)]
pub struct Sat {
    vars: V<Cell>,
    clauses: V<V<i32>>,
    trail: V<i32>,
    head: usize,
    level: usize,
    conflicts: u64,
    origins: V<(usize, RowId)>,
    in_conflict: V<bool>,
}

fn index(l: i32) -> usize {
    l.unsigned_abs() as usize - 1
}
fn val(vars: &[Cell], lit: i32) -> i8 {
    vars[index(lit)].value * lit.signum() as i8
}
impl Sat {
    pub fn variable(&mut self, f: &mut Fuel) -> R<i32> {
        f.step(1)?;
        ensure(self.vars.len() < i32::MAX as usize, Error::Range)?;
        self.vars.push(Cell::default(), f)?;
        Ok(self.vars.len() as i32)
    }
    pub fn clause(&mut self, lits: &[i32], f: &mut Fuel) -> R<()> {
        let mut row = V::new();
        for &l in lits {
            f.step(1 + 2 * row.len())?;
            ensure(l != 0 && index(l) < self.vars.len(), Error::Unbound)?;
            if row.contains(&-l) {
                return Ok(());
            }
            if !row.contains(&l) {
                row.push(l, f)?;
            }
        }
        self.clauses.push(row, f)?;
        Ok(())
    }
    pub(super) fn assert_rows(&mut self, lits: &[i32], rows: &[RowId], f: &mut Fuel) -> R<()> {
        let index = self.clauses.len();
        self.clause(lits, f)?;
        if index < self.clauses.len() {
            for &row in rows {
                self.origins.push((index, row), f)?;
            }
        }
        Ok(())
    }

    fn conflict(&mut self, clause: usize, f: &mut Fuel) -> R<()> {
        if self.origins.is_empty() {
            return Ok(());
        }
        while self.in_conflict.len() < self.clauses.len() {
            f.step(1)?;
            self.in_conflict.push(false, f)?;
        }
        let mut seen = fill(self.vars.len(), false, f)?;
        let mut pending = copy(&[clause], f)?;
        while let Some(i) = pending.pop() {
            f.step(1 + self.clauses[i].len())?;
            self.in_conflict[i] = true;
            for &lit in self.clauses[i].iter() {
                let var = index(lit);
                if !core::mem::replace(&mut seen[var], true)
                    && let Some(reason) = self.vars[var].reason
                    && reason != i
                {
                    pending.push(reason, f)?;
                }
            }
        }
        Ok(())
    }

    pub(super) fn support(&self, f: &mut Fuel) -> R<V<RowId>> {
        f.step(self.origins.len())?;
        let mut rows = V::new();
        for &(i, row) in self.origins.iter() {
            if self.in_conflict[i] {
                rows.push(row, f)?;
            }
        }
        Ok(rows)
    }
    pub fn value(&self, lit: i32) -> R<bool> {
        ensure(
            lit != 0 && index(lit) < self.vars.len() && self.vars[index(lit)].value != 0,
            Error::Model,
        )?;
        Ok(val(&self.vars, lit) > 0)
    }
    fn assign(&mut self, l: i32, reason: Option<usize>, f: &mut Fuel) -> R<bool> {
        f.step(1)?;
        let v = &mut self.vars[index(l)];
        if v.value != 0 {
            return Ok(v.value == l.signum() as i8);
        }
        self.trail.push(l, f)?;
        v.value = l.signum() as i8;
        v.phase = l > 0;
        v.reason = reason;
        v.level = self.level;
        Ok(true)
    }
    fn propagate(&mut self, f: &mut Fuel) -> R<Option<usize>> {
        while self.head < self.trail.len() {
            let false_lit = -self.trail[self.head];
            self.head += 1;
            f.step(1 + self.clauses.len())?;
            for i in 0..self.clauses.len() {
                let c = &mut self.clauses[i];
                if c.len() < 2 {
                    continue;
                }
                if c[0] == false_lit {
                    c.swap(0, 1);
                }
                if c[1] != false_lit || val(&self.vars, c[0]) > 0 {
                    continue;
                }
                f.step(c.len())?;
                if let Some(pos) = (2..c.len()).find(|&p| val(&self.vars, c[p]) >= 0) {
                    c.swap(1, pos);
                    continue;
                }
                let unit = c[0];
                if !self.assign(unit, Some(i), f)? {
                    return Ok(Some(i));
                }
            }
        }
        Ok(None)
    }
    fn backtrack(&mut self, level: usize, f: &mut Fuel) -> R<()> {
        while let Some(&lit) = self.trail.last() {
            f.step(1)?;
            let v = &mut self.vars[index(lit)];
            if v.level <= level {
                break;
            }
            v.value = 0;
            v.reason = None;
            self.trail.pop();
        }
        self.level = level;
        self.head = self.head.min(self.trail.len());
        Ok(())
    }
    fn learn(&mut self, mut reason: usize, f: &mut Fuel) -> R<()> {
        let mut seen = fill(self.vars.len(), false, f)?;
        let mut clause = copy(&[0], f)?;
        let mut pending = 0;
        let mut cursor = self.trail.len();
        loop {
            f.step(1 + self.clauses[reason].len())?;
            for &l in self.clauses[reason].iter() {
                let k = index(l);
                let v = &mut self.vars[k];
                if seen[k] || v.level == 0 {
                    continue;
                }
                seen[k] = true;
                v.activity = v.activity.saturating_add(1024);
                if v.level == self.level {
                    pending += 1;
                } else {
                    clause.push(l, f)?;
                }
            }
            let pivot = loop {
                f.step(1)?;
                cursor = cursor.checked_sub(1).ok_or(Error::Evidence)?;
                let l = self.trail[cursor];
                if seen[index(l)] {
                    break l;
                }
            };
            ensure(pending > 0, Error::Evidence)?;
            pending -= 1;
            if pending == 0 {
                clause[0] = -pivot;
                break;
            }
            reason = self.vars[index(pivot)].reason.ok_or(Error::Evidence)?;
        }
        let mut jump = 0;
        for j in 1..clause.len() {
            let level = self.vars[index(clause[j])].level;
            if level > jump {
                jump = level;
                clause.swap(1, j);
            }
        }
        self.backtrack(jump, f)?;
        let unit = clause[0];
        self.clauses.push(clause, f)?;
        ensure(
            self.assign(unit, Some(self.clauses.len() - 1), f)?,
            Error::Evidence,
        )?;
        self.conflicts = self.conflicts.wrapping_add(1);
        if self.conflicts.is_multiple_of(64) {
            f.step(self.vars.len())?;
            for v in self.vars.iter_mut() {
                v.activity >>= 1;
            }
        }
        Ok(())
    }
    pub fn solve(&mut self, f: &mut Fuel) -> R<bool> {
        f.step(self.vars.len() + self.clauses.len())?;
        for v in self.vars.iter_mut() {
            v.value = 0;
            v.reason = None;
            v.level = 0;
        }
        while self.trail.pop().is_some() {}
        self.head = 0;
        self.level = 0;
        for i in 0..self.clauses.len() {
            let c = &self.clauses[i];
            if c.is_empty() || c.len() == 1 && !self.assign(c[0], Some(i), f)? {
                self.conflict(i, f)?;
                return Ok(false);
            }
        }
        loop {
            if let Some(i) = self.propagate(f)? {
                self.conflict(i, f)?;
                if self.level == 0 {
                    return Ok(false);
                }
                self.learn(i, f)?;
                continue;
            }
            f.step(self.vars.len() + 1)?;
            let Some((k, v)) = self
                .vars
                .iter()
                .enumerate()
                .filter(|(_, v)| v.value == 0)
                .max_by_key(|(i, v)| (v.activity, core::cmp::Reverse(*i)))
            else {
                return Ok(true);
            };
            self.level += 1;
            let l = (k as i32 + 1) * if v.phase { 1 } else { -1 };
            self.assign(l, None, f)?;
        }
    }
}

use super::*;

#[derive(Clone, Copy)]
enum Match<'a> {
    Id,
    Class(Option<Table<'a>>),
    Coverage(Table<'a>),
}
impl Match<'_> {
    fn accepts(self, id: u16, test: u16) -> Result<bool> {
        Ok(match self {
            Self::Id => id == test,
            Self::Class(c) => c.map(|t| t.class(id)).transpose()?.unwrap_or(0) == test,
            Self::Coverage(_) if test == 0 => return Err(Error::Invalid),
            Self::Coverage(t) => t.at(test as usize)?.coverage(id)?.is_some(),
        })
    }
}
impl<'a> Vm<'a, '_, '_> {
    pub(super) fn context(
        &mut self,
        l: Lookup<'a>,
        t: Table<'a>,
        at: usize,
        chain: bool,
        f: &mut Fuel,
    ) -> Result<Option<usize>> {
        let fmt = t.u(0)?;
        let gid = self.run.glyph(at).id;
        if fmt == 3 {
            return self.rule(l, at, t.at(2)?, [Match::Coverage(t); 3], chain, f);
        }
        let Some(ix) = t.sub(2)?.coverage(gid)? else {
            return Ok(None);
        };
        let (p, idx, tests) = match fmt {
            1 => (4, ix, [Match::Id; 3]),
            2 => {
                let input = t.sub(if chain { 6 } else { 4 })?;
                let tests = if chain {
                    [
                        Match::Class(t.opt(4)?),
                        Match::Class(Some(input)),
                        Match::Class(t.opt(8)?),
                    ]
                } else {
                    [Match::Class(Some(input)); 3]
                };
                (
                    if chain { 10 } else { 6 },
                    input.class(gid)? as usize,
                    tests,
                )
            }
            _ => return Err(Error::Invalid),
        };
        if idx >= t.n(p)? {
            return Ok(None);
        }
        let Some(set) = t.opt(p + 2 + idx * 2)? else {
            return Ok(None);
        };
        for j in 0..set.n(0)? {
            f.step(1)?;
            let r = self.rule(l, at, set.item(0, j)?, tests, chain, f)?;
            if r.is_some() {
                return Ok(r);
            }
        }
        Ok(None)
    }
    fn rule(
        &mut self,
        l: Lookup<'a>,
        at: usize,
        r: Table<'a>,
        tests: [Match<'a>; 3],
        chain: bool,
        f: &mut Fuel,
    ) -> Result<Option<usize>> {
        let first = self.run.trail.len();
        let result = self.matched(l, at, r, tests, chain, f);
        self.run.trail.truncate(first);
        result
    }
    fn matched(
        &mut self,
        l: Lookup<'a>,
        at: usize,
        r: Table<'a>,
        tests: [Match<'a>; 3],
        chain: bool,
        f: &mut Fuel,
    ) -> Result<Option<usize>> {
        let first = self.run.trail.len();
        let mut p = 0;
        let mut end = at;
        let mut records = 0;
        for (index, test) in tests.into_iter().enumerate() {
            let phase = if index == 1 {
                Phase::Input
            } else {
                Phase::Context
            };
            if phase == Phase::Context && !chain {
                continue;
            }
            let n = r.n(p)?;
            p += 2;
            if !chain {
                records = r.n(p)?;
                p += 2
            }
            if phase == Phase::Input {
                if n == 0 {
                    return Err(Error::Invalid);
                }
                push(&mut self.run.trail, at, f)?
            }
            let mut k = if index == 2 { end } else { at };
            for idx in 0..n {
                f.step(1)?;
                if phase == Phase::Input && idx == 0 {
                    if matches!(test, Match::Coverage(_)) {
                        if !test.accepts(self.run.glyph(at).id, r.u(p)?)? {
                            return Ok(None);
                        }
                        p += 2
                    }
                    continue;
                }
                let value = r.u(p)?;
                let step = Step {
                    at: k,
                    back: index == 0,
                    phase,
                };
                let Some(next) = self.seek(l, step, f, |g| test.accepts(g.id, value))? else {
                    return Ok(None);
                };
                k = next;
                if phase == Phase::Input {
                    push(&mut self.run.trail, k, f)?
                }
                p += 2
            }
            if phase == Phase::Input {
                end = k
            }
        }
        if chain {
            records = r.n(p)?;
            p += 2
        }
        let mut stop = end + 1;
        for _ in 0..records {
            f.step(1)?;
            let seq = first + r.n(p)?;
            let sub = Lookup::read(self.list, r.n(p + 2)?)?;
            p += 4;
            let Some(&k) = self.run.trail.get(seq) else {
                continue;
            };
            let before = self.run.len();
            if k >= before || sub.reverse(self.pos)? || self.execute(sub, k, f)?.is_none() {
                continue;
            }
            stop = self.shift(seq, before, stop, f)?.max(at)
        }
        Ok(Some(stop))
    }
    /// Move the matched positions after a nested lookup changed the run length.
    fn shift(&mut self, seq: usize, before: usize, stop: usize, f: &mut Fuel) -> Result<usize> {
        let after = self.run.len();
        let trail = &mut self.run.trail;
        let k = trail[seq];
        f.step(trail.len() - seq)?;
        if after > before {
            let added = after - before;
            grow(trail, added, f)?;
            for v in &mut trail[seq + 1..] {
                *v += added
            }
            trail.splice(seq + 1..seq + 1, k + 1..=k + added);
            Ok(stop + added)
        } else {
            let removed = before - after;
            let gone = removed.min(trail.len() - seq - 1);
            trail.drain(seq + 1..seq + 1 + gone);
            for v in &mut trail[seq + 1..] {
                *v = v.saturating_sub(removed)
            }
            Ok(stop.saturating_sub(removed))
        }
    }
}

use super::*;
#[derive(Default)]
pub(super) struct Rule {
    chain: bool,
    back: Vec<Vec<u16>>,
    pub input: Vec<Vec<u16>>,
    ahead: Vec<Vec<u16>>,
    pub calls: Vec<(u16, u16)>,
}
impl Rule {
    fn finish(&mut self, t: Data<'_>, p: usize, n: usize) -> Result<bool> {
        if self.input.is_empty() {
            return Err(Error::Invalid);
        }
        if self
            .input
            .iter()
            .chain(&self.back)
            .chain(&self.ahead)
            .any(Vec::is_empty)
        {
            return Ok(false);
        }
        t.work(n, 8)?;
        for j in 0..n {
            self.calls.push((t.u(p + 4 * j)?, t.u(p + 4 * j + 2)?))
        }
        Ok(true)
    }
    pub fn encode(&self, map: &Gids, live: &Gids) -> Result<Vec<u8>> {
        let calls: Vec<_> = self
            .calls
            .iter()
            .filter_map(|(i, j)| live.get(j).map(|id| (*i, *id)))
            .collect();
        let mut b = words(&[3]);
        let mut parts = Vec::new();
        for (k, seq) in [&self.back, &self.input, &self.ahead]
            .into_iter()
            .enumerate()
        {
            if k != 1 && !self.chain {
                continue;
            }
            push(&mut b, small(seq.len())?);
            if !self.chain {
                push(&mut b, small(calls.len())?)
            }
            for group in seq {
                let ids = group
                    .iter()
                    .map(|&g| translated(map, g))
                    .collect::<Result<Vec<_>>>()?;
                parts.push((b.len(), cov(&ids)?));
                push(&mut b, 0)
            }
        }
        if self.chain {
            push(&mut b, small(calls.len())?)
        }
        for (i, j) in calls {
            push(&mut b, i);
            push(&mut b, j)
        }
        for (p, v) in parts {
            link(&mut b, p, &v)?
        }
        Ok(b)
    }
}
fn groups(t: Data<'_>, map: &Gids) -> Result<Map<u16, Vec<u16>>> {
    t.work(map.len(), 64)?;
    let mut out = Map::<_, Vec<_>>::new();
    for &g in map.keys() {
        out.entry(class(t, g)?).or_default().push(g)
    }
    Ok(out)
}
pub(super) fn read(
    t: Data<'_>,
    chain: bool,
    map: &Gids,
    targets: Option<&Set<u16>>,
) -> Result<Vec<Rule>> {
    let mut rules = Vec::new();
    let fmt = t.u(0)?;
    let allowed = |g: &u16| targets.is_none_or(|s| s.contains(g));
    if fmt == 3 {
        let mut r = Rule {
            chain,
            ..Rule::default()
        };
        let mut p = 2;
        for (k, seq) in [&mut r.back, &mut r.input, &mut r.ahead]
            .into_iter()
            .enumerate()
        {
            if !chain && k != 1 {
                continue;
            }
            let n = t.n(p)?;
            p += if chain { 2 } else { 4 };
            t.work(n, 48)?;
            for j in 0..n {
                let mut glyphs: Vec<_> = coverage(t.sub(p)?, map)?.iter().map(|v| v.1).collect();
                p += 2;
                if k == 1 && j == 0 {
                    glyphs.retain(allowed)
                }
                seq.push(glyphs)
            }
        }
        let (p, n) = if chain {
            (p + 2, t.n(p)?)
        } else {
            (p, t.n(4)?)
        };
        if r.finish(t, p, n)? {
            rules.push(r)
        }
        return Ok(rules);
    }
    if fmt != 1 && fmt != 2 {
        return Err(Error::Invalid);
    }
    let mut sets = Map::<usize, Vec<u16>>::new();
    let mut defs = [Map::new(), Map::new(), Map::new()];
    let start = if fmt == 1 {
        4
    } else if chain {
        10
    } else {
        6
    };
    if fmt == 2 {
        for (i, def) in defs.iter_mut().enumerate() {
            if chain || i == 1 {
                *def = groups(class_def(t, if chain { 4 + 2 * i } else { 4 })?, map)?
            }
        }
    }
    for (idx, g) in coverage(t.sub(2)?, map)? {
        if !allowed(&g) {
            continue;
        }
        let key = if fmt == 1 {
            idx
        } else {
            class(class_def(t, if chain { 6 } else { 4 })?, g)? as usize
        };
        sets.entry(key).or_default().push(g);
    }
    for (idx, first) in sets {
        if idx >= t.n(start)? {
            continue;
        }
        let Some(set) = t.opt(start + 2 + idx * 2)? else {
            continue;
        };
        for j in 0..set.n(0)? {
            let d = item(set, 0, j)?;
            let mut p = 0;
            let mut r = Rule {
                chain,
                ..Rule::default()
            };
            d.work(1, 192)?;
            for (k, seq) in [&mut r.back, &mut r.input, &mut r.ahead]
                .into_iter()
                .enumerate()
            {
                if k != 1 && !chain {
                    continue;
                }
                let n = d.n(p)?;
                p += if chain { 2 } else { 4 };
                d.work(n, 48)?;
                for i in 0..n {
                    if k == 1 && i == 0 {
                        d.work(first.len(), 2)?;
                        seq.push(first.clone());
                        continue;
                    }
                    let key = d.u(p)?;
                    p += 2;
                    seq.push(if fmt == 1 {
                        if map.contains_key(&key) {
                            vec![key]
                        } else {
                            Vec::new()
                        }
                    } else if let Some(v) = defs[k].get(&key) {
                        d.work(v.len(), 2)?;
                        v.clone()
                    } else {
                        Vec::new()
                    });
                }
            }
            let (p, n) = if chain {
                (p + 2, d.n(p)?)
            } else {
                (p, d.n(2)?)
            };
            if r.finish(d, p, n)? {
                rules.push(r)
            }
        }
    }
    Ok(rules)
}

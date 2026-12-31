//! Ground terms in topological order. Applications of a symbol share one signature.
use super::*;
#[derive(Clone, Copy)]
pub struct Application<'a> {
    pub function: Symbol,
    pub args: &'a [Var],
    pub result: Var,
}
#[derive(Debug)]
pub struct Equality {
    pub left: Var,
    pub right: Var,
    pub reason: Reason,
}
#[derive(Debug)]
pub enum Reason {
    Given(u32),
    Congruent(u32, u32),
}
#[derive(Debug)]
pub struct Closure {
    pub classes: V<Var>,
    pub derivation: V<Equality>,
    pub conflict: Option<u32>,
}
fn root(parents: &[Var], mut x: Var, f: &mut Fuel) -> R<Var> {
    loop {
        f.step(1)?;
        let y = *parents.get(x.0 as usize).ok_or(Error::Unbound)?;
        if y == x {
            return Ok(x);
        }
        x = y;
    }
}
impl Closure {
    fn unite(
        &mut self,
        sizes: &mut [usize],
        eq: Equality,
        f: &mut Fuel,
    ) -> R<Option<(usize, usize)>> {
        let mut a = root(&self.classes, eq.left, f)?.0 as usize;
        let mut b = root(&self.classes, eq.right, f)?.0 as usize;
        if a == b {
            return Ok(None);
        }
        if sizes[a] < sizes[b] {
            core::mem::swap(&mut a, &mut b);
        }
        sizes[a] += sizes[b];
        self.classes[b] = Var(a as u32);
        self.derivation.push(eq, f)?;
        Ok(Some((a, b)))
    }
    fn congruence(&mut self, sizes: &mut [usize], apps: &[Application<'_>], f: &mut Fuel) -> R<()> {
        let mut uses = V::new();
        f.step(self.classes.len() + 32 * apps.len())?;
        for _ in self.classes.iter() {
            uses.push(V::<usize>::new(), f)?;
        }
        let mut arities = V::new();
        let mut buckets = V::new();
        let mut queue = V::new();
        let mut pending = fill(apps.len(), true, f)?;
        let mut slot = fill(apps.len(), None::<usize>, f)?;
        for (i, a) in apps.iter().enumerate() {
            ensure((a.result.0 as usize) < self.classes.len(), Error::Type)?;
            arities.push((a.function, a.args.len()), f)?;
            for &v in a.args {
                ensure(v.0 < a.result.0, Error::Type)?;
                let k = root(&self.classes, v, f)?.0 as usize;
                uses[k].push(i, f)?;
            }
            buckets.push(V::<usize>::new(), f)?;
            queue.push(i, f)?;
        }
        arities.sort_unstable();
        ensure(
            arities
                .windows(2)
                .all(|p| p[0].0 != p[1].0 || p[0].1 == p[1].1),
            Error::Type,
        )?;
        let mut head = 0;
        while head < queue.len() {
            let i = queue[head];
            head += 1;
            pending[i] = false;
            let a = &apps[i];
            f.step(1)?;
            if let Some(old) = slot[i] {
                let entries = &mut buckets[old];
                f.step(entries.len())?;
                let pos = entries
                    .iter()
                    .position(|&k| k == i)
                    .ok_or(Error::Evidence)?;
                entries[pos] = *entries.last().ok_or(Error::Evidence)?;
                entries.pop();
            }
            let mut h = a.function.0 as u64;
            for &v in a.args {
                h = h.wrapping_mul(16777619) ^ u64::from(root(&self.classes, v, f)?.0);
            }
            let k = (h % (buckets.len() as u64)) as usize;
            'candidate: for &j in buckets[k].iter() {
                let b = &apps[j];
                f.step(1)?;
                if a.function != b.function {
                    continue;
                }
                for (&x, &y) in a.args.iter().zip(b.args) {
                    if root(&self.classes, x, f)? != root(&self.classes, y, f)? {
                        continue 'candidate;
                    }
                }
                let (later, earlier) = (i.max(j), i.min(j));
                let eq = Equality {
                    left: apps[later].result,
                    right: apps[earlier].result,
                    reason: Reason::Congruent(later as u32, earlier as u32),
                };
                if let Some((winner, loser)) = self.unite(sizes, eq, f)? {
                    let parents = core::mem::take(&mut uses[loser]);
                    f.step(parents.len())?;
                    for &parent in parents.iter() {
                        if !pending[parent] {
                            pending[parent] = true;
                            queue.push(parent, f)?;
                        }
                        uses[winner].push(parent, f)?;
                    }
                }
                break;
            }
            buckets[k].push(i, f)?;
            slot[i] = Some(k);
        }
        Ok(())
    }
}
pub fn close(
    n: usize,
    apps: &[Application<'_>],
    facts: &[(Var, Var, bool)],
    f: &mut Fuel,
) -> R<Closure> {
    ensure(
        n <= 1048576 && apps.len() <= 1048576 && facts.len() <= 1048576,
        Error::Range,
    )?;
    let mut classes = V::new();
    let mut sizes = fill(n, 1, f)?;
    for i in 0..n {
        classes.push(Var(i as u32), f)?;
    }
    let mut out = Closure {
        classes,
        derivation: V::new(),
        conflict: None,
    };
    for (i, &(left, right, negated)) in facts.iter().enumerate() {
        f.step(1)?;
        ensure(
            (left.0 as usize) < n && (right.0 as usize) < n,
            Error::Unbound,
        )?;
        if !negated {
            out.unite(
                &mut sizes,
                Equality {
                    left,
                    right,
                    reason: Reason::Given(i as u32),
                },
                f,
            )?;
        }
    }
    if !apps.is_empty() {
        out.congruence(&mut sizes, apps, f)?;
    }
    for i in 0..n {
        out.classes[i] = root(&out.classes, Var(i as u32), f)?;
    }
    for (i, &(a, b, neg)) in facts.iter().enumerate() {
        f.step(1)?;
        if neg && out.classes[a.0 as usize] == out.classes[b.0 as usize] {
            out.conflict = Some(i as u32);
            break;
        }
    }
    Ok(out)
}

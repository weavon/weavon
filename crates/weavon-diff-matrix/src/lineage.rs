use crate::{Fuel, MAX_DOCUMENTS, Matrix, Options, Result, index};
use alloc::vec::Vec;
use weavon_base::BoundedVec;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Finding {
    MissingModified(u8),
    UncertainDate(u8),
    InvalidDate(u8),
    ConflictingMetadata(u8),
    CreatedEqualsModified(u8),
    ModifiedBeforeCreation(u8),
    TimestampTie(u8, u8),
    IdenticalContentDifferentDates(u8, u8),
    Inversion {
        middle: u8,
        left: u8,
        right: u8,
    },
    ParentTie(u8),
    Fork {
        base: u8,
        left: u8,
        right: u8,
        join: Option<u8>,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Edge {
    pub a: u8,
    pub b: u8,
    pub directed: bool,
}

#[derive(Default, Debug, Eq, PartialEq)]
pub struct Lineage {
    pub chronology: Vec<u8>,
    pub tree: Vec<Edge>,
    pub candidates: Vec<Edge>,
    pub findings: Vec<Finding>,
}

fn unite(groups: &mut [u8], a: u8, b: u8) -> bool {
    let (x, y) = (groups[a as usize], groups[b as usize]);
    if x == y {
        return false;
    }
    for g in groups {
        if *g == x.max(y) {
            *g = x.min(y);
        }
    }
    true
}

impl Matrix<'_> {
    pub fn lineage(&self) -> &Lineage {
        &self.lineage
    }

    fn pair(&self, a: u8, b: u8) -> crate::Score {
        self.pairs[index(self.versions.len(), a.min(b) as usize, a.max(b) as usize)].score
    }

    pub(crate) fn analyze(&mut self, opts: Options, fuel: &mut Fuel) -> Result<()> {
        use Finding::*;
        let n = self.versions.len();
        fuel.step(n * n * n * 5 + self.pairs.len() * 32 + n * 16)?;
        let mut order = BoundedVec::new();
        let mut findings = BoundedVec::new();
        let mut groups = core::array::from_fn::<_, MAX_DOCUMENTS, _>(|i| i as u8);
        let mut forest = groups;
        let mut best = [0; MAX_DOCUMENTS];
        let mut rank = [0u8; MAX_DOCUMENTS];
        for (i, v) in self.versions.iter().enumerate() {
            let id = i as u8;
            order.push(id, fuel)?;
            let d = v.dates;
            for (flag, issue) in [
                (d.modified.is_none(), MissingModified(id)),
                (d.uncertain, UncertainDate(id)),
                (d.invalid, InvalidDate(id)),
                (d.conflict, ConflictingMetadata(id)),
                (
                    d.modified.is_some() && d.modified == d.created,
                    CreatedEqualsModified(id),
                ),
                (
                    d.modified.is_some() && d.modified < d.created,
                    ModifiedBeforeCreation(id),
                ),
            ] {
                if flag {
                    findings.push(issue, fuel)?;
                }
            }
        }
        let dates = |i: u8| self.versions[i as usize].dates;
        order.sort_unstable_by_key(|&id| {
            let t = dates(id).selected().0;
            (t.is_none(), t, id)
        });
        for (i, &id) in order.iter().enumerate() {
            rank[id as usize] = i as u8;
        }
        let mut edges = BoundedVec::new();
        for (i, p) in self.pairs.iter().enumerate() {
            edges.push(i as u16, fuel)?;
            let (a, b) = (p.a, p.b);
            if p.score.exact || p.near {
                unite(&mut groups[..n], a, b);
            }
            for k in [a, b] {
                best[k as usize] = best[k as usize].max(p.score.similarity_bp);
            }
            let x = dates(a).selected().0;
            let y = dates(b).selected().0;
            if x.is_some() && y.is_some() {
                if x == y {
                    findings.push(TimestampTie(a, b), fuel)?;
                } else if p.score.distance() == 0 {
                    findings.push(IdenticalContentDifferentDates(a, b), fuel)?;
                }
            }
        }
        edges.sort_unstable_by_key(|&i| {
            let p = self.pairs[i as usize];
            let gap = rank[p.a as usize].abs_diff(rank[p.b as usize]);
            (p.score.distance(), !p.score.exact, gap, i)
        });
        let mut tree = BoundedVec::new();
        for &i in edges.iter() {
            let p = self.pairs[i as usize];
            let (mut a, mut b) = (p.a, p.b);
            if !unite(&mut forest[..n], a, b) {
                continue;
            }
            let (x, y) = (dates(a).reliable(), dates(b).reliable());
            let directed = p.score.distance() > 0 && x.is_some() && y.is_some() && x != y;
            if directed && y < x {
                core::mem::swap(&mut a, &mut b);
            }
            tree.push(Edge { a, b, directed }, fuel)?;
        }
        let mut candidates = BoundedVec::new();
        let mut children = [0u64; MAX_DOCUMENTS];
        let ids = 0..n as u8;
        let mut reliable = BoundedVec::new();
        for i in ids.clone() {
            if self.versions[i as usize].representative == i && dates(i).reliable().is_some() {
                reliable.push(i, fuel)?;
            }
        }
        for &child in reliable.iter() {
            let mut parents = 0u64;
            let mut min = u64::MAX;
            for &p in reliable.iter() {
                if dates(p).modified >= dates(child).modified {
                    continue;
                }
                let distance = self.pair(p, child).distance();
                if distance == 0 {
                    continue;
                }
                if distance < min {
                    parents = 0;
                    min = distance;
                }
                if distance == min {
                    parents |= 1 << p;
                }
            }
            if parents.count_ones() > 1 {
                findings.push(ParentTie(child), fuel)?;
            }
            for p in ids.clone() {
                if parents & (1 << p) != 0 {
                    children[p as usize] |= 1 << child;
                    candidates.push(
                        Edge {
                            a: p,
                            b: child,
                            directed: true,
                        },
                        fuel,
                    )?;
                }
            }
        }
        for &base in reliable.iter() {
            for &left in reliable.iter() {
                if dates(left).modified <= dates(base).modified {
                    continue;
                }
                for &right in reliable.iter() {
                    if left >= right || dates(right).modified <= dates(base).modified {
                        continue;
                    }
                    let x = self.pair(base, left);
                    let y = self.pair(base, right);
                    let z = self.pair(left, right);
                    let between = |a: u64, b: u64, c: u64| a > 0 && b > 0 && a + b == c;
                    if between(x.distance(), y.distance(), z.distance())
                        || between(
                            x.words.distance.into(),
                            y.words.distance.into(),
                            z.words.distance.into(),
                        )
                    {
                        findings.push(
                            Inversion {
                                middle: base,
                                left,
                                right,
                            },
                            fuel,
                        )?;
                    }
                    let branch = children[base as usize];
                    if branch & (1 << left) != 0
                        && branch & (1 << right) != 0
                        && z.distance() > x.distance().max(y.distance())
                    {
                        let common = children[left as usize] & children[right as usize];
                        fuel.step(n)?;
                        let join = order.iter().copied().find(|j| common & (1 << j) != 0);
                        findings.push(
                            Fork {
                                base,
                                left,
                                right,
                                join,
                            },
                            fuel,
                        )?;
                    }
                }
            }
        }
        for (i, v) in self.versions.iter_mut().enumerate() {
            v.cluster = groups[i];
            v.outlier = n > 2 && best[i] < opts.outlier_bp;
        }
        self.lineage = Lineage {
            chronology: order.into_vec(),
            tree: tree.into_vec(),
            candidates: candidates.into_vec(),
            findings: findings.into_vec(),
        };
        Ok(())
    }
}

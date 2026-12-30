use super::*;
use weavon_base::alloc_zeroed_bounded;

fn siblings(ids: &[StableId<'_>], fuel: &mut Fuel) -> Result<Vec<usize>> {
    let mut order = BoundedVec::new();
    order.try_reserve_exact(ids.len(), fuel)?;
    for i in 0..ids.len() {
        order.push(i, fuel)?;
    }
    charge_sort(ids.len(), ids.len().saturating_mul(128), fuel)?;
    weavon_base::sort::sort_usize_by(&mut order, &|a, b| {
        (ids[a].parent, ids[a].kind, a).cmp(&(ids[b].parent, ids[b].kind, b))
    });
    Ok(order.into_vec())
}

struct Matches<'a, 'b, 'p> {
    base: &'a [StableId<'b>],
    branch: &'a [StableId<'p>],
    matched: Vec<Option<usize>>,
    taken: Vec<u8>,
    uncertain: Vec<u8>,
}

impl Matches<'_, '_, '_> {
    fn pair(&mut self, a: usize, b: usize) {
        self.matched[b] = Some(a);
        self.taken[a] = 1;
    }

    fn group(&mut self, left: &[usize], right: &[usize], fuel: &mut Fuel) -> Result<()> {
        let mut anchors = BoundedVec::new();
        for &i in left {
            if self.taken[i] == 0
                && let Some(key) = self.base[i].fingerprint
            {
                anchors.push((key, false, i), fuel)?;
            }
        }
        for &i in right {
            if self.matched[i].is_none()
                && let Some(key) = self.branch[i].fingerprint
            {
                anchors.push((key, true, i), fuel)?;
            }
        }
        charge_sort(anchors.len(), anchors.len(), fuel)?;
        weavon_base::sort::sort_unstable(&mut anchors);
        for block in anchors.chunk_by(|a, b| a.0 == b.0) {
            if let [(_, false, a), (_, true, b)] = block
                && (self.base[*a].origin == Origin::Derived
                    || self.branch[*b].origin == Origin::Derived)
            {
                self.pair(*a, *b);
            }
        }
        let mut start = 0;
        let mut begin = 0;
        for end in 0..=right.len() {
            let stop = if end == right.len() {
                left.len()
            } else if let Some(a) = self.matched[right[end]] {
                let Ok(i) = left.binary_search(&a) else {
                    continue;
                };
                if i < start {
                    continue;
                }
                i
            } else {
                continue;
            };
            let old = &left[start..stop];
            let new = &right[begin..end];
            let mut same_order = old.len() == new.len()
                && old.iter().all(|&i| self.taken[i] == 0)
                && new.iter().all(|&i| self.matched[i].is_none());
            if same_order && old.len() > 1 {
                charge_sort(anchors.len(), new.len().saturating_mul(2), fuel)?;
                same_order = new.iter().zip(old).all(|(&b, &at)| {
                    let Some(key) = self.branch[b].fingerprint else {
                        return true;
                    };
                    let first = anchors.partition_point(|&x| x < (key, false, old[0]));
                    let end = anchors.partition_point(|&x| x <= (key, false, old[old.len() - 1]));
                    match &anchors[first..end] {
                        [] => true,
                        [(_, _, a)] => *a == at,
                        _ => false,
                    }
                });
            }
            for (pos, &b) in new.iter().enumerate() {
                if self.matched[b].is_some() || self.branch[b].origin == Origin::Native {
                    continue;
                }
                if same_order && self.base[old[pos]].origin == Origin::Derived {
                    self.pair(old[pos], b);
                } else if !old.is_empty() {
                    self.uncertain[b] = 1;
                }
            }
            start = stop + 1;
            begin = end + 1;
        }
        Ok(())
    }
}

/// Align parts the caller has already paired, for example by workbook sheet ID.
/// The returned keys use the base path. Node IDs still refer to the branch tree.
pub fn align_renamed_part<'p>(
    base: &[StableId<'p>],
    mut branch: Vec<StableId<'p>>,
    fuel: &mut Fuel,
) -> Result<Vec<StableId<'p>>> {
    if let (Some(old), Some(first)) = (base.first(), branch.first()) {
        let path = first.part_path;
        for id in &mut branch {
            fuel.step(id.part_path.len())?;
            if !crate::zip::cmp(path, id.part_path).is_eq() {
                return Err(Error::InvalidEdit);
            }
            id.part_path = old.part_path;
            if id.kind == "package_part" {
                id.id = token(id.kind, &[old.part_path], fuel)?;
            }
        }
    }
    align(base, branch, fuel)
}

/// Transport keys from one base part to the same part on a branch.
/// Pass complete, fresh extractions in document order. Ambiguous targets need a conflict.
pub fn align<'p>(
    base: &[StableId<'_>],
    mut branch: Vec<StableId<'p>>,
    fuel: &mut Fuel,
) -> Result<Vec<StableId<'p>>> {
    let Some(first) = branch.first() else {
        return Ok(branch);
    };
    for list in [base, &branch] {
        let mut last = None;
        for id in list {
            fuel.step(id.part_path.len())?;
            if !crate::zip::cmp(first.part_path, id.part_path).is_eq()
                || !matches!(id.origin, Origin::Native | Origin::Derived)
                || id.node.is_some_and(|n| last.is_some_and(|p| p >= n))
            {
                return Err(Error::InvalidEdit);
            }
            if let Some(node) = id.node {
                last = Some(node);
            }
        }
    }
    let mut native = BoundedVec::new();
    for (i, id) in base.iter().enumerate() {
        if id.origin == Origin::Native {
            native.push((id.id.as_str(), i), fuel)?;
        }
    }
    charge_sort(native.len(), native.len().saturating_mul(128), fuel)?;
    weavon_base::sort::sort_unstable(&mut native);
    let mut matched = BoundedVec::new();
    let mut taken = alloc_zeroed_bounded(base.len(), fuel)?;
    for id in &branch {
        let found = if id.origin == Origin::Native {
            charge_sort(native.len(), id.id.len(), fuel)?;
            native
                .binary_search_by_key(&id.id.as_str(), |p| p.0)
                .ok()
                .map(|i| native[i].1)
        } else {
            None
        };
        if let Some(a) = found {
            taken[a] = 1;
        }
        matched.push(found, fuel)?;
    }
    let mut matches = Matches {
        base,
        branch: &branch,
        matched: matched.into_vec(),
        taken,
        uncertain: alloc_zeroed_bounded(branch.len(), fuel)?,
    };
    let left = siblings(base, fuel)?;
    let right = siblings(&branch, fuel)?;
    for group in right
        .chunk_by(|&a, &b| (branch[a].parent, branch[a].kind) == (branch[b].parent, branch[b].kind))
    {
        let id = &branch[group[0]];
        let parent = if let Some(node) = id.parent {
            let pos = branch.partition_point(|x| x.node.is_some_and(|n| n < node));
            if branch.get(pos).and_then(|x| x.node) != Some(node) {
                return Err(Error::InvalidEdit);
            }
            let Some(base_index) = matches.matched[pos] else {
                for &b in group {
                    matches.uncertain[b] = matches.uncertain[pos];
                }
                continue;
            };
            base[base_index].node
        } else {
            None
        };
        let key = (parent, id.kind);
        let start = left.partition_point(|&i| (base[i].parent, base[i].kind) < key);
        let end = left.partition_point(|&i| (base[i].parent, base[i].kind) <= key);
        matches.group(&left[start..end], group, fuel)?;
    }
    let Matches {
        matched, uncertain, ..
    } = matches;
    for (i, id) in branch.iter_mut().enumerate() {
        if let Some(a) = matched[i] {
            if id.origin == Origin::Derived || base[a].origin == Origin::Derived {
                id.id = join(&[&base[a].id], fuel)?;
                id.origin = Origin::Aligned;
            }
        } else if id.origin == Origin::Derived {
            id.origin = if uncertain[i] != 0 {
                Origin::Ambiguous
            } else {
                Origin::Inserted
            };
            let mut hash = Sha256::new();
            hash.update(id.id.as_bytes());
            if let Some(key) = id.fingerprint {
                hash.update(key.as_bytes());
            }
            id.id = join(
                &[
                    id.kind,
                    ":new:",
                    hex(hash.finalize().as_bytes(), &mut [0; 64])?,
                ],
                fuel,
            )?;
        }
    }
    Ok(branch)
}

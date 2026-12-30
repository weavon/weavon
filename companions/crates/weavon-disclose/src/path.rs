use crate::{
    Commitment, Digest32 as D, DisclosedOutputPin, DocumentHandle, Error, Fuel, List, Result,
    VisibleUnit, product,
    unit::{Opening, parent},
};
use alloc::{collections::BTreeSet, string::String};

#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Step {
    Visible(Opening, VisibleUnit),
    Mask(String, List<Opening>),
}

#[derive(Debug, PartialEq, Eq)]
pub struct PublicPath {
    pub(crate) commitment: Commitment,
    pub(crate) handle: DocumentHandle,
    pub(crate) output: DisclosedOutputPin,
    pub(crate) steps: List<Step>,
    pub(crate) siblings: List<D>,
}

impl PublicPath {
    pub fn commitment(&self) -> Commitment {
        self.commitment
    }
    pub fn handle(&self) -> &DocumentHandle {
        &self.handle
    }
    pub fn output(&self) -> DisclosedOutputPin {
        self.output
    }
    pub fn siblings(&self) -> &[D] {
        &self.siblings
    }
    pub fn mask_ids(&self) -> impl Iterator<Item = &str> {
        self.steps.iter().filter_map(|s| match s {
            Step::Mask(id, _) => Some(id.as_str()),
            _ => None,
        })
    }
    pub fn visible_units(&self) -> impl Iterator<Item = &VisibleUnit> {
        self.steps.iter().filter_map(|s| match s {
            Step::Visible(_, u) => Some(u),
            _ => None,
        })
    }
}

pub(crate) fn insert<T: Ord>(
    set: &mut BTreeSet<T>,
    key: T,
    bytes: usize,
    f: &mut Fuel,
) -> Result<bool> {
    let rounds = set.len().max(1).ilog2() as usize + 1;
    f.step(product(bytes.max(1), rounds)?)?;
    f.reserve(if set.is_empty() {
        16 * size_of::<T>() + 128
    } else {
        4 * size_of::<T>() + 64
    })?;
    Ok(set.insert(key))
}

pub(crate) fn distinct<T: Ord>(
    set: &mut BTreeSet<T>,
    key: T,
    bytes: usize,
    f: &mut Fuel,
) -> Result<()> {
    if insert(set, key, bytes, f)? {
        Ok(())
    } else {
        Err(Error::Duplicate)
    }
}

pub(crate) fn fold(
    leaves: &mut [(u64, D)],
    height: u8,
    mut sibling: impl FnMut(u8, u64, &mut Fuel) -> Result<D>,
    f: &mut Fuel,
) -> Result<D> {
    let mut len = leaves.len();
    if len == 0 {
        return Err(Error::Merkle);
    }
    f.step(product(len, len.ilog2() as usize + 1)?)?;
    leaves.sort_unstable_by_key(|leaf| leaf.0);
    if leaves[len - 1].0 >= 1u64 << height {
        return Err(Error::Merkle);
    }
    if leaves.windows(2).any(|w| w[0].0 == w[1].0) {
        return Err(Error::Duplicate);
    }
    for level in 0..height {
        let (mut i, mut out) = (0, 0);
        f.step(len)?;
        while i < len {
            let (slot, digest) = leaves[i];
            i += 1;
            let node = if slot & 1 == 1 {
                parent(sibling(level, slot - 1, f)?, digest, f)?
            } else if i < len && leaves[i].0 == slot + 1 {
                i += 1;
                parent(digest, leaves[i - 1].1, f)?
            } else {
                parent(digest, sibling(level, slot + 1, f)?, f)?
            };
            leaves[out] = (slot >> 1, node);
            out += 1;
        }
        len = out;
    }
    if len != 1 || leaves[0].0 != 0 {
        return Err(Error::Merkle);
    }
    Ok(leaves[0].1)
}

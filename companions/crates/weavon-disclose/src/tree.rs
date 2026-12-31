use crate::{
    Capacity, Commitment, Digest32 as D, DisclosedOutputPin, DocumentHandle, Error, Fuel, List,
    MaskId, NodeId, PublicPath, Result, Unit, copy_text, hash, list,
    path::{Step, distinct, fold, insert},
    product,
    unit::{Opening, parent},
};
use alloc::collections::BTreeSet;
use core::ops::Range;

pub trait Entropy {
    fn fill(&mut self, out: &mut [u8], f: &mut Fuel) -> Result<()>;
}

pub struct ApprovedPlan<'a> {
    pub visible: &'a [Range<usize>],
    pub masks: &'a [MaskId<'a>],
    pub handle: &'a DocumentHandle,
    pub output: DisclosedOutputPin,
}

pub struct PrivateTree<'a> {
    units: &'a [Unit<'a>],
    class: Capacity,
    nodes: List<NodeId>,
    salts: List<[u8; 16]>,
    placement: List<usize>,
    heap: List<D>,
}

fn draw<const N: usize>(rng: &mut dyn Entropy, f: &mut Fuel) -> Result<[u8; N]> {
    let mut out = [0; N];
    f.step(N)?;
    rng.fill(&mut out, f)?;
    Ok(out)
}

fn names(count: usize, rng: &mut dyn Entropy, f: &mut Fuel) -> Result<List<NodeId>> {
    let mut names = list(count, f)?;
    let mut seen = BTreeSet::new();
    while names.len() < count {
        let name = draw(rng, f)?;
        if insert(&mut seen, name, 16, f)? {
            names.push(name, f)?;
        }
    }
    Ok(names)
}

fn permutation(count: usize, rng: &mut dyn Entropy, f: &mut Fuel) -> Result<List<usize>> {
    let mut slots = list(count, f)?;
    f.step(count)?;
    for i in 0..count {
        slots.push(i, f)?;
    }
    for i in (1..count).rev() {
        let bound = (i + 1) as u64;
        let threshold = bound.wrapping_neg() % bound;
        loop {
            let v = u64::from_be_bytes(draw(rng, f)?);
            if v >= threshold {
                slots.swap(i, (v % bound) as usize);
                break;
            }
        }
    }
    Ok(slots)
}

pub fn commit<'a>(
    units: &'a [Unit<'a>],
    class: Capacity,
    rng: &mut dyn Entropy,
    f: &mut Fuel,
) -> Result<PrivateTree<'a>> {
    f.step(1)?;
    if units.is_empty() || units.len() as u64 > class.units {
        return Err(Error::Capacity);
    }
    let leaves = usize::try_from(class.leaves()).map_err(|_| Error::Capacity)?;
    let total = product(leaves, 2)?;
    let count = product(units.len() + 1, usize::from(class.layers))?;
    for &unit in units {
        unit.validate(f)?;
    }
    f.step(total)?;
    let mut heap = list(total, f)?;
    let placement = permutation(leaves, rng, f)?;
    let nodes = names(count, rng, f)?;
    let salts = names(leaves, rng, f)?;
    for _ in 0..total {
        heap.push(D::from_bytes([0; 32]), f)?;
    }
    let mut tree = PrivateTree {
        units,
        class,
        nodes,
        salts,
        placement,
        heap,
    };
    let edge_limit = product(count, 3)?;
    for i in 0..leaves {
        let digest = if i < units.len() {
            tree.visible(i).unit(units[i], f)?
        } else if i - units.len() < edge_limit {
            let key = i - units.len();
            let layer = (key / 3 / (units.len() + 1)) as u8;
            let pos = key / 3 % (units.len() + 1);
            match tree.edge(layer, pos, key % 3) {
                Some(edge) => edge.edge(layer, f)?,
                None => tree.filler(i, rng, f)?,
            }
        } else {
            tree.filler(i, rng, f)?
        };
        tree.heap[leaves + tree.placement[i]] = digest;
    }
    for i in (1..leaves).rev() {
        tree.heap[i] = parent(tree.heap[2 * i], tree.heap[2 * i + 1], f)?;
    }
    Ok(tree)
}

impl PrivateTree<'_> {
    pub fn commitment(&self) -> Commitment {
        Commitment {
            root: self.heap[1],
            capacity: self.class,
            start: self.nodes[0],
            end: self.nodes[self.units.len()],
        }
    }
    fn filler(&self, i: usize, rng: &mut dyn Entropy, f: &mut Fuel) -> Result<D> {
        let nonce = draw::<32>(rng, f)?;
        hash(&[&[3, 0], &nonce, &self.salts[i]], f)
    }
    fn opening(&self, id: usize, from: usize, to: usize) -> Opening {
        Opening {
            slot: self.placement[id] as u64,
            from: self.nodes[from],
            to: self.nodes[to],
            salt: self.salts[id],
        }
    }
    fn visible(&self, i: usize) -> Opening {
        self.opening(i, i, i + 1)
    }
    fn edge(&self, layer: u8, pos: usize, digit: usize) -> Option<Opening> {
        let width = self.units.len() + 1;
        let from = usize::from(layer) * width + pos;
        let next = pos + advance(layer, digit);
        if next >= width {
            return None;
        }
        let target_layer = (layer + 1) % self.class.layers;
        Some(self.opening(
            self.units.len() + from * 3 + digit,
            from,
            usize::from(target_layer) * width + next,
        ))
    }
    fn pair(&self, opening: Opening) -> (u64, D) {
        (
            opening.slot,
            self.heap[self.placement.len() + opening.slot as usize],
        )
    }
}

fn advance(layer: u8, digit: usize) -> usize {
    if layer == 0 {
        digit + 1
    } else {
        digit * 3usize.pow(u32::from(layer))
    }
}

pub fn open(tree: &PrivateTree<'_>, plan: &ApprovedPlan<'_>, f: &mut Fuel) -> Result<PublicPath> {
    plan.handle.validate(f)?;
    plan.output.validate(tree.class)?;
    tree.class.envelope(plan.handle.detached_bytes() != 0)?;
    let n = tree.units.len();
    let mut cursor = 0;
    let mut masks = plan.masks.iter();
    let mut steps = List::new();
    let mut pairs = List::new();
    let mut ids = BTreeSet::new();
    let mut fixed = BTreeSet::new();
    for (j, range) in plan.visible.iter().chain([&(n..n)]).enumerate() {
        f.step(1)?;
        if range.start < cursor || range.end > n || (j < plan.visible.len() && range.is_empty()) {
            return Err(Error::Plan);
        }
        if cursor < range.start {
            let id = *masks.next().ok_or(Error::Plan)?;
            id.validate()?;
            distinct(&mut ids, id.0, id.0.len(), f)?;
            let mut digits = range.start - cursor - 1;
            let mut edges = list(tree.class.layers.into(), f)?;
            for layer in 0..tree.class.layers {
                f.step(1)?;
                let digit = digits % 3;
                digits /= 3;
                let edge = tree.edge(layer, cursor, digit).ok_or(Error::Plan)?;
                cursor += advance(layer, digit);
                edges.push(edge, f)?;
                pairs.push(tree.pair(edge), f)?;
            }
            steps.push(Step::Mask(copy_text(id.0, f)?, edges), f)?;
        }
        f.step(range.len())?;
        for i in range.clone() {
            let u = tree.units[i];
            if let Unit::Fixed { template, slot, .. } = u {
                distinct(&mut fixed, (template, slot), template.len() + slot.len(), f)?;
            }
            let op = tree.visible(i);
            pairs.push(tree.pair(op), f)?;
            steps.push(Step::Visible(op, u.owned(f)?), f)?;
        }
        cursor = range.end;
    }
    if masks.next().is_some() {
        return Err(Error::Plan);
    }
    let mut siblings = List::new();
    let root = fold(
        &mut pairs,
        tree.class.height,
        |level, slot, f| {
            let d = tree.heap[(tree.placement.len() >> level) + slot as usize];
            siblings.push(d, f)?;
            Ok(d)
        },
        f,
    )?;
    let commitment = tree.commitment();
    if commitment.root != root {
        return Err(Error::Merkle);
    }
    Ok(PublicPath {
        commitment,
        handle: plan.handle.duplicate(f)?,
        output: plan.output,
        steps,
        siblings,
    })
}

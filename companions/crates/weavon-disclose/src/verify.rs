use crate::{
    BoundedBuf, Commitment, Decoded, Digest32 as D, DisclosedOutputPin, DocumentHandle, Error,
    Fuel, List, MaskId, NodeId, PublicPath, Registration, Result, Unit, VisibleUnit, decode_frame,
    decode_logical_json, encode, hash,
    path::{Step, distinct, fold},
    registration_payload,
    unit::Opening,
};
use alloc::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ObservedStep<'a> {
    Visible(Unit<'a>),
    Mask(MaskId<'a>),
}

pub struct ObservedRelease<'a> {
    pub output: DisclosedOutputPin,
    pub steps: &'a [ObservedStep<'a>],
}

pub struct VerifiedPath {
    path: PublicPath,
    words: u64,
    statement: D,
    population: BoundedBuf,
    artifact_digest: D,
    artifact_bytes: u64,
}

impl VerifiedPath {
    pub fn artifact_digest(&self) -> D {
        self.artifact_digest
    }
    pub fn artifact_bytes(&self) -> u64 {
        self.artifact_bytes
    }
    pub fn root(&self) -> D {
        self.path.commitment.root
    }
    pub fn output(&self) -> D {
        self.path.output.digest
    }
    pub fn output_pin(&self) -> DisclosedOutputPin {
        self.path.output
    }
    pub fn word_inventory(&self) -> &[u8] {
        &self.population
    }
    pub fn public_words(&self) -> u64 {
        self.words
    }
    pub fn statement(&self) -> D {
        self.statement
    }
    pub fn capacity_pages(&self) -> u32 {
        self.path.commitment.capacity.pages()
    }
    pub fn commitment(&self) -> Commitment {
        self.path.commitment
    }
    pub fn handle(&self) -> &DocumentHandle {
        &self.path.handle
    }
    pub fn mask_ids(&self) -> impl Iterator<Item = &str> {
        self.path.mask_ids()
    }
    pub fn visible_units(&self) -> impl Iterator<Item = &VisibleUnit> {
        self.path.visible_units()
    }
    pub fn path(&self) -> &PublicPath {
        &self.path
    }
}

/// A framed disclosure whose approval and origin [`verify_release`] accepted.
pub struct VerifiedRelease(VerifiedPath);

impl VerifiedRelease {
    pub fn statement(&self) -> D {
        self.0.statement
    }
    pub fn path(&self) -> &VerifiedPath {
        &self.0
    }
}

struct Chain {
    current: NodeId,
    nodes: BTreeSet<NodeId>,
    salts: BTreeSet<[u8; 16]>,
}

impl Chain {
    fn visit(&mut self, op: Opening, f: &mut Fuel) -> Result<()> {
        if self.current != op.from {
            return Err(Error::Chain);
        }
        distinct(&mut self.nodes, op.to, 16, f)?;
        distinct(&mut self.salts, op.salt, 16, f)?;
        self.current = op.to;
        Ok(())
    }
}

fn replay(path: &PublicPath, f: &mut Fuel) -> Result<()> {
    let c = path.commitment;
    if c.start == c.end {
        return Err(Error::Chain);
    }
    let mut chain = Chain {
        current: c.start,
        nodes: BTreeSet::new(),
        salts: BTreeSet::new(),
    };
    distinct(&mut chain.nodes, c.start, 16, f)?;
    let mut fixed = BTreeSet::new();
    let mut masks = BTreeSet::new();
    let mut pairs = List::new();
    for step in path.steps.iter() {
        f.step(1)?;
        match step {
            Step::Visible(op, unit) => {
                let u = unit.borrowed();
                if let Unit::Fixed { template, slot, .. } = u {
                    distinct(&mut fixed, (template, slot), template.len() + slot.len(), f)?;
                }
                chain.visit(*op, f)?;
                pairs.push((op.slot, op.unit(u, f)?), f)?;
            }
            Step::Mask(name, edges) => {
                distinct(&mut masks, name.as_str(), name.len(), f)?;
                for (i, edge) in edges.iter().enumerate() {
                    chain.visit(*edge, f)?;
                    pairs.push((edge.slot, edge.edge(i as u8, f)?), f)?;
                }
            }
        }
    }
    if chain.current != c.end {
        return Err(Error::Chain);
    }
    let mut proof = path.siblings.iter().copied();
    let root = fold(
        &mut pairs,
        c.capacity.height(),
        |_, _, _| proof.next().ok_or(Error::Merkle),
        f,
    )?;
    if proof.next().is_some() || root != c.root {
        return Err(Error::Merkle);
    }
    Ok(())
}

fn observe(
    path: &PublicPath,
    file: &ObservedRelease<'_>,
    f: &mut Fuel,
) -> Result<(u64, BoundedBuf)> {
    if path.output != file.output || path.steps.len() != file.steps.len() {
        return Err(Error::Observation);
    }
    let mut words = List::new();
    for (step, observed) in path.steps.iter().zip(file.steps) {
        f.step(1)?;
        match (step, observed) {
            (Step::Mask(id, _), ObservedStep::Mask(mask)) if id == mask.0 => {}
            (Step::Visible(_, visible), ObservedStep::Visible(unit)) => {
                match visible.borrowed() {
                    Unit::Word { text, cell, .. } => {
                        f.step(text.len())?;
                        f.step(cell.map_or(0, str::len))?;
                    }
                    Unit::Fixed {
                        template,
                        slot,
                        value,
                        ..
                    } => {
                        f.step(template.len())?;
                        f.step(slot.len())?;
                        f.step(value.len())?;
                    }
                    Unit::ParaBreak => {}
                }
                if visible.borrowed() != *unit {
                    return Err(Error::Observation);
                }
                if matches!(unit, Unit::Word { .. }) {
                    words.push(unit.content(f)?.ok_or(Error::Observation)?, f)?;
                }
            }
            _ => return Err(Error::Observation),
        }
    }
    Ok((words.len() as u64, encode::inventory(&words, f)?))
}

pub fn check_decoded(
    decoded: Decoded<'_>,
    file: &ObservedRelease<'_>,
    f: &mut Fuel,
) -> Result<VerifiedPath> {
    let path = decoded.public;
    replay(&path, f)?;
    let (words, population) = observe(&path, file, f)?;
    Ok(VerifiedPath {
        words,
        population,
        statement: path.statement(f)?,
        artifact_digest: hash(&[decoded.artifact], f)?,
        artifact_bytes: decoded.artifact.len() as u64,
        path,
    })
}

pub fn verify_logical_json(
    bytes: &[u8],
    file: &ObservedRelease<'_>,
    f: &mut Fuel,
) -> Result<VerifiedPath> {
    check_decoded(decode_logical_json(bytes, f)?, file, f)
}

pub fn check_path(frame: &[u8], file: &ObservedRelease<'_>, f: &mut Fuel) -> Result<VerifiedPath> {
    check_decoded(decode_frame(frame, f)?, file, f)
}

pub use check_path as verify_frame;

pub trait IssuerSignatureVerifier {
    fn verify(
        &mut self,
        registration: &Registration,
        payload: &[u8],
        signature_b64: &str,
        f: &mut Fuel,
    ) -> Result<()>;
}

pub trait ZkProofVerifier {
    fn verify(&mut self, path: &VerifiedPath, proof: &[u8], f: &mut Fuel) -> Result<()>;
}

pub enum Origin<'a> {
    Registered(&'a mut dyn IssuerSignatureVerifier),
    SignedBy {
        verifier: &'a mut dyn ZkProofVerifier,
        proof: &'a [u8],
    },
}

pub fn verify_release(
    frame: &[u8],
    file: &ObservedRelease<'_>,
    approved_statement: D,
    origin: Origin<'_>,
    f: &mut Fuel,
) -> Result<VerifiedRelease> {
    let verified = check_path(frame, file, f)?;
    if verified.statement != approved_statement {
        return Err(Error::Authorization);
    }
    match (verified.handle(), origin) {
        (
            DocumentHandle::Registered {
                registration,
                signature_b64,
            },
            Origin::Registered(port),
        ) => {
            let message = registration_payload(verified.commitment(), registration, f)?;
            port.verify(registration, &message, signature_b64, f)?;
        }
        (DocumentHandle::SignedBy { witness, .. }, Origin::SignedBy { verifier, proof }) => {
            if proof.len() as u64 != witness.proof_bytes
                || hash(&[proof], f)? != witness.proof_digest
            {
                return Err(Error::Witness);
            }
            verifier.verify(&verified, proof, f)?;
        }
        _ => return Err(Error::Authorization),
    }
    Ok(VerifiedRelease(verified))
}

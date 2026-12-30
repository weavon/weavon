use crate::{Digest32, Error, Fuel, Result, Statement, cms};
use weavon_base::hash::Sha256;
use weavon_disclose::{DocumentHandle, ProofSystem};
pub const RELATION_ID: &str = "zk.signed_pdf_radix3_v1";
pub const POLICY_ID: &str = "disclose.radix3_zk_d2_v1";
pub const CANONICALIZER: &str = "canon.pdf_tiled_transcript_v1";
pub const SUBJECT: &str = "CN=Form Signer";

/// Reserved length of a production proof.
pub const PROOF_BYTES: usize = 686_592;

/// Reserved digest of the production parameters. No experimental profile accepts it.
pub fn parameters() -> Digest32 {
    Sha256::digest(b"weavon.zk.production.v1\0relation=zk.signed_pdf_radix3_v1;policy=disclose.radix3_zk_d2_v1;reserved")
}

/// The names, parameters and sizes that a statement must carry for one proof profile.
#[derive(Clone, Copy)]
pub(crate) struct Relation {
    pub id: &'static str,
    pub policy: &'static str,
    pub parameters: fn() -> Digest32,
    pub proof_bytes: usize,
    pub pages: u32,
}
pub(crate) const PRODUCTION: Relation = Relation {
    id: RELATION_ID,
    policy: POLICY_ID,
    parameters,
    proof_bytes: PROOF_BYTES,
    pages: 1,
};

pub(crate) fn context(s: &Statement<'_>, relation: &Relation, f: &mut Fuel) -> Result<Digest32> {
    let DocumentHandle::SignedBy {
        signer_key,
        signer_subject,
        policy,
        relation_id,
        proof_system: ProofSystem::BinaryFieldSumcheckV1,
        witness,
    } = s.path.handle()
    else {
        return Err(Error::Statement);
    };
    if relation_id != relation.id || policy.id != relation.policy {
        return Err(Error::Statement);
    }
    if s.params != (relation.parameters)() || s.path.capacity_pages() != relation.pages {
        return Err(Error::Parameters);
    }
    if s.policy.len() != 58
        || s.key_der.len() > 512
        || s.public_projection != s.path.statement().as_bytes()
    {
        return Err(Error::Statement);
    }
    f.step(4096)?;
    if *signer_key != Sha256::digest(s.key_der)
        || signer_subject != SUBJECT
        || policy.canonicalizer != CANONICALIZER
        || policy.digest != Sha256::digest(s.policy)
        || witness.proof_bytes != relation.proof_bytes as u64
    {
        return Err(Error::Statement);
    }
    cms::Policy::parse(s.policy)?;
    let c = s.path.commitment();
    let o = s.path.output_pin();
    let mut hash = Sha256::new();
    let mut add = |b: &[u8]| {
        hash.update(&(b.len() as u64).to_be_bytes());
        hash.update(b);
    };
    add(b"weavon.zk.statement.v1");
    add(b"binary_field_sumcheck_v1");
    add(b"zero_knowledge_masked");
    add(&[1]);
    add(relation_id.as_bytes());
    add(policy.canonicalizer.as_bytes());
    add(policy.id.as_bytes());
    add(policy.digest.as_bytes());
    add(s.policy);
    add(s.params.as_bytes());
    add(&c.capacity.pages().to_be_bytes());
    add(&c.capacity.units().to_be_bytes());
    add(&[c.capacity.layers(), c.capacity.height()]);
    add(signer_key.as_bytes());
    add(signer_subject.as_bytes());
    add(s.key_der);
    add(c.root.as_bytes());
    add(&c.start);
    add(&c.end);
    add(s.public_projection);
    add(o.digest.as_bytes());
    add(&o.page_count.to_be_bytes());
    add(&o.byte_size.to_be_bytes());
    add(witness.proof_id.as_bytes());
    add(&witness.proof_bytes.to_be_bytes());
    f.step(s.path.path().siblings().len() * 40)?;
    for sibling in s.path.path().siblings() {
        add(sibling.as_bytes())
    }
    Ok(hash.finalize())
}

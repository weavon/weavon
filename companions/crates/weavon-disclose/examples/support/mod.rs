use weavon_base::hash::Sha256;
use weavon_disclose::*;

pub struct FixtureEntropy(pub u64);
impl Entropy for FixtureEntropy {
    fn fill(&mut self, out: &mut [u8], f: &mut Fuel) -> Result<()> {
        for chunk in out.chunks_mut(8) {
            f.step(1)?;
            let mut x = self.0;
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            self.0 = x;
            chunk.copy_from_slice(&x.to_be_bytes()[..chunk.len()]);
        }
        Ok(())
    }
}

pub fn budget() -> Fuel {
    Fuel::new(512 << 20, 1_500_000_000, 32)
}
pub fn word(text: &str) -> Unit<'_> {
    Unit::Word {
        text,
        style: Sha256::digest(b"style"),
        outline: Sha256::digest(text.as_bytes()),
        cell: None,
    }
}
pub fn policy() -> Policy {
    Policy {
        id: "disclose.radix3_order_v1".into(),
        digest: Sha256::digest(b"test policy"),
        canonicalizer: "canon.pdf_stream_v1".into(),
    }
}
pub fn registered() -> DocumentHandle {
    DocumentHandle::Registered {
        registration: Registration {
            document_handle: "doc_public_0042".into(),
            registry_id: "registry.fixtures_v1".into(),
            issuer_key: Sha256::digest(b"issuer"),
            policy: policy(),
            algorithm: SignatureAlgorithm::Ed25519,
        },
        signature_b64: "AQIDBA==".into(),
    }
}
pub fn info() -> CertificateInfo<'static> {
    CertificateInfo {
        certificate_id: "cert_aabbccdd00112233",
        policy_version: "1.0.0",
        revision_id: "fixture-1",
        producer_source_tree: Sha256::digest(b"fixture producer revision"),
    }
}
pub fn pin(pages: u32) -> DisclosedOutputPin {
    DisclosedOutputPin {
        digest: Sha256::digest(b"fixture output"),
        page_count: pages,
        byte_size: 14,
    }
}

struct Issuer;
impl IssuerSignatureVerifier for Issuer {
    fn verify(&mut self, _: &Registration, _: &[u8], signature: &str, f: &mut Fuel) -> Result<()> {
        f.step(signature.len())?;
        (signature == "AQIDBA==")
            .then_some(())
            .ok_or(Error::Signature)
    }
}
struct Proof;
impl ZkProofVerifier for Proof {
    fn verify(&mut self, _: &VerifiedPath, _: &[u8], f: &mut Fuel) -> Result<()> {
        Ok(f.step(1)?)
    }
}
pub fn release(
    frame: &[u8],
    file: &ObservedRelease<'_>,
    approved: Digest32,
    proof: Option<&[u8]>,
    f: &mut Fuel,
) -> Result<VerifiedRelease> {
    let (issuer, verifier) = (&mut Issuer, &mut Proof);
    let origin = match proof {
        None => Origin::Registered(issuer),
        Some(proof) => Origin::SignedBy { verifier, proof },
    };
    verify_release(frame, file, approved, origin, f)
}

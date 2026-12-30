use crate::{
    BoundedBuf, Digest32, DocumentHandle, Error, Fuel, List, Result, VerifiedPath, VerifiedRelease,
    hash, registration_artifact,
};
use weavon_base::json::JsonValue;
use weavon_proof_check::wire::{
    self, Artifact, ArtifactSchema, Binding, Certificate, ClaimKind, Coverage, CoverageUnit,
    Evidence, InapplicableReason, PolicyBinding, RevisionBinding, Version,
};

pub use weavon_proof_check::wire::CheckerResult;

#[derive(Clone, Copy, Debug)]
pub struct CertificateInfo<'a> {
    pub certificate_id: &'a str,
    pub policy_version: &'a str,
    pub revision_id: &'a str,
    pub producer_source_tree: Digest32,
}

impl From<weavon_proof_check::Error> for Error {
    fn from(e: weavon_proof_check::Error) -> Self {
        match e {
            weavon_proof_check::Error::Budget(b) => Self::Budget(b),
            _ => Self::Certificate,
        }
    }
}

fn certificate<'a>(
    path: &'a VerifiedPath,
    info: CertificateInfo<'a>,
    f: &mut Fuel,
) -> Result<Certificate<'a>> {
    let policy = path.handle().policy();
    for s in [
        info.certificate_id,
        info.policy_version,
        info.revision_id,
        &policy.id,
    ] {
        f.step(s.len())?;
    }
    let mut inputs = List::new();
    inputs.push(
        Artifact {
            role: "commitment_root",
            artifact_id: "radix3-root",
            digest: path.root(),
            byte_size: 32,
        },
        f,
    )?;
    if matches!(path.handle(), DocumentHandle::Registered { .. }) {
        let bytes = registration_artifact(path.handle(), f)?;
        inputs.push(
            Artifact {
                role: "issuer_registration",
                artifact_id: "registration.json",
                digest: hash(&[&bytes], f)?,
                byte_size: bytes.len() as u64,
            },
            f,
        )?;
    }
    let mut bound = List::new();
    bound.push(("commitment_root", path.root()), f)?;
    bound.push(("disclosed_pdf", path.output()), f)?;
    let words = path.public_words();
    Ok(Certificate {
        version: Version::V1_0,
        certificate_id: info.certificate_id,
        claim: ClaimKind::FaithfulRedaction,
        inputs,
        output: Artifact {
            role: "disclosed_pdf",
            artifact_id: "disclosed.pdf",
            digest: path.output(),
            byte_size: path.output_pin().byte_size,
        },
        policy: PolicyBinding {
            policy_id: &policy.id,
            policy_version: info.policy_version,
            digest: policy.digest,
        },
        revision: RevisionBinding {
            revision_id: info.revision_id,
            source_tree: info.producer_source_tree,
            generation: None,
        },
        checker_version: "0.4.0",
        producer: "weavon-disclose 0.4.0",
        coverage: Coverage {
            unit: CoverageUnit::Word,
            covered: words,
            total: words,
            population: hash(&[path.word_inventory()], f)?,
            population_source: "disclosed_visible_word_inventory_v1",
            inapplicable: (words == 0).then_some(InapplicableReason::EmptyPopulation),
        },
        evidence: Evidence::Binding(Binding {
            schema: ArtifactSchema::Disclosure,
            digest: path.artifact_digest(),
            byte_size: path.artifact_bytes(),
            proof_profile: &policy.id,
            bound,
        }),
    })
}

/// Write the `faithful_redaction` certificate of an accepted release.
///
/// ```
/// use weavon_disclose::*;
/// fn emit(x: &VerifiedRelease, info: CertificateInfo<'_>, f: &mut Fuel) -> Result<BoundedBuf> {
///     emit_certificate(x, info, f)
/// }
/// ```
///
/// A path check alone cannot produce a certificate.
///
/// ```compile_fail,E0308
/// use weavon_disclose::*;
/// fn emit(x: &VerifiedPath, info: CertificateInfo<'_>, f: &mut Fuel) -> Result<BoundedBuf> {
///     emit_certificate(x, info, f)
/// }
/// ```
pub fn emit_certificate(
    release: &VerifiedRelease,
    info: CertificateInfo<'_>,
    f: &mut Fuel,
) -> Result<BoundedBuf> {
    let path = release.path();
    let bytes = certificate(path, info, f)?.encode(f)?;
    let expected = if path.public_words() == 0 {
        CheckerResult::Inapplicable
    } else {
        CheckerResult::Verified
    };
    if wire::replay_certificate(&bytes, f)? != expected {
        return Err(Error::Certificate);
    }
    Ok(bytes)
}

/// Compare a certificate with an accepted release and replay it.
///
/// ```
/// use weavon_disclose::*;
/// fn replay(b: &[u8], x: &VerifiedRelease, i: CertificateInfo<'_>, f: &mut Fuel) -> Result<CheckerResult> {
///     replay_certificate(b, x, i, f)
/// }
/// ```
///
/// A path check alone cannot confirm a certificate.
///
/// ```compile_fail,E0308
/// use weavon_disclose::*;
/// fn replay(b: &[u8], x: &VerifiedPath, i: CertificateInfo<'_>, f: &mut Fuel) -> Result<CheckerResult> {
///     replay_certificate(b, x, i, f)
/// }
/// ```
pub fn replay_certificate(
    bytes: &[u8],
    release: &VerifiedRelease,
    info: CertificateInfo<'_>,
    f: &mut Fuel,
) -> Result<CheckerResult> {
    let doc = JsonValue::parse_bytes(bytes, f)?;
    let actual = Certificate::decode(&doc, f)?;
    f.step(bytes.len())?;
    if actual != certificate(release.path(), info, f)? {
        return Err(Error::Certificate);
    }
    Ok(actual.replay(f)?)
}

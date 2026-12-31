use crate::{Digest32 as D, Fuel, Result, require};
use alloc::string::String;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignatureAlgorithm {
    EcdsaP384Sha384,
    Ed25519,
    MlDsa65,
}

impl SignatureAlgorithm {
    pub fn name(self) -> &'static str {
        match self {
            Self::EcdsaP384Sha384 => "ecdsa_p384_sha384",
            Self::Ed25519 => "ed25519",
            Self::MlDsa65 => "ml_dsa_65",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProofSystem {
    BinaryFieldSumcheckV1,
    HashMaskedZkV1,
}

impl ProofSystem {
    pub fn name(self) -> &'static str {
        match self {
            Self::BinaryFieldSumcheckV1 => "binary_field_sumcheck_v1",
            Self::HashMaskedZkV1 => "hash_masked_zk_v1",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Policy {
    pub id: String,
    pub digest: D,
    pub canonicalizer: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Registration {
    pub document_handle: String,
    pub registry_id: String,
    pub issuer_key: D,
    pub policy: Policy,
    pub algorithm: SignatureAlgorithm,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WitnessProofHandle {
    pub proof_id: String,
    pub proof_digest: D,
    pub proof_bytes: u64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DocumentHandle {
    Registered {
        registration: Registration,
        signature_b64: String,
    },
    SignedBy {
        signer_key: D,
        signer_subject: String,
        policy: Policy,
        relation_id: String,
        proof_system: ProofSystem,
        witness: WitnessProofHandle,
    },
}

pub(crate) fn single_line(s: &str, f: &mut Fuel) -> Result<()> {
    f.step(s.len())?;
    require(!s.trim().is_empty() && !s.bytes().any(|b| b < 32 || b == 127))
}

pub(crate) fn rule(s: &str, f: &mut Fuel) -> Result<()> {
    f.step(s.len())?;
    require(
        s.contains('.')
            && s.split('.').enumerate().all(|(i, part)| {
                part.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
                    && part.bytes().all(|b| {
                        b.is_ascii_lowercase()
                            || b.is_ascii_digit()
                            || b == b'_'
                            || (i != 0 && b == b'-')
                    })
            }),
    )
}

pub(crate) fn slug(s: &str, min: usize, max: usize, number: bool) -> bool {
    (min..=max).contains(&s.len())
        && s.as_bytes()
            .first()
            .is_some_and(|b| b.is_ascii_lowercase() || number && b.is_ascii_digit())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_.:/-".contains(&b))
}

impl Policy {
    fn validate(&self, f: &mut Fuel) -> Result<()> {
        rule(&self.id, f)?;
        rule(&self.canonicalizer, f)
    }
}

impl Registration {
    pub(crate) fn validate(&self, f: &mut Fuel) -> Result<()> {
        self.policy.validate(f)?;
        rule(&self.registry_id, f)?;
        require(
            self.document_handle
                .strip_prefix("doc_")
                .is_some_and(|s| slug(s, 4, 128, true)),
        )
    }
}

impl DocumentHandle {
    pub fn policy(&self) -> &Policy {
        match self {
            Self::Registered { registration, .. } => &registration.policy,
            Self::SignedBy { policy, .. } => policy,
        }
    }
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Registered { .. } => "registered",
            Self::SignedBy { .. } => "signed_by",
        }
    }
    pub(crate) fn detached_bytes(&self) -> u64 {
        match self {
            Self::Registered { .. } => 0,
            Self::SignedBy { witness, .. } => witness.proof_bytes,
        }
    }
    pub(crate) fn validate(&self, f: &mut Fuel) -> Result<()> {
        f.step(1)?;
        match self {
            Self::Registered {
                registration,
                signature_b64: s,
            } => {
                registration.validate(f)?;
                f.step(s.len())?;
                let data = s.trim_end_matches('=');
                require(
                    s.len() >= 4
                        && s.len() % 4 == 0
                        && s.len() - data.len() <= 2
                        && data
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || b == b'+' || b == b'/'),
                )
            }
            Self::SignedBy {
                signer_subject,
                policy,
                relation_id,
                witness,
                ..
            } => {
                policy.validate(f)?;
                rule(relation_id, f)?;
                single_line(signer_subject, f)?;
                require(
                    witness.proof_bytes > 0
                        && witness.proof_id.strip_prefix("zkp_").is_some_and(|s| {
                            (16..=64).contains(&s.len())
                                && s.bytes().all(|b| matches!(b,b'0'..=b'9'|b'a'..=b'f'))
                        }),
                )
            }
        }
    }
    pub(crate) fn duplicate(&self, f: &mut Fuel) -> Result<Self> {
        let policy = self.policy();
        let extra = match self {
            Self::Registered {
                registration: r,
                signature_b64: s,
            } => [&r.document_handle, &r.registry_id, s],
            Self::SignedBy {
                signer_subject,
                relation_id,
                witness,
                ..
            } => [signer_subject, relation_id, &witness.proof_id],
        };
        for s in [&policy.id, &policy.canonicalizer].into_iter().chain(extra) {
            f.step(s.len())?;
            f.reserve(s.len())?;
        }
        Ok(self.clone())
    }
}

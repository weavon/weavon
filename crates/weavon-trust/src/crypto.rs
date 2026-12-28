mod ecdsa;
mod hash;
mod modulus;
mod rsa;

use std::error::Error;
use std::fmt;

use weavon_core::pack::{PublicKey as Ed25519Key, Signature as Ed25519Signature};

pub use hash::HashAlgorithm;

/// An elliptic curve of FIPS 186-5.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum Curve {
    /// P-256 (`secp256r1`).
    P256,
    /// P-384 (`secp384r1`).
    P384,
    /// P-521 (`secp521r1`).
    P521,
}

impl Curve {
    /// Returns the uncompressed SEC 1 encoding (`0x04 || x || y`) of a
    /// compressed (`0x02` or `0x03`) or uncompressed (`0x04`) point on this
    /// curve, or `None` when the point is invalid.
    pub fn uncompressed_point(self, point: &[u8]) -> Option<Vec<u8>> {
        ecdsa::uncompressed_point(self, point)
    }
}

/// An algorithm that signs a message.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum SignatureAlgorithm {
    /// Ed25519 (RFC 8032). It takes the message and no digest.
    Ed25519,
    /// RSASSA-PKCS1-v1_5 (RFC 8017, 8.2).
    RsaPkcs1(HashAlgorithm),
    /// RSASSA-PSS (RFC 8017, 8.1), whose mask uses the same hash.
    RsaPss {
        /// The hash of the message and of the mask.
        hash: HashAlgorithm,
        /// The number of salt bytes.
        salt_len: usize,
    },
    /// ECDSA (FIPS 186-5, 6). The curve comes from the key.
    Ecdsa(HashAlgorithm),
}

impl SignatureAlgorithm {
    /// Returns the hash that the message digest of a signature with this
    /// algorithm uses. For Ed25519 it is SHA-512 (RFC 8419, 3.1).
    pub fn hash(self) -> HashAlgorithm {
        match self {
            SignatureAlgorithm::Ed25519 => HashAlgorithm::Sha512,
            SignatureAlgorithm::RsaPkcs1(hash)
            | SignatureAlgorithm::RsaPss { hash, .. }
            | SignatureAlgorithm::Ecdsa(hash) => hash,
        }
    }

    pub(crate) fn fits(self, key: &PublicKey) -> bool {
        match key {
            PublicKey::Ed25519(_) => self == SignatureAlgorithm::Ed25519,
            PublicKey::Rsa { .. } => matches!(
                self,
                SignatureAlgorithm::RsaPkcs1(_) | SignatureAlgorithm::RsaPss { .. }
            ),
            PublicKey::Ecdsa { .. } => matches!(self, SignatureAlgorithm::Ecdsa(_)),
            PublicKey::Other(_) => false,
        }
    }
}

/// The public key of a certificate.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum PublicKey {
    /// An Ed25519 key.
    Ed25519([u8; 32]),
    /// An RSA key.
    Rsa {
        /// The modulus, as big-endian bytes with no zero byte in front.
        modulus: Vec<u8>,
        /// The public exponent, in the same form.
        exponent: Vec<u8>,
    },
    /// A key on an elliptic curve.
    Ecdsa {
        /// The curve.
        curve: Curve,
        /// The point, in the form of SEC 1 (2.3.3).
        point: Vec<u8>,
    },
    /// A key of an algorithm that this crate does not know, as the bytes of
    /// its `SubjectPublicKeyInfo`.
    Other(Vec<u8>),
}

/// Why a signature did not pass its check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[non_exhaustive]
pub enum VerifyError {
    /// The signature does not belong to the message and the key.
    Invalid,
    /// The verifier does not know the algorithm, or the key does not fit it.
    Unsupported,
    /// The key is too short to trust. An RSA key needs 2048 bits.
    WeakKey,
}

impl fmt::Display for VerifyError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            VerifyError::Invalid => "the signature does not match the signed data",
            VerifyError::Unsupported => "the signature algorithm is not supported",
            VerifyError::WeakKey => "the key is too short",
        })
    }
}

impl Error for VerifyError {}

/// Checks signatures. [`BuiltinVerifier`] knows Ed25519, RSA and ECDSA. An
/// implementation for a different algorithm can pass the others on to it.
pub trait SignatureVerifier {
    /// Checks that `signature` signs `message` with the private part of
    /// `key`.
    ///
    /// # Errors
    ///
    /// A [`VerifyError`] for each signature that does not pass.
    fn verify(
        &self,
        key: &PublicKey,
        algorithm: SignatureAlgorithm,
        message: &[u8],
        signature: &[u8],
    ) -> Result<(), VerifyError>;
}

/// The checks that this crate has for Ed25519, RSA with 2048 to 8192 bits,
/// and ECDSA on P-256, P-384 and P-521.
///
/// It reads public data only, so its time can depend on the values.
#[derive(Debug, Clone, Copy, Default)]
pub struct BuiltinVerifier;

impl SignatureVerifier for BuiltinVerifier {
    fn verify(
        &self,
        key: &PublicKey,
        algorithm: SignatureAlgorithm,
        message: &[u8],
        signature: &[u8],
    ) -> Result<(), VerifyError> {
        match (key, algorithm) {
            (PublicKey::Ed25519(key), SignatureAlgorithm::Ed25519) => {
                let signature =
                    Ed25519Signature::from_slice(signature).ok_or(VerifyError::Invalid)?;
                Ed25519Key::from_bytes(*key)
                    .verify(message, &signature)
                    .map_err(|_| VerifyError::Invalid)
            }
            (PublicKey::Rsa { modulus, exponent }, SignatureAlgorithm::RsaPkcs1(hash)) => {
                rsa::Key::new(modulus, exponent)?.verify_pkcs1(hash, message, signature)
            }
            (
                PublicKey::Rsa { modulus, exponent },
                SignatureAlgorithm::RsaPss { hash, salt_len },
            ) => rsa::Key::new(modulus, exponent)?.verify_pss(hash, salt_len, message, signature),
            (PublicKey::Ecdsa { curve, point }, SignatureAlgorithm::Ecdsa(hash)) => {
                ecdsa::verify(*curve, point, &hash.digest(message), signature)
            }
            _ => Err(VerifyError::Unsupported),
        }
    }
}

/// A private key that signs, with the certificates of its owner.
///
/// The crate never sees the private key. An implementation can hold it in
/// memory, or it can call a PKCS#11 token, a hardware security module or a
/// key service. [`Ed25519Backend`] holds a key in memory.
pub trait KeyBackend {
    /// Returns the algorithm of [`KeyBackend::sign`].
    fn algorithm(&self) -> SignatureAlgorithm;

    /// Returns the DER certificates, first the one of the key, then each
    /// certificate that issued the one before it.
    fn certificates(&self) -> &[Vec<u8>];

    /// Signs `message`. A device that takes a digest gets it from
    /// [`HashAlgorithm::digest`] of the hash of the algorithm.
    ///
    /// An ECDSA signature has the DER form `SEQUENCE { r, s }`.
    ///
    /// # Errors
    ///
    /// The error of the device or the service.
    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, Box<dyn Error + Send + Sync>>;
}

/// An Ed25519 key in memory.
#[derive(Debug)]
pub struct Ed25519Backend {
    key: weavon_core::pack::SigningKey,
    certificates: Vec<Vec<u8>>,
}

impl Ed25519Backend {
    /// Returns the backend of the key with this RFC 8032 seed, and the
    /// certificates that [`KeyBackend::certificates`] gives.
    pub fn new(
        seed: [u8; weavon_core::pack::SEED_LEN],
        certificates: impl Into<Vec<Vec<u8>>>,
    ) -> Self {
        Ed25519Backend {
            key: weavon_core::pack::SigningKey::from_seed(seed),
            certificates: certificates.into(),
        }
    }
}

impl KeyBackend for Ed25519Backend {
    fn algorithm(&self) -> SignatureAlgorithm {
        SignatureAlgorithm::Ed25519
    }

    fn certificates(&self) -> &[Vec<u8>] {
        &self.certificates
    }

    fn sign(&self, message: &[u8]) -> Result<Vec<u8>, Box<dyn Error + Send + Sync>> {
        Ok(self.key.sign(message).to_bytes().to_vec())
    }
}

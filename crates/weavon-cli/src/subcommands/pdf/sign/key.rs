//! Key files and certificate files.

use crate::BoxError;
use crate::Result;
use crate::lists::CollectVec as _;
use std::error::Error;
use std::path::Path;

use weavon::pack::SigningKey;
use weavon_trust::{HashAlgorithm, KeyBackend, PublicKey, SignatureAlgorithm};

use super::super::edit::failed;
use super::ecdsa::{P256, P384, PrivateKey};
use crate::subcommands::check::x509::{
    self, Block, INTEGER, MAX_FILE, OCTET_STRING, OID, SEQUENCE, Secret, blocks, element, only,
};
use crate::subcommands::publish::read;

/// The curve of an RFC 5915 key.
const CURVE: u8 = 0xA0;

const OID_EC_KEY: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x02, 0x01];
const OID_P256: &[u8] = &[0x2A, 0x86, 0x48, 0xCE, 0x3D, 0x03, 0x01, 0x07];
const OID_P384: &[u8] = &[0x2B, 0x81, 0x04, 0x00, 0x22];
const OID_ED25519: &[u8] = &[0x2B, 0x65, 0x70];

pub(super) enum Key {
    Ed25519(SigningKey),
    Ecdsa(PrivateKey),
}

impl Key {
    /// Reads a key with the DER form of PKCS#8 (RFC 5208) or of SEC 1
    /// (RFC 5915).
    #[cold]
    #[inline(never)]
    fn from_der(der: &[u8]) -> Option<Self> {
        let mut key = only(der, SEQUENCE)?;
        element(&mut key, INTEGER)?;
        if key.first() != Some(&SEQUENCE) {
            return Key::from_sec1(der, None);
        }
        let mut algorithm = element(&mut key, SEQUENCE)?;
        let secret = element(&mut key, OCTET_STRING)?;
        match element(&mut algorithm, OID)? {
            OID_EC_KEY => Key::from_sec1(secret, Some(element(&mut algorithm, OID)?)),
            OID_ED25519 => {
                let seed = only(secret, OCTET_STRING)?.try_into().ok()?;
                Some(Key::Ed25519(SigningKey::from_seed(seed)))
            }
            _ => None,
        }
    }

    fn from_sec1(der: &[u8], curve: Option<&[u8]>) -> Option<Self> {
        let mut key = only(der, SEQUENCE)?;
        element(&mut key, INTEGER)?;
        let secret = element(&mut key, OCTET_STRING)?;
        let curve = match curve {
            Some(curve) => curve,
            None => only(element(&mut key, CURVE)?, OID)?,
        };
        let curve = match curve {
            OID_P256 => &P256,
            OID_P384 => &P384,
            _ => return None,
        };
        PrivateKey::new(curve, secret).map(Key::Ecdsa)
    }

    /// Returns the public key with the form that a certificate has.
    pub(super) fn public_key(&self) -> Vec<u8> {
        match self {
            Key::Ed25519(key) => key.public_key().as_bytes().to_vec(),
            Key::Ecdsa(key) => key.public_key(),
        }
    }
}

pub(super) struct Signer {
    key: Key,
    certificates: Vec<Vec<u8>>,
    /// The first and the last second of the certificate of the key.
    pub(super) validity: (i64, i64),
}

impl Signer {
    /// Reads the key from `key`, and the certificates from `certificates` or
    /// from `key`.
    #[cold]
    #[inline(never)]
    pub(super) fn read(key: &str, certificates: Option<&str>) -> Result<Self> {
        let file = Secret(read(Path::new(key), MAX_FILE)?);
        let mut found = blocks(&file.0).unwrap_or_default();
        let Some(Block { der, .. }) = found.iter().find(|block| {
            block
                .label
                .is_none_or(|label| label.ends_with("PRIVATE KEY"))
        }) else {
            return Err(no_key(key));
        };
        let Some(der) = der else {
            return Err(failed(say!(
                "the key in {} has a password. Write it to a new file without the password, for example with `openssl pkey -in {} -out plain.pem`",
                key,
                key
            )));
        };
        let own = Key::from_der(&der.0).ok_or_else(|| no_key(key))?;
        let place = certificates.unwrap_or(key);
        let file;
        let found = match certificates {
            Some(path) => {
                file = read(Path::new(path), MAX_FILE)?;
                blocks(&file)
            }
            None => {
                found.retain(|block| block.label.is_some());
                Some(found)
            }
        };
        let mut found = x509::certificates(found).map_err(|problem| {
            failed(say!(
                "the file {} {}. Give the certificate of the key with --cert",
                place,
                problem
            ))
        })?;
        let public_key = own.public_key();
        let Some(at) = found.iter().position(|one| match one.public_key() {
            PublicKey::Ed25519(bytes) => bytes[..] == public_key,
            PublicKey::Ecdsa { point, .. } => *point == public_key,
            _ => false,
        }) else {
            // SEC 1 (2.3.3) starts each form of a point with one byte and x.
            let x = &public_key[1..=public_key.len() / 2];
            let is_compressed = found.iter().any(|one| {
                matches!(one.public_key(), PublicKey::Ecdsa { point, .. } if point.get(1..) == Some(x))
            });
            return Err(match is_compressed {
                true => failed(say!(
                    "the certificate in {} has the compressed form of the public key. Weavon needs a certificate with the uncompressed form",
                    place
                )),
                false => failed(say!("no certificate in {} belongs to the key", place)),
            });
        };
        found[..=at].rotate_right(1);
        Ok(Signer {
            key: own,
            validity: found[0].validity(),
            certificates: found.iter().map(|one| one.der().to_vec()).collect_vec(),
        })
    }

    pub(super) fn is_p256(&self) -> bool {
        self.algorithm() == SignatureAlgorithm::Ecdsa(HashAlgorithm::Sha256)
    }
}

fn no_key(path: &str) -> BoxError {
    failed(say!(
        "the file {} has no private key that Weavon can use. Give a P-384, P-256 or Ed25519 key as a PEM or DER file",
        path
    ))
}

impl KeyBackend for Signer {
    fn algorithm(&self) -> SignatureAlgorithm {
        match &self.key {
            Key::Ed25519(_) => SignatureAlgorithm::Ed25519,
            Key::Ecdsa(key) => SignatureAlgorithm::Ecdsa(key.curve.algorithm),
        }
    }

    fn certificates(&self) -> &[Vec<u8>] {
        &self.certificates
    }

    fn sign(&self, message: &[u8]) -> std::result::Result<Vec<u8>, Box<dyn Error + Send + Sync>> {
        Ok(match &self.key {
            Key::Ed25519(key) => key.sign(message).to_bytes().to_vec(),
            Key::Ecdsa(key) => key.sign(message),
        })
    }
}
